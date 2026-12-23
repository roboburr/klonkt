// Wat anderen deden (shaer:notifications, shaer-1jgw): de Events-lade van Shaer.
//
// Wat hier vastligt: likes, boosts, antwoorden, volgers en afgelopen polls staan
// er nieuwste eerst in, als de gewone AS2-activiteit die het was en met de post
// erbij; wat je zelf deed, een gesprek of een poll die nog loopt niet; alleen de
// eigenaar mag kijken; en bladeren mist niets, ook niet binnen dezelfde seconde.
//
// In-memory SQLite. Run: npm test
import { test, before, after } from 'node:test';
import assert from 'node:assert/strict';
import crypto from 'node:crypto';

process.env.DATABASE_PATH = ':memory:';
process.env.PUBLIC_BASE_URL = 'https://klonkt.test';

const dbMod = await import('../src/config/database.js');
const db = dbMod.default;
dbMod.initializeDatabase();
const AP = await import('../src/services/ActivityPubService.js');
const express = (await import('express')).default;
const routes = (await import('../src/routes/activitypub.js')).default;

for (const [u, rol, site, slug] of [['u1', 'god', 's1', 'kind'], ['u2', 'user', 's2', 'buur']]) {
  db.prepare('INSERT INTO users (id, username, email, password_hash, role) VALUES (?,?,?,?,?)').run(u, u, `${u}@t`, 'x', rol);
  db.prepare('INSERT INTO sites (id, slug, title, owner_id) VALUES (?,?,?,?)').run(site, slug, slug, u);
}
const post = (id, extra = {}) => {
  const r = { status: 'published', poll_json: null, fan_only: 0, site_id: 's1', ...extra };
  db.prepare(`INSERT INTO posts (id, site_id, slug, title, content, status, author_id, poll_json, fan_only, published_at)
              VALUES (?,?,?,?,?,?,?,?,?,'2026-12-01T10:00:00Z')`)
    .run(id, r.site_id, id, `Titel ${id}`, `<p>tekst ${id}</p>`, r.status, 'u1', r.poll_json, r.fan_only);
};
const ANNA = 'https://elders/u/anna';
const BEN = 'https://elders/u/ben';
const IK = 'https://klonkt.test/ap/users/kind';
const doe = (kind, postId, actor, at, { uri = '', content = null, naam = null, zicht = 'public' } = {}) => db.prepare(`
  INSERT INTO ap_interactions (kind, post_id, object_uri, actor_uri, actor_name, actor_handle, content, visibility, created_at)
  VALUES (?,?,?,?,?,?,?,?,?)`).run(kind, postId, uri, actor, naam, naam ? `@${naam.toLowerCase()}@elders` : null, content, zicht, at);
const poll = (endTime, extra = {}) => JSON.stringify({ multiple: false, options: [{ name: 'Ja' }, { name: 'Nee' }], endTime, ...extra });

let server;
const bearer = 'test-token-' + 'n'.repeat(24);
const get = async (pad, auth = true) => {
  const r = await fetch(`http://127.0.0.1:${server.address().port}${pad.replace(/^https:\/\/klonkt\.test/, '')}`,
    { headers: auth ? { Authorization: `Bearer ${bearer}` } : {} });
  return { status: r.status, body: r.status === 200 ? await r.json() : null };
};

before(async () => {
  post('p1');
  post('p2', { fan_only: 1 });
  post('concept', { status: 'draft' });
  post('van-buur', { site_id: 's2' });
  post('poll-klaar', { poll_json: poll('2026-12-10T12:00:00Z', { closed: 1 }) });
  post('poll-loopt', { poll_json: poll('2099-01-01T00:00:00Z') });
  post('poll-stuk', { poll_json: '{geen json' });
  db.prepare('INSERT INTO poll_votes (post_id, actor_uri, choice) VALUES (?,?,?)').run('poll-klaar', ANNA, 'Ja');

  doe('like', 'p1', ANNA, '2026-12-09T08:00:00Z', { naam: 'Anna' });
  // De oude schrijfwijze van SQLite hoort op dezelfde lijn te sorteren.
  doe('announce', 'p1', BEN, '2026-12-09 09:00:00', { naam: 'Ben' });
  doe('reply', 'p1', ANNA, '2026-12-11T08:00:00Z', { naam: 'Anna', uri: 'https://elders/n/leuk', content: '<p>wat leuk</p>' });
  // Een antwoord onder een post voor fans mag de eigenaar gewoon zien.
  doe('reply', 'p2', BEN, '2026-12-08T08:00:00Z', { naam: 'Ben', uri: 'https://elders/n/fan', content: '<p>dank</p>', zicht: 'followers' });
  // Dit niet: van mezelf, op een concept, bij een ander.
  doe('reply', 'p1', IK, '2026-12-12T08:00:00Z', { uri: 'https://klonkt.test/ap/notes/zelf', content: '<p>zelf</p>' });
  doe('like', 'concept', ANNA, '2026-12-12T09:00:00Z');
  doe('like', 'van-buur', ANNA, '2026-12-12T10:00:00Z');
  db.prepare("INSERT INTO ap_followers (slug, actor_uri, name, handle, icon, created_at) VALUES ('kind', ?, 'Ben', '@ben@elders', 'https://elders/ben.png', '2026-12-07 08:00:00')").run(BEN);
  db.prepare("INSERT INTO ap_followers (slug, actor_uri, created_at) VALUES ('buur', ?, '2026-12-12 08:00:00')").run(ANNA);

  // Een poll van een ander: gestemd en klaar, gestemd en open, en niet gestemd.
  const tl = db.prepare("INSERT INTO ap_timeline (id, slug, author_uri, author_name, content, published, poll_json) VALUES (?, 'kind', ?, 'Anna', '<p>taart?</p>', '2026-12-05T08:00:00Z', ?)");
  const vreemd = (endTime, voted) => JSON.stringify({ multiple: false, options: [{ name: 'Appel', count: 3 }, { name: 'Peer', count: 1 }], endTime, voters: 4, voted });
  tl.run('https://elders/n/poll', ANNA, vreemd('2026-12-06T12:00:00Z', 'Appel'));
  tl.run('https://elders/n/poll-open', ANNA, vreemd('2099-01-01T00:00:00Z', 'Appel'));
  tl.run('https://elders/n/poll-niet', ANNA, vreemd('2026-12-06T13:00:00Z', null));
  tl.run('https://elders/n/poll-stuk', ANNA, 'kapot');

  // Een gesprek hoort hier niet: dat heeft zijn eigen plek.
  db.prepare("INSERT INTO ap_mentions (slug, object_uri, actor_uri, content, visibility, created_at) VALUES ('kind', 'https://elders/n/dm', ?, '<p>psst</p>', 'direct', '2026-12-12T11:00:00Z')").run(ANNA);

  db.prepare('INSERT INTO oauth_tokens (token_hash, client_id, user_id, site_slug, scope) VALUES (?,?,?,?,?)')
    .run(crypto.createHash('sha256').update(bearer).digest('base64url'), 'c', 'u1', 'kind', 'read write');
  const app = express();
  app.use(routes);
  server = app.listen(0);
  await new Promise((r) => server.once('listening', r));
});
after(() => server.close());

test('het actor-document wijst de lijst aan', () => {
  const site = db.prepare('SELECT * FROM sites WHERE slug = ?').get('kind');
  assert.equal(AP.buildActor('https://klonkt.test', site)['shaer:notifications'], `${IK}/notifications`);
});

test('alleen de eigenaar mag kijken', async () => {
  assert.equal((await get('/ap/users/kind/notifications', false)).status, 403);
  assert.equal((await get('/ap/users/buur/notifications')).status, 403);
});

test('alles wat anderen deden, nieuwste eerst, als de activiteit die het was', async () => {
  const { body } = await get('/ap/users/kind/notifications');
  assert.equal(body.type, 'OrderedCollection');
  assert.deepEqual(body.orderedItems.map((i) => [i.type, i.published]), [
    ['Create', '2026-12-11T08:00:00Z'],
    ['Update', '2026-12-10T12:00:00Z'],
    ['Announce', '2026-12-09T09:00:00Z'],
    ['Like', '2026-12-09T08:00:00Z'],
    ['Create', '2026-12-08T08:00:00Z'],
    ['Follow', '2026-12-07T08:00:00Z'],
    ['Update', '2026-12-06T12:00:00Z'],
  ]);
  const ids = body.orderedItems.map((i) => i.id);
  assert.equal(new Set(ids).size, ids.length, 'elk item een eigen id');
  assert.ok(!JSON.stringify(body).includes('psst'), 'een gesprek staat er niet in');

  const [antwoord, uitslag, boost, like, , volger, gestemd] = body.orderedItems;
  assert.equal(antwoord.object.id, 'https://elders/n/leuk');
  assert.equal(antwoord.object.inReplyTo, 'https://klonkt.test/ap/notes/p1');
  assert.equal(antwoord.actor.name, 'Anna');

  assert.equal(like.actor.name, 'Anna');
  assert.equal(like.object.id, 'https://klonkt.test/ap/notes/p1', 'de post zit erin, om heen te springen');
  assert.match(like.object.content, /tekst p1/);
  assert.equal(boost.object.id, like.object.id);

  assert.equal(volger.object, IK);
  assert.deepEqual([volger.actor.id, volger.actor.name, volger.actor.icon.url], [BEN, 'Ben', 'https://elders/ben.png']);

  assert.equal(uitslag.object.type, 'Question');
  assert.ok(uitslag.object.closed, 'een afgelopen poll zegt dat hij dicht is');
  assert.deepEqual(uitslag.object.oneOf.map((o) => [o.name, o.replies.totalItems]), [['Ja', 1], ['Nee', 0]]);

  assert.equal(gestemd.object.id, 'https://elders/n/poll');
  assert.equal(gestemd.object.type, 'Question');
  assert.equal(gestemd.actor.id, ANNA);
  assert.equal(gestemd.object.votersCount, 4);
  assert.deepEqual(gestemd.object.oneOf.map((o) => [o.name, o.replies.totalItems]), [['Appel', 3], ['Peer', 1]]);
});

test('bladeren geeft alles precies een keer, ook binnen dezelfde seconde', async () => {
  for (let i = 0; i < 5; i++) doe('like', 'p1', `https://elders/u/tegelijk-${i}`, '2026-12-13T08:00:00Z');
  const heel = (await get('/ap/users/kind/notifications')).body.orderedItems.map((i) => i.id);
  assert.equal(heel.length, 12);
  const gelezen = [];
  let url = '/ap/users/kind/notifications?limit=3', stappen = 0;
  while (url) {
    const { body } = await get(url);
    gelezen.push(...body.orderedItems.map((i) => i.id));
    url = body.next;
    assert.ok(++stappen < 10, 'de ketting houdt op');
  }
  assert.deepEqual(gelezen, heel);
});

test('een ingetrokken like is weg', async () => {
  db.prepare("DELETE FROM ap_interactions WHERE kind = 'like' AND actor_uri = ?").run(ANNA);
  const { body } = await get('/ap/users/kind/notifications');
  assert.ok(!body.orderedItems.some((i) => i.type === 'Like' && i.actor.id === ANNA));
});
