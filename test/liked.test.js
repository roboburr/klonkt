// Liked (AP §5.5, shaer-4wvb): een plek om terug te zien wat je leuk vond.
//
// Wat hier vastligt: alles wat je leuk vond staat erin -- een post uit je
// stroom, een bericht, je eigen dingen -- nieuwste eerst en in pagina's; een
// bericht zegt bij welk gesprek het hoort; alleen de eigenaar mag kijken; en
// een like is geen achterdeur naar een note die je nooit mocht zien.
//
// In-memory SQLite. Run: npm test
import { test } from 'node:test';
import assert from 'node:assert/strict';

process.env.DATABASE_PATH = ':memory:';
process.env.PUBLIC_BASE_URL = 'https://klonkt.test';

const dbMod = await import('../src/config/database.js');
const db = dbMod.default;
dbMod.initializeDatabase();
const AP = await import('../src/services/ActivityPubService.js');
const { setReaction } = await import('../src/services/ap-reactions.js');

db.prepare('INSERT INTO users (id, username, email, password_hash, role) VALUES (?,?,?,?,?)').run('u1', 'u1', 'u1@t', 'x', 'god');
db.prepare('INSERT INTO users (id, username, email, password_hash, role) VALUES (?,?,?,?,?)').run('u2', 'u2', 'u2@t', 'x', 'user');
db.prepare('INSERT INTO sites (id, slug, title, owner_id) VALUES (?,?,?,?)').run('s1', 'kind', 'Kind', 'u1');
db.prepare('INSERT INTO sites (id, slug, title, owner_id) VALUES (?,?,?,?)').run('s2', 'buur', 'Buur', 'u2');

const TANTE = 'https://elders/u/tante';
const POST = 'https://elders/n/koffie';
const BERICHT = 'https://elders/n/hoi';
const ONBEKEND = 'https://elders/n/nooit-gezien';

db.prepare(`INSERT INTO ap_timeline (id, slug, author_uri, author_name, content, published)
            VALUES (?, 'kind', ?, 'Tante', '<p>koffie!</p>', '2026-12-08T08:00:00Z')`).run(POST, TANTE);
db.prepare(`INSERT INTO ap_mentions (slug, object_uri, actor_uri, actor_name, content, published)
            VALUES ('kind', ?, ?, 'Tante', '<p>hoi</p>', '2026-12-08T09:00:00Z')`).run(BERICHT, TANTE);
// Een vrienden-antwoord van de BUURMAN aan iemand anders: 'kind' ontving het nooit.
db.prepare(`INSERT INTO ap_outbox (id, site_slug, post_id, to_actor, content, visibility, created_at)
            VALUES ('geheim', 'buur', '', ?, '<p>alleen voor vrienden</p>', 'friends', '2026-12-08T09:30:00Z')`).run(TANTE);
const GEHEIM = 'https://klonkt.test/ap/notes/geheim';

// In deze volgorde geliked: de onbekende het laatst, dus bovenaan.
setReaction('kind', POST, 'like', true);
setReaction('kind', BERICHT, 'like', true);
setReaction('kind', GEHEIM, 'like', true);
setReaction('kind', ONBEKEND, 'like', true);
// Een boost is geen like.
setReaction('kind', 'https://elders/n/geboost', 'boost', true);

test('het actor-document wijst de liked-collectie aan', () => {
  const site = db.prepare('SELECT * FROM sites WHERE slug = ?').get('kind');
  assert.equal(AP.buildActor('https://klonkt.test', site).liked, 'https://klonkt.test/ap/users/kind/liked');
});

test('liked: alles wat je leuk vond, nieuwste eerst, en alleen voor jou', async (t) => {
  const crypto = await import('crypto');
  const express = (await import('express')).default;
  const routes = (await import('../src/routes/activitypub.js')).default;
  const bearer = 'test-token-' + 'l'.repeat(24);
  db.prepare('INSERT INTO oauth_tokens (token_hash, client_id, user_id, site_slug, scope) VALUES (?,?,?,?,?)')
    .run(crypto.createHash('sha256').update(bearer).digest('base64url'), 'c', 'u1', 'kind', 'read write');
  const app = express();
  app.use(routes);
  const server = app.listen(0);
  t.after(() => server.close());
  await new Promise((r) => server.once('listening', r));
  const get = async (pad, auth = true) => {
    const r = await fetch(`http://127.0.0.1:${server.address().port}${pad}`,
      { headers: auth ? { Authorization: `Bearer ${bearer}` } : {} });
    return { status: r.status, body: r.status === 200 ? await r.json() : null };
  };

  assert.equal((await get('/ap/users/kind/liked', false)).status, 403, 'zonder token niets');
  assert.equal((await get('/ap/users/buur/liked')).status, 403, 'en niet van een ander');

  const { body } = await get('/ap/users/kind/liked');
  const ids = body.orderedItems.map((i) => (typeof i === 'string' ? i : i.object.id));
  assert.deepEqual(ids, [ONBEKEND, GEHEIM, BERICHT, POST], 'nieuwste like eerst, en geen boost');

  const [onbekend, geheim, bericht, post] = body.orderedItems;
  assert.equal(onbekend, ONBEKEND, 'wat de server niet kent is een kale link');
  assert.equal(geheim, GEHEIM, 'een like is geen achterdeur: alleen de link, niet de inhoud');
  assert.ok(!JSON.stringify(body).includes('alleen voor vrienden'));
  assert.equal(bericht.object['shaer:conversation'], TANTE, 'een bericht zegt in welk gesprek het staat');
  assert.equal(bericht.object['shaer:liked'], true);
  assert.equal(post.object.content, '<p>koffie!</p>');
  assert.equal(post.object['shaer:liked'], true);

  // Pagina's: de next-link volgen geeft de rest, zonder overlap.
  const eerste = await get('/ap/users/kind/liked?limit=3');
  assert.equal(eerste.body.orderedItems.length, 3);
  assert.ok(eerste.body.next && eerste.body.next.includes('limit=3'));
  const tweede = await get(eerste.body.next.replace(/^https?:\/\/[^/]+/, ''));
  assert.equal(tweede.body.type, 'OrderedCollectionPage');
  assert.deepEqual(tweede.body.orderedItems.map((i) => i.object.id), [POST]);
  assert.equal(tweede.body.next, undefined, 'op is op');

  // Weggehaald is weg; opnieuw gegeven staat weer bovenaan.
  setReaction('kind', BERICHT, 'like', false);
  setReaction('kind', POST, 'like', false);
  setReaction('kind', POST, 'like', true);
  const daarna = await get('/ap/users/kind/liked');
  assert.deepEqual(daarna.body.orderedItems.map((i) => (typeof i === 'string' ? i : i.object.id)), [POST, ONBEKEND, GEHEIM]);
});
