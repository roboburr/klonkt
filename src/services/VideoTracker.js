/**
 * De tracker: stelt kijkers van dezelfde video aan elkaar voor (shaer-3y5a.3).
 *
 * De taal is die van WebTorrent, zodat hun speler ongewijzigd meedoet: een
 * kijker meldt zich met een handvol aanbiedingen (offers), de tracker geeft elk
 * daarvan aan een andere kijker, en brengt het antwoord terug. Wat ze elkaar
 * daarna geven komt hier niet meer langs.
 *
 * ZELF GESCHREVEN en niet `bittorrent-tracker`: dat pakket kan ook UDP, HTTP en
 * zelf meekijken, en brengt daarvoor 79 pakketten mee, met een gecompileerde
 * WebRTC-module. Wij hebben er een deur van nodig.
 *
 * ELKE VIDEO IS EEN EIGEN ZWERM. Alleen video's van deze site die gedeeld mogen
 * worden bestaan hier, en een bericht gaat nooit naar iemand buiten de zwerm van
 * de afzender. Mag een video niet meer, dan is zijn zwerm binnen een hartslag weg.
 */
import { WebSocketServer, WebSocket } from 'ws';
import { sameOrigin } from './SocketDoors.js';
import { isShareable, videoOfHash } from './VideoSwarm.js';

const HEARTBEAT = 15_000;
const MAX_OFFERS = 10;
const MAX_PEERS = 200;       // per video; wie erbij komt krijgt gewoon het bestand
const MAX_SOCKETS = 2000;
const MAX_VIDEOS = 8;        // op een lijn
const MAX_SDP = 16 * 1024;
const PER_WINDOW = 80;       // berichten per hartslag; een speler stuurt er een paar per minuut

const binary20 = (s) => (typeof s === 'string' && /^[\0-\xff]{20}$/.test(s) ? s : null);
const sdp = (v, type) => (v && v.type === type && typeof v.sdp === 'string' && v.sdp.length <= MAX_SDP ? { type, sdp: v.sdp } : null);

export function videoTrackerDoor(server, { shareable = isShareable, videoOf = videoOfHash } = {}) {
  const sockets = new WebSocketServer({ noServer: true, maxPayload: 200 * 1024, perMessageDeflate: false });
  const swarms = new Map(); // info_hash -> Map(peer_id -> ws)

  const send = (ws, message) => { if (ws.readyState === WebSocket.OPEN) ws.send(JSON.stringify(message)); };
  function leave(ws, hash) {
    const peerId = ws.joined.get(hash);
    const swarm = swarms.get(hash);
    ws.joined.delete(hash);
    // Kwam hij onder dit nummer alweer binnen langs een nieuwe lijn, dan is die nu de goede.
    if (swarm?.get(peerId) !== ws) return;
    swarm.delete(peerId);
    if (!swarm.size) swarms.delete(hash);
  }
  function allowed(hash) {
    const id = videoOf(Buffer.from(hash, 'latin1').toString('hex'));
    return !!id && shareable(id);
  }

  function onMessage(ws, data) {
    if (++ws.messages > PER_WINDOW) return ws.close(1008, 'Too many messages');
    let m;
    try { m = JSON.parse(data); } catch { return ws.close(1008, 'Not JSON'); }
    const hash = binary20(m?.info_hash);
    const peerId = binary20(m?.peer_id);
    if (m?.action !== 'announce' || !hash || !peerId) return ws.close(1008, 'Not an announce');
    if (m.event === 'stopped') return leave(ws, hash);
    if (!allowed(hash)) {
      leave(ws, hash);
      return send(ws, { action: 'announce', info_hash: hash, 'failure reason': 'unknown video' });
    }

    const swarm = swarms.get(hash) || new Map();
    if (m.answer) {
      const answer = sdp(m.answer, 'answer');
      const to = swarm.get(m.to_peer_id);
      // Alleen wie zelf meedoet mag iemand antwoorden.
      if (answer && to && binary20(m.offer_id) && ws.joined.get(hash) === peerId) {
        send(to, { action: 'announce', answer, offer_id: m.offer_id, peer_id: peerId, info_hash: hash });
      }
      return;
    }

    if (ws.joined.get(hash) !== peerId) {
      if (ws.joined.has(hash)) leave(ws, hash);
      if (swarm.size >= MAX_PEERS || ws.joined.size >= MAX_VIDEOS) {
        return send(ws, { action: 'announce', info_hash: hash, 'failure reason': 'full' });
      }
      ws.joined.set(hash, peerId);
    }
    swarm.set(peerId, ws);
    swarms.set(hash, swarm);
    send(ws, { action: 'announce', info_hash: hash, interval: 60, complete: 0, incomplete: swarm.size });

    const offers = (Array.isArray(m.offers) ? m.offers.slice(0, MAX_OFFERS) : [])
      .map((o) => ({ offer: sdp(o?.offer, 'offer'), offer_id: binary20(o?.offer_id) })).filter((o) => o.offer && o.offer_id);
    const others = [...swarm].filter(([, other]) => other !== ws);
    for (const { offer, offer_id } of offers) {
      if (!others.length) break;
      const [[, other]] = others.splice(Math.floor(Math.random() * others.length), 1);
      send(other, { action: 'announce', offer, offer_id, peer_id: peerId, info_hash: hash });
    }
  }

  const timer = setInterval(() => {
    for (const ws of sockets.clients) {
      // Een telefoon die van netwerk wisselt neemt geen afscheid.
      if (!ws.alive) { ws.terminate(); continue; }
      ws.alive = false;
      ws.messages = 0;
      ws.ping();
      for (const hash of [...ws.joined.keys()]) {
        if (allowed(hash)) continue;
        leave(ws, hash);
        send(ws, { action: 'announce', info_hash: hash, 'failure reason': 'unknown video' });
      }
    }
  }, HEARTBEAT);
  timer.unref();
  server.on('close', () => { clearInterval(timer); for (const ws of sockets.clients) ws.terminate(); sockets.close(); });

  function door(req, socket, head) {
    // Alleen van onze eigen pagina's: anders kan een andere site zijn bezoekers
    // hier laten meedoen, en zo elkaars adres laten zien.
    if (!sameOrigin(req) || sockets.clients.size >= MAX_SOCKETS) return socket.destroy();
    sockets.handleUpgrade(req, socket, head, (ws) => {
      ws.alive = true;
      ws.messages = 0;
      ws.joined = new Map();
      ws.on('error', () => ws.terminate());
      ws.on('pong', () => { ws.alive = true; });
      ws.on('message', (data) => onMessage(ws, data));
      ws.on('close', () => { for (const hash of [...ws.joined.keys()]) leave(ws, hash); });
    });
  }
  door.swarms = swarms;
  return door;
}
