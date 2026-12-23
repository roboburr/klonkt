import { test } from 'node:test';
import assert from 'node:assert/strict';
import { once } from 'node:events';
import { createServer } from 'node:http';
import express from 'express';
import session from 'express-session';
import WebSocket from 'ws';

process.env.DATABASE_PATH = ':memory:';
const { default: db, initializeDatabase } = await import('../src/config/database.js');
const { liveSocketDoor } = await import('../src/services/LiveSocket.js');
const { socketDoors } = await import('../src/services/SocketDoors.js');
const { liveVersion } = await import('../src/services/LiveState.js');

test('een lezer krijgt vastgelegde publieke wijzigingen, ook bij opnieuw verbinden', {timeout: 10000}, async t => {
  initializeDatabase();
  db.prepare("INSERT INTO users (id, username, email, password_hash) VALUES ('owner', 'owner', 'owner@example.test', 'unused')").run();
  db.prepare("INSERT INTO sites (id, owner_id, slug, title, is_primary) VALUES ('site', 'owner', 'owner', 'Home', 1)").run();
  const app = express();
  const server = createServer(app);
  const sessions = session({ secret: 'alleen voor de test', resave: false, saveUninitialized: false });
  app.use(sessions);
  app.get('/test-login', (req, res) => {
    req.session.user = { id: 'owner' };
    res.end();
  });
  socketDoors(server).open('/ws/views', liveSocketDoor(server, sessions, { pap: false }));
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  const origin = 'http://127.0.0.1:' + server.address().port;
  process.env.PUBLIC_BASE_URL = origin;
  const url = origin.replace('http:', 'ws:') + '/ws/views?view=';
  const connections = [];
  t.after(async () => {
    for (const ws of connections) ws.terminate();
    await new Promise(resolve => server.close(resolve));
  });
  async function connect(rev) {
    const ws = new WebSocket(url + 'reader', { origin });
    connections.push(ws);
    const [frame] = await once(ws, 'message');
    assert.equal(String(frame), String(rev));
    return ws;
  }
  const client = await connect(0);
  const post = db.prepare("INSERT INTO posts (id, site_id, slug, author_id, status, ap_visibility) VALUES (?, 'site', ?, 'owner', ?, ?)");
  post.run('draft','draft','draft','public');
  post.run('private','private','published','direct');
  assert.equal(liveVersion(db, 'reader:site'), 0);
  assert.throws(db.transaction(() => { post.run('rolled','rolled','published','public'); throw Error('rollback'); }));
  assert.equal(liveVersion(db, 'reader:site'), 0);
  const next = once(client, 'message');
  post.run('published','published','published','public');
  assert.equal(String((await next)[0]), '1');
  client.close();
  await once(client, 'close');
  db.prepare("UPDATE posts SET status = 'draft' WHERE id = 'published'").run();
  await connect(2);
  for (const [view, from] of [['admin', origin], ['fediverse', origin], ['fediverse-dashboard', origin], ['reader', 'http://elsewhere.test']]) {
    const denied = new WebSocket(url + view, { origin: from });
    await once(denied, 'error');
  }
  const cookie = (await fetch(origin + '/test-login')).headers.get('set-cookie').split(';')[0];
  const dashboard = new WebSocket(url + 'fediverse-dashboard&site=owner', { origin, headers: { Cookie: cookie } });
  connections.push(dashboard);
  const frames = [];
  const panes = async (frame) => {
    const { contacts, feed, messages, ...rest } = JSON.parse(String((await frame)[0]));
    frames.push(rest);
    return { contacts, feed, messages };
  };
  assert.deepEqual(await panes(once(dashboard, 'message')), { contacts: 0, feed: 0, messages: 0 });
  assert.deepEqual(frames.at(-1).events, [], 'een nieuwe verbinding begint zonder achterstand');
  const newPost = once(dashboard, 'message');
  db.prepare("INSERT INTO ap_timeline (slug, id, author_uri) VALUES ('owner', 'https://remote.test/post', 'https://remote.test/actor')").run();
  assert.deepEqual(await panes(newPost), { contacts: 0, feed: 1, messages: 0 });
  assert.deepEqual(frames.at(-1).events, [{ kind: 'post', id: 'https://remote.test/post', author: 'https://remote.test/actor', media: [] }]);
  assert.ok(frames.at(-1).seq > frames.at(-2).seq);
  const follow = once(dashboard, 'message');
  db.prepare("INSERT INTO ap_following (slug, actor_uri) VALUES ('owner', 'https://remote.test/actor')").run();
  assert.deepEqual(await panes(follow), { contacts: 1, feed: 1, messages: 0 });
  assert.deepEqual(frames.at(-1).events, [], 'een ander vak brengt geen Krant-gebeurtenissen mee');
  const dm = once(dashboard, 'message');
  db.prepare("INSERT INTO ap_mentions (slug, object_uri) VALUES ('owner', 'https://remote.test/message')").run();
  assert.deepEqual(await panes(dm), { contacts: 1, feed: 1, messages: 1 });
  const featured = once(dashboard, 'message');
  db.prepare("UPDATE ap_following SET auto_boost = 1 WHERE slug = 'owner'").run();
  assert.deepEqual(await panes(featured), { contacts: 2, feed: 1, messages: 1 });
  const request = once(dashboard, 'message');
  db.prepare("INSERT INTO ap_pending_follows (id, ward_slug, follower_uri) VALUES ('follow', 'owner', 'https://other.test/actor')").run();
  assert.deepEqual(await panes(request), { contacts: 3, feed: 1, messages: 1 });
});
