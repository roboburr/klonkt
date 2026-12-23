// De portier voor WebSockets (shaer-3y5a.2): één luisteraar die op pad verdeelt.
// Wat hier vastligt: twee deuren zitten elkaar niet in de weg, alles zonder deur
// is dicht, elke deur bepaalt zelf wie erin mag, en een kapot verzoek of een deur
// die struikelt haalt de server niet neer.
import { test, before, after } from 'node:test';
import assert from 'node:assert/strict';
import { once } from 'node:events';
import { createServer } from 'node:http';
import net from 'node:net';
import WebSocket, { WebSocketServer } from 'ws';
import { socketDoors, sameOrigin } from '../src/services/SocketDoors.js';

let server, doors, port;
const wss = new WebSocketServer({ noServer: true });
const door = (naam, mag = () => true) => (req, socket, head, url) => {
  if (!mag(req)) return socket.destroy();
  wss.handleUpgrade(req, socket, head, (ws) => {
    ws.send(`${naam} ${url.searchParams.get('x') || ''}`.trim());
    ws.on('message', (m) => ws.send(`echo ${m}`));
  });
};
const verbind = (pad, opties = {}) => new WebSocket(`ws://127.0.0.1:${port}${pad}`, opties);
// Meteen op 'message' wachten: de deur zegt iets zodra je binnen bent.
const binnen = async (pad, opties) => {
  const ws = verbind(pad, opties);
  const [bericht] = await once(ws, 'message');
  return { ws, bericht: String(bericht) };
};
const dicht = (pad, opties) => assert.rejects(once(verbind(pad, opties), 'open'), undefined, `${pad} hoort dicht te zijn`);

before(async () => {
  delete process.env.PUBLIC_BASE_URL;
  server = createServer((req, res) => res.end('gewoon'));
  doors = socketDoors(server);
  doors.open('/ws/views', door('views', sameOrigin));
  doors.open('/tracker', door('tracker'));
  doors.open('/struikel', () => { throw new Error('met opzet'); });
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  port = server.address().port;
});
after(() => { for (const ws of wss.clients) ws.terminate(); server.close(); });

test('twee deuren naast elkaar, en ze blijven allebei open', async () => {
  const views = await binnen('/ws/views?x=1', { origin: `http://127.0.0.1:${port}` });
  const tracker = await binnen('/tracker?x=2');
  assert.deepEqual([views.bericht, tracker.bericht], ['views 1', 'tracker 2']);
  for (const { ws } of [views, tracker]) {
    ws.send('hoi');
    assert.equal(String((await once(ws, 'message'))[0]), 'echo hoi');
    ws.close();
  }
});

test('zonder deur is het dicht', async () => {
  for (const pad of ['/', '/ws', '/ws/views/', '/tracker/x', '/WS/views', '//tracker']) await dicht(pad);
});

test('de herkomst hoort bij de deur', async () => {
  await dicht('/ws/views');
  await dicht('/ws/views', { origin: 'http://elders.test' });
  await dicht('/ws/views', { origin: 'null' });
  (await binnen('/tracker', { origin: 'http://elders.test' })).ws.close();
});

test('een vast adres gaat voor op de Host die iemand meestuurt', async () => {
  process.env.PUBLIC_BASE_URL = 'https://klonkt.test';
  try {
    await dicht('/ws/views', { origin: `http://127.0.0.1:${port}` });
    (await binnen('/ws/views', { origin: 'https://klonkt.test' })).ws.close();
  } finally { delete process.env.PUBLIC_BASE_URL; }
});

test('een onleesbaar adres of een deur die struikelt sluit alleen die verbinding', async () => {
  const rauw = net.connect(port, '127.0.0.1');
  rauw.write('GET http://[ HTTP/1.1\r\nHost: x\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\r\n');
  rauw.on('error', () => {});
  await once(rauw, 'close');
  await dicht('/struikel');
  assert.equal(await (await fetch(`http://127.0.0.1:${port}/`)).text(), 'gewoon');
  (await binnen('/tracker')).ws.close();
});

test('op een pad past maar een deur', () => {
  assert.throws(() => doors.open('/tracker', () => {}), /al een deur/);
});
