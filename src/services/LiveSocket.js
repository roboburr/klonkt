import { ServerResponse } from 'node:http';
import { WebSocketServer, WebSocket } from 'ws';
import db from '../config/database.js';
import { getPrimarySite } from '../middleware/site.js';
import { isWardSite, seesWholeSite } from '../middleware/ward-profile.js';
import { livePayload, liveKey, liveEvents, liveEventSeq, pruneLiveEvents, dashboardFeedTopic } from './LiveState.js';
import { originOf } from './SiteHost.js';

// De verbinding geeft uitsluitend revisies door. De gewone HTTP-route controleert
// opnieuw de rechten en levert het zichtbare deel van de pagina. Het dashboard
// krijgt er voor de Krant bij wat er per item gebeurde (soort, id, auteur,
// media): genoeg om te beslissen of het vak het item kan bevatten, nooit de
// inhoud zelf (shaer-1lt4).
const DASHBOARD = 'fediverse-dashboard:';

function frame(ws, version) {
  if (!ws.feedTopic) return version;
  const { seq, events, overflow } = liveEvents(db, ws.feedTopic, ws.seq);
  ws.seq = seq;
  return JSON.stringify({ ...JSON.parse(version), seq, events, ...(overflow ? { overflow } : {}) });
}

export function attachLiveSocket(server, sessionMiddleware, { pap, papTopic = () => null }) {
  const sockets = new WebSocketServer({ noServer: true, maxPayload: 128, perMessageDeflate: false });
  function allowed(topic, userId, slug) {
    if (pap) return papTopic(topic, userId);
    const user = userId && db.prepare('SELECT id, role FROM users WHERE id = ?').get(userId);
    if (topic === 'account') return user ? liveKey(topic, null, user) : null;
    if (topic === 'admin') return user?.role === 'god' ? 'admin' : null;
    const site = topic === 'fediverse-dashboard' && slug
      ? db.prepare('SELECT * FROM sites WHERE slug = ?').get(slug)
      : getPrimarySite();
    if (!site) return null;
    if (topic === 'reader' && (!isWardSite(site) || seesWholeSite(user, site))) return 'reader:' + site.id;
    if (['admin-site', 'fediverse', 'fediverse-dashboard'].includes(topic) && seesWholeSite(user, site)) return liveKey(topic, site, user);
    return null;
  }

  server.on('upgrade', (req, socket, head) => {
    let url, origin, expectedOrigin;
    try {
      url = new URL(req.url, 'http://localhost');
      origin = originOf(req.headers.origin);
      const protocol = req.socket.encrypted || (process.env.NODE_ENV === 'production' || process.env.TRUST_PROXY === '1') && req.headers['x-forwarded-proto'] === 'https' ? 'https:' : 'http:';
      expectedOrigin = originOf(process.env.PUBLIC_BASE_URL || protocol + '//' + req.headers.host);
    } catch { return socket.destroy(); }
    const topic = url.searchParams.get('view');
    const slug = url.searchParams.get('site');
    if (url.pathname !== '/ws/views' || !['reader', 'fediverse', 'fediverse-dashboard', 'admin', 'admin-site', 'account', 'pap-admin', 'pap-mod'].includes(topic)
        || !origin || origin !== expectedOrigin) return socket.destroy();
    socket.on('error', () => socket.destroy());
    sessionMiddleware(req, new ServerResponse(req), err => {
      if (err || socket.destroyed) return socket.destroy();
      const userId = req.session?.user?.id;
      const key = allowed(topic, userId, slug);
      if (!key) return socket.end('HTTP/1.1 403 Forbidden\r\nConnection: close\r\n\r\n');
      sockets.handleUpgrade(req, socket, head, ws => {
        ws.on('error', () => ws.terminate());
        ws.on('message', () => ws.close(1008));
        ws.on('pong', () => { ws.alive = true; });
        ws.alive = true;
        ws.key = key;
        ws.authorize = callback => {
          if (!userId) return callback(allowed(topic, null, slug) === key);
          req.sessionStore.get(req.sessionID, (err, current) => {
            callback(!err && current?.user?.id === userId && allowed(topic, userId, slug) === key);
          });
        };
        ws.version = livePayload(db, key);
        if (key.startsWith(DASHBOARD)) {
          ws.feedTopic = dashboardFeedTopic(key.slice(DASHBOARD.length));
          ws.seq = liveEventSeq(db);
        }
        ws.send(frame(ws, ws.version));
      });
    });
  });
  let ticks = 0;
  const timer = setInterval(() => {
    const heartbeat = ++ticks % 25 === 0;
    if (ticks % 60 === 0) pruneLiveEvents(db);
    const versions = new Map();
    for (const ws of sockets.clients) {
      if (ws.readyState !== WebSocket.OPEN) continue;
      if (heartbeat) {
        if (!ws.alive) { ws.terminate(); continue; }
        ws.alive = false;
        ws.ping();
      }
      if (!versions.has(ws.key)) versions.set(ws.key, livePayload(db, ws.key));
      const version = versions.get(ws.key);
      if (version === ws.version && !heartbeat) continue;
      ws.authorize(ok => {
        if (ws.readyState !== WebSocket.OPEN) return;
        if (!ok) return ws.close(1008, 'Access changed');
        if (version !== ws.version) { ws.version = version; ws.send(frame(ws, version)); }
      });
    }
  }, 1000);
  timer.unref();
  server.on('close', () => { clearInterval(timer); sockets.close(); });
}
