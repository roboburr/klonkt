// De kamer (shaer-z8fl.1): je speler in de ene browser, de knoppen in de andere. De
// server geeft alleen door, en alleen binnen dezelfde gebruiker.
import { test, before, after } from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';
import { once } from 'node:events';
import WebSocket from 'ws';
import { socketDoors } from '../src/services/SocketDoors.js';
import { playerRoomDoor } from '../src/services/PlayerRooms.js';

process.env.PUBLIC_BASE_URL = 'https://klonkt.test';
let server, url;
const suspended = new Set();
before(async () => {
  server = http.createServer();
  // De sessie is hier een kopje; wie hem intrekt wordt bij de volgende ronde weggestuurd.
  const session = (req, res, next) => {
    const id = req.headers['test-user'];
    req.session = id ? { user: { id } } : {};
    req.sessionStore = { get: (sid, done) => done(null, req.session) };
    next();
  };
  socketDoors(server).open('/ws/player', playerRoomDoor(server, session, { allowed: (id) => !suspended.has(id) }));
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  url = `ws://127.0.0.1:${server.address().port}/ws/player`;
});
after(() => { server.closeAllConnections(); server.close(); });

const settle = () => new Promise((r) => { setTimeout(r, 40); });
async function browser(user, name = 'Firefox (Mac)', origin = 'https://klonkt.test') {
  const ws = new WebSocket(`${url}?name=${encodeURIComponent(name)}`, { headers: { origin, ...(user ? { 'test-user': user } : {}) } });
  const got = [];
  ws.on('message', (d) => got.push(JSON.parse(d)));
  await once(ws, 'open');
  await settle();
  return { ws, got, say: async (m) => { ws.send(JSON.stringify(m)); await settle(); }, last: (t) => got.filter((m) => m.t === t).at(-1), forget: () => { got.length = 0; } };
}
const refused = (user, origin) => browser(user, 'x', origin).then(() => false, () => true);
const leave = async (...all) => { for (const b of all) b.ws.close(); await settle(); };

test('alleen voor wie is ingelogd, en alleen vanaf de eigen pagina', async () => {
  assert.ok(await refused(null));
  assert.ok(await refused('u1', 'https://elders.test'));
  suspended.add('geschorst');
  assert.ok(await refused('geschorst'));
});

test('wie het eerst komt is de kamer; de tweede hoort waar die is', async () => {
  const a = await browser('u1', 'Safari (Mac)'), b = await browser('u1', 'Firefox (Mac)');
  assert.deepEqual(a.last('room'), { t: 'room', id: null, name: '', you: false });
  await a.say({ t: 'host', id: 'kamer1' });
  assert.deepEqual(a.last('room'), { t: 'room', id: 'kamer1', name: 'Safari (Mac)', you: true });
  assert.deepEqual(b.last('room'), { t: 'room', id: 'kamer1', name: 'Safari (Mac)', you: false });
  await b.say({ t: 'host', id: 'kamer2' });
  assert.equal(b.last('room').id, 'kamer1', 'de eerste blijft het');
  await b.say({ t: 'host', id: 'kamer2', move: true });
  assert.equal(b.last('room').you, true, 'tenzij je hem verhuist');
  assert.deepEqual(a.last('room'), { t: 'room', id: 'kamer2', name: 'Firefox (Mac)', you: false });
  await leave(a, b);
});

test('knoppen gaan naar de kamer, en wat er speelt gaat naar de rest', async () => {
  const [a, b, c] = [await browser('u1'), await browser('u1'), await browser('u1')];
  await a.say({ t: 'host', id: 'kamer1' });
  for (const x of [a, b, c]) x.forget();
  await b.say({ t: 'do', what: 'seekToRatio', args: [0.5] });
  assert.deepEqual(a.got, [{ t: 'do', what: 'seekToRatio', args: [0.5] }]);
  assert.deepEqual(c.got, []);
  await a.say({ t: 'state', s: { qid: 'x', playing: true } });
  for (const x of [b, c]) assert.deepEqual(x.got, [{ t: 'state', s: { qid: 'x', playing: true }, name: 'Firefox (Mac)' }]);
  await b.say({ t: 'state', s: { qid: 'y' } });
  assert.equal(c.got.length, 1, 'een ander dan de kamer vertelt niets');
  a.forget();
  await b.say({ t: 'hello' });
  assert.deepEqual(a.got, [{ t: 'hello' }], 'wie het wil weten vraagt het aan de kamer');
  await leave(a, b, c);
});

test('een andere gebruiker hoort en doet niets', async () => {
  const a = await browser('u1'), x = await browser('u2');
  await a.say({ t: 'host', id: 'kamer1' });
  for (const w of [a, x]) w.forget();
  await a.say({ t: 'state', s: { qid: 'geheim' } });
  await x.say({ t: 'do', what: 'pause' });
  await x.say({ t: 'hello' });
  assert.deepEqual([a.got, x.got], [[], []]);
  await leave(a, x);
});

test('de kamer gaat dicht: iedereen hoort dat er geen meer is', async () => {
  const a = await browser('u1'), b = await browser('u1');
  await a.say({ t: 'host', id: 'kamer1' });
  await leave(a);
  assert.equal(b.last('room').id, null);
  await b.say({ t: 'host', id: 'kamer2' });
  await b.say({ t: 'leave' });
  assert.deepEqual(b.last('room'), { t: 'room', id: null, name: '', you: false }, 'ook als het venster zelf ermee ophoudt');
  await leave(b);
});

test('zonder kamer kan een spelervenster vragen of er al iets speelt', async () => {
  const a = await browser('u1', 'Safari (Mac)'), b = await browser('u1');
  await b.say({ t: 'hello' });
  assert.deepEqual(a.last('hello'), { t: 'hello' });
  await a.say({ t: 'state', s: { qid: 'x', playing: true } });
  assert.deepEqual(b.last('state'), { t: 'state', s: { qid: 'x', playing: true }, name: 'Safari (Mac)' });
  await leave(a, b);
});

test('onzin sluit de deur, en een naam blijft een naam', async () => {
  const a = await browser('u1', '<b>Mijn</b> kamer "x"'), b = await browser('u1');
  await a.say({ t: 'host', id: '../../x' });
  assert.equal(a.last('room').id, null, 'geen geldig nummer');
  await a.say({ t: 'host', id: 'kamer1' });
  assert.equal(b.last('room').name, 'bMijnb kamer x');
  const closed = once(b.ws, 'close');
  b.ws.send('geen json');
  assert.equal((await closed)[0], 1008);
  await leave(a);
});

test('een venster dat maar door blijft sturen gaat eruit', async () => {
  const a = await browser('u1');
  const closed = once(a.ws, 'close');
  for (let i = 0; i < 450; i++) a.ws.send('{"t":"hello"}');
  assert.equal((await closed)[0], 1008);
});
