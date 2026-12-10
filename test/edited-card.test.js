// Een bewerkte post met een andere video (Robins melding, 9-12-2026).
//
// De post "wasabii" kreeg een andere YouTube-video. De Krant speelde daarna de
// nieuwe video, maar onder de titel en het plaatje van de oude: de linkkaart
// werd alleen bij binnenkomst opgehaald en een Update liet hem staan.
//
// Twee kanten, en allebei nodig:
//   - de weergave neemt titel en plaatje van de kaart alleen over als die kaart
//     bij DEZELFDE media hoort (dat repareert ook rijen die al scheef staan);
//   - een binnenkomende bewerking haalt de kaart opnieuw op.
import { test, after } from 'node:test';
import assert from 'node:assert/strict';

process.env.DATABASE_PATH = ':memory:';
process.env.PUBLIC_BASE_URL = 'https://klonkt.test';
process.env.AP_ALLOW_HOSTS = 'vriend.example,video.example';

const dbMod = await import('../src/config/database.js');
const db = dbMod.default;
{ const stil = console.log; console.log = () => {}; try { dbMod.initializeDatabase(); } finally { console.log = stil; } }
const AP = (await import('../src/services/ActivityPubService.js')).default;
const { extractTimelineEmbed } = await import('../src/routes/posts.js');
const HtmlSanitizerService = (await import('../src/services/HtmlSanitizerService.js')).default;

const VRIEND = 'https://vriend.example/users/v';
const NOTE = 'https://vriend.example/notes/wasabii';
const PUBLIC = 'https://www.w3.org/ns/activitystreams#Public';

// ── De weergave ─────────────────────────────────────────────────────────────

const OUDE_KAART = JSON.stringify({
  url: 'https://youtu.be/FB90PpEzgyU?is=abc', kind: 'oembed', title: 'Oude video',
  media: [{ url: 'https://i.ytimg.com/vi/FB90PpEzgyU/hqdefault.jpg' }],
});

test('een kaart van een andere video geeft zijn titel en plaatje niet door', () => {
  const html = '<p><strong>wasabii</strong></p><p><a href="https://www.youtube.com/watch?v=siPhSuSn0FQ">kijk</a></p>';
  const emb = extractTimelineEmbed(html, OUDE_KAART);
  assert.equal(emb.ref, 'siPhSuSn0FQ', 'de nieuwe video speelt');
  assert.equal(emb.title, 'wasabii', 'de titel komt uit de post, niet van de oude video');
  assert.equal(emb.cover, '', 'geen plaatje van de oude video');
});

test('dezelfde video in een andere schrijfwijze houdt zijn kaart', () => {
  const html = '<p><a href="https://www.youtube.com/watch?v=FB90PpEzgyU">kijk</a></p>';
  const emb = extractTimelineEmbed(html, OUDE_KAART);
  assert.equal(emb.title, 'Oude video');
  assert.equal(emb.cover, 'https://i.ytimg.com/vi/FB90PpEzgyU/hqdefault.jpg');
});

test('een SoundCloud-link met een andere staart houdt zijn kaart', () => {
  const kaart = JSON.stringify({ url: 'https://soundcloud.com/artiest/nummer', title: 'Het nummer', media: [] });
  const html = '<p><a href="https://soundcloud.com/artiest/nummer?si=123&amp;utm_source=x">luister</a></p>';
  assert.equal(extractTimelineEmbed(html, kaart).title, 'Het nummer');
});

// ── De bewerking die binnenkomt ─────────────────────────────────────────────

db.prepare('INSERT INTO users (id, username, email, password_hash, role) VALUES (?,?,?,?,?)').run('u1', 'ik', 'u1@t', 'x', 'god');
db.prepare('INSERT INTO sites (id, slug, title, owner_id, is_primary, is_public) VALUES (?,?,?,?,1,1)').run('s1', 'ik', 'Ik', 'u1');
db.prepare(`INSERT INTO ap_following (slug, actor_uri, handle, name, inbox, status)
            VALUES ('ik', ?, '@v@vriend.example', 'Vriend', ?, 'accepted')`).run(VRIEND, `${VRIEND}/inbox`);

const opgehaald = [];
const echt = globalThis.fetch;
globalThis.fetch = async (url) => {
  const u = String(url);
  if (u.startsWith(VRIEND)) {
    return new Response(JSON.stringify({ id: VRIEND, type: 'Person', preferredUsername: 'v', name: 'Vriend', inbox: `${VRIEND}/inbox` }),
      { status: 200, headers: { 'Content-Type': 'application/activity+json' } });
  }
  if (u.startsWith('https://video.example/')) {
    opgehaald.push(u);
    if (u.includes('/kapot')) return new Response('', { status: 503 });
    const naam = u.split('/').pop();
    return new Response(`<html><head><meta property="og:title" content="Video ${naam}">
      <meta property="og:image" content="https://video.example/${naam}.jpg"></head></html>`,
    { status: 200, headers: { 'Content-Type': 'text/html' } });
  }
  return new Response('', { status: 404 });
};
after(() => { globalThis.fetch = echt; });

const kaartVan = (url, title) => JSON.stringify({ url, kind: 'oembed', title, media: [] });
// Opgeslagen zoals de inbox het opslaat: gesanitized.
const zet = (content, embed) => {
  db.prepare('DELETE FROM ap_timeline WHERE id = ?').run(NOTE);
  content = HtmlSanitizerService.sanitize(content);
  db.prepare('INSERT INTO ap_timeline (slug, id, author_uri, author_name, content, media_json, published, embed_json) VALUES (?,?,?,?,?,?,?,?)')
    .run('ik', NOTE, VRIEND, 'Vriend', content, '[]', '2026-12-09T09:00:00Z', embed);
};
const bewerk = (content) => AP.handleInbox(
  { body: { type: 'Update', actor: VRIEND, to: [PUBLIC], object: { type: 'Note', id: NOTE, attributedTo: VRIEND, to: [PUBLIC], content } },
    ip: '1.2.3.4', protocol: 'https', get: () => 'klonkt.test', headers: {} },
  'ik', { id: VRIEND });
const kaart = () => JSON.parse(db.prepare('SELECT embed_json FROM ap_timeline WHERE id = ?').get(NOTE).embed_json || 'null');
// De kaart komt buiten de band; wacht tot hij er is, of tot het duidelijk niet komt.
async function wachtOp(klaar) {
  for (let i = 0; i < 100 && !klaar(); i++) await new Promise((r) => setTimeout(r, 10));
}

test('een bewerking met een andere link haalt de kaart opnieuw op', async () => {
  zet('<p><a href="https://video.example/oud">oud</a></p>', kaartVan('https://video.example/oud', 'Video oud'));
  await bewerk('<p><a href="https://video.example/nieuw">nieuw</a></p>');
  await wachtOp(() => kaart()?.title === 'Video nieuw');
  assert.equal(kaart()?.title, 'Video nieuw');
  assert.equal(kaart()?.url, 'https://video.example/nieuw');
});

test('een Update met dezelfde tekst gaat niet opnieuw het netwerk op', async () => {
  const html = '<p><a href="https://video.example/zelfde">zelfde</a></p>';
  zet(html, kaartVan('https://video.example/zelfde', 'Video zelfde'));
  opgehaald.length = 0;
  await bewerk(html);   // zoals een peiling bij elke stem
  await new Promise((r) => setTimeout(r, 100));
  assert.deepEqual(opgehaald, []);
  assert.equal(kaart()?.title, 'Video zelfde');
});

test('is de link weg, dan is de kaart weg', async () => {
  zet('<p><a href="https://video.example/oud">oud</a></p>', kaartVan('https://video.example/oud', 'Video oud'));
  await bewerk('<p>Toch geen video.</p>');
  await wachtOp(() => kaart() === null);
  assert.equal(kaart(), null);
});

test('een hapering bij de bron wist een kaart die nog klopt niet', async () => {
  const link = 'https://video.example/kapot';
  zet('<p>eerst</p>', kaartVan(link, 'Video kapot'));
  opgehaald.length = 0;
  await bewerk(`<p>andere tekst, zelfde link: <a href="${link}">kijk</a></p>`);
  await wachtOp(() => opgehaald.length > 0);
  await new Promise((r) => setTimeout(r, 50));
  assert.ok(opgehaald.length > 0, 'de kaart werd wel opnieuw geprobeerd');
  assert.equal(kaart()?.title, 'Video kapot');
});
