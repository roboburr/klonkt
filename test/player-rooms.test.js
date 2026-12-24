// De kamer (shaer-z8fl.1): je speler in de ene browser, de knoppen in de andere. De
// server geeft alleen door, en alleen binnen dezelfde gebruiker.
import { test, before, after } from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';
import { once } from 'node:events';
import WebSocket from 'ws';
import { socketDoors } from '../src/services/SocketDoors.js';
import { playerRooms, guestView } from '../src/services/PlayerRooms.js';

process.env.PUBLIC_BASE_URL = 'https://klonkt.test';
let server, url, rooms;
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
  rooms = playerRooms(server, session, { allowed: (id) => !suspended.has(id), secret: 'geheim van deze server' });
  const doors = socketDoors(server);
  doors.open('/ws/player', rooms.door);
  doors.open('/ws/player/visit', rooms.guestDoor);
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  url = `ws://127.0.0.1:${server.address().port}/ws/player`;
});
after(() => { for (const ws of open) ws.terminate(); server.closeAllConnections(); server.close(); });

const open = [];
const settle = () => new Promise((r) => { setTimeout(r, 40); });
async function browser(user, name = 'Firefox (Mac)', origin = 'https://klonkt.test') {
  const ws = new WebSocket(`${url}?name=${encodeURIComponent(name)}`, { headers: { origin, ...(user ? { 'test-user': user } : {}) } });
  open.push(ws);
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

// ── Op bezoek bij een andere Klonkt (shaer-z8fl.2) ──
const THERE = 'https://elders.test';
const ticket = (n) => `kaartje-${n}-`.padEnd(40, 'x');
/** Een pagina op een andere Klonkt, die zich meldt met een kaartje of een sleutel. */
async function visitor(first, origin = THERE) {
  const ws = new WebSocket(url + '/visit', { headers: { origin } });
  open.push(ws);
  const got = [];
  let closed = null;
  ws.on('message', (d) => got.push(JSON.parse(d)));
  ws.on('close', (code) => { closed = code; });
  await once(ws, 'open');
  ws.send(JSON.stringify(first));
  await settle();
  return { ws, got, code: () => closed, say: async (m) => { ws.send(JSON.stringify(m)); await settle(); }, last: (t) => got.filter((m) => m.t === t).at(-1), forget: () => { got.length = 0; } };
}
const song = (title, via) => ({ title, artist: 'Maker', url: '/news/media?note=geheim', ...(via ? { via } : {}) });

test('een kaartje: alleen met een kamer, een keer, en alleen vanaf dat adres', async () => {
  assert.equal(rooms.lend('u1', THERE, ticket(1)), false, 'geen kamer, geen kaartje');
  const a = await browser('u1');
  assert.equal(rooms.lend('u1', THERE, ticket(1)), false, 'een gewoon venster is geen kamer');
  await a.say({ t: 'host', id: 'kamer1' });
  assert.equal(rooms.lend('u1', THERE, 'kort'), false);
  assert.equal(rooms.lend('u1', 'javascript:alert(1)', ticket(1)), false);
  assert.equal(rooms.lend('u1', THERE + '/een/pagina', ticket(1)), true);

  const wrong = await visitor({ ticket: ticket(1) }, 'https://dief.test');
  assert.equal(wrong.code(), 1008, 'een ander adres heeft er niets aan');
  const v = await visitor({ ticket: ticket(1) });
  assert.deepEqual(v.last('room'), { t: 'room', id: 'home' }, 'zonder nummer of naam van de kamer');
  const { key } = v.last('key');
  assert.ok(!key.includes('u1'), 'en de sleutel noemt niemand');
  assert.equal((await visitor({ ticket: ticket(1) })).code(), 1008, 'het kaartje is op');
  assert.equal((await visitor({ key }, 'https://dief.test')).code(), 4001, 'de sleutel hoort bij het adres');
  assert.equal((await visitor({ key: key.slice(0, -2) + 'xx' })).code(), 4001);
  assert.equal((await visitor({ key: 'onzin' })).code(), 1008);
  const again = await visitor({ key });
  assert.ok(again.last('room') && !again.last('key'), 'met de sleutel mag je terugkomen');
  await leave(a, v, again);
});

test('op bezoek hoor je dat er iets speelt, en alleen wat je zelf startte', async () => {
  const s = { qid: 'x', index: 1, album: 'Prive', room: 'kamer1', later: [{}], playing: true, cur: 3, dur: 90, queue: [song('Geheim'), song('Ook geheim')] };
  assert.deepEqual(guestView(s, THERE), { qid: 'x:1', index: 0, own: true, playing: true, tap: false, tape: false, wind: 0, cur: 3, dur: 90, bandCur: 0, bandDur: 0, ratio: 0, queue: [{ title: '' }], album: '' });
  assert.deepEqual(guestView({ ...s, queue: [s.queue[0], song('Een', THERE)] }, THERE).queue, [{ title: 'Een' }]);
  assert.deepEqual(guestView({ ...s, queue: [s.queue[0], song('Een', 'https://derde.test')] }, THERE).queue, [{ title: '' }]);

  const a = await browser('u1');
  await a.say({ t: 'host', id: 'kamer1' });
  rooms.lend('u1', THERE, ticket(2));
  const v = await visitor({ ticket: ticket(2) });
  v.forget();
  await a.say({ t: 'state', s });
  const { queue, later, ...place } = s;
  await a.say({ t: 'place', s: place });
  assert.ok(!/geheim|Prive|kamer1/i.test(JSON.stringify(v.got)), JSON.stringify(v.got));
  assert.equal(v.last('place').s.cur, 3);
  await leave(a, v);
});

test('op bezoek mag je knoppen indrukken en muziek van dat adres vragen', async () => {
  const a = await browser('u1'), x = await browser('u2');
  await a.say({ t: 'host', id: 'kamer1' });
  await x.say({ t: 'host', id: 'kamer1' });
  rooms.lend('u1', THERE, ticket(3));
  const v = await visitor({ ticket: ticket(3) });
  for (const w of [a, x, v]) w.forget();
  await v.say({ t: 'do', what: 'seekToRatio', args: [0.5, 'x'] });
  await v.say({ t: 'do', what: 'setQueue', args: [[{ url: 'https://dief.test/x.mp3' }], 0] });
  await v.say({ t: 'do', what: 'removeFromQueue', args: [1] });
  await v.say({ t: 'host', id: 'mijne', move: true });
  await v.say({ t: 'state', s: { qid: 'vals' } });
  assert.deepEqual(a.got, [{ t: 'do', what: 'seekToRatio', args: [0.5] }], 'verder niets');
  a.forget();
  await v.say({ t: 'from', uris: ['https://dief.test/post', THERE + '/liedjes'], title: 'Een', titles: ['Een', 7], index: '1', at: -4, extra: 'x' });
  const { visit, ...asked } = a.last('from');
  assert.deepEqual(asked, { t: 'from', uris: [THERE + '/liedjes'], title: 'Een', titles: ['Een', ''], index: 1, at: 0, add: false, first: false, via: THERE });
  await a.say({ t: 'answer', visit, why: 'not_allowed' });
  assert.deepEqual(v.got, [{ t: 'refused', why: 'not_allowed' }]);
  await v.say({ t: 'from', uris: ['https://dief.test/post'] });
  assert.deepEqual(v.last('refused'), { t: 'refused', why: 'nothing' });
  assert.equal(a.got.length, 1, 'een ander adres komt niet eens aan');
  assert.deepEqual(x.got, [], 'en een andere gebruiker merkt niets');
  await leave(a, x, v);
});

test('de sleutel stopt met de kamer, maar niet als die verhuist of herlaadt', async () => {
  const a = await browser('u1'), b = await browser('u1');
  await a.say({ t: 'host', id: 'kamer1' });
  rooms.lend('u1', THERE, ticket(4));
  const v = await visitor({ ticket: ticket(4) });
  const { key } = v.last('key');
  await b.say({ t: 'host', id: 'kamer1', move: true });
  await v.say({ t: 'do', what: 'pause' });
  assert.deepEqual(b.last('do'), { t: 'do', what: 'pause', args: [] }, 'verhuisd: de knoppen gaan mee');
  await b.say({ t: 'leave' });
  assert.deepEqual(v.last('room'), { t: 'room', id: null });
  assert.equal((await visitor({ key })).code(), 4001, 'even weg: probeer het zo weer');
  await b.say({ t: 'host', id: 'kamer1' });
  assert.equal(v.last('room').id, 'home', 'dezelfde kamer is terug');
  await b.say({ t: 'leave' });
  await a.say({ t: 'host', id: 'kamer9' });
  assert.equal(v.code(), 1008, 'een nieuwe kamer is een andere');
  assert.equal((await visitor({ key })).code(), 4001);
  await leave(a, b);
});

test('wie geschorst wordt neemt zijn bezoek mee', async () => {
  const a = await browser('u3');
  await a.say({ t: 'host', id: 'kamer3' });
  rooms.lend('u3', THERE, ticket(5));
  suspended.add('u3');
  assert.equal((await visitor({ ticket: ticket(5) })).code(), 1008);
  await leave(a);
});
