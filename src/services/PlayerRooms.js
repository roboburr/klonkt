import { ServerResponse } from 'node:http';
import { WebSocketServer, WebSocket } from 'ws';
import { sameOrigin } from './SocketDoors.js';

/**
 * De kamer: een speler die je vanuit je andere browsers bedient (shaer-z8fl.1).
 *
 * Van elke gebruiker is hooguit een venster de kamer; daar komt het geluid
 * vandaan. De andere browsers waar diezelfde gebruiker is ingelogd zijn de
 * afstandsbediening. Vensters binnen een browser regelen het zelf
 * (assets/js/player-windows.js), dus hier komt er per browser een langs.
 *
 * Deze server geeft alleen door. Hij onthoudt wie er verbonden is en welk
 * venster de kamer is, niet wat er speelt: wie dat wil weten vraagt het
 * (hello) en krijgt antwoord van het venster zelf. Valt de server even weg,
 * dan melden de vensters zich weer en is alles terug.
 *
 * Van een venster:
 *   { t:'host', id, move }   dit venster wil de kamer zijn. De eerste wint;
 *                            met move verhuist de kamer hierheen.
 *   { t:'hello' }            wat speelt er?
 *   { t:'state'|'place', s } dit speelt er
 *   { t:'do', what, args }   een knop, voor de kamer
 * Naar een venster:
 *   { t:'room', id, name, you }  dit is de kamer (id null: er is er geen)
 */
const MAX_MESSAGE = 512 * 1024;     // een wachtrij van een paar honderd nummers
const MAX_WINDOWS = 24;             // per gebruiker
const PER_SECOND = 40;

export function playerRoomDoor(server, sessionMiddleware, { allowed = () => true } = {}) {
  const sockets = new WebSocketServer({ noServer: true, maxPayload: MAX_MESSAGE, perMessageDeflate: false });
  const people = new Map();         // gebruiker -> { all: Set van vensters, host, id }

  const send = (ws, message) => { if (ws?.readyState === WebSocket.OPEN) ws.send(JSON.stringify(message)); };
  const tellRoom = (mine, ws) => send(ws, { t: 'room', id: mine.host ? mine.id : null, name: mine.host?.name || '', you: !!ws && ws === mine.host });

  function hear(ws, mine, m) {
    if (m.t === 'host') {
      if (typeof m.id !== 'string' || !/^[a-z0-9]{4,32}$/.test(m.id)) return;
      if (mine.host && mine.host !== ws && !m.move) return tellRoom(mine, ws);
      mine.host = ws;
      mine.id = m.id;
      for (const other of mine.all) tellRoom(mine, other);
    } else if (m.t === 'leave') {
      leave(ws, mine);
    } else if (m.t === 'do') {
      if (mine.host && mine.host !== ws) send(mine.host, { t: 'do', what: m.what, args: m.args });
    } else if (m.t === 'hello') {
      for (const other of mine.host ? [mine.host] : mine.all) if (other !== ws) send(other, { t: 'hello' });
    } else if (m.t === 'state' || m.t === 'place') {
      // Is er een kamer, dan vertelt alleen de kamer wat er speelt.
      if (mine.host && mine.host !== ws) return;
      for (const other of mine.all) if (other !== ws) send(other, { t: m.t, s: m.s, name: ws.name });
    }
  }

  function leave(ws, mine) {
    if (mine.host !== ws) return;
    mine.host = null;
    for (const other of mine.all) tellRoom(mine, other);
  }

  function door(req, socket, head, url) {
    if (!sameOrigin(req)) return socket.destroy();
    sessionMiddleware(req, new ServerResponse(req), (err) => {
      if (err || socket.destroyed) return socket.destroy();
      const userId = req.session?.user?.id;
      if (!userId || !allowed(userId)) return socket.end('HTTP/1.1 403 Forbidden\r\nConnection: close\r\n\r\n');
      sockets.handleUpgrade(req, socket, head, (ws) => {
        const mine = people.get(userId) || { all: new Set(), host: null, id: null };
        if (mine.all.size >= MAX_WINDOWS) return ws.close(1013, 'Too many windows');
        people.set(userId, mine);
        mine.all.add(ws);
        ws.name = String(url.searchParams.get('name') || '').replace(/[^\p{L}\p{N} .()-]/gu, '').slice(0, 40);
        ws.alive = true;
        ws.count = 0;
        ws.stillIn = (answer) => req.sessionStore.get(req.sessionID, (e, now) => answer(!e && now?.user?.id === userId && allowed(userId)));
        ws.on('error', () => ws.terminate());
        ws.on('pong', () => { ws.alive = true; });
        ws.on('close', () => {
          mine.all.delete(ws);
          leave(ws, mine);
          if (!mine.all.size) people.delete(userId);
        });
        ws.on('message', (data, binary) => {
          if (binary || ++ws.count > PER_SECOND * 10) return ws.close(1008);
          let m;
          try { m = JSON.parse(data); } catch { return ws.close(1008); }
          if (m && typeof m === 'object') hear(ws, mine, m);
        });
        tellRoom(mine, ws);
      });
    });
  }

  let ticks = 0;
  const timer = setInterval(() => {
    const check = ++ticks % 3 === 0;
    for (const ws of sockets.clients) {
      ws.count = 0;
      if (!check || ws.readyState !== WebSocket.OPEN) continue;
      if (!ws.alive) { ws.terminate(); continue; }
      ws.alive = false;
      ws.ping();
      ws.stillIn?.((ok) => { if (!ok) ws.close(1008, 'Access changed'); });   // uitgelogd
    }
  }, 10_000);
  timer.unref();
  server.on('close', () => { clearInterval(timer); sockets.close(); });
  return door;
}
