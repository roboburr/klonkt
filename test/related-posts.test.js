// Gerelateerde posts: ook uit de Cirkel, niet alleen van jezelf (shaer-69g2).
//
// Wat hier vastligt: gedeelde tags gaan voor, van wie de post ook is; daarna
// vult het nieuwste aan, om en om; en er komt onder een openbare post niets
// van een ander te staan dat niet ook op /cirkel had gemogen.
//
// In-memory SQLite. Run: npm test
import { test, after } from 'node:test';
import assert from 'node:assert/strict';

process.env.DATABASE_PATH = ':memory:';
process.env.PUBLIC_BASE_URL = 'https://klonkt.test';

const dbMod = await import('../src/config/database.js');
const db = dbMod.default;
{ const stil = console.log; console.log = () => {}; try { dbMod.initializeDatabase(); } finally { console.log = stil; } }
const { eigenTags, noteTags, kiesVerwant, eigenTitel } = await import('../src/services/related-posts.js');
const { tidySnippet, htmlToText } = await import('../src/services/cirkel-card.js');

const k = (id, dag, ...tags) => ({ id, published_at: `2026-12-${String(dag).padStart(2, '0')}T10:00:00Z`, _tags: new Set(tags) });
const ids = (l) => l.map((p) => p.id);

test('tags: het tagveld en het lijf van een vreemde note vinden elkaar', () => {
  assert.deepEqual([...eigenTags('["Live Music","2026"]')], ['livemusic'], 'een jaartal is geen onderwerp');
  assert.deepEqual([...noteTags('<p>hoi <a class="mention hashtag" href="https://m.test/tags/LiveMusic">#<span>LiveMusic</span></a></p><p>#folk</p>')],
    ['livemusic', 'folk'], 'Mastodon zet een span tussen # en woord');
  assert.deepEqual([...noteTags('<p><a href="https://x.test/#anker">https://x.test/#anker</a></p>')], []);
});

test('kiezen: gedeelde tags eerst, over beide bronnen', () => {
  const uit = kiesVerwant({ tags: new Set(['folk', 'live']),
    eigen: [k('e-nieuw', 9), k('e-folk', 1, 'folk')],
    cirkel: [k('c-nieuw', 10), k('c-beide', 2, 'folk', 'live')] });
  assert.deepEqual(ids(uit), ['c-beide', 'e-folk', 'c-nieuw']);
  assert.ok(!('_tags' in uit[0]), 'de werkvelden gaan niet mee naar de pagina');
});

test('aanvullen: om en om, zodat geen van beide de ander wegdrukt', () => {
  const druk = [10, 9, 8, 7].map((d) => k('c' + d, d));
  assert.deepEqual(ids(kiesVerwant({ tags: new Set(), eigen: [k('e2', 2), k('e1', 1)], cirkel: druk })), ['c10', 'e2', 'c9']);
  // Twee eigen met een gedeelde tag: de aanvulling komt dan uit de Cirkel.
  assert.deepEqual(ids(kiesVerwant({ tags: new Set(['x']), eigen: [k('a', 1, 'x'), k('b', 2, 'x'), k('c', 9)], cirkel: [k('ver', 1)] })), ['b', 'a', 'ver']);
  // Geen Cirkel: zoals het altijd was. Geen eigen posts: de Cirkel alleen.
  assert.deepEqual(ids(kiesVerwant({ tags: new Set(), eigen: [k('e3', 3), k('e2', 2), k('e1', 1), k('e0', 1)] })), ['e3', 'e2', 'e1']);
  assert.deepEqual(ids(kiesVerwant({ tags: new Set(), cirkel: druk })), ['c10', 'c9', 'c8']);
});

test('aanvullen rond de post: niet steeds het nieuwste (shaer-m9ba)', () => {
  // Bijna geen post heeft tags. Met 'het nieuwste' stond onder elke post
  // hetzelfde; nu komt de aanvulling uit de tijd van de post die je leest.
  const eigen = [k('e10', 10), k('e6', 6), k('e2', 2), k('e1', 1)];
  const cirkel = [k('c11', 11), k('c5', 5), k('c3', 3)];
  assert.deepEqual(ids(kiesVerwant({ tags: new Set(), eigen, cirkel, rond: '2026-12-02T10:00:00Z' })), ['e2', 'c3', 'e1']);
  assert.deepEqual(ids(kiesVerwant({ tags: new Set(), eigen, cirkel, rond: '2026-12-10 09:00:00' })), ['e10', 'c11', 'e6']);
  // Een gedeelde tag gaat nog altijd voor, hoe ver weg ook.
  assert.deepEqual(ids(kiesVerwant({ tags: new Set(['x']), eigen: [...eigen, k('ver', 1, 'x')], cirkel, rond: '2026-12-10T10:00:00Z' }))[0], 'ver');
});

test('titels: geen hashtag-ruis, en een eigen post zonder titel krijgt er een', () => {
  const tekst = tidySnippet(htmlToText('<p>Winter food. <a class="mention hashtag">#<span>grickledoodle</span></a> <a class="mention hashtag">#<span>horror</span></a></p>'));
  assert.equal(tekst, 'Winter food.');
  assert.equal(tidySnippet(htmlToText('<p>#notesArt #mastoArt</p>')), '', 'alleen tags: dan valt de kaart terug op de naam');
  assert.equal(eigenTitel({ title: '', content: '<p>Een foto van de zee</p>' }), 'Een foto van de zee');
  assert.equal(eigenTitel({ title: '', content: '<p>geheim</p>', ap_visibility: 'friends' }), '', 'uit een vriendenpost geen tekst in een lijst');
  assert.equal(eigenTitel({ title: '', content: '<p>geheim</p>', fan_only: 1 }), '');
});

// ── De pagina zelf ────────────────────────────────────────────────
db.prepare('INSERT INTO users (id, username, email, password_hash, role) VALUES (?,?,?,?,?)').run('u1', 'maker', 'u1@t', 'x', 'god');
db.prepare('INSERT INTO sites (id, slug, title, owner_id, is_primary) VALUES (?,?,?,?,1)').run('s1', 'ik', 'Ik', 'u1');
const post = (id, tags, dag) => db.prepare(`INSERT INTO posts (id, site_id, author_id, slug, title, content, status, tags, published_at)
  VALUES (?, 's1', 'u1', ?, ?, '<p>tekst</p>', 'published', ?, ?)`).run(id, id, 'Titel ' + id, JSON.stringify(tags), `2026-12-0${dag} 10:00:00`);
post('lees', ['folk'], 5);
post('eigen-folk', ['Folk'], 1);
post('buur-nieuwer', [], 6);
post('buur-ouder', [], 4);

const IK = 'https://klonkt.test/ap/users/ik';
const RADIO = 'https://radio.test/u/radio', KENNIS = 'https://elders.test/u/kennis';
const volg = (uri, uitgelicht) => db.prepare(`INSERT INTO ap_following (slug, actor_uri, status, auto_boost) VALUES ('ik', ?, 'accepted', ?)`).run(uri, uitgelicht);
volg(RADIO, 1); volg(KENNIS, 0);
const note = (id, author, name, content, { zicht = 'public', cw = null, url } = {}) =>
  db.prepare(`INSERT INTO ap_timeline (id, slug, author_uri, author_name, content, url, published, visibility, nsfw, cw)
    VALUES (?, 'ik', ?, ?, ?, ?, '2026-12-04T10:00:00Z', ?, ?, ?)`)
    .run(id, author, name, content, url === undefined ? id : url, zicht, cw ? 1 : 0, cw);

const express = (await import('express')).default;
const web = express();
web.use((req, res, next) => {
  res.locals.site = db.prepare("SELECT * FROM sites WHERE id = 's1'").get();
  res.locals.siteUrlBase = '';
  req.session = {};
  next();
});
web.use('/', (await import('../src/routes/posts.js')).default);
const server = web.listen(0);
await new Promise((r) => server.once('listening', r));
server.unref();
after(() => server.close());
const blok = async () => {
  const r = await fetch(`http://127.0.0.1:${server.address().port}/lees`, { signal: AbortSignal.timeout(10000) });
  assert.equal(r.status, 200);
  const html = await r.text();
  const van = html.indexOf('<section class="post-related"');
  return van < 0 ? '' : html.slice(van, html.indexOf('</section>', van));
};

test('de pagina: een Cirkel-post staat ertussen, noemt zijn bron en opent daar', async () => {
  note('https://radio.test/n/1', RADIO, 'Radio Katwijk', '<p><strong>Folk vanavond</strong></p><p>#folk</p>');
  const html = await blok();
  assert.match(html, /href="https:\/\/radio\.test\/n\/1" target="_blank" rel="noopener"/);
  assert.match(html, /Radio Katwijk/);
  assert.match(html, /Folk vanavond/);
  assert.match(html, /href="\/eigen-folk"\s+hx-get="\/eigen-folk\?partial=1"/, 'en de eigen post opent zoals altijd');
  assert.doesNotMatch(html, /buur-nieuwer|buur-ouder/, 'wat post-nav al toont, staat hier niet nog eens');
});

test('de pagina: alleen wat ook op de Cirkel mag, en nooit tekst achter een waarschuwing', async () => {
  db.prepare('DELETE FROM ap_timeline').run();
  note('https://radio.test/n/vrienden', RADIO, 'Radio', '<p>GEHEIM-VRIENDEN #folk</p>', { zicht: 'followers' });
  note('https://radio.test/n/onbekend', RADIO, 'Radio', '<p>GEHEIM-ONBEKEND #folk</p>', { zicht: null });
  note('https://elders.test/n/1', KENNIS, 'Kennis', '<p>NIET-UITGELICHT #folk</p>');
  note(`${IK}/notes/x`, IK, 'Ik', '<p>EIGEN-BOOST #folk</p>');
  db.prepare("INSERT INTO ap_my_reactions (site_slug, target_uri, kind) VALUES ('ik', ?, 'boost')").run(`${IK}/notes/x`);
  note('https://radio.test/n/link', RADIO, 'Radio', '<p>ZONDER-ADRES #folk</p>', { url: 'javascript:alert(1)' });
  note('https://radio.test/n/cw', RADIO, 'Radio', '<p>ACHTER-DE-WAARSCHUWING #folk</p>', { cw: 'spinnen' });
  const html = await blok();
  assert.doesNotMatch(html, /GEHEIM|NIET-UITGELICHT|EIGEN-BOOST|ZONDER-ADRES|javascript:|ACHTER-DE-WAARSCHUWING/);
  assert.match(html, /class="post-related-title">spinnen</);
});

test('ActivityPub uit: geen Cirkel, dus alleen de eigen posts', async () => {
  const { setSetting } = await import('../src/services/SettingsService.js');
  setSetting('ap_enabled', '0');
  const html = await blok();
  assert.doesNotMatch(html, /radio\.test/);
  assert.match(html, /eigen-folk/);
});
