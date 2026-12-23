import { originOf } from './SiteHost.js';

/**
 * De portier voor WebSockets (shaer-3y5a.2): één luisteraar op `upgrade`, die op
 * pad verdeelt. Wat geen deur heeft, gaat dicht.
 *
 * Node geeft een upgrade aan ELKE luisteraar. Deed ieder onderdeel dat voor
 * zichzelf en sloot het wat het niet kende, dan sloot het eerste de verbinding
 * van het tweede: zo kon er naast /ws/views nooit een tracker staan.
 *
 * Of de bezoeker erin mag (herkomst, inlog) beslist de deur zelf, want dat
 * verschilt per deur; `sameOrigin` is er voor wie alleen de eigen pagina's wil.
 */
export function socketDoors(server) {
  const doors = new Map();
  server.on('upgrade', (req, socket, head) => {
    // Eerst dit: een verbinding die wegvalt voor er een deur is, geeft anders een
    // fout die niemand opvangt, en die haalt het hele proces neer.
    socket.on('error', () => socket.destroy());
    try {
      const url = new URL(req.url, 'http://localhost');
      const door = doors.get(url.pathname);
      if (!door) return socket.destroy();
      door(req, socket, head, url);
    } catch (e) {
      if (e.code !== 'ERR_INVALID_URL') console.warn('[ws] deur gaf een fout:', e.message);
      socket.destroy();
    }
  });
  return {
    open(path, door) {
      if (doors.has(path)) throw new Error(`Er is al een deur op ${path}`);
      doors.set(path, door);
    },
  };
}

/** Komt dit verzoek van een pagina van deze site zelf? Zonder Origin: nee. */
export function sameOrigin(req) {
  const origin = originOf(req.headers.origin);
  const viaProxy = process.env.NODE_ENV === 'production' || process.env.TRUST_PROXY === '1';
  const secure = req.socket.encrypted || (viaProxy && req.headers['x-forwarded-proto'] === 'https');
  return !!origin && origin === originOf(process.env.PUBLIC_BASE_URL || `${secure ? 'https' : 'http'}://${req.headers.host}`);
}
