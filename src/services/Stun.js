/**
 * Een eigen STUN (RFC 8489, alleen Binding): hij vertelt een browser vanaf welk
 * adres die binnenkomt, en verder niets. Zonder vraagt WebRTC het aan Google.
 *
 * Hij onthoudt niets en het antwoord hangt alleen van de vraag af. Draaien er
 * meer Klonkts op een machine, dan is het dus genoeg dat EEN van hen de poort
 * heeft; de anderen proberen het af en toe opnieuw, voor als die ermee stopt.
 */
import dgram from 'node:dgram';

const COOKIE = 0x2112a442;
const RETRY = 60_000;
const PER_SECOND = 500; // genoeg voor honderden kijkers, te weinig om iemand mee te bestoken

export const stunPort = () => {
  const n = Number(process.env.VIDEO_STUN_PORT);
  return Number.isInteger(n) && n > 0 && n < 65536 ? n : 3478;
};

/** Het adres als bytes: 4 voor IPv4 (ook als het in IPv6 verpakt zit), anders 16. */
function addressBytes(address) {
  const v4 = /^(?:::ffff:)?(\d+\.\d+\.\d+\.\d+)$/i.exec(address);
  if (v4) return Buffer.from(v4[1].split('.').map(Number));
  const [left, right] = address.split('%')[0].split('::');
  const l = left ? left.split(':') : [];
  const r = right ? right.split(':') : [];
  const groups = right === undefined ? l : [...l, ...Array(8 - l.length - r.length).fill('0'), ...r];
  const out = Buffer.alloc(16);
  groups.forEach((g, i) => out.writeUInt16BE(parseInt(g, 16), i * 2));
  return out;
}

/** Het antwoord op een vraag, of null als het er geen is. */
export function stunAnswer(msg, from) {
  if (msg.length < 20 || msg.length > 1500 || msg.readUInt16BE(0) !== 0x0001 || msg.readUInt32BE(4) !== COOKIE) return null;
  const address = addressBytes(from.address);
  for (let i = 0; i < address.length; i++) address[i] ^= msg[4 + i]; // koekje + transactienummer
  const out = Buffer.alloc(28 + address.length);
  out.writeUInt16BE(0x0101, 0);                    // Binding, gelukt
  out.writeUInt16BE(8 + address.length, 2);
  msg.copy(out, 4, 4, 20);
  out.writeUInt16BE(0x0020, 20);                   // XOR-MAPPED-ADDRESS
  out.writeUInt16BE(4 + address.length, 22);
  out[25] = address.length === 4 ? 1 : 2;
  out.writeUInt16BE(from.port ^ (COOKIE >>> 16), 26);
  address.copy(out, 28);
  return out;
}

let running = null;
export function startStun(port = stunPort(), host = '::') {
  if (running) return running;
  const state = running = { socket: null, timer: null };
  let told = false;
  let second = 0;
  let answered = 0;
  const open = () => {
    const socket = dgram.createSocket({ type: host.includes(':') ? 'udp6' : 'udp4', ipv6Only: false });
    socket.on('message', (msg, from) => {
      const now = Math.floor(Date.now() / 1000);
      if (now !== second) { second = now; answered = 0; }
      if (answered >= PER_SECOND) return;
      const answer = stunAnswer(msg, from);
      if (answer) { answered++; socket.send(answer, from.port, from.address, () => { /* weg is weg */ }); }
    });
    socket.on('error', (e) => {
      if (!told) console.log(e.code === 'EADDRINUSE' ? `[stun] poort ${port} is al bezet; de STUN die daar draait volstaat` : `[stun] ${e.message}`);
      told = true;
      try { socket.close(); } catch { /* was al dicht */ }
      state.timer = setTimeout(open, RETRY);
      state.timer.unref();
    });
    socket.bind(port, host);
    socket.unref();
    state.socket = socket;
  };
  open();
  return state;
}
export function stopStun() {
  if (!running) return;
  clearTimeout(running.timer);
  try { running.socket.close(); } catch { /* was al dicht */ }
  running = null;
}
