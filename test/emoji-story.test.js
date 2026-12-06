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
