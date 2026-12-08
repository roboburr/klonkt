// Per niveau de directe antwoorden (shaer-jw2y). Shaer loopt een thread naar
// beneden af door van elk antwoord DIENS replies-collectie te vragen. Klonkt
// gaf onder een post de hele thread plat, en onder een antwoord nooit iets --
// een antwoord had niet eens een `replies`-link. Dus een antwoord op een
// antwoord stond onder de post, en openvouwen leverde niets op.
//
// Run: npm test

import { test } from 'node:test';
import assert from 'node:assert/strict';

process.env.DATABASE_PATH = ':memory:';
process.env.PUBLIC_BASE_URL = 'https://klonkt.test';

const dbMod = await import('../src/config/database.js');
const db = dbMod.default;
dbMod.initializeDatabase();
const AP = await import('../src/services/ActivityPubService.js');

const BASE = 'https://klonkt.test';
const note = (id) => `${BASE}/ap/notes/${id}`;
const R = 'https://elders.test/notes';

db.prepare('INSERT INTO users (id, username, email, password_hash, role) VALUES (?,?,?,?,?)').run('u1', 'u1', 'u1@test', 'x', 'god');
db.prepare('INSERT INTO sites (id, slug, title, owner_id) VALUES (?,?,?,?)').run('s1', 'love', 'Love', 'u1');
db.prepare(`INSERT INTO posts (id, site_id, author_id, slug, title, content, status, published_at)
  VALUES ('root', 's1', 'u1', 'hallo', 'Hallo', '<p>hallo</p>', 'published', '2026-12-01T10:00:00Z')`).run();

const uit = db.prepare('INSERT INTO ap_outbox (id, site_slug, post_id, in_reply_to, content, visibility) VALUES (?,?,?,?,?,?)');
const binnen = db.prepare(`INSERT INTO ap_interactions (kind, post_id, object_uri, actor_uri, content, parent_uri, created_at)
  VALUES ('reply', ?, ?, 'https://elders.test/users/x', '<p>x</p>', ?, ?)`);

// De thread onder "root":
//   A (van ons)            -> root
//     B (van ons)          -> A
//     D (van elders)       -> A
//   C (van elders)         -> root
//     E (van elders)       -> C   (een vreemd antwoord: zijn lijst is van elders)
//   F (van elders, oud)    -> geen ouder bekend
//   M (van ons, een DM)    -> root
uit.run('A', 'love', 'root', note('root'), '<p>A</p>', null);
uit.run('B', 'love', 'root', note('A'), '<p>B</p>', null);
uit.run('M', 'love', 'root', note('root'), '<p>M</p>', 'direct');
binnen.run('root', `${R}/C`, note('root'), '2026-12-01T11:00:00Z');
binnen.run('root', `${R}/D`, note('A'), '2026-12-01T12:00:00Z');
binnen.run('root', `${R}/E`, `${R}/C`, '2026-12-01T13:00:00Z');
binnen.run('root', `${R}/F`, null, '2026-12-01T14:00:00Z');

// Een thread onder een post van ELDERS: onze antwoorden dragen geen post_id.
uit.run('X', 'love', '', `${R}/vreemd`, '<p>X</p>', null);
uit.run('Y', 'love', '', note('X'), '<p>Y</p>', null);

const lijst = (id) => AP.getReplyUris(BASE, id).map((u) => u.split('/').pop());

test('onder de post: alleen wat er direct onder hangt, plus wat we niet dieper kunnen hangen', () => {
  // C, E en F van elders (op volgorde van binnenkomst), dan A van ons. B en D
  // hangen onder A en horen daar; E hangt onder een vreemd antwoord, waarvan
  // de lijst niet van ons is -- die blijft hier, anders is hij nergens.
  assert.deepEqual(lijst('root'), ['C', 'E', 'F', 'A']);
});

test('onder een antwoord van ons: zijn eigen antwoorden, van hier en van elders', () => {
  assert.deepEqual(lijst('A'), ['D', 'B']);
  assert.deepEqual(lijst('B'), []);
});

test('ook in een thread onder een vreemde post', () => {
  assert.deepEqual(lijst('X'), ['Y']);
});

test('een DM staat in geen enkele lijst', () => {
  assert.ok(!lijst('root').includes('M'));
});

test('een antwoord draagt zijn eigen replies-link, een DM niet', () => {
  assert.equal(AP.getOutboxNote(BASE, 'A').replies, `${note('A')}/replies`);
  assert.equal(AP.getOutboxNote(BASE, 'M').replies, undefined);
});
