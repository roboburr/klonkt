// Je account opheffen (shaer-5k8g): dicht op het verzoek, weg na veertien dagen.
//
// De belangrijkste toets is de laatste vraag: staat er daarna nog IETS van deze
// persoon? Die vult elke tabel waar een account in voorkomt, heft het op, en
// zoekt dan de hele database af op zijn id, adres en mailadres. Een nieuwe tabel
// die iemand vergeet op te ruimen, valt daar of in de schematoets om.
import { test, beforeEach } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const ROOT = fs.mkdtempSync(path.join(os.tmpdir(), 'klonkt-departure-'));
process.env.KLONKT_MODE = 'pap';
process.env.DATABASE_PATH = ':memory:';
process.env.MEDIA_PATH = path.join(ROOT, 'media');
process.env.AUDIO_PATH = path.join(ROOT, 'audio');
process.env.PUBLIC_BASE_URL = 'https://pap.test';
process.on('exit', () => fs.rmSync(ROOT, { recursive: true, force: true }));

const { default: db, initializeDatabase } = await import('../src/config/database.js');
initializeDatabase();
const AP = (await import('../src/services/ActivityPubService.js')).default;
const D = await import('../src/services/PapDeparture.js');
const A = await import('../src/services/PapAccounts.js');
const { forgetActor } = await import('../src/services/ap-forget.js');
const { readPapActivity } = await import('../src/services/PapActivity.js');
const { papMediaSuspended } = await import('../src/services/PapStorage.js');

const DAY = 24 * 60 * 60 * 1000;
const uri = (slug) => `https://pap.test/ap/users/${slug}`;
const user = (id) => db.prepare('SELECT * FROM users WHERE id = ?').get(id);
const site = (slug) => db.prepare('SELECT * FROM sites WHERE slug = ?').get(slug);

function account(slug, role = 'member') {
  db.prepare("INSERT INTO users (id, username, email, password_hash, role, pap_status) VALUES (?,?,?,'x',?,'approved')")
    .run(`u-${slug}`, slug, `${slug}@mail.test`, role);
  db.prepare('INSERT INTO sites (id, slug, title, tagline, owner_id, profile_photo) VALUES (?,?,?,?,?,?)')
    .run(`s-${slug}`, slug, `Naam van ${slug}`, 'mijn bio', `u-${slug}`, `/media/avatars/${slug}.webp`);
}
const guards = (guardian, ward) => {
  db.prepare("INSERT INTO ap_guardianships (slug, role, other_uri, status) VALUES (?,'guardian',?,'accepted')").run(guardian, uri(ward));
  db.prepare("INSERT INTO ap_guardianships (slug, role, other_uri, status) VALUES (?,'ward',?,'accepted')").run(ward, uri(guardian));
};
const guardiansOf = (slug) => db.prepare("SELECT other_uri FROM ap_guardianships WHERE slug = ? AND role = 'ward' ORDER BY other_uri").all(slug).map((r) => r.other_uri);

const tables = () => db.prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name NOT LIKE 'posts_fts_%' ORDER BY name").all().map((r) => r.name);

beforeEach(() => {
  db.pragma('foreign_keys = OFF');
  for (const name of tables()) if (name !== 'ap_feed_rev') db.prepare(`DELETE FROM "${name}"`).run();
  db.pragma('foreign_keys = ON');
  account('baas', 'god'); account('anna'); account('ben');
});

test('op het verzoek is het account meteen dicht, en nergens meer te zien', () => {
  db.prepare("INSERT INTO oauth_tokens (token_hash, client_id, user_id, site_slug, scope) VALUES ('h','c','u-anna','anna','c2s')").run();
  const now = Date.now();
  const r = D.requestDeletion('u-anna', { now });
  assert.equal(Date.parse(r.deleteAt) - now, 14 * DAY);
  assert.equal(A.papSiteSuspended('anna'), true, 'niet meer zichtbaar');
  assert.equal(A.canFederate(user('u-anna')), false, 'niets meer plaatsen');
  assert.equal(db.prepare('SELECT COUNT(*) n FROM oauth_tokens').get().n, 0, 'de apps zijn uitgelogd');
  assert.equal(A.papSiteMuted('anna'), false, 'maar een Move en een Delete mogen nog');
  assert.equal(user('u-anna').pap_suspended_at, null, 'en het is geen schorsing');
});

test('het adres blijft bestaan zonder iets over de persoon te zeggen', () => {
  D.requestDeletion('u-anna');
  const actor = AP.buildActor('https://pap.test', site('anna'));
  assert.equal(actor.id, uri('anna'));
  assert.ok(actor.publicKey.publicKeyPem, 'de sleutel, om zijn Move mee te controleren');
  assert.ok(!JSON.stringify(actor).includes('Naam van anna') && !JSON.stringify(actor).includes('mijn bio'));
  assert.equal(actor.icon, undefined);
});

test('bedenken zet alles terug, en raakt een schorsing niet', () => {
  D.requestDeletion('u-anna');
  db.prepare("UPDATE users SET pap_suspended_at = CURRENT_TIMESTAMP WHERE id = 'u-anna'").run();
  assert.equal(D.cancelDeletion('u-anna'), true);
  assert.equal(D.closingOf('u-anna'), null);
  assert.ok(user('u-anna').pap_suspended_at, 'een beheerder schorste hem, dus dat blijft');
  db.prepare("UPDATE users SET pap_suspended_at = NULL WHERE id = 'u-anna'").run();
  assert.equal(AP.buildActor('https://pap.test', site('anna')).name, 'Naam van anna');
});

test('de beheerder kan zichzelf niet opheffen', () => {
  assert.equal(D.requestDeletion('u-baas').error, 'administrator');
});

test('een kind vraagt het eerst aan zijn guardians', () => {
  guards('ben', 'anna');
  assert.equal(D.requestDeletion('u-anna').error, 'guardians');
  assert.equal(D.closingOf('u-anna'), null, 'er is niets gebeurd');
  db.prepare("UPDATE sites SET gate_account_delete = 1 WHERE slug = 'anna'").run();
  assert.ok(D.requestDeletion('u-anna').deleteAt, 'de guardian zette de poort open');
});

test('pas na de termijn wordt er gewist', async () => {
  const now = Date.now();
  D.requestDeletion('u-anna', { now });
  await D.processDepartures(now + 13 * DAY);
  assert.ok(user('u-anna'), 'na dertien dagen staat hij er nog');
  await D.processDepartures(now + 14 * DAY + 1000);
  assert.equal(user('u-anna'), undefined);
  assert.ok(user('u-ben'), 'de buurman niet');
});

test('een beheerder ziet daarna nog wie het was, bij naam', async () => {
  D.requestDeletion('u-anna');
  await D.deleteAccount('u-anna');
  assert.deepEqual(readPapActivity(null).entries.map((e) => [e.action, e.actor_name]),
    [['account.deleted', 'anna'], ['account.closing', 'anna']]);
});

test('wie niet om opheffen vroeg, wordt nooit gewist', async () => {
  assert.equal(await D.deleteAccount('u-anna'), false);
  assert.ok(user('u-anna'));
});

test('de naam blijft bezet, en de sleutel verdwijnt als de Delete overal is', async () => {
  db.prepare("INSERT INTO ap_followers (slug, actor_uri, inbox, shared_inbox) VALUES ('anna','https://ver.test/u/x','https://ver.test/u/x/inbox','https://ver.test/inbox')").run();
  D.requestDeletion('u-anna');
  await D.deleteAccount('u-anna');
  assert.equal(A.createPendingAccount({ username: 'Anna', email: 'nieuw@mail.test', password: 'lang genoeg' }).status, 409);
  const rows = db.prepare('SELECT slug, inbox, body FROM ap_delivery').all();
  assert.deepEqual(rows.map((r) => [r.slug, r.inbox]), [['anna', 'https://ver.test/inbox']]);
  const del = JSON.parse(rows[0].body);
  assert.equal(del.type, 'Delete');
  assert.equal(del.object, uri('anna'));
  assert.ok(AP.buildDepartedActor('https://pap.test', 'anna').publicKey.publicKeyPem);
  await D.processDepartures(Date.now() + 5 * DAY);
  assert.ok(AP.buildDepartedActor('https://pap.test', 'anna'), 'er wacht nog een Delete, dus de sleutel blijft');
  db.prepare('DELETE FROM ap_delivery').run();
  await D.processDepartures(Date.now() + 5 * DAY);
  assert.equal(AP.buildDepartedActor('https://pap.test', 'anna'), null);
});

test('de laatste guardian weghalen maakt een kind niet stilletjes zelfstandig', async () => {
  account('kind'); guards('anna', 'kind');
  D.requestDeletion('u-anna');
  await D.deleteAccount('u-anna');
  assert.deepEqual(guardiansOf('kind'), [uri('anna')], 'de grenzen blijven staan');
  forgetActor(uri('anna'));
  assert.deepEqual(guardiansOf('kind'), [uri('anna')]);

  account('kind2'); account('cor'); guards('cor', 'kind2'); guards('ben', 'kind2');
  D.requestDeletion('u-cor');
  await D.deleteAccount('u-cor');
  assert.deepEqual(guardiansOf('kind2'), [uri('ben')], 'met een ander erbij mag hij wel gaan');
});

test('een kind dat weg is staat niet meer bij zijn guardian', async () => {
  guards('ben', 'anna');
  db.prepare("UPDATE sites SET gate_account_delete = 1 WHERE slug = 'anna'").run();
  D.requestDeletion('u-anna');
  await D.deleteAccount('u-anna');
  assert.equal(db.prepare("SELECT COUNT(*) n FROM ap_guardianships WHERE slug = 'ben'").get().n, 0);
});

test('een hulpvraag blijft bij de guardian, ook als het account weg is', () => {
  const ins = db.prepare('INSERT INTO ap_mentions (slug, object_uri, actor_uri, content, help_request) VALUES (?,?,?,?,?)');
  ins.run('ben', 'https://ver.test/n/1', 'https://ver.test/u/kind', 'help', 1);
  ins.run('ben', 'https://ver.test/n/2', 'https://ver.test/u/kind', 'hoi', 0);
  db.prepare("UPDATE ap_mentions SET visibility = 'public'").run();
  forgetActor('https://ver.test/u/kind');
  assert.deepEqual(db.prepare('SELECT object_uri FROM ap_mentions').all().map((r) => r.object_uri), ['https://ver.test/n/1']);
});

test('zijn bestanden gaan weg, die van een ander blijven', async () => {
  const write = (rel) => {
    const file = path.join(process.env.MEDIA_PATH, rel);
    fs.mkdirSync(path.dirname(file), { recursive: true });
    fs.writeFileSync(file, rel);
    return file;
  };
  const own = ['reply-media/a.mp4', 'reply-media/a.mp4.poster.jpg', '.thumbs/480/reply-media/a.mp4.poster.jpg.webp', 'avatars/anna.webp', '.thumbs/96/avatars/anna.webp.webp'].map(write);
  const others = ['reply-media/b.png', 'avatars/ben.webp'].map(write);
  const owner = db.prepare('INSERT INTO pap_media_owners (path, user_id) VALUES (?,?)');
  owner.run('reply-media/a.mp4', 'u-anna'); owner.run('reply-media/b.png', 'u-ben');
  // Anna plaatst een bericht met het plaatje van Ben erin: dat maakt het niet van haar.
  db.prepare("INSERT INTO posts (id, site_id, slug, author_id, title, content, status) VALUES ('p','s-anna','p','u-anna','','<img src=\"/media/reply-media/b.png\">','published')").run();
  D.requestDeletion('u-anna');
  await D.deleteAccount('u-anna');
  assert.deepEqual(own.filter((f) => fs.existsSync(f)), []);
  assert.deepEqual(others.filter((f) => !fs.existsSync(f)), []);
  assert.equal(db.prepare("SELECT files FROM pap_departed WHERE slug = 'anna'").get().files, null);
});

// ── Een gesprek is van iedereen die erin zit (Barts besluit, 17-12) ──

const message = (slug, id, from, content, { visibility = 'direct', media = null } = {}) => db.prepare(`INSERT INTO ap_mentions
  (slug, object_uri, actor_uri, actor_name, actor_handle, content, published, visibility, conv, media_json) VALUES (?,?,?,?,?,?,?,?,?,?)`)
  .run(slug, id, uri(from), from, `@${from}@pap.test`, content, `2026-12-01T10:0${id.slice(-1)}:00Z`, visibility, uri(from), media && JSON.stringify(media));
const reads = (slug, other) => AP.conversationHistory(slug, uri(other)).rows.map((r) => r.ref);

test('wie weggaat neemt het gesprek niet mee van wie blijft', async () => {
  message('ben', 'm1', 'anna', 'kom je morgen?');
  message('ben', 'm2', 'anna', 'kijk allemaal', { visibility: 'public' });
  db.prepare("INSERT INTO ap_outbox (id, site_slug, post_id, to_actor, to_actors, content, visibility, conv) VALUES ('o1','ben','',?,?,'ja','direct',?)")
    .run(uri('anna'), JSON.stringify([uri('anna')]), uri('anna'));
  AP.markRead('ben', 'm1');
  D.requestDeletion('u-anna');
  assert.deepEqual(reads('ben', 'anna').sort(), ['m1', 'o1'], 'ook al als het account alleen nog dicht is');
  await D.deleteAccount('u-anna');
  assert.deepEqual(reads('ben', 'anna').sort(), ['m1', 'o1'], 'en daarna; alleen het openbare bericht is weg');
  assert.equal(AP.getDirectMessages('ben', 10)[0].actor_name, 'anna', 'met haar naam er nog bij');
  assert.equal(AP.unreadPerConversation('ben').size, 0, 'en het wordt niet opeens ongelezen');
});

test('hetzelfde als zij op een andere server woonde', () => {
  db.prepare("INSERT INTO posts (id, site_id, slug, author_id, title, content, status) VALUES ('p-ben','s-ben','p','u-ben','','x','published')").run();
  const reply = db.prepare("INSERT INTO ap_interactions (kind, post_id, object_uri, actor_uri, content, visibility) VALUES ('reply','p-ben',?,'https://ver.test/u/x',?,?)");
  reply.run('https://ver.test/n/1', 'onder ons', 'direct');
  reply.run('https://ver.test/n/2', 'voor iedereen', 'public');
  forgetActor('https://ver.test/u/x');
  assert.deepEqual(db.prepare('SELECT content FROM ap_interactions').all().map((r) => r.content), ['onder ons']);
});

test('een schorsing is geen deelnemer: die verbergt het gesprek wel', () => {
  message('ben', 'm1', 'anna', 'kom je morgen?');
  db.prepare("UPDATE users SET pap_suspended_at = CURRENT_TIMESTAMP WHERE id = 'u-anna'").run();
  assert.deepEqual(reads('ben', 'anna'), []);
});

test('een foto in een gesprek blijft, tot de laatste die hem kreeg weg is', async () => {
  account('cor');
  const photo = path.join(process.env.MEDIA_PATH, 'reply-media/samen.png');
  fs.mkdirSync(path.dirname(photo), { recursive: true });
  fs.writeFileSync(photo, 'samen');
  db.prepare("INSERT INTO pap_media_owners (path, user_id) VALUES ('reply-media/samen.png','u-anna')").run();
  const media = [{ url: 'https://pap.test/media/reply-media/samen.png', type: 'image/png' }];
  message('ben', 'm1', 'anna', 'kijk', { media });
  message('cor', 'm1', 'anna', 'kijk', { media });
  D.requestDeletion('u-anna');
  assert.equal(papMediaSuspended('/reply-media/samen.png'), false, 'te zien terwijl haar account dicht is');
  await D.deleteAccount('u-anna');
  assert.ok(fs.existsSync(photo));
  D.requestDeletion('u-ben');
  await D.deleteAccount('u-ben');
  assert.ok(fs.existsSync(photo), 'Cor heeft hem nog');
  D.requestDeletion('u-cor');
  await D.deleteAccount('u-cor');
  assert.equal(fs.existsSync(photo), false);
});

test('een bericht aan iemand die vertrekt mislukt, in plaats van te verdwijnen', async () => {
  const send = () => AP.deliverDirectNote(site('ben'), { recipients: [uri('anna')], text: 'ben je er nog?' });
  assert.ok((await send()).id);
  D.requestDeletion('u-anna');
  assert.equal(await send(), null);
  await D.deleteAccount('u-anna');
  assert.equal(await send(), null);
});

// Mastodon wist op een Delete van een account, en op een 410, ook de
// privéberichten bij de ander. Nagekeken in hun broncode (17-12).
test('een server met een privégesprek krijgt alles los, en geen Delete van het account', async () => {
  // Wat er bezorgd wordt, zonder het net op te gaan: de rij lezen voor hij loopt.
  const follow = db.prepare('INSERT INTO ap_followers (slug, actor_uri, inbox, shared_inbox) VALUES (?,?,?,?)');
  follow.run('anna', 'https://gesprek.test/u/vera', 'https://gesprek.test/u/vera/inbox', 'https://gesprek.test/inbox');
  follow.run('anna', 'https://anders.test/u/wim', 'https://anders.test/u/wim/inbox', 'https://anders.test/inbox');
  db.prepare("INSERT INTO ap_following (slug, actor_uri, inbox, follow_id, status) VALUES ('anna','https://gesprek.test/u/vera','https://gesprek.test/u/vera/inbox','https://pap.test/ap/users/anna#follow-1','accepted')").run();
  db.prepare("INSERT INTO ap_my_reactions (site_slug, target_uri, kind) VALUES ('anna','https://gesprek.test/n/5','like')").run();
  db.prepare("INSERT INTO ap_my_reactions (site_slug, target_uri, kind) VALUES ('anna','https://derde.test/n/9','boost'),('anna','https://derde.test/n/8','boost')").run();
  db.prepare("INSERT INTO ap_sent_reactions (site_slug, target_uri, kind, activity_id) VALUES ('anna','https://derde.test/n/9','boost','https://pap.test/ap/users/anna/announce/1-abc')").run();
  const post = db.prepare("INSERT INTO posts (id, site_id, slug, author_id, title, content, status) VALUES (?,'s-anna',?,'u-anna','','x',?)");
  post.run('open', 'open', 'published'); post.run('concept', 'concept', 'draft');
  const out = db.prepare("INSERT INTO ap_outbox (id, site_slug, post_id, to_actor, to_actors, content, visibility, reached) VALUES (?,'anna','',?,?,'x',?,?)");
  out.run('onder-ons', 'https://gesprek.test/u/vera', '["https://gesprek.test/u/vera"]', 'direct', '["https://gesprek.test/inbox"]');
  out.run('antwoord', 'https://anders.test/u/wim', null, null, '["https://anders.test/inbox"]');

  D.requestDeletion('u-anna');
  await D.deleteAccount('u-anna');
  const to = (host) => db.prepare('SELECT inbox, body FROM ap_delivery ORDER BY id').all()
    .filter((r) => new URL(r.inbox).host === host).map((r) => JSON.parse(r.body));
  const whole = (a) => a.type === 'Delete' && a.object === uri('anna');
  assert.ok(to('anders.test').every(whole) && to('anders.test').length > 0, 'daar ligt geen gesprek');

  const split = to('gesprek.test').filter((a) => a.actor === uri('anna'));
  assert.ok(!split.some(whole), 'anders gooit Mastodon het gesprek weg');
  const [first] = split;
  assert.equal(first.type, 'Update');
  assert.deepEqual([first.object.name, first.object.summary, first.object.icon], ['', '', undefined]);
  const deleted = new Set(split.filter((a) => a.type === 'Delete').map((a) => a.object.id));
  assert.deepEqual([...deleted].sort(), ['https://pap.test/ap/notes/antwoord', 'https://pap.test/ap/notes/open'], 'niet het privébericht, en geen concept dat ze nooit zagen');
  assert.deepEqual(split.filter((a) => ['Reject', 'Undo'].includes(a.type)).map((a) => [a.type, a.object.type, a.object.object]).sort(),
    [['Reject', 'Follow', uri('anna')], ['Undo', 'Announce', 'https://derde.test/n/9'], ['Undo', 'Follow', 'https://gesprek.test/u/vera'], ['Undo', 'Like', 'https://gesprek.test/n/5']]);
  assert.equal(split.find((a) => a.object?.type === 'Announce').object.id, 'https://pap.test/ap/users/anna/announce/1-abc', 'onder het id waarmee hij vertrok');
  assert.equal(A.papDepartedStatus('anna'), 404, 'en ook geen 410, want daar doet Mastodon hetzelfde op');
});

// ── Niets laten liggen ────────────────────────────────────────────

const OWNING = new Set(['slug', 'site_slug', 'ward_slug', 'guardian_slug', 'site_id', 'user_id', 'author_id', 'owner_id', 'post_id', 'user_a_id', 'user_b_id']);
const ELSEWHERE = {
  'posts.slug': 'de slug van het bericht, niet van het account',
  'sites.slug': 'de site zelf', 'sites.owner_id': 'de site zelf',
  'ap_keys.slug': 'blijft tot de Delete bezorgd is',
  'pap_departed.slug': 'houdt de naam bezet',
  'ap_outbox.post_id': 'gaat weg op site_slug',
  'pap_moderation_actions.post_id': 'gaat weg op slug',
  'ap_video_announced.post_id': 'gaat weg op slug',
};

test('elke tabel waar een account in staat, staat ook in de opruimlijst', () => {
  const known = new Set(Object.values(D.ACCOUNT_TABLES).flat().map(([table, column]) => `${table}.${column}`));
  const missing = [];
  for (const table of tables()) {
    for (const { name } of db.prepare(`PRAGMA table_info("${table}")`).all()) {
      const key = `${table}.${name}`;
      if (OWNING.has(name) && !known.has(key) && !ELSEWHERE[key]) missing.push(key);
    }
  }
  assert.deepEqual(missing, [], 'zet ze in ACCOUNT_TABLES (PapDeparture.js), of hier met een reden');
});

test('na het wissen staat er niets meer van deze persoon in de database', async () => {
  db.prepare("INSERT INTO posts (id, site_id, slug, author_id, title, content, status) VALUES ('p-anna','s-anna','hoi','u-anna','Hoi','tekst van anna','published')").run();
  db.prepare("INSERT INTO posts (id, site_id, slug, author_id, title, content, status) VALUES ('p-ben','s-ben','dag','u-ben','Dag','tekst van ben','published')").run();
  // In elke tabel één rij van Anna, en haar sporen bij Ben.
  const value = { slug: 'anna', site: 's-anna', user: 'u-anna', post: 'p-anna' };
  db.pragma('foreign_keys = OFF');
  const fill = (table, fixed) => {
    const columns = db.prepare(`PRAGMA table_info("${table}")`).all();
    const use = columns.filter((c) => c.name in fixed || (c.notnull && c.dflt_value === null) || (c.pk && !/INT/i.test(c.type)));
    db.prepare(`INSERT OR IGNORE INTO "${table}" (${use.map((c) => `"${c.name}"`).join(',')}) VALUES (${use.map(() => '?').join(',')})`)
      .run(...use.map((c) => (c.name in fixed ? fixed[c.name] : /INT|REAL|NUM/i.test(c.type) ? 1 : `vul-${table}-${c.name}`)));
  };
  for (const [kind, list] of Object.entries(D.ACCOUNT_TABLES)) for (const [table, column] of list) if (table !== 'posts') fill(table, { [column]: value[kind] });
  fill('ap_interactions', { post_id: 'p-ben', actor_uri: uri('anna'), kind: 'reply', object_uri: 'x1' });
  fill('ap_timeline', { id: 'x2', slug: 'ben', author_uri: uri('anna') });
  fill('ap_mentions', { slug: 'ben', actor_uri: uri('anna'), object_uri: 'x3', visibility: 'public' });
  fill('ap_followers', { slug: 'ben', actor_uri: uri('anna') });
  fill('ap_following', { slug: 'ben', actor_uri: uri('anna') });
  fill('ap_my_reactions', { site_slug: 'ben', target_uri: 'https://pap.test/ap/notes/p-anna', kind: 'like' });
  db.prepare("INSERT INTO app_settings (key, value) VALUES ('fedi_notif_seen:anna', 'nu')").run();
  db.pragma('foreign_keys = ON');

  D.requestDeletion('u-anna');
  assert.equal(await D.deleteAccount('u-anna'), true);

  const trace = /\bu-anna\b|\bs-anna\b|\bp-anna\b|anna@mail\.test|ap\/users\/anna\b|tekst van anna|Naam van anna|:anna$/m;
  const left = {};
  for (const table of tables()) {
    for (const row of db.prepare(`SELECT * FROM "${table}"`).all()) {
      if (trace.test(Object.values(row).map(String).join('\n')) || row.slug === 'anna' || row.site_slug === 'anna' || row.ward_slug === 'anna') {
        left[table] = (left[table] || 0) + 1;
      }
    }
  }
  assert.deepEqual(Object.keys(left).sort(), ['ap_keys', 'pap_audit_events', 'pap_departed'], JSON.stringify(left));
  assert.deepEqual(db.pragma('foreign_key_check').filter((r) => !/^(media|audio_tracks|comments|conversations|messages|playlist)/.test(r.table)), []);
  assert.ok(db.prepare("SELECT 1 FROM posts WHERE id = 'p-ben'").get(), 'en wat van Ben is staat er nog');
});
