// De gevallen voor rust/tests/post_services.rs: wat Node antwoordt voor de
// diensten van de postpagina die naar Rust zijn overgezet.
//
//   getInteractions(postId, base, site)   services/ActivityPubService.js
//   ownPollView(post)                     services/ap-polls.js
//   MusicMeta.build(base, site, post)     services/MusicMeta.js
//   postAudioFediOpen(siteId, content)    routes/posts.js (niet geëxporteerd:
//                                         de functie wordt uit de bron gelezen)
//   requiredCents, patreonUrl             services/PaidPatreonService.js
//   signBlob, verifyBlob                  services/CryptoBox.js
//
// Het script bouwt een tijdelijke database uit rust/tests/fixtures/schema.sql,
// zet er de rijen hieronder in (dezelfde SQL gaat mee in de uitvoer, zodat de
// Rust-toets dezelfde database bouwt), wijst database.js er met DATABASE_PATH
// naartoe en roept de echte Node-functies aan. Elk geval wordt
// { fn, args, out } of, als Node gooide, { fn, args, error }.
//
// TZ staat op UTC: Rust leest een databasetijd zonder zone als UTC
// (js::db_date_parse), Node als lokale tijd. Zo meten de gevallen de rest.
//
// Draai vanuit de wortel van de repo (node_modules moet er zijn):
//   node rust/tools/dump-post-services.mjs [uitvoer.json]
// Standaard schrijft hij rust/tests/fixtures/post-services-cases.json naast
// dit script.

import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';

process.env.TZ = 'UTC';
delete process.env.PUBLIC_BASE_URL;
const SECRET = 'toets-geheim-voor-betaalde-posts';
process.env.PAID_SECRET = SECRET;

const root = process.cwd();
if (!fs.existsSync(path.join(root, 'src/services/ActivityPubService.js'))) {
  console.error('Draai dit vanuit de wortel van de repo.');
  process.exit(2);
}
const here = path.dirname(fileURLToPath(import.meta.url));
const outFile = path.resolve(process.argv[2] || path.join(here, '../tests/fixtures/post-services-cases.json'));
const require = createRequire(path.join(root, 'package.json'));
const Database = require('better-sqlite3');

// ── De rijen ─────────────────────────────────────────────────────────

/** Een waarde als SQL-literal. */
function lit(v) {
  if (v === null || v === undefined) return 'NULL';
  if (typeof v === 'number') return String(v);
  return `'${String(v).replace(/'/g, "''")}'`;
}
const seed = [];
function ins(table, row) {
  const cols = Object.keys(row);
  seed.push(`INSERT INTO ${table} (${cols.join(', ')}) VALUES (${cols.map((c) => lit(row[c])).join(', ')})`);
}

const BASE = 'https://kid.example';
const R = (n) => `https://m.example/notes/${n}`;
const NOTE = (id) => `${BASE}/ap/notes/${id}`;

ins('sites', { id: 'site-1', slug: 'kid', title: 'Kid Site', owner_id: 'u1', profile_photo: '/media/kid.jpg', is_primary: 1 });
ins('sites', { id: 'site-2', slug: 'band', title: '', owner_id: 'u1', is_primary: 0 });
ins('sites', { id: 'site-3', slug: 'a b', title: 'Spatie', owner_id: 'u1', is_primary: 0 });

let postN = 0;
function post(id, extra) {
  ins('posts', { id, site_id: 'site-1', slug: extra.slug || `post-${++postN}`, author_id: 'u1', status: 'published', ...extra });
}

// Een interactie; de standaarden zijn een openbaar antwoord.
function inter(row) {
  ins('ap_interactions', { kind: 'reply', visibility: 'public', ...row });
}

// ── p1: het gewone draadje ──
post('p1', { slug: 'draad', title: 'Draad', content: 'Hallo' });
inter({
  post_id: 'p1', object_uri: R('r1'), parent_uri: NOTE('p1'), actor_uri: 'https://m.example/users/alice',
  actor_name: 'Alice', actor_handle: '@alice@m.example', actor_url: 'https://m.example/@alice', actor_icon: 'https://m.example/a.png',
  content: '<p><a href="https://kid.example/@kid" class="u-url mention">@kid</a> Hallo!</p>',
  published: '2026-03-01T10:00:00Z', created_at: '2026-03-01T10:00:05Z', emoji_json: '[{"name":":blob:"}]',
  actor_emoji_json: '[]',
  media_json: JSON.stringify([
    { url: 'https://m.example/1.jpg', type: 'image/jpeg', name: 'Een foto' },
    { url: 'ftp://m.example/2.jpg' }, null, 'x', { name: 'zonder url' },
    { url: 'HTTPS://m.example/3.mp4', mediaType: 'video/mp4', name: 7, poster: 'https://m.example/p.jpg' },
    { url: 'https://m.example/4.ogg', type: ['audio', null, 'ogg'], poster: 'ftp://x' },
    { url: 'https://m.example/5.png', type: '', mediaType: '' },
    { url: 'https://m.example/6.png' },
  ]),
});
inter({
  post_id: 'p1', object_uri: R('r2'), parent_uri: R('r1'), actor_uri: 'https://m.example/users/bob',
  content: '@alice@m.example @bob hoi terug', published: null, created_at: '2026-03-01 11:00:00',
});
inter({
  post_id: 'p1', object_uri: R('r3'), parent_uri: R('r2'), actor_uri: 'https://p.example/u/carol', actor_name: 'Carol',
  actor_handle: '', content: '<p>@jöhn hoi</p>', published: '2026-03-01T09:00:00+01:00', created_at: '2026-03-01T11:10:00Z',
});
inter({ post_id: 'p1', object_uri: R('r4'), actor_uri: 'https://m.example/users/vriend', content: 'alleen volgers', visibility: 'followers', created_at: '2026-03-01T11:11:00Z' });
inter({ post_id: 'p1', object_uri: R('r5'), actor_uri: 'https://m.example/users/dm', content: 'direct', visibility: 'direct', created_at: '2026-03-01T11:12:00Z' });
inter({ post_id: 'p1', object_uri: R('r6'), actor_uri: 'https://m.example/users/raar', content: 'onbekend', visibility: 'onbekend', created_at: '2026-03-01T11:13:00Z' });
inter({
  post_id: 'p1', object_uri: R('r7'), parent_uri: null, actor_uri: 'https://m.example/users/alice', actor_name: 'Alice',
  content: '', visibility: null, published: '2026-03-01T12:00:00.500Z', created_at: '2026-03-01T12:00:01Z', media_json: '{kapot',
});
inter({
  post_id: 'p1', object_uri: R('r8'), parent_uri: 'https://elders.example/notes/x', actor_uri: 'https://q.example/@dave',
  content: '<P>@dave <a href="x">@niet</a> tekst</P>', published: 'garbage', created_at: '2026-03-01T12:30:00Z',
  media_json: '{"url":"https://x/y.jpg"}',
});
inter({
  post_id: 'p1', object_uri: R('r10'), parent_uri: NOTE('o1'), actor_uri: 'https://n.example/users/frank', actor_name: 'Frank',
  actor_url: '', content: '<p><a href="https://kid.example/@kid">@kid</a> <a href="https://m.example/@bob">@bob</a> ja</p>',
  published: '2026-03-01T11:45:00Z', created_at: '2026-03-01T11:45:01Z',
});
for (const [i, who] of ['x', 'y', 'z'].entries()) {
  ins('ap_interactions', { kind: 'like', post_id: 'p1', actor_uri: `https://m.example/users/${who}`, visibility: i === 2 ? 'followers' : 'public', created_at: `2026-03-01T13:0${i}:00Z` });
}
for (const who of ['x', 'y']) ins('ap_interactions', { kind: 'announce', post_id: 'p1', actor_uri: `https://m.example/users/${who}`, created_at: `2026-03-01T14:0${who === 'x' ? 0 : 1}:00Z` });

// Onze eigen antwoorden.
function own(row) {
  ins('ap_outbox', { site_slug: 'kid', post_slug: 'draad', ...row });
}
own({
  id: 'o1', post_id: 'p1', in_reply_to: R('r2'), content: '<p><a href="https://m.example/users/bob" class="mention">@bob</a> dank je</p>',
  created_at: '2026-03-01T11:30:00Z', attachments: '[{"type":"Image","url":"https://kid.example/media/x.jpg","mediaType":"image/jpeg"}]',
});
own({ id: 'o2', post_id: 'p1', in_reply_to: R('r1'), content: 'vrienden', created_at: '2026-03-01T11:31:00Z', visibility: 'friends' });
own({ id: 'o3', post_id: 'p1', in_reply_to: R('r1'), content: 'direct', created_at: '2026-03-01T11:32:00Z', visibility: 'direct' });
own({ id: 'o4', post_id: 'p1', in_reply_to: null, content: 'Bovenaan', created_at: '2026-03-01 09:30:00', visibility: 'public', attachments: '[kapot' });
own({ id: 'o5', post_id: 'p1', in_reply_to: R('nope'), content: '', created_at: '2026-03-02T00:00:00Z', attachments: 'null' });

// Wat ik deed: een like op r1, en op r2 via de tijdlijn (de permalink wordt
// de object-URI), en beide op r3.
ins('ap_timeline', { id: 'https://m.example/objects/r2', slug: 'kid', url: R('r2') });
ins('ap_timeline', { id: R('r3'), slug: 'kid', url: 'https://m.example/@carol/3' });
ins('ap_my_reactions', { site_slug: 'kid', target_uri: R('r1'), kind: 'like' });
ins('ap_my_reactions', { site_slug: 'kid', target_uri: 'https://m.example/objects/r2', kind: 'boost' });
ins('ap_my_reactions', { site_slug: 'kid', target_uri: R('r2'), kind: 'like' });
ins('ap_my_reactions', { site_slug: 'kid', target_uri: R('r3'), kind: 'like' });
ins('ap_my_reactions', { site_slug: 'kid', target_uri: R('r3'), kind: 'boost' });
ins('ap_my_reactions', { site_slug: 'band', target_uri: R('r1'), kind: 'boost' });

// ── p-dup: twee antwoorden met dezelfde note-id (de laatste wint in de Map) ──
post('p-dup', { content: 'dup' });
inter({ post_id: 'p-dup', object_uri: R('d1'), actor_uri: 'https://m.example/users/alice', published: '2026-03-02T10:00:00Z', content: 'eerste' });
inter({ post_id: 'p-dup', object_uri: R('d1'), actor_uri: 'https://m.example/users/bob', published: '2026-03-02T09:00:00Z', content: 'tweede' });
inter({ post_id: 'p-dup', object_uri: R('d3'), parent_uri: R('d1'), actor_uri: 'https://m.example/users/carol', published: '2026-03-02T11:00:00Z', content: 'onder' });

// ── p-chain: een keten van zestien, langer dan de grens van twaalf ──
post('p-chain', { content: 'keten' });
for (let k = 1; k <= 15; k++) {
  inter({
    post_id: 'p-chain', object_uri: R(`c${k}`), parent_uri: k === 1 ? NOTE('p-chain') : R(`c${k - 1}`),
    actor_uri: `https://chain.example/users/u${k % 10}`, actor_name: k % 3 ? `U${k % 10}` : null,
    actor_handle: k % 4 ? null : `@u${k % 10}@chain.example`, actor_url: k % 5 ? null : `https://chain.example/@u${k % 10}`,
    published: k === 5 ? '2026-03-01T00:00:00Z' : `2026-03-03T${String(k).padStart(2, '0')}:00:00Z`, content: `schakel ${k}`,
    created_at: `2026-03-03T${String(k).padStart(2, '0')}:00:01Z`,
  });
}
own({ id: 'oc1', post_id: 'p-chain', in_reply_to: R('c3'), content: 'van ons', created_at: '2026-03-03T03:30:00Z' });
inter({ post_id: 'p-chain', object_uri: R('c16'), parent_uri: NOTE('oc1'), actor_uri: 'https://chain.example/users/u3', published: '2026-03-03T16:00:00Z', content: 'op ons' });

// ── p-cycle: A en B wijzen naar elkaar, C hangt aan A ──
post('p-cycle', { content: 'kring' });
inter({ post_id: 'p-cycle', object_uri: R('ca'), parent_uri: R('cb'), actor_uri: 'https://m.example/users/a', content: 'a', published: '2026-03-04T01:00:00Z' });
inter({ post_id: 'p-cycle', object_uri: R('cb'), parent_uri: R('ca'), actor_uri: 'https://m.example/users/b', content: 'b', published: '2026-03-04T02:00:00Z' });
inter({ post_id: 'p-cycle', object_uri: R('cc'), parent_uri: R('ca'), actor_uri: 'https://m.example/users/c', content: 'c', published: '2026-03-04T03:00:00Z' });
inter({ post_id: 'p-cycle', object_uri: R('cd'), actor_uri: 'https://m.example/users/d', content: 'd', published: '2026-03-04T04:00:00Z' });

// ── p-story: de PNG van een Emoji Story valt uit de media ──
post('p-story', { content: 'verhaal' });
const STORY = '{"cells":[{"r":0,"c":0,"e":"🙂"}],"render":"/media/story/render.png"}';
own({
  id: 'os1', post_id: 'p-story', content: 'verhaal', created_at: '2026-03-05T10:00:00Z', emoji_story_json: STORY,
  attachments: '[{"url":"/media/story/render.png","type":"Image"},{"url":"https://kid.example/media/other.jpg"},null,"x"]',
});
own({ id: 'os2', post_id: 'p-story', content: 'object', created_at: '2026-03-05T11:00:00Z', attachments: '{"a":1,"w":2.0,"h":1e2,"z":-0,"big":9007199254740993}' });
own({ id: 'os3', post_id: 'p-story', content: 'kapotte story', created_at: '2026-03-05T12:00:00Z', attachments: '[{"url":"/media/story/render.png"}]', emoji_story_json: '{kapot' });

// ── p-err: geen array, wel een Story: m.filter gooit ──
post('p-err', { content: 'fout' });
own({ id: 'oe1', post_id: 'p-err', content: 'fout', created_at: '2026-03-05T10:00:00Z', attachments: '{"a":1}', emoji_story_json: STORY });

post('p-empty', { content: 'leeg' });

// ── Peilingen ──
const polls = {
  pp1: { options: [{ name: 'Rood' }, { name: 'Groen' }, { name: 'Blauw' }], multiple: false, endTime: '2099-01-01T00:00:00Z' },
  pp2: { options: [{ name: 'A' }, { name: 'B' }, { name: 'C' }], multiple: true, endTime: '2020-01-01T00:00:00Z' },
  pp3: { options: ['a', 'b'], closed: true },
  pp5: { options: [{ name: 'Alleen' }] },
  pp6: { options: ['__proto__', 'constructor', 'toString', '1', 'hasOwnProperty'] },
  pp7: { options: ['x', 'y'], multiple: true, endTime: 1700000000000 },
  pp8: { options: [{ name: 5 }, { name: null, x: 1 }, '', null, { name: 'a'.repeat(310) }, { name: ['a', null, 'b'] }, { name: true }, false, 0, { name: '' }] },
  pp9: null,
  pp11: { options: ['ja', 'nee'], endTime: '2020-01-01 10:00:00' },
  pp12: { options: ['A', 'B'] },
  pp13: { options: ['p', 'q'], multiple: 'yes', closed: 0, endTime: '' },
  pp14: { options: 'ab' },
  pp15: [1, 2],
  pp16: 'str',
};
// Wat letterlijk in de kolom staat, niet via JSON.stringify.
const rawPolls = { pp4: '{options:', pp17: '{"options":["x","y"],"endTime":1.7e12,"multiple":1}' };
for (const [id, p] of Object.entries(polls)) post(id, { content: 'peiling', poll_json: p === null ? null : JSON.stringify(p) });
for (const [id, raw] of Object.entries(rawPolls)) post(id, { content: 'peiling', poll_json: raw });
function vote(postId, actor, choice) {
  ins('poll_votes', { post_id: postId, actor_uri: `https://v.example/${actor}`, choice });
}
vote('pp1', 'v1', 'Rood'); vote('pp1', 'v2', 'Rood'); vote('pp1', 'v3', 'Groen'); vote('pp1', 'v4', 'Paars');
vote('pp2', 'v1', 'A'); vote('pp2', 'v1', 'B'); vote('pp2', 'v2', 'A'); vote('pp2', 'v3', 'C');
vote('pp6', 'v1', 'constructor'); vote('pp6', 'v2', '__proto__'); vote('pp6', 'v3', '__proto__'); vote('pp6', 'v4', '1');
vote('pp12', 'v0', 'A'); for (let i = 1; i <= 7; i++) vote('pp12', `v${i}`, 'B');
vote('pp13', 'v1', 'p'); vote('pp13', 'v1', 'q'); vote('pp13', 'v2', 'q');

// ── Muziek ──
function track(id, row) {
  ins('audio_tracks', { id, site_id: 'site-1', ...row });
}
track('t1', { title: 'Eerste', album: 'Plaat', duration: 200, credit: 'Kid & co', license: 'CC BY 4.0', cover_url: '/media/c1.jpg', media_id: 'm1', fedi_open: 1 });
track('t2', { title: 'Tweede', album: 'Plaat', duration: 65.7, cover_url: 'https://cdn.example/c2.jpg', media_id: 'm2', fedi_open: 0 });
track('t3', { title: 'Zonder bestand', media_id: null, fedi_open: 1 });
track('t4', { title: 'Leeg bestand', album: 'Leeg', media_id: '', fedi_open: 1 });
track('t5', { site_id: 'site-2', title: 'Van de band', album: 'Plaat', media_id: 'm5', fedi_open: 1, license: 'CC0' });
track('t6', { title: '', album: ' Spaties ', duration: -5, media_id: 'm6', fedi_open: 1 });
track('t7', { title: 'Zeven', duration: null, album: null, cover_url: 'covers/x.jpg', media_id: 'm7', fedi_open: 1 });
track('t8', { title: 'Acht', duration: '3:20', media_id: 'm8', fedi_open: 1 });
track('t9', { title: 'Negen', duration: 1e21, media_id: 'm9', license: 'CC BY-SA 4.0', fedi_open: 1 });
track('t10', { title: 'Tien', album: 'Open', media_id: 'm10', fedi_open: 1, duration: 59 });
track('t11', { title: 'Elf', album: 'Open', media_id: 'm11', fedi_open: 1, duration: 3600 });
ins('playlists', { id: 'pl1', site_id: 'site-1', title: 'Lijst' });
ins('playlists', { id: 'pl2', site_id: 'site-1', title: 'Open lijst' });
for (const [i, t] of ['t2', 't1', 't3', 't5'].entries()) ins('playlist_tracks', { playlist_id: 'pl1', track_id: t, position: i });
for (const [i, t] of ['t11', 't10'].entries()) ins('playlist_tracks', { playlist_id: 'pl2', track_id: t, position: i });

const music = {
  'm-single': { slug: 'een-track', title: 'Een track', content: 'Luister: [[track:t1]]', published_at: '2026-03-01 10:00:00' },
  'm-album': { slug: 'de-plaat', title: 'De plaat', content: '[[album:Plaat]]', cover_image_url: '/media/cover.jpg', published_at: '2026-03-02T10:00:00+02:00' },
  'm-mixed': { slug: 'mix', title: 'Mix', content: '[[track:t7]] [[playlist:pl1]] [[album: Spaties ]] [[track:t3]]', published_at: null, created_at: '2026-03-03 08:00:00' },
  'm-none': { slug: 'geen', title: 'Geen', content: '[[track:t3]]' },
  'm-nocontent': { slug: 'zonder', title: 'Zonder', content: null },
  'm-text': { slug: 'tekst', title: 'Tekst', content: 'Gewoon tekst' },
  'm-baddate': { slug: 'kapot', title: 'Kapot', content: '[[track:t1]]', published_at: 'garbage' },
  'm-nodate': { slug: 'nooit', title: 'Nooit', content: '[[track:t1]]', published_at: null, created_at: null },
  'm-dup': { slug: 'dubbel', title: 'Dubbel', content: '[[track:t1]][[track:t1]]', published_at: '2026-03-04' },
  'm-case': { slug: 'hoofd', title: 'Hoofd', content: '[[TRACK:t1]]' },
  'm-durations': { slug: 'duren', title: 'Duren', content: '[[track:t8]][[track:t9]][[track:t6]]', published_at: '2026-03-05T10:00:00Z' },
  'm-licence': { slug: 'licentie', title: 'Licentie', content: '[[track:t7]][[track:t9]]', published_at: '2026-03-05T10:00:00Z' },
  'm-notitle': { slug: 'naamloos', title: null, content: '[[track:t7]][[track:t8]]', published_at: '2026-03-05T10:00:00Z' },
  'm-untitled': { slug: 'zonder-titel', title: null, content: '[[track:t6]]', cover_image_url: 'https://cdn.example/post.jpg', published_at: '2026-03-05T10:00:00Z' },
  'm-t4': { slug: 'leeg-bestand', title: 'Leeg', content: '[[track:t4]]' },
  'm-leeg-album': { slug: 'leeg-album', title: 'Leeg album', content: '[[album:Leeg]]', published_at: '2026-03-05T10:00:00Z' },
  'm-open': { slug: 'open', title: 'Open', content: '[[playlist:pl2]]', published_at: '2026-03-05T10:00:00Z' },
};
for (const [id, p] of Object.entries(music)) post(id, p);
post('m-band', { site_id: 'site-2', slug: 'band-lijst', title: 'Band', content: '[[playlist:pl1]] [[album: Plaat ]]', published_at: '2026-03-06T10:00:00Z' });

// ── Betaald ──
ins('paid_patreon', { site_id: 'site-1', default_min_cents: 500, patreon_url: 'https://www.patreon.com/kid', client_secret_enc: 'abc:def:ghi' });
ins('paid_patreon', { site_id: 'site-2', default_min_cents: 0, patreon_url: '' });
ins('paid_patreon', { site_id: 'site-3', default_min_cents: 'abc', patreon_url: null });
ins('paid_patreon', { site_id: 'site-4', default_min_cents: 2.5, patreon_url: 'https://patreon.com/vier' });

// ── De database en de Node-functies ──────────────────────────────────

const work = fs.mkdtempSync(path.join(os.tmpdir(), 'klonkt-postsvc-'));
const dbFile = path.join(work, 'db.sqlite');
{
  const d = new Database(dbFile);
  d.exec(fs.readFileSync(path.join(here, '../tests/fixtures/schema.sql'), 'utf8'));
  // De rijen verwijzen naar gebruikers en media die er niet zijn; die doen
  // voor deze functies niet mee. better-sqlite3 zet de sleutels standaard aan.
  d.pragma('foreign_keys = OFF');
  d.exec('BEGIN');
  for (const s of seed) d.exec(s);
  d.exec('COMMIT');
  d.close();
}
process.env.DATABASE_PATH = dbFile;

const stil = console.log; console.log = (...a) => console.error(...a);
const db = (await import(path.join(root, 'src/config/database.js'))).default;
const AP = await import(path.join(root, 'src/services/ActivityPubService.js'));
const MusicMeta = (await import(path.join(root, 'src/services/MusicMeta.js'))).default;
const Paid = await import(path.join(root, 'src/services/PaidPatreonService.js'));
const Box = await import(path.join(root, 'src/services/CryptoBox.js'));
console.log = stil;

/** Een functie uit de bron, voor wat routes/posts.js niet exporteert. */
function extractFunction(src, name) {
  const start = src.indexOf(`function ${name}(`);
  if (start < 0) throw new Error(`${name} niet gevonden`);
  let i = src.indexOf('{', start);
  for (let depth = 0; i < src.length; i++) {
    if (src[i] === '{') depth++;
    else if (src[i] === '}' && --depth === 0) break;
  }
  return src.slice(start, i + 1);
}
const postsSrc = fs.readFileSync(path.join(root, 'src/routes/posts.js'), 'utf8');
const postAudioFediOpen = new Function('db', `${extractFunction(postsSrc, 'postAudioFediOpen')}\nreturn postAudioFediOpen;`)(db);

const cases = [];
function run(fn, args, f) {
  try {
    cases.push({ fn, args, out: f() });
  } catch (e) {
    cases.push({ fn, args, error: String(e && e.message ? `${e.name}: ${e.message}` : e) });
  }
}
const siteRow = (id) => db.prepare('SELECT * FROM sites WHERE id = ?').get(id);
const postRow = (id) => db.prepare('SELECT * FROM posts WHERE id = ?').get(id);
const [s1, s2, s3] = ['site-1', 'site-2', 'site-3'].map(siteRow);

// getInteractions
for (const [pid, base, site] of [
  ['p1', BASE, s1], ['p1', `${BASE}///`, s1], ['p1', '', s1], ['p1', BASE, null], ['p1', BASE, s2],
  ['p1', 'https://Kïd.Example:8443', s1], ['p1', 'geen url', s1], [5, BASE, s1], ['p-empty', BASE, s1],
  ['p-dup', BASE, s1], ['p-chain', BASE, s1], ['p-cycle', BASE, s1], ['p-story', BASE, s1], ['p-err', BASE, s1],
  [true, BASE, s1], ['p1', BASE, { slug: 'kid' }], ['p1', BASE, { title: 'Alleen titel', slug: '', profile_photo: '' }],
]) {
  run('getInteractions', [pid, base, site], () => AP.getInteractions(pid, base, site));
}

// ownPollView
for (const id of [...Object.keys(polls), ...Object.keys(rawPolls)]) run('ownPollView', [postRow(id)], () => AP.ownPollView(postRow(id)));
for (const p of [
  null, {}, { id: 'pp1', poll_json: { options: ['Rood', 'Groen'] } }, { poll_json: '{"options":["Rood","Groen"]}' },
  { id: 'pp1', poll_json: 5 }, { id: true, poll_json: '{"options":["Rood","Groen"]}' }, 'tekst',
]) {
  run('ownPollView', [p], () => AP.ownPollView(p));
}

// MusicMeta.build
for (const id of Object.keys(music)) run('MusicMeta.build', [BASE, s1, postRow(id)], () => MusicMeta.build(BASE, s1, postRow(id)));
const band = postRow('m-band');
run('MusicMeta.build', [`${BASE}//`, s2, band], () => MusicMeta.build(`${BASE}//`, s2, band));
run('MusicMeta.build', ['', s3, postRow('m-single')], () => MusicMeta.build('', s3, postRow('m-single')));
run('MusicMeta.build', [BASE, null, postRow('m-single')], () => MusicMeta.build(BASE, null, postRow('m-single')));
run('MusicMeta.build', [BASE, s1, null], () => MusicMeta.build(BASE, s1, null));
for (const p of [
  { content: '[[track:t1]]', published_at: 1700000000000 },
  { content: '[[track:t8]]', slug: 'x', cover_image_url: 5 },
  { content: '[[track:t8]]', slug: 'x', cover_image_url: ['https://x/y.jpg'], published_at: true },
  { content: '[[track:t1]]', slug: 'x', cover_image_url: 5, title: 7 },
  { content: 42, slug: 'x' },
  { content: '[[album:Plaat]]', slug: 'x', title: 'Zonder site-id' },
]) {
  run('MusicMeta.build', [BASE, s1, p], () => MusicMeta.build(BASE, s1, p));
}
run('MusicMeta.build', [BASE, { slug: 'kid', title: '' }, { content: '[[album:Plaat]]', slug: 'y' }], () => MusicMeta.build(BASE, { slug: 'kid', title: '' }, { content: '[[album:Plaat]]', slug: 'y' }));
run('MusicMeta.build', [BASE, { id: 'site-1', is_primary: 0 }, { content: '[[track:t1]]', slug: 'y' }], () => MusicMeta.build(BASE, { id: 'site-1', is_primary: 0 }, { content: '[[track:t1]]', slug: 'y' }));

// postAudioFediOpen
for (const [siteId, content] of [
  ['site-1', ''], ['site-1', 'tekst'], ['site-1', '[[track:t1]]'], ['site-1', '[[track:t1]][[track:t2]]'],
  ['site-1', '[[track:t3]]'], ['site-1', '[[album:Plaat]]'], ['site-1', '[[album:Open]]'], ['site-1', '[[playlist:pl2]]'],
  ['site-1', '[[playlist:pl1]]'], ['site-2', '[[track:t1]]'], ['site-2', '[[track:t5]] [[album: Plaat ]]'], [5, '[[track:t1]]'],
  [true, '[[track:t1]] [[playlist:pl2]]'], [true, '[[playlist:pl2]]'], ['site-1', '[[TRACK:t1]]'], ['site-1', '[[track:t4]]'],
  ['site-1', '[[track:t1]] [[track:t3]] [[album:Leeg]]'],
]) {
  run('postAudioFediOpen', [siteId, content], () => postAudioFediOpen(siteId, content));
}

// requiredCents en patreonUrl
for (const [siteId, p] of [
  ['site-1', { paid_min_cents: null }], ['site-1', { paid_min_cents: 0 }], ['site-1', { paid_min_cents: 250 }],
  ['site-1', { paid_min_cents: -5 }], ['site-1', { paid_min_cents: '12.5' }], ['site-1', { paid_min_cents: 'abc' }],
  ['site-1', {}], ['site-1', null], ['site-9', null], ['site-3', null], ['site-4', { paid_min_cents: null }],
  ['site-2', null], ['site-1', { paid_min_cents: '' }], ['site-1', { paid_min_cents: [7] }], ['site-1', 'tekst'],
  ['site-1', { paid_min_cents: true }], [true, null], [true, { paid_min_cents: 3 }],
]) {
  run('requiredCents', [siteId, p], () => Paid.requiredCents(siteId, p));
}
for (const siteId of ['site-1', 'site-2', 'site-3', 'site-4', 'site-9', 5, true]) {
  run('patreonUrl', [siteId], () => Paid.patreonUrl(siteId));
}

// verifyBlob: wat signBlob maakt, en met de hand getekende pakketjes.
const KEY = crypto.scryptSync(SECRET, 'klonkt-paid', 32);
const hmac = (key, b) => crypto.createHmac('sha256', key).update(b).digest('base64url');
const craft = (json, key = KEY) => { const b = Buffer.from(json).toString('base64url'); return `${b}.${hmac(key, b)}`; };
const TIEN_JAAR = 10 * 365 * 86400;
const geldig = Box.signBlob({ site: 'kid', post: 'p1' }, TIEN_JAAR);
const tokens = [
  geldig, `${geldig}.extra`, geldig.slice(0, -1) + (geldig.endsWith('A') ? 'B' : 'A'), `${geldig}A`,
  `${geldig.split('.')[0]}x.${geldig.split('.')[1]}`, 'abc', '', '.x', 'x.', '..',
  craft('{"site":"kid","exp":1}'), craft('{"site":"kid"}'), craft('{"exp":"9999999999","a":1}'), craft('{"exp":"1"}'),
  craft('{"exp":"abc"}'), craft('{"exp":0,"x":[1,2.5,-0,1e21,0.1,2.0,1e2,9007199254740993]}'), craft('5'), craft('null'), craft('0'), craft('"str"'),
  craft('[1,2]'), craft('{}'), craft('false'), craft('{kapot'), craft('{"b":1,"2":2,"a":{"10":1,"1":2}}'),
  craft('{"a":1,"a":2,"b":3}'), craft('{"tekst":"héé 🎵 \\u00e9"}'), craft(' {"spatie":true} '), craft('{"exp":true}'),
  craft('{"site":"kid"}', crypto.scryptSync('een-heel-ander-geheim', 'klonkt-paid', 32)),
];
for (const t of tokens) run('verifyBlob', [t], () => Box.verifyBlob(t));

// signBlob: dezelfde bytes bij dezelfde exp en nonce.
for (const payload of [{ site: 'kid', post: 'p1' }, { site: 'kid', 2: 'twee', exp: 'oud', nested: { b: 1, a: [true, null] } }, {}]) {
  const token = Box.signBlob(payload, 600);
  const body = JSON.parse(Buffer.from(token.split('.')[0], 'base64url').toString('utf8'));
  cases.push({ fn: 'signBlob', args: [payload, body.exp, body.nonce], out: token });
}

// De sleutel zelf, voor andere geheimen: een pakketje getekend met
// scryptSync(geheim) moet in Rust met PaidKey::from_secret(geheim) kloppen.
for (const s of ['geheimpje-met-ëmoji-🎵-erin', 'x'.repeat(100), SECRET]) {
  const key = crypto.scryptSync(s, 'klonkt-paid', 32);
  cases.push({ fn: 'verifyBlobWith', args: [s, craft('{"ok":1}', key)], out: { ok: 1 } });
}

fs.writeFileSync(outFile, `${JSON.stringify({ secret: SECRET, seed, cases }, null, 1)}\n`);
// Opruimen bij het afsluiten, na de exit-handlers van de diensten zelf (die
// openen de database nog eens; ervoor opgeruimd liet een nieuwe file achter).
process.on('exit', () => fs.rmSync(work, { recursive: true, force: true }));
console.error(`${cases.length} gevallen naar ${outFile}`);
process.exit(0);
