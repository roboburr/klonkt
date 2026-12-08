// Emoji Story (shaer-4tnc.3): de bron komt mee de kolom in, reist terug in de
// Note, en zijn PNG staat niet op de eigen webpagina (daar staat de tabel al),
// maar federeert wel -- elders is de PNG het enige dat overkomt.
import { test } from 'node:test';
import assert from 'node:assert/strict';

process.env.DATABASE_PATH = ':memory:';
process.env.PUBLIC_BASE_URL = 'https://test.example';

const dbMod = await import('../src/config/database.js');
const db = dbMod.default;
dbMod.initializeDatabase();
const AP = (await import('../src/services/ActivityPubService.js')).default;
const { normalizeEmojiStory } = await import('../src/services/emoji-story.js');

db.prepare('INSERT INTO users (id, username, email, password_hash, role) VALUES (?,?,?,?,?)')
  .run('u1', 'robin', 'u1@t', 'x', 'god');
db.prepare('INSERT INTO sites (id, slug, title, owner_id, is_primary) VALUES (?,?,?,?,1)').run('s1', 'kid', 'kid', 'u1');
const site = db.prepare('SELECT * FROM sites WHERE slug = ?').get('kid');
const user = db.prepare('SELECT * FROM users WHERE id = ?').get('u1');

const TABEL = '<table class="emoji-story"><tbody><tr><td>🐶<sup class="emoji-story-bubble">💭 Woef!</sup></td><td></td><td>🐱</td></tr></tbody></table>';
const PNG = '/media/reply-media/verhaal.png';

const maak = (story, attachment = [{ type: 'Image', url: PNG, mediaType: 'image/png', name: 'Emoji story: 🐶 💭 Woef! 🐱' }]) => AP.ingestOutboxActivity(site, user, {
  type: 'Create',
  object: {
    type: 'Note', content: TABEL,
    source: { content: '🐶 💭 Woef! 🐱', mediaType: 'text/plain' },
    to: ['https://test.example/ap/users/kid/followers'],
    cc: ['https://www.w3.org/ns/activitystreams#Public'],
    attachment,
    'shaer:emojiStory': story,
  },
});

const VERHAAL = {
  v: 1, cols: 25, rows: 25, render: PNG,
  cells: [{ r: 12, c: 14, e: '🐱' }, { r: 12, c: 12, e: '🐶', b: 'Woef!' }],
};

test('de bron gaat de kolom in, de tabel is de content, de PNG niet op het web', async () => {
  const r = await maak(VERHAAL);
  assert.equal(r.status, 201);
  const post = db.prepare('SELECT * FROM posts WHERE id = ?').get(r.id);
  assert.match(post.content, /<table class="emoji-story">/, 'de tabel staat op het web');
  assert.match(post.content, /class="emoji-story-bubble"/, 'met zijn ballon');
  assert.ok(!post.content.includes('verhaal.png'), 'de PNG staat er niet nog eens onder');
  const bron = JSON.parse(post.emoji_story_json);
  assert.deepEqual(bron.cells.map((c) => c.e), ['🐶', '🐱'], 'gesorteerd in leesvolgorde');
  assert.equal(bron.cells[0].b, 'Woef!');
  assert.equal(bron.render, PNG);
  assert.ok(JSON.parse(post.c2s_attachments).some((a) => a.url === PNG), 'maar hij blijft een bijlage');
});

test('de Note draagt de bron met een absolute render, en de PNG als bijlage', async () => {
  const r = await maak(VERHAAL);
  const post = db.prepare('SELECT * FROM posts WHERE id = ?').get(r.id);
  const note = AP.buildNote('https://test.example', site, post);
  const s = note['shaer:emojiStory'];
  assert.ok(s, 'de bron reist mee');
  assert.equal(s.render, 'https://test.example' + PNG, 'absoluut: elders is /media nergens');
  assert.ok((note.attachment || []).some((a) => a.url === 'https://test.example' + PNG && a.type === 'Image'),
    'de PNG federeert, want Mastodon haalt de tabel weg');
});

test('een render die geen eigen bijlage is, wijst nergens heen', async () => {
  const r = await maak({ ...VERHAAL, render: '/media/reply-media/iets-anders.png' });
  const post = db.prepare('SELECT * FROM posts WHERE id = ?').get(r.id);
  assert.equal(JSON.parse(post.emoji_story_json).render, undefined);
  assert.match(post.content, /verhaal\.png/, 'en de echte bijlage staat dan gewoon op het web');
});

test('de vorm wordt bewaakt: buiten het raster, dubbel, leeg en te lang vallen af', () => {
  const s = normalizeEmojiStory({
    render: 'https://evil.test/x.png',
    cells: [
      { r: 0, c: 0, e: '🐸', b: '  ' },
      { r: 0, c: 0, e: '🐷' },                 // dubbel: de eerste wint
      { r: 25, c: 3, e: '🐮' },                // buiten het raster
      { r: 1, c: -1, e: '🐮' },
      { r: 1.5, c: 2, e: '🐮' },
      { r: 2, c: 2, e: '' },                   // leeg
      { r: 3, c: 3, e: '🐵'.repeat(20) },     // te lang
      { r: 4, c: 4, e: '🦊', b: 'x'.repeat(500) },
    ],
  });
  assert.deepEqual(s.cells.map((c) => [c.r, c.c, c.e]), [[0, 0, '🐸'], [4, 4, '🦊']]);
  assert.equal(s.cells[0].b, undefined, 'een lege ballon is geen ballon');
  assert.equal(s.cells[1].b.length, 140);
  assert.equal(s.render, undefined, 'alleen een eigen upload');
  assert.equal(normalizeEmojiStory({ cells: [] }), null);
  assert.equal(normalizeEmojiStory('onzin'), null);
});

test('een gewone post heeft geen bron, en de Note ook niet', async () => {
  const r = await AP.ingestOutboxActivity(site, user, {
    type: 'Create', object: { type: 'Note', content: '<p>hoi</p>', to: ['https://test.example/ap/users/kid/followers'] },
  });
  const post = db.prepare('SELECT * FROM posts WHERE id = ?').get(r.id);
  assert.equal(post.emoji_story_json, null);
  assert.equal(AP.buildNote('https://test.example', site, post)['shaer:emojiStory'], undefined);
});

// ── Bewerken en dupliceren (shaer-v3pc) ──────────────────────────────
// Lang drukken op een story in Shaer: Edit wordt een C2S Update van de eigen
// note, Duplicate & edit een antwoord met een eigen bron onder het origineel.

const PNG2 = '/media/reply-media/verhaal-2.png';
const NIEUW = { v: 1, cols: 25, rows: 25, render: 'https://test.example' + PNG2, cells: [{ r: 3, c: 3, e: '🦊', b: 'Hé!' }] };
const TABEL2 = '<table class="emoji-story"><tbody><tr><td>🦊<sup class="emoji-story-bubble">💭 Hé!</sup></td></tr></tbody></table>';
const bewerk = (id, extra = {}) => AP.ingestOutboxActivity(site, user, {
  type: 'Update',
  object: {
    id: `https://test.example/ap/notes/${id}`, type: 'Note', content: TABEL2,
    source: { content: '🦊 💭 Hé!', mediaType: 'text/plain' },
    attachment: [{ type: 'Image', url: 'https://test.example' + PNG2, mediaType: 'image/png', name: 'Emoji story: 🦊 💭 Hé!' }],
    'shaer:emojiStory': NIEUW,
    ...extra,
  },
});

test('Edit: een eigen story-post krijgt een nieuwe bron, tabel en PNG', async () => {
  const r = await maak(VERHAAL);
  const u = await bewerk(r.id, { language: 'en' });
  assert.equal(u.status, 200);
  const post = db.prepare('SELECT * FROM posts WHERE id = ?').get(r.id);
  assert.match(post.content, /🦊/);
  assert.ok(!post.content.includes('🐶'), 'de oude tabel is weg');
  assert.ok(!post.content.includes('verhaal-2.png'), 'de nieuwe PNG staat ook niet op het web');
  const bron = JSON.parse(post.emoji_story_json);
  assert.deepEqual(bron.cells.map((c) => c.e), ['🦊']);
  assert.equal(bron.render, PNG2, 'de absolute render terug naar zijn pad');
  assert.deepEqual(JSON.parse(post.c2s_attachments).map((a) => a.url), [PNG2], 'de oude PNG is geen bijlage meer');
  assert.equal(post.language, 'en');
  assert.equal(post.ap_visibility, 'quiet', 'het publiek blijft wat het was');
});

test('Edit: wat de Update niet noemt, blijft staan', async () => {
  const r = await maak(VERHAAL);
  const u = await AP.ingestOutboxActivity(site, user, {
    type: 'Update', object: { id: `https://test.example/ap/notes/${r.id}`, type: 'Note', content: TABEL },
  });
  assert.equal(u.status, 200);
  const post = db.prepare('SELECT * FROM posts WHERE id = ?').get(r.id);
  assert.equal(JSON.parse(post.emoji_story_json).render, PNG, 'de bron blijft');
  assert.deepEqual(JSON.parse(post.c2s_attachments).map((a) => a.url), [PNG], 'en de PNG ook');
});

test('Edit: andermans post of een onbekende note niet', async () => {
  db.prepare('INSERT INTO sites (id, slug, title, owner_id) VALUES (?,?,?,?)').run('s2', 'ander', 'ander', 'u1');
  const ander = db.prepare('SELECT * FROM sites WHERE slug = ?').get('ander');
  const r = await maak(VERHAAL);
  const u = await AP.ingestOutboxActivity(ander, user, {
    type: 'Update', object: { id: `https://test.example/ap/notes/${r.id}`, type: 'Note', content: TABEL2 },
  });
  assert.equal(u.status, 403);
  const v = await AP.ingestOutboxActivity(site, user, {
    type: 'Update', object: { id: 'https://test.example/ap/notes/bestaat-niet', type: 'Note', content: TABEL2 },
  });
  assert.equal(v.status, 404);
});

test('Edit: een webpost met media in de tekst blijft voor de webeditor', async () => {
  db.prepare("INSERT INTO posts (id, site_id, slug, author_id, title, content, status, type) VALUES ('w1','s1','w-1','u1','','<p>x</p><p><img src=\"/media/a.png\"></p>','published','post')").run();
  const u = await AP.ingestOutboxActivity(site, user, {
    type: 'Update', object: { id: 'https://test.example/ap/notes/w1', type: 'Note', content: '<p>y</p>' },
  });
  assert.equal(u.status, 409);
  assert.match(db.prepare("SELECT content FROM posts WHERE id = 'w1'").get().content, /a\.png/);
});

test('Duplicate & edit: een story als antwoord houdt zijn bron, en is zelf te bewerken', async () => {
  const r = await maak(VERHAAL);
  const a = await AP.ingestOutboxActivity(site, user, {
    type: 'Create',
    object: {
      type: 'Note', content: TABEL2, inReplyTo: `https://test.example/ap/notes/${r.id}`,
      source: { content: '🦊 💭 Hé!', mediaType: 'text/plain' },
      to: ['https://test.example/ap/users/kid/followers'],
      cc: ['https://www.w3.org/ns/activitystreams#Public'],
      attachment: [{ type: 'Image', url: PNG2, mediaType: 'image/png', name: 'Emoji story: 🦊' }],
      'shaer:emojiStory': { ...NIEUW, render: PNG2 },
    },
  });
  assert.equal(a.status, 201, JSON.stringify(a));
  const row = db.prepare('SELECT * FROM ap_outbox WHERE id = ?').get(a.id);
  assert.equal(JSON.parse(row.emoji_story_json).render, PNG2);
  const note = AP.buildReplyNote('https://test.example', site, row);
  assert.equal(note['shaer:emojiStory'].render, 'https://test.example' + PNG2, 'de bron reist mee op het antwoord');
  const draad = AP.getInteractions(r.id, 'https://test.example', site);
  const knoop = JSON.stringify(draad);
  assert.ok(!knoop.includes('verhaal-2.png'), 'de PNG staat niet onder de tabel op de postpagina');

  const PNG3 = '/media/reply-media/verhaal-3.png';
  const u = await bewerk(a.id, {
    attachment: [{ type: 'Image', url: 'https://test.example' + PNG3, mediaType: 'image/png', name: 'Emoji story: 🦊🦊' }],
    'shaer:emojiStory': { ...NIEUW, render: 'https://test.example' + PNG3, cells: [{ r: 3, c: 3, e: '🦊' }, { r: 3, c: 4, e: '🦊' }] },
  });
  assert.equal(u.status, 200, JSON.stringify(u));
  const na = db.prepare('SELECT * FROM ap_outbox WHERE id = ?').get(a.id);
  assert.equal(JSON.parse(na.emoji_story_json).cells.length, 2);
  assert.equal(JSON.parse(na.emoji_story_json).render, PNG3);
  assert.deepEqual(JSON.parse(na.attachments).map((x) => x.url), [PNG3]);
});

// ── De lezer (shaer-jm60) ─────────────────────────────────────────────
// Een draadje in Shaer komt via /thread en /object, en readerNote liet de bron
// daar vallen: een story-antwoord stond er als platte regel emoji.

test('de lezer krijgt de bron mee, met een absolute render', async () => {
  const r = await maak(VERHAAL);
  const { note } = await AP.getObject('kid', `https://test.example/ap/notes/${r.id}`);
  assert.ok(note, 'de eigen note is te vinden');
  const s = note['shaer:emojiStory'];
  assert.ok(s, 'de bron reist mee');
  assert.deepEqual(s.cells.map((c) => c.e), ['🐶', '🐱']);
  assert.equal(s.render, 'https://test.example' + PNG);
});

test('een groepsbericht noemt elk profiel met één adres, niet met [object Object]', async () => {
  db.prepare('INSERT OR IGNORE INTO sites (id, slug, title, owner_id) VALUES (?,?,?,?)').run('s3', 'derde', 'derde', 'u1');
  db.prepare('INSERT OR IGNORE INTO sites (id, slug, title, owner_id) VALUES (?,?,?,?)').run('s4', 'vierde', 'vierde', 'u1');
  const r = await AP.ingestOutboxActivity(site, user, {
    type: 'Create',
    object: {
      type: 'Note', content: '<p>hoi samen</p>', source: { content: 'hoi samen', mediaType: 'text/plain' },
      to: ['https://test.example/ap/users/derde', 'https://test.example/ap/users/vierde'],
    },
  });
  assert.ok(r.status < 300, JSON.stringify(r));
  const row = db.prepare("SELECT content FROM ap_outbox WHERE site_slug = 'kid' AND visibility = 'direct' ORDER BY rowid DESC LIMIT 1").get();
  assert.ok(row, 'het bericht staat er');
  assert.ok(!row.content.includes('[object Object]'), row.content);
  assert.match(row.content, /href="https:\/\/test\.example\/[^"]*derde/);
});
