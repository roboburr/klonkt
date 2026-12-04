// De teller wijzigt in dezelfde transactie als de data. Ook andere processen
// en rechtstreeks geïmporteerde rijen worden daardoor na de commit zichtbaar.
export function watchTable(db, name, table, key, predicate = () => '1', columns = '') {
  for (const op of ['INSERT', 'UPDATE', 'DELETE']) {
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
  for (const table of ['sites', 'posts', 'site_members', 'audio_tracks', 'playlists', 'shows', 'media']) {
    watchTable(db, 'site_' + table, table, r => "'admin-site:' || " + r + (table === 'sites' ? '.id' : '.site_id'));
  }
  watchTable(db, 'own_account', 'users', r => "'account:' || " + r + '.id');
  // Alleen de instantie-eigenaar ontvangt deze brede beheerteller.
  for (const table of ['users', 'sites', 'posts', 'app_settings', 'site_members', 'audio_tracks', 'playlists', 'shows', 'media']) {
    watchTable(db, 'admin_' + table, table, () => "'admin'");
  }
}

export function liveVersion(db, key) {
  return db.prepare('SELECT rev FROM live_revisions WHERE topic = ?').pluck().get(key) || 0;
}

export function liveKey(topic, site, user) {
  if (topic === 'account') return 'account:' + user.id;
  if (topic === 'reader' || topic === 'admin-site') return topic + ':' + site.id;
  if (topic === 'fediverse') return 'fediverse:' + site.slug;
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
