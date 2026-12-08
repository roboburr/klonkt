// Een like op een bericht blijft staan (shaer-wc5y).
//
// Shaer kreeg een long-press op berichten, met Like erin. De server bewaarde de
// like wel, maar de gesprekslezingen zeiden het niet: bij elke herlezing stond
// het hartje weer uit. Deze toets legt vast dat /messages en /conversations
// shaer:liked dragen, net als de tijdlijn.
//
// In-memory SQLite. Run: npm test
import { test } from 'node:test';
import assert from 'node:assert/strict';

process.env.DATABASE_PATH = ':memory:';
process.env.PUBLIC_BASE_URL = 'https://klonkt.test';

const dbMod = await import('../src/config/database.js');
const db = dbMod.default;
dbMod.initializeDatabase();
const { setReaction } = await import('../src/services/ap-reactions.js');

db.prepare('INSERT INTO users (id, username, email, password_hash, role) VALUES (?,?,?,?,?)')
  .run('u1', 'u1', 'u1@t', 'x', 'god');
db.prepare('INSERT INTO sites (id, slug, title, owner_id) VALUES (?,?,?,?)').run('s1', 'kind', 'Kind', 'u1');

const TANTE = 'https://elders/u/tante';
const arrived = (uri, stamp) =>
  db.prepare(`INSERT INTO ap_mentions (slug, object_uri, actor_uri, actor_name, content, published)
              VALUES ('kind', ?, ?, 'tante', '<p>hoi</p>', ?)`).run(uri, TANTE, stamp);
arrived('https://elders/n/eerste', '2026-12-08T09:00:00Z');
arrived('https://elders/n/tweede', '2026-12-08T10:00:00Z');
setReaction('kind', 'https://elders/n/eerste', 'like', true);

test('de gesprekslezingen zeggen welk bericht jij leuk vond', async (t) => {
  const crypto = await import('crypto');
  const express = (await import('express')).default;
  const routes = (await import('../src/routes/activitypub.js')).default;

  const bearer = 'test-token-' + 'f'.repeat(24);
  db.prepare('INSERT INTO oauth_tokens (token_hash, client_id, user_id, site_slug, scope) VALUES (?,?,?,?,?)')
    .run(crypto.createHash('sha256').update(bearer).digest('base64url'), 'c', 'u1', 'kind', 'read write');

  const app = express();
  app.use(routes);
  const server = app.listen(0);
  t.after(() => server.close());
  await new Promise((r) => server.once('listening', r));
  const get = async (pad) => {
    const r = await fetch(`http://127.0.0.1:${server.address().port}${pad}`,
      { headers: { Authorization: `Bearer ${bearer}` } });
    return { status: r.status, body: await r.json() };
  };

  const talk = await get(`/ap/users/kind/messages?with=${encodeURIComponent(TANTE)}`);
  assert.equal(talk.status, 200);
  const byId = Object.fromEntries(talk.body.orderedItems.map((i) => [i.object.id, i.object]));
  assert.equal(byId['https://elders/n/eerste']['shaer:liked'], true, 'de like staat er na een herlezing nog');
  assert.equal(byId['https://elders/n/tweede']['shaer:liked'], undefined, 'en alleen op dat ene bericht');

  // Het kopje in de hemel komt uit dezelfde opbouw.
  setReaction('kind', 'https://elders/n/tweede', 'like', true);
  const heads = await get('/ap/users/kind/conversations');
  assert.equal(heads.body.orderedItems.find((i) => i.object.id === 'https://elders/n/tweede').object['shaer:liked'], true);

  // Weggehaald is weg.
  setReaction('kind', 'https://elders/n/eerste', 'like', false);
  const again = await get(`/ap/users/kind/messages?with=${encodeURIComponent(TANTE)}`);
  assert.equal(again.body.orderedItems.find((i) => i.object.id === 'https://elders/n/eerste').object['shaer:liked'], undefined);
});
