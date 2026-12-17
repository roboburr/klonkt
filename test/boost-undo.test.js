// Een boost intrekken (shaer-ql9n). Mastodon bewaart een boost onder het id van de
// Announce, en haalt hem alleen weg als de Undo datzelfde id noemt (nagekeken in
// app/lib/activitypub/activity/announce.rb en undo.rb, 17-12). Wij verzonnen er
// telkens een nieuw.
//
// De andere kant hieronder is een echte server over HTTP die precies dat doet.
import { test, before, after, beforeEach } from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';
import { once } from 'node:events';

process.env.DATABASE_PATH = ':memory:';
process.env.PUBLIC_BASE_URL = 'https://klonkt.test';

// Mastodon in het klein: boosts op id, likes op bericht.
let boosts; let likes; let seen;
const peer = http.createServer(async (req, res) => {
  const me = `http://${req.headers.host}/u/vera`;
  if (req.method === 'GET') {
    res.setHeader('content-type', 'application/activity+json');
    return res.end(JSON.stringify({ id: me, type: 'Person', preferredUsername: 'vera', inbox: `${me}/inbox` }));
  }
  const body = [];
  for await (const chunk of req) body.push(chunk);
  const act = JSON.parse(Buffer.concat(body));
  seen.push(act);
  if (act.type === 'Announce' && ![...boosts.values()].includes(act.object)) boosts.set(act.id, act.object);
  if (act.type === 'Like') likes.add(act.object);
  if (act.type === 'Undo' && act.object.type === 'Announce') boosts.delete(act.object.id);
  if (act.type === 'Undo' && act.object.type === 'Like') likes.delete(act.object.object);
  return res.writeHead(202).end();
});
peer.listen(0, '127.0.0.1');
await once(peer, 'listening');
const HOST = `127.0.0.1:${peer.address().port}`;
process.env.AP_ALLOW_HOSTS = HOST;
const VERA = `http://${HOST}/u/vera`;
const NOTE = `http://${HOST}/n/1`;

const { default: db, initializeDatabase } = await import('../src/config/database.js');
const AP = (await import('../src/services/ActivityPubService.js')).default;
const site = () => db.prepare("SELECT * FROM sites WHERE slug = 'ik'").get();

before(() => {
  initializeDatabase();
  db.prepare("INSERT INTO users (id, username, email, password_hash, role) VALUES ('u','u','u@x.test','x','god')").run();
  db.prepare("INSERT INTO sites (id, slug, title, owner_id) VALUES ('s','ik','Ik','u')").run();
});
after(() => peer.close());
beforeEach(() => {
  boosts = new Map(); likes = new Set(); seen = [];
  for (const t of ['ap_my_reactions', 'ap_sent_reactions', 'ap_timeline', 'ap_following', 'ap_delivery']) db.prepare(`DELETE FROM ${t}`).run();
});

const send = async (kind, uri = NOTE) => {
  const n = seen.length;
  assert.ok((await AP.sendInteraction(site(), kind, uri, VERA)).ok);
  for (let i = 0; i < 100 && seen.length === n; i++) await new Promise((r) => setTimeout(r, 10));
  assert.equal(seen.length, n + 1, `${kind} kwam niet aan`);
  return seen.at(-1);
};

test('een ingetrokken boost is bij de ander ook echt weg', async () => {
  const announce = await send('boost');
  assert.equal(boosts.size, 1);
  const undo = await send('unboost');
  assert.equal(undo.object.id, announce.id);
  assert.equal(boosts.size, 0);
});

test('een like ook, en onder zijn eigen id', async () => {
  const like = await send('like');
  const undo = await send('unlike');
  assert.equal(undo.object.id, like.id);
  assert.equal(likes.size, 0);
});

test('twee keer boosten en dan intrekken: ook weg', async () => {
  const first = await send('boost');
  assert.equal((await send('boost')).id, first.id, 'dezelfde boost, dus hetzelfde id');
  await send('unboost');
  assert.equal(boosts.size, 0);
});

test('na het intrekken opnieuw boosten is een nieuwe boost', async () => {
  const first = await send('boost');
  await send('unboost');
  const second = await send('boost');
  assert.notEqual(second.id, first.id, 'anders houdt een server die ids onthoudt hem tegen');
  await send('unboost');
  assert.equal(boosts.size, 0);
});

test('boosten op de ene pagina en intrekken op de andere', async () => {
  // Een bericht heeft twee adressen: zijn id, en de pagina die je in de browser ziet.
  db.prepare("INSERT INTO ap_timeline (id, slug, author_uri, url, content) VALUES (?,'ik',?,?,'x')").run(NOTE, VERA, `http://${HOST}/@vera/1`);
  await send('boost', `http://${HOST}/@vera/1`);
  await send('unboost', NOTE);
  assert.equal(boosts.size, 0);
});

test('een like en een boost op hetzelfde bericht lopen niet door elkaar', async () => {
  await send('boost'); await send('like');
  await send('unlike');
  assert.equal(boosts.size, 1);
  await send('unboost');
  assert.equal(boosts.size, 0);
});

test('van een oude boost weten we het id niet; dan gaat de Undo toch', async () => {
  const undo = await send('unboost');
  assert.match(undo.object.id, /\/announce\//);
});

// ── En andersom: iemand die jij volgt trekt zijn boost in ─────────

const inbound = (act) => AP.handleInbox({ body: act, headers: {}, get: () => null, ip: 'toets', protocol: 'https' }, 'ik', { id: act.actor });
const undoOf = (object) => ({ type: 'Undo', id: 'https://ver.test/undo/1', actor: 'https://ver.test/u/bo', object: { id: 'https://ver.test/a/1', type: 'Announce', actor: 'https://ver.test/u/bo', object } });
const timeline = () => db.prepare('SELECT id, reblog_handle FROM ap_timeline ORDER BY id').all();

test('een ingetrokken boost verdwijnt uit je tijdlijn, en de rest blijft', async () => {
  db.prepare("INSERT INTO ap_following (slug, actor_uri, handle, inbox, status) VALUES ('ik','https://ver.test/u/bo','@bo@ver.test','x','accepted')").run();
  const row = db.prepare("INSERT INTO ap_timeline (id, slug, author_uri, content, reblog_handle, liked) VALUES (?,'ik','https://derde.test/u/z','x',?,?)");
  row.run('n1', '@bo@ver.test', 0);       // alleen door de boost hier
  row.run('n2', '@bo@ver.test', 0);       // een andere boost van hem
  row.run('n3', '@bo@ver.test', 1);       // ook zelf geliket
  row.run('n4', null, 0);                 // van iemand die je volgt
  for (const id of ['n1', 'n3', 'n4']) assert.equal(await inbound(undoOf(id)), 202);
  assert.deepEqual(timeline(), [{ id: 'n2', reblog_handle: '@bo@ver.test' }, { id: 'n3', reblog_handle: null }, { id: 'n4', reblog_handle: null }]);
});

test('ook als je hem intussen niet meer volgt', async () => {
  db.prepare("INSERT INTO ap_timeline (id, slug, author_uri, content, reblog_handle) VALUES ('n1','ik','https://derde.test/u/z','x','@bo@ver.test')").run();
  await inbound(undoOf('n1'));
  assert.equal(timeline().length, 0);
});

test('een ander kan zijn boost niet voor hem intrekken', async () => {
  db.prepare("INSERT INTO ap_following (slug, actor_uri, handle, inbox, status) VALUES ('ik','https://ver.test/u/bo','@bo@ver.test','x','accepted')").run();
  db.prepare("INSERT INTO ap_timeline (id, slug, author_uri, content, reblog_handle) VALUES ('n1','ik','https://derde.test/u/z','x','@bo@ver.test')").run();
  await inbound({ ...undoOf('n1'), actor: 'https://kwaad.test/u/x' });
  assert.equal(timeline().length, 1);
});
