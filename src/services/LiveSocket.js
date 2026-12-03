import { ServerResponse } from 'node:http';
import { WebSocketServer, WebSocket } from 'ws';
import db from '../config/database.js';
import { getPrimarySite } from '../middleware/site.js';
import { isWardSite, seesWholeSite } from '../middleware/ward-profile.js';
import { liveVersion } from './LiveState.js';

// De verbinding geeft uitsluitend revisies door. De gewone HTTP-route controleert
// opnieuw de rechten en levert het zichtbare deel van de pagina.
export function attachLiveSocket(server, sessionMiddleware, { pap, papTopic = () => null }) {
  const sockets = new WebSocketServer({ noServer: true, maxPayload: 128, perMessageDeflate: false });
  function allowed(topic, userId) {
    if (pap) return papTopic(topic, userId);
    const user = userId && db.prepare('SELECT id, role FROM users WHERE id = ?').get(userId);
    if (topic === 'admin') return user?.role === 'god' ? 'admin' : null;
    const site = getPrimarySite();
    if (!site) return null;
    if (topic === 'reader' && (!isWardSite(site) || seesWholeSite(user, site))) return 'reader:' + site.id;
    if (topic === 'fediverse' && seesWholeSite(user, site)) return 'fediverse:' + site.slug;
    return null;
  }

  server.on('upgrade', (req, socket, head) => {
    let url, origin;
    try {
      url = new URL(req.url, 'http://localhost');
      origin = new URL(req.headers.origin);
    } catch { return socket.destroy(); }
    const topic = url.searchParams.get('view');
    if (url.pathname !== '/live/views' || !['reader', 'fediverse', 'admin', 'pap-admin', 'pap-mod'].includes(topic)
        || !['http:', 'https:'].includes(origin.protocol) || origin.host !== req.headers.host) return socket.destroy();
    socket.on('error', () => socket.destroy());
    sessionMiddleware(req, new ServerResponse(req), err => {
      if (err || socket.destroyed) return socket.destroy();
      const userId = req.session?.user?.id;
      const key = allowed(topic, userId);
      if (!key) return socket.end('HTTP/1.1 403 Forbidden\r\nConnection: close\r\n\r\n');
      sockets.handleUpgrade(req, socket, head, ws => {
        ws.on('error', () => ws.terminate());
        ws.on('message', () => ws.close(1008));
        ws.on('pong', () => { ws.alive = true; });
        ws.alive = true;
        ws.key = key;
        ws.authorize = callback => {
          if (!userId) return callback(allowed(topic, null) === key);
          req.sessionStore.get(req.sessionID, (err, current) => {
            callback(!err && current?.user?.id === userId && allowed(topic, userId) === key);
          });
        };
        ws.version = liveVersion(db, key);
        ws.send(String(ws.version));
      });
    });
  });
  let ticks = 0;
  const timer = setInterval(() => {
    const heartbeat = ++ticks % 25 === 0;
    const versions = new Map();
    for (const ws of sockets.clients) {
      if (ws.readyState !== WebSocket.OPEN) continue;
      if (heartbeat) {
        if (!ws.alive) { ws.terminate(); continue; }
        ws.alive = false;
        ws.ping();
      }
      if (!versions.has(ws.key)) versions.set(ws.key, liveVersion(db, ws.key));
      const version = versions.get(ws.key);
      if (version === ws.version && !heartbeat) continue;
      ws.authorize(ok => {
        if (ws.readyState !== WebSocket.OPEN) return;
        if (!ok) return ws.close(1008, 'Access changed');
        if (version !== ws.version) { ws.version = version; ws.send(String(version)); }
      });
    }
  }, 1000);
  timer.unref();
  server.on('close', () => { clearInterval(timer); sockets.close(); });
}
