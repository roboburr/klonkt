// De teller wijzigt in dezelfde transactie als de data. Ook andere processen
// en rechtstreeks geïmporteerde rijen worden daardoor na de commit zichtbaar.
export function watchTable(db, name, table, key, predicate = () => '1', columns = '', operations = ['INSERT', 'UPDATE', 'DELETE']) {
  for (const op of operations) {
    const row = op === 'DELETE' ? 'OLD' : 'NEW';
    const change = op === 'UPDATE' && columns ? 'UPDATE OF ' + columns : op;
    const bump = (alias, when) => `INSERT INTO live_revisions (topic, rev)
      SELECT ${key(alias)}, 1 WHERE ${when}
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;`;
    const oldScope = op === 'UPDATE' ? bump('OLD', `(${predicate('OLD')}) AND
      (NOT (${predicate('NEW')}) OR ${key('OLD')} IS NOT ${key('NEW')})`) : '';
    db.exec(`CREATE TRIGGER IF NOT EXISTS live_${name}_${op} AFTER ${change} ON ${table} BEGIN
      ${bump(row, predicate(row))}
      ${oldScope}
    END`);
  }
}

export function installLiveState(db) {
  db.exec('CREATE TABLE IF NOT EXISTS live_revisions (topic TEXT PRIMARY KEY, rev INTEGER NOT NULL)');
  installLiveEvents(db);
  const listed = r => `${r}.status = 'published' AND coalesce(${r}.ap_visibility, '') <> 'direct'`;
  watchTable(db, 'reader', 'posts', r => "'reader:' || " + r + '.site_id', listed,
    'site_id, slug, title, content, excerpt, status, pinned, published_at, cover_image_url, cover_video_url, cover_alt, ap_visibility, fan_only, paid, paid_min_cents, nsfw, content_warning, type, tags');
  const relatedSite = (r, field) => `(SELECT s.${field} FROM sites s JOIN posts p ON p.site_id = s.id WHERE p.id = ${r}.post_id)`;
  watchTable(db, 'reader_responses', 'ap_interactions', r => "'reader:' || " + relatedSite(r, 'id'),
    r => `coalesce(${r}.visibility, 'public') IN ('public', 'quiet') AND EXISTS (
      SELECT 1 FROM posts p WHERE p.id = ${r}.post_id AND ${listed('p')})`,
    'content, media_json, visibility');
  watchTable(db, 'inbox_responses', 'ap_interactions', r => "'fediverse:' || " + relatedSite(r, 'slug'),
    r => relatedSite(r, 'id') + ' IS NOT NULL');
  for (const table of ['ap_feed_state', 'ap_following', 'ap_followers', 'ap_blocks', 'ap_read_markers', 'ap_guardian_offers', 'ap_guardianships']) {
    watchTable(db, table, table, r => "'fediverse:' || " + r + '.slug');
  }
  watchTable(db, 'reactions', 'ap_my_reactions', r => "'fediverse:' || " + r + '.site_slug');
  watchTable(db, 'notif_seen', 'app_settings', r => "'fediverse:' || substr(" + r + '.key, 17)', r => r + ".key GLOB 'fedi_notif_seen:*'");
  watchTable(db, 'thread_seen', 'ap_thread_read_markers', r => "'fediverse:' || " + r + '.slug');
  const dashboard = (pane, slug) => "'dashboard-" + pane + ":' || " + slug;
  watchTable(db, 'dashboard_feed', 'ap_timeline', r => dashboard('feed', r + '.slug'));
  watchTable(db, 'dashboard_reactions', 'ap_my_reactions', r => dashboard('feed', r + '.site_slug'));
  watchTable(db, 'dashboard_following', 'ap_following', r => dashboard('contacts', r + '.slug'), undefined,
    'slug, actor_uri, name, handle, icon, status');
  watchTable(db, 'dashboard_followers', 'ap_followers', r => dashboard('contacts', r + '.slug'), undefined,
    'slug, actor_uri, name, handle, icon');
  // Beheeracties wijzigen ook velden die eerder niet in de korte contactenlijst stonden.
  watchTable(db, 'dashboard_connect_cirkel', 'ap_following', r => dashboard('contacts', r + '.slug'), undefined,
    'auto_boost, url', ['UPDATE']);
  watchTable(db, 'dashboard_connect_sent', 'ap_following', r => dashboard('contacts', r + '.slug'), undefined,
    'follow_id, follow_failed_at', ['UPDATE']);
  watchTable(db, 'dashboard_connect_delivery', 'ap_followers', r => dashboard('contacts', r + '.slug'), undefined,
    'last_delivery_at, last_error_at', ['UPDATE']);
  watchTable(db, 'dashboard_connect_requests', 'ap_pending_follows', r => dashboard('contacts', r + '.ward_slug'));
  watchTable(db, 'dashboard_connect_guardians', 'ap_guardianships', r => dashboard('contacts', r + '.slug'));
  watchTable(db, 'dashboard_connect_settings', 'sites', r => dashboard('contacts', r + '.slug'), undefined,
    'approve_followers, moved_to, hub_invite_until', ['UPDATE']);
  watchTable(db, 'dashboard_new_followers', 'ap_followers', r => dashboard('messages', r + '.slug'), undefined,
    'slug, actor_uri, created_at');
  for (const table of ['ap_mentions', 'ap_reports', 'ap_guardian_offers', 'ap_guardian_offer_accepts', 'ap_guardianships']) {
    watchTable(db, 'dashboard_' + table, table, r => dashboard('messages', r + '.slug'));
  }
  watchTable(db, 'dashboard_sent', 'ap_outbox', r => dashboard('messages', r + '.site_slug'));
  watchTable(db, 'dashboard_replies', 'ap_interactions', r => dashboard('messages', relatedSite(r, 'slug')),
    r => relatedSite(r, 'id') + ' IS NOT NULL');
  watchTable(db, 'dashboard_seen', 'app_settings', r => dashboard('messages', 'substr(' + r + '.key, 17)'),
    r => r + ".key GLOB 'fedi_notif_seen:*'");
  watchTable(db, 'dashboard_thread_seen', 'ap_thread_read_markers', r => dashboard('messages', r + '.slug'));
  const postSite = r => '(SELECT slug FROM sites WHERE id = ' + r + '.site_id)';
  watchTable(db, 'dashboard_post_links', 'posts', r => dashboard('messages', postSite(r)),
    r => postSite(r) + ' IS NOT NULL AND (' + [
      `CASE WHEN json_valid(${r}.poll_json) THEN json_extract(${r}.poll_json, '$.closed') = 1 ELSE 0 END`,
      `EXISTS (SELECT 1 FROM ap_interactions WHERE post_id = ${r}.id)`,
      `EXISTS (SELECT 1 FROM ap_outbox WHERE post_id = ${r}.id)`,
    ].join(' OR ') + ')', 'site_id, slug, title, poll_json');
  for (const table of ['sites', 'posts', 'site_members', 'audio_tracks', 'playlists', 'shows', 'media']) {
    watchTable(db, 'site_' + table, table, r => "'admin-site:' || " + r + (table === 'sites' ? '.id' : '.site_id'));
  }
  watchTable(db, 'own_account', 'users', r => "'account:' || " + r + '.id');
  // Alleen de instantie-eigenaar ontvangt deze brede beheerteller.
  for (const table of ['users', 'sites', 'posts', 'app_settings', 'site_members', 'audio_tracks', 'playlists', 'shows', 'media']) {
    watchTable(db, 'admin_' + table, table, () => "'admin'");
  }
}

// Een teller zegt DAT de Krant veranderde, niet WAT. Daarmee kan een open
// weergave alleen het hele vak opnieuw ophalen, ook als het nieuwe item er
// nooit in zou staan (een ander account, een ander filter). Deze rijen zeggen
// wat er gebeurde, per item: de service worker beslist ermee of het vak het
// item kan bevatten (shaer-1lt4). Ze leven kort: wie ze mist, krijgt de
// teller nog, en een teller zonder gebeurtenissen betekent "haal het vak op".
const FEED_EVENT_MEDIA = r => `(SELECT group_concat(DISTINCT substr(m.value ->> '$.type', 1, instr(m.value ->> '$.type', '/') - 1))
  FROM json_each(CASE WHEN json_valid(${r}.media_json) THEN ${r}.media_json ELSE '[]' END) m
  WHERE m.type = 'object' AND instr(m.value ->> '$.type', '/') > 1)`;
export const LIVE_EVENT_LIMIT = 200;
export const LIVE_EVENT_TTL = 600;

function installLiveEvents(db) {
  db.exec(`CREATE TABLE IF NOT EXISTS live_events (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    topic TEXT NOT NULL,
    kind TEXT NOT NULL,
    ref TEXT,
    author TEXT,
    media TEXT,
    at INTEGER NOT NULL DEFAULT (unixepoch())
  )`);
  db.exec('CREATE INDEX IF NOT EXISTS idx_live_events_topic ON live_events(topic, seq)');
  const feed = r => "'dashboard-feed:' || " + r;
  const event = (name, table, op, row, topic, kind, ref, author = 'NULL', media = 'NULL') =>
    db.exec(`CREATE TRIGGER IF NOT EXISTS live_event_${name}_${op} AFTER ${op} ON ${table} BEGIN
      INSERT INTO live_events (topic, kind, ref, author, media)
      VALUES (${topic(row)}, '${kind}', ${row}.${ref}, ${author}, ${media});
    END`);
  event('timeline', 'ap_timeline', 'INSERT', 'NEW', r => feed(r + '.slug'), 'post', 'id', 'NEW.author_uri', FEED_EVENT_MEDIA('NEW'));
  event('timeline', 'ap_timeline', 'UPDATE', 'NEW', r => feed(r + '.slug'), 'change', 'id');
  event('timeline', 'ap_timeline', 'DELETE', 'OLD', r => feed(r + '.slug'), 'remove', 'id');
  for (const [op, row] of [['INSERT', 'NEW'], ['UPDATE', 'NEW'], ['DELETE', 'OLD']]) {
    event('reaction', 'ap_my_reactions', op, row, r => feed(r + '.site_slug'), 'reaction', 'target_uri');
  }
  pruneLiveEvents(db);
}

export function pruneLiveEvents(db, ttl = LIVE_EVENT_TTL) {
  db.prepare('DELETE FROM live_events WHERE at < unixepoch() - ?').run(ttl);
}

export function liveEventSeq(db) {
  return db.prepare('SELECT coalesce(max(seq), 0) FROM live_events').pluck().get();
}

export function dashboardFeedTopic(slug) {
  return 'dashboard-feed:' + slug;
}

// Te veel in een keer (een backfill, een herstel van weergavenamen) heet
// overflow: dan beslist de pagina niets en haalt ze het vak gewoon op.
export function liveEvents(db, topic, since) {
  const rows = db.prepare(`SELECT seq, kind, ref, author, media FROM live_events
    WHERE topic = ? AND seq > ? ORDER BY seq LIMIT ?`).all(topic, since, LIVE_EVENT_LIMIT + 1);
  if (rows.length > LIVE_EVENT_LIMIT) return { seq: liveEventSeq(db), events: [], overflow: true };
  return {
    seq: rows.length ? rows[rows.length - 1].seq : Math.max(since, 0),
    events: rows.map(row => {
      const out = { kind: row.kind, id: row.ref };
      if (row.kind === 'post') {
        out.author = row.author || '';
        out.media = row.media ? row.media.split(',') : [];
      }
      return out;
    }),
    overflow: false,
  };
}

export function liveVersion(db, key) {
  return db.prepare('SELECT rev FROM live_revisions WHERE topic = ?').pluck().get(key) || 0;
}

export const dashboardPanes = ['contacts', 'feed', 'messages'];

export function dashboardRevision(db, slug, pane) {
  return liveVersion(db, 'dashboard-' + pane + ':' + slug);
}

export function dashboardRevisions(db, slug) {
  return Object.fromEntries(dashboardPanes.map(pane => [pane, dashboardRevision(db, slug, pane)]));
}

export function livePayload(db, key) {
  const prefix = 'fediverse-dashboard:';
  if (!key.startsWith(prefix)) return String(liveVersion(db, key));
  const slug = key.slice(prefix.length);
  return JSON.stringify(dashboardRevisions(db, slug));
}

export function liveKey(topic, site, user) {
  if (topic === 'account') return 'account:' + user.id;
  if (topic === 'reader' || topic === 'admin-site') return topic + ':' + site.id;
  if (topic === 'fediverse' || topic === 'fediverse-dashboard') return topic + ':' + site.slug;
  return topic;
}

export function livePage(view, site, user, pap) {
  if (!pap && view === 'pages/account' && user) return 'account';
  if (!pap && site) {
    if (['pages/home', 'pages/post'].includes(view)) return 'reader';
    if (['pages/news', 'pages/connect', 'pages/messages', 'pages/blocking'].includes(view)) return 'fediverse';
    if (view.startsWith('pages/admin') && user) return user.role === 'god' ? 'admin' : 'admin-site';
  }
  return '';
}
