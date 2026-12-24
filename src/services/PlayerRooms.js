import { createHmac, timingSafeEqual } from 'node:crypto';
import { ServerResponse } from 'node:http';
import { WebSocketServer, WebSocket } from 'ws';
import { sameOrigin } from './SocketDoors.js';
import { originOf } from './SiteHost.js';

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
 *   { t:'answer', visit, why }  van de kamer: wat die bezoeker vroeg kan niet
 * Naar een venster:
 *   { t:'room', id, name, you }  dit is de kamer (id null: er is er geen)
 *
 * OP BEZOEK (shaer-z8fl.2). Ga je naar een andere Klonkt, dan bedient de pagina
 * daar ook je kamer. Zij praat rechtstreeks met deze server, haar eigen server
 * weet van niets. Maar het is de code van een ander, dus krijgt ze weinig:
 *
 *  - De link draagt een kaartje (lend): een keer te gebruiken, twee minuten, en
 *    alleen vanaf dat ene adres. De pagina ruilt het voor een sleutel, die geldt
 *    zolang deze kamer er is. De sleutel is getekend en niet bewaard, dus een
 *    herstart van de server maakt hem niet ongeldig.
 *  - Ze mag knoppen indrukken, en vragen om muziek van haar eigen adres te
 *    spelen ({ t:'from', uris, ... }). De kamer haalt die zelf op.
 *  - Ze hoort dat er iets speelt en waar het is, maar wat het is alleen van
 *    muziek die daar vandaan is gestart (guestView).
 */
const MAX_MESSAGE = 512 * 1024;     // een wachtrij van een paar honderd nummers
const MAX_WINDOWS = 24;             // per gebruiker
const PER_SECOND = 40;
const TICKET_FOR = 2 * 60 * 1000;
const KEY_FOR = 24 * 60 * 60 * 1000;
const ROOM_AWAY = 30 * 1000;        // zo lang mag een kamer weg zijn, om te herladen
const ROOM_ID = /^[a-z0-9]{4,32}$/;
const NOT_NOW = 4001;               // de kamer is er even niet; probeer het zo weer
const GUEST_BUTTONS = new Set(['play', 'pause', 'next', 'prev', 'close', 'seekBy', 'seekToRatio', 'startWind', 'stopWind']);

/** Wat een pagina op bezoek ziet van wat er speelt. */
export function guestView(s, origin) {
  if (!s || typeof s !== 'object') return null;
  const view = { qid: `${s.qid}:${s.index}`, index: 0, own: true, playing: !!s.playing, tap: !!s.tap, tape: !!s.tape, wind: Number(s.wind) || 0 };
  for (const time of ['cur', 'dur', 'bandCur', 'bandDur', 'ratio']) view[time] = Number(s[time]) || 0;
  if (!Array.isArray(s.queue)) return view;                       // alleen de plek
  const t = s.queue[s.index];
  const theirs = !!t && t.via === origin;
  view.queue = t ? [{ title: theirs ? String(t.title || '') : '' }] : [];
  view.album = theirs ? String(s.album || '') : '';
  return view;
}

/** Een vraag om muziek van het eigen adres, of null als er iets niet klopt. */
function request(m, origin) {
  const uris = (Array.isArray(m.uris) ? m.uris : []).filter((u) => typeof u === 'string' && u.length <= 2048 && originOf(u) === origin).slice(0, 2);
  if (!uris.length) return null;
  const word = (x) => (typeof x === 'string' ? x.slice(0, 300) : '');
  return {
    t: 'from', uris, title: word(m.title), titles: (Array.isArray(m.titles) ? m.titles : []).slice(0, 100).map(word),
    index: Math.max(0, Math.trunc(Number(m.index)) || 0), at: Math.max(0, Number(m.at) || 0), add: !!m.add, first: !!m.first,
  };
}

export function playerRooms(server, sessionMiddleware, { allowed = () => true, secret = process.env.SESSION_SECRET } = {}) {
  const sockets = new WebSocketServer({ noServer: true, maxPayload: MAX_MESSAGE, perMessageDeflate: false });
  const guestSockets = new WebSocketServer({ noServer: true, maxPayload: 64 * 1024, perMessageDeflate: false });
  const people = new Map();         // gebruiker -> { all: Set van vensters, guests, host, id }
  const tickets = new Map();        // kaartje -> { userId, origin, until }
  let guestNumber = 0;

  const send = (ws, message) => { if (ws?.readyState === WebSocket.OPEN) ws.send(JSON.stringify(message)); };
  const tellRoom = (mine, ws) => send(ws, { t: 'room', id: mine.host ? mine.id : null, name: mine.host?.name || '', you: !!ws && ws === mine.host });
  const tellGuest = (mine, ws) => send(ws, { t: 'room', id: mine.host ? 'home' : null });
  const tellAll = (mine) => { for (const ws of mine.all) tellRoom(mine, ws); for (const ws of mine.guests) tellGuest(mine, ws); };
  const sendAway = (mine) => { for (const ws of mine.guests) ws.close(1008, 'The room is closed'); };

  function hear(ws, mine, m) {
    if (m.t === 'host') {
      if (typeof m.id !== 'string' || !ROOM_ID.test(m.id)) return;
      if (mine.host && mine.host !== ws && !m.move) return tellRoom(mine, ws);
      if (mine.id !== m.id) sendAway(mine);      // een andere kamer: de sleutels van de vorige gelden niet
      mine.host = ws;
      mine.id = m.id;
      tellAll(mine);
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
      if (mine.host) for (const guest of mine.guests) send(guest, { t: m.t, s: guestView(m.s, guest.origin) });
    } else if (m.t === 'answer') {
      if (mine.host !== ws) return;
      for (const guest of mine.guests) if (guest.number === m.visit) send(guest, { t: 'refused', why: m.why === 'not_allowed' ? 'not_allowed' : 'nothing' });
    }
  }

  function hearGuest(ws, mine, m) {
    if (!mine.host) return;
    if (m.t === 'hello') send(mine.host, { t: 'hello' });
    else if (m.t === 'do' && GUEST_BUTTONS.has(m.what)) {
      const n = Number(Array.isArray(m.args) ? m.args[0] : NaN);
      send(mine.host, { t: 'do', what: m.what, args: Number.isFinite(n) ? [n] : [] });
    } else if (m.t === 'from') {
      const wanted = request(m, ws.origin);
      if (wanted) send(mine.host, { ...wanted, visit: ws.number, via: ws.origin });
      else send(ws, { t: 'refused', why: 'nothing' });
    }
  }

  function leave(ws, mine) {
    if (mine.host !== ws) return;
    mine.host = null;
    mine.since = Date.now();
    tellAll(mine);
  }

  const mineOf = (userId) => {
    if (!people.has(userId)) people.set(userId, { all: new Set(), guests: new Set(), host: null, id: null, since: 0 });
    return people.get(userId);
  };
  const tidy = (userId, mine) => { if (!mine.all.size && !mine.guests.size && people.get(userId) === mine) people.delete(userId); };

  /** Beide deuren: tellen, lezen, en onzin eruit. */
  function listen(ws, onMessage, onClose) {
    ws.alive = true;
    ws.count = 0;
    ws.on('error', () => ws.terminate());
    ws.on('pong', () => { ws.alive = true; });
    ws.on('close', onClose);
    ws.on('message', (data, binary) => {
      if (binary || ++ws.count > PER_SECOND * 10) return ws.close(1008);
      let m;
      try { m = JSON.parse(data); } catch { return ws.close(1008); }
      if (m && typeof m === 'object') onMessage(m);
    });
  }

  function door(req, socket, head, url) {
    if (!sameOrigin(req)) return socket.destroy();
    sessionMiddleware(req, new ServerResponse(req), (err) => {
      if (err || socket.destroyed) return socket.destroy();
      const userId = req.session?.user?.id;
      if (!userId || !allowed(userId)) return socket.end('HTTP/1.1 403 Forbidden\r\nConnection: close\r\n\r\n');
      sockets.handleUpgrade(req, socket, head, (ws) => {
        const mine = mineOf(userId);
        if (mine.all.size >= MAX_WINDOWS) return ws.close(1013, 'Too many windows');
        mine.all.add(ws);
        ws.name = String(url.searchParams.get('name') || '').replace(/[^\p{L}\p{N} .()-]/gu, '').slice(0, 40);
        ws.stillIn = (answer) => req.sessionStore.get(req.sessionID, (e, now) => answer(!e && now?.user?.id === userId && allowed(userId)));
        listen(ws, (m) => hear(ws, mine, m), () => {
          mine.all.delete(ws);
          leave(ws, mine);
          tidy(userId, mine);
        });
        tellRoom(mine, ws);
      });
    });
  }

  // ── Op bezoek ──
  const sign = (userId, origin, room, until) => createHmac('sha256', secret).update(JSON.stringify(['klonkt-player-visit', userId, origin, room, until])).digest('base64url');
  const same = (a, b) => a.length === b.length && timingSafeEqual(Buffer.from(a), Buffer.from(b));

  /** Een kaartje voor de site waar deze gebruiker nu heen gaat. */
  function lend(userId, site, ticket) {
    const origin = originOf(site);
    if (!origin || !people.get(userId)?.host || !/^[\w-]{20,64}$/.test(String(ticket))) return false;
    const now = Date.now();
    for (const [key, t] of tickets) if (t.until < now) tickets.delete(key);
    if ([...tickets.values()].filter((t) => t.userId === userId).length >= MAX_WINDOWS) return false;
    tickets.set(ticket, { userId, origin, until: now + TICKET_FOR });
    return true;
  }

  /** Wiens kamer hoort bij dit kaartje of deze sleutel? null: van niemand (meer). */
  function hostOf(ws, m) {
    if (typeof m.ticket === 'string') {
      const t = tickets.get(m.ticket);
      if (!t || t.origin !== ws.origin) return null;
      tickets.delete(m.ticket);
      const mine = people.get(t.userId);
      return t.until > Date.now() && mine?.host ? { userId: t.userId, mine, fresh: true } : null;
    }
    const [room, until, mac] = String(m.key || '').split('.');
    if (!ROOM_ID.test(room) || !mac || !(Number(until) > Date.now())) return null;
    for (const [userId, mine] of people) {
      if (mine.host && mine.id === room && same(mac, sign(userId, ws.origin, room, Number(until)))) return { userId, mine };
    }
    return undefined;                // misschien laadt de kamer net opnieuw
  }

  function guestDoor(req, socket, head) {
    const origin = originOf(req.headers.origin);
    if (!origin || guestSockets.clients.size >= 500) return socket.destroy();
    guestSockets.handleUpgrade(req, socket, head, (ws) => {
      let userId, mine;
      const hurry = setTimeout(() => ws.close(1008), 5000);
      ws.origin = origin;
      ws.number = ++guestNumber;
      listen(ws, (m) => {
        if (mine) return hearGuest(ws, mine, m);
        clearTimeout(hurry);
        const found = hostOf(ws, m);
        if (found === undefined) return ws.close(NOT_NOW);
        if (!found || !allowed(found.userId)) return ws.close(1008);
        if (found.mine.guests.size >= MAX_WINDOWS) return ws.close(1013, 'Too many windows');
        ({ userId, mine } = found);
        mine.guests.add(ws);
        if (found.fresh) {
          const until = Date.now() + KEY_FOR;
          send(ws, { t: 'key', key: [mine.id, until, sign(userId, origin, mine.id, until)].join('.') });
        }
        tellGuest(mine, ws);
      }, () => {
        clearTimeout(hurry);
        if (!mine) return;
        mine.guests.delete(ws);
        tidy(userId, mine);
      });
    });
  }

  let ticks = 0;
  const timer = setInterval(() => {
    const check = ++ticks % 3 === 0;
    for (const mine of people.values()) if (!mine.host && Date.now() - mine.since > ROOM_AWAY) sendAway(mine);
    for (const ws of [...sockets.clients, ...guestSockets.clients]) {
      ws.count = 0;
      if (!check || ws.readyState !== WebSocket.OPEN) continue;
      if (!ws.alive) { ws.terminate(); continue; }
      ws.alive = false;
      ws.ping();
      ws.stillIn?.((ok) => { if (!ok) ws.close(1008, 'Access changed'); });   // uitgelogd
    }
  }, 10_000);
  timer.unref();
  server.on('close', () => { clearInterval(timer); sockets.close(); guestSockets.close(); });
  return { door, guestDoor, lend };
}
