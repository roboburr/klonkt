// Openbare video's van kijker naar kijker (shaer-3y5a.3), de kant van de server.
//
// Wat hier vastligt: alleen wat iedereen mag lezen wordt gedeeld, en alleen als de
// eigenaar het aanzette; de torrent klopt met het bestand; de tracker houdt elke
// video apart, laat niemand van buiten meedoen en laat een video los zodra hij niet
// meer mag. Of twee echte browsers elkaar vinden toetst tools/video-meet.mjs.
import { test, before, after } from 'node:test';
import assert from 'node:assert/strict';
import crypto from 'node:crypto';
import dgram from 'node:dgram';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { once } from 'node:events';
import WebSocket from 'ws';

const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'klonkt-delen-'));
process.env.DATABASE_PATH = ':memory:';
process.env.VIDEO_PATH = dir;
process.env.VIDEO_STUN = 'stun:stun.example.test:3478';

const dbMod = await import('../src/config/database.js');
const db = dbMod.default;
dbMod.initializeDatabase();
const express = (await import('express')).default;
const Swarm = await import('../src/services/VideoSwarm.js');
const { videoTrackerDoor } = await import('../src/services/VideoTracker.js');
const { videoFile, removeVideo } = await import('../src/services/VideoStore.js');
const { socketDoors } = await import('../src/services/SocketDoors.js');
const { stunAnswer, startStun, stopStun } = await import('../src/services/Stun.js');

const uuid = (n) => `${String(n).padStart(8, '0')}-0000-4000-8000-000000000000`;
const [OPEN, TWEEDE, BETAALD, FANS, VRIENDEN, CONCEPT, LOS, WARD] = [1, 2, 3, 4, 5, 6, 7, 8].map(uuid);
const inhoud = crypto.randomBytes(600 * 1024 + 17);
const tag = (id) => `<p><video controls src="/media/video/${id}.mp4"></video></p>`;

let server, base, door;
const get = (pad) => fetch(base + pad);
const bdecode = (b) => { let i = 0; const lees = () => { const c = String.fromCharCode(b[i]);
  if (c === 'i') { const e = b.indexOf('e', i); const n = Number(b.toString('latin1', i + 1, e)); i = e + 1; return n; }
  if (c === 'l' || c === 'd') { i++; const uit = c === 'l' ? [] : {}; while (b[i] !== 101) { if (c === 'l') uit.push(lees()); else { const k = lees().toString(); const van = i; uit[k] = lees(); if (k === 'info') uit.rauw = b.subarray(van, i); } } i++; return uit; }
  const d = b.indexOf(':', i); const n = Number(b.toString('latin1', i, d)); i = d + 1 + n; return b.subarray(d + 1, d + 1 + n); }; const uit = lees(); assert.equal(i, b.length); return uit; };
const torrent = async (id) => { for (;;) { const r = await get(`/media/video/${id}.mp4.torrent`); if (r.status !== 503) { assert.equal(r.status, 200); return bdecode(Buffer.from(await r.arrayBuffer())); } await new Promise((k) => setTimeout(k, 20)); } };
const hash = (t) => crypto.createHash('sha1').update(t.rauw).digest('latin1');

before(async () => {
  for (const [u, slug] of [['u1', 'maker'], ['u2', 'kind']]) {
    db.prepare('INSERT INTO users (id, username, email, password_hash, role) VALUES (?,?,?,?,?)').run(u, u, `${u}@t`, 'x', 'user');
    db.prepare('INSERT INTO sites (id, slug, title, owner_id) VALUES (?,?,?,?)').run(`s-${slug}`, slug, slug, u);
  }
  const guardianship = await import('../src/services/guardianship/index.js');
  assert.equal(typeof guardianship.listGuardians, 'function');
  db.prepare("INSERT INTO ap_guardianships (slug, other_uri, role, status) VALUES ('kind', 'https://elders/u/oma', 'ward', 'accepted')").run();
  assert.equal(guardianship.listGuardians('kind').length, 1);
  const post = (id, extra = {}) => { const r = { site: 's-maker', status: 'published', paid: 0, fan: 0, zicht: null, ...extra };
    db.prepare("INSERT INTO posts (id, site_id, slug, title, content, status, author_id, paid, fan_only, ap_visibility) VALUES (?,?,?,?,?,?,'u1',?,?,?)")
      .run(`p-${id}`, r.site, id, 'x', tag(id), r.status, r.paid, r.fan, r.zicht); };
  post(OPEN); post(TWEEDE); post(BETAALD, { paid: 1 }); post(FANS, { fan: 1 }); post(VRIENDEN, { zicht: 'friends' }); post(CONCEPT, { status: 'draft' }); post(WARD, { site: 's-kind' });
  for (const id of [OPEN, TWEEDE, BETAALD, FANS, VRIENDEN, CONCEPT, LOS, WARD]) fs.writeFileSync(path.join(dir, `${id}.mp4`), Buffer.concat([inhoud, Buffer.from(id)]));

  const app = express();
  app.get('/media/video/:id.mp4.torrent', Swarm.videoTorrent);
  app.get('/media/video/:id.mp4.viewers', Swarm.videoViewers);
  app.get('/media/video/:file', videoFile);
  server = http.createServer(app).listen(0, '127.0.0.1');
  await once(server, 'listening');
  base = `http://127.0.0.1:${server.address().port}`;
  process.env.PUBLIC_BASE_URL = base;
  door = videoTrackerDoor(server);
  socketDoors(server).open('/tracker', door);
});
after(() => { stopStun(); server.closeAllConnections(); server.close(); fs.rmSync(dir, { recursive: true, force: true }); });

test('uit tot de eigenaar het aanzet', async () => {
  assert.equal(Swarm.sharingOn(), false);
  assert.equal((await get(`/media/video/${OPEN}.mp4.torrent`)).status, 404);
  assert.equal(Swarm.offerSharing(tag(OPEN), 'nl'), tag(OPEN));
  Swarm.setSharing(true);
  assert.equal(Swarm.isShareable(OPEN), true);
});

test('alleen wat iedereen mag lezen, en nooit op de site van een ward', async () => {
  for (const [naam, id] of Object.entries({ BETAALD, FANS, VRIENDEN, CONCEPT, LOS, WARD, 'geen video': uuid(99), onzin: '../../etc/passwd' })) {
    assert.equal(Swarm.isShareable(id), false, naam);
    for (const soort of ['torrent', 'viewers?me=abcdefgh']) assert.ok([404, 400].includes((await get(`/media/video/${encodeURIComponent(id)}.mp4.${soort}`)).status), `${naam} ${soort}`);
    assert.equal(Swarm.offerSharing(tag(id), 'nl'), tag(id), naam);
  }
  const html = Swarm.offerSharing(tag(OPEN), 'nl');
  assert.match(html, new RegExp(`<video data-share="${OPEN}" data-share-bytes="${inhoud.length + 36}" controls src=`));
  assert.match(html, /<span class="video-share" role="status" hidden>.*IP-adres.*data-share-choice="off"/);
});

test('de torrent klopt met het bestand, en wijst ernaar', async () => {
  const eerste = await get(`/media/video/${OPEN}.mp4.torrent`);
  assert.ok([200, 503].includes(eerste.status), 'nog niet uitgerekend: dan gewoon het bestand');
  const t = await torrent(OPEN);
  const bestand = Buffer.concat([inhoud, Buffer.from(OPEN)]);
  assert.deepEqual([t.info.length, t.info['piece length'], t.info.private, String(t.info.name)], [bestand.length, 256 * 1024, 1, `${OPEN}.mp4`]);
  const stukken = []; for (let i = 0; i < bestand.length; i += 256 * 1024) stukken.push(crypto.createHash('sha1').update(bestand.subarray(i, i + 256 * 1024)).digest());
  assert.ok(t.info.pieces.equals(Buffer.concat(stukken)));
  assert.equal(String(t.announce), `${base.replace('http', 'ws')}/tracker`);
  assert.deepEqual(t['url-list'].map(String), [`${base}/media/video/${OPEN}.mp4`]);
  const deel = await fetch(String(t['url-list'][0]), { headers: { range: 'bytes=262144-262153' } });
  assert.deepEqual([deel.status, deel.headers.get('access-control-allow-origin')], [206, '*']);
  assert.ok(Buffer.from(await deel.arrayBuffer()).equals(bestand.subarray(262144, 262154)));
  assert.notEqual(hash(t), hash(await torrent(TWEEDE)));
  assert.equal(Swarm.pieceLength(100), 256 * 1024);
  assert.ok(Swarm.pieceLength(2 * 1024 ** 3) <= 4 * 1024 ** 2 && 2 * 1024 ** 3 / Swarm.pieceLength(2 * 1024 ** 3) <= 2048);
});

test('kijkt er nog iemand: tellen zonder te zeggen wie', async () => {
  const vraag = async (me, bye = '') => (await get(`/media/video/${OPEN}.mp4.viewers?me=${me}${bye}`)).json();
  assert.deepEqual(await vraag('kijker-aaa'), { others: 0, stun: 'stun:stun.example.test:3478' });
  assert.equal((await vraag('kijker-bbb')).others, 1);
  assert.equal((await vraag('kijker-aaa')).others, 1);
  await vraag('kijker-bbb', '&bye=1');
  assert.equal((await vraag('kijker-aaa')).others, 0);
  assert.equal((await get(`/media/video/${OPEN}.mp4.viewers?me=<x>`)).status, 400);
  // Wie stil wegvalt telt na een kwart minuut niet meer.
  Swarm.countOthers(OPEN, 'stil-weg', false, Date.now() - 16_000);
  assert.equal((await vraag('kijker-aaa')).others, 0);
});

// ── De tracker ────────────────────────────────────────────────────
const nummer = () => crypto.randomBytes(20).toString('latin1');
const aanbod = () => ({ offer: { type: 'offer', sdp: 'v=0 ' + Math.random() }, offer_id: nummer() });
async function kijker(info_hash, { offers = [], peer_id = nummer(), origin = base } = {}) {
  const ws = new WebSocket(base.replace('http', 'ws') + '/tracker', { origin });
  const post = []; let wek = () => {};
  ws.on('message', (m) => { post.push(JSON.parse(m)); wek(); });
  await once(ws, 'open');
  const stuur = (m) => ws.send(JSON.stringify({ action: 'announce', info_hash, peer_id, ...m }));
  const volgende = async (wat, ms = 1500) => { const eind = Date.now() + ms; for (;;) { const i = post.findIndex(wat); if (i >= 0) return post.splice(i, 1)[0]; if (Date.now() > eind) return null; await Promise.race([new Promise((r) => { wek = r; }), new Promise((r) => setTimeout(r, 50))]); } };
  stuur({ event: 'started', numwant: offers.length, offers });
  return { ws, peer_id, stuur, volgende, dicht: async () => {
    ws.close(); await once(ws, 'close');
    // De server hoort het een tel later dan wij.
    for (let i = 0; i < 30 && [...door.swarms.values()].some((z) => z.has(peer_id)); i++) await new Promise((r) => setTimeout(r, 10));
  } };
}

test('twee kijkers worden aan elkaar voorgesteld, en het antwoord komt terug', async () => {
  const h = hash(await torrent(OPEN));
  const a = await kijker(h);
  assert.equal((await a.volgende((m) => m.interval)).incomplete, 1);
  const bod = aanbod();
  const b = await kijker(h, { offers: [bod, aanbod()] });
  const kreeg = await a.volgende((m) => m.offer);
  assert.equal(kreeg.peer_id, b.peer_id);
  assert.equal(await a.volgende((m) => m.offer, 200), null, 'een ander krijgt er een, niet allemaal');
  a.stuur({ answer: { type: 'answer', sdp: 'v=0 ja', extra: 'weg' }, offer_id: kreeg.offer_id, to_peer_id: b.peer_id });
  assert.deepEqual(await b.volgende((m) => m.answer), { action: 'announce', answer: { type: 'answer', sdp: 'v=0 ja' }, offer_id: kreeg.offer_id, peer_id: a.peer_id, info_hash: h });
  await b.dicht();
  const c = await kijker(h, { offers: [aanbod()] });
  assert.equal((await c.volgende((m) => m.interval)).incomplete, 2, 'wie wegging telt niet meer');
  await a.dicht(); await c.dicht();
  assert.equal(door.swarms.size, 0);
});

test('elke video is een eigen zwerm', async () => {
  const [h1, h2] = [hash(await torrent(OPEN)), hash(await torrent(TWEEDE))];
  const a = await kijker(h1);
  const b = await kijker(h2, { offers: [aanbod()] });
  assert.equal(await a.volgende((m) => m.offer, 200), null);
  // Een antwoord aan iemand in een zwerm waar je niet in zit, komt niet aan.
  b.ws.send(JSON.stringify({ action: 'announce', info_hash: h1, peer_id: b.peer_id, to_peer_id: a.peer_id, offer_id: nummer(), answer: { type: 'answer', sdp: 'x' } }));
  assert.equal(await a.volgende((m) => m.answer, 200), null);
  const vreemd = await kijker(nummer(), { offers: [aanbod()] });
  assert.equal((await vreemd.volgende((m) => m['failure reason']))['failure reason'], 'unknown video');
  for (const k of [a, b, vreemd]) await k.dicht();
});

test('terug langs een nieuwe lijn onder hetzelfde nummer: de nieuwe wint', async () => {
  const h = hash(await torrent(OPEN)); const peer_id = nummer();
  const oud = await kijker(h, { peer_id });
  await oud.volgende((m) => m.interval);
  const nieuw = await kijker(h, { peer_id });
  await nieuw.volgende((m) => m.interval);
  await oud.dicht();
  const b = await kijker(h, { offers: [aanbod()] });
  assert.ok(await nieuw.volgende((m) => m.offer), 'de oude lijn neemt de nieuwe niet mee');
  await nieuw.dicht(); await b.dicht();
});

test('van een andere site, onzin of te veel: eruit', async () => {
  await assert.rejects(kijker(nummer(), { origin: 'http://elders.test' }));
  const h = hash(await torrent(OPEN));
  for (const slecht of ['geen json', '[]', 'null', '{"action":"scrape"}', JSON.stringify({ action: 'announce', info_hash: 'kort', peer_id: nummer() }), JSON.stringify({ action: 'announce', info_hash: h, peer_id: 'ééé'.repeat(20) })]) {
    const k = await kijker(h); k.ws.send(slecht);
    assert.equal((await once(k.ws, 'close'))[0], 1008, slecht);
  }
  const druk = await kijker(h);
  for (let i = 0; i < 100; i++) druk.stuur({});
  assert.equal((await once(druk.ws, 'close'))[0], 1008);
  const a = await kijker(h); const b = await kijker(h, { offers: [{ offer: { type: 'offer', sdp: 'x'.repeat(20_000) }, offer_id: nummer() }, { offer: { type: 'answer', sdp: 'x' }, offer_id: nummer() }] });
  assert.equal(await a.volgende((m) => m.offer, 200), null, 'een te groot of verkeerd bod gaat niet door');
  await a.dicht(); await b.dicht();
});

test('mag een video niet meer, dan is zijn zwerm weg; weggooien ruimt alles op', async () => {
  const t = await torrent(TWEEDE); const h = hash(t);
  const a = await kijker(h);
  await a.volgende((m) => m.interval);
  db.prepare('UPDATE posts SET paid = 1 WHERE id = ?').run(`p-${TWEEDE}`);
  Swarm.setSharing(true);   // vergeet wat we onthielden, zoals na tien seconden vanzelf
  a.stuur({ offers: [aanbod()] });
  assert.equal((await a.volgende((m) => m['failure reason']))['failure reason'], 'unknown video');
  assert.equal(door.swarms.size, 0);
  assert.equal((await get(`/media/video/${TWEEDE}.mp4.torrent`)).status, 404);
  await a.dicht();
  removeVideo(TWEEDE);
  assert.deepEqual(fs.readdirSync(dir).filter((f) => f.startsWith(TWEEDE)), []);
});

// ── STUN ──────────────────────────────────────────────────────────
test('STUN zegt vanaf welk adres je komt, en antwoordt alleen op een echte vraag', async () => {
  // RFC 5769 2.2 en 2.3: 192.0.2.1:32853 en 2001:db8:1234:5678:11:2233:4455:6677:32853.
  const vraag = Buffer.from('000100002112a442b7e7a701bc34d686fa87dfae', 'hex');
  assert.equal(stunAnswer(vraag, { address: '192.0.2.1', port: 32853 }).toString('hex'), '0101000c2112a442b7e7a701bc34d686fa87dfae002000080001a147e112a643');
  assert.equal(stunAnswer(vraag, { address: '::ffff:192.0.2.1', port: 32853 }).subarray(20).toString('hex'), '002000080001a147e112a643');
  assert.equal(stunAnswer(vraag, { address: '2001:db8:1234:5678:11:2233:4455:6677', port: 32853 }).subarray(20).toString('hex'), '002000140002a1470113a9faa5d3f179bc25f4b5bed2b9d9');
  assert.equal(stunAnswer(vraag, { address: '::1', port: 1 }).length, 44);
  for (const niet of [Buffer.alloc(0), vraag.subarray(0, 19), Buffer.from('010100002112a442b7e7a701bc34d686fa87dfae', 'hex'), Buffer.alloc(20)]) assert.equal(stunAnswer(niet, { address: '1.2.3.4', port: 5 }), null);

  const { socket } = startStun(0, '127.0.0.1');
  await once(socket, 'listening');
  const klant = dgram.createSocket('udp4');
  klant.send(vraag, socket.address().port, '127.0.0.1');
  const [antwoord] = await once(klant, 'message');
  assert.equal(antwoord.readUInt16BE(26) ^ 0x2112, klant.address().port);
  klant.close();
});

test('nooit bij Google: de eigen STUN, een opgegeven, of geen', () => {
  const met = (env, fn) => { const oud = { ...process.env }; Object.assign(process.env, env); try { return fn(); } finally { process.env.VIDEO_STUN = oud.VIDEO_STUN; process.env.PUBLIC_BASE_URL = oud.PUBLIC_BASE_URL; delete process.env.VIDEO_STUN_PORT; } };
  assert.equal(met({ VIDEO_STUN: '', PUBLIC_BASE_URL: 'https://klonkt.test' }, Swarm.stunUrl), 'stun:klonkt.test:3478');
  assert.equal(met({ VIDEO_STUN: '', PUBLIC_BASE_URL: 'https://klonkt.test:8443', VIDEO_STUN_PORT: '4000' }, Swarm.stunUrl), 'stun:klonkt.test:4000');
  assert.equal(met({ VIDEO_STUN: 'off' }, Swarm.stunUrl), null);
});

test('de speler leunt op WebTorrent zoals het hier ligt', () => {
  const mod = fs.readFileSync(new URL('../src/assets/js/mod/video-share.js', import.meta.url), 'utf8');
  assert.match(mod, /const LIB = '\/assets\/vendor\/webtorrent\.min\.js\?v=3\.0\.21'/);
  const lib = fs.readFileSync(new URL('../src/assets/vendor/webtorrent.min.js', import.meta.url));
  // Een nieuwe versie? Draai tools/video-meet.mjs; pas daarna mag deze hash mee.
  assert.equal(crypto.createHash('sha256').update(lib).digest('hex'), '60eb00f5633eb1444bb769b5391e6f315d96e9331d8f8944f5083f69c36f4b30');
  for (const deel of ['peerPieces', '_updateWireInterest', '_onTrackerPeer', '_createTracker', '_trackerOpts', '_announce']) assert.ok(lib.includes(deel) && mod.includes(deel), deel);
  assert.ok(!/google|twilio/i.test(mod.replace(/^\s*\/\/.*$/gm, '')));
});
