// Twee (of meer) kijkers in echte, gescheiden Firefoxen op een wegwerp-Klonkt: vinden
// ze elkaar en geven ze de video door? (shaer-3y5a.3)
//
//   node tools/video-meet.mjs [kijkers=2] [seconden=20] [wachttijd tussen kijkers=4]
//
// Draai dit bij elke nieuwe WebTorrent, en als mod/video-share.js verandert. Hoort niet
// bij `npm test`: het vraagt een Firefox (FIREFOX=/pad/naar/firefox), duurt een minuut en
// heeft een relais nodig: npm install --no-save --ignore-scripts node-turn@0.0.6
//
// Browsers op dezelfde Mac mogen elkaar niet rechtstreeks bereiken (lokaal netwerk), dus
// loopt het verkeer hier via dat relais op 127.0.0.1. Wie wat aan wie geeft is echt; de
// rechtstreekse verbinding moet op echte apparaten blijken.
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { spawn, spawnSync } from 'node:child_process';
import { once } from 'node:events';
import WebSocket from 'ws';
import ffmpeg from 'ffmpeg-static';

const { default: Turn } = await import('node-turn').catch(() => { console.log('Eerst: npm install --no-save --ignore-scripts node-turn@0.0.6'); process.exit(1); });

const [COUNT, SECONDS, LATER] = [2, 20, 4].map((d, i) => Number(process.argv[2 + i] || d));
const FIREFOX = process.env.FIREFOX || ['/Applications/Firefox.app', '/Applications/Firefox Nightly.app'].map((a) => `${a}/Contents/MacOS/firefox`).find(fs.existsSync) || 'firefox';
const root = path.resolve(path.dirname(new URL(import.meta.url).pathname), '..');
const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'klonkt-meet-'));
const children = [];
const wait = (ms) => new Promise((r) => { setTimeout(r, ms); });
const until = async (fn, ms = 40000) => { const end = Date.now() + ms; for (;;) { const r = await fn().catch(() => null); if (r) return r; if (Date.now() > end) throw new Error('te lang gewacht op ' + fn); await wait(200); } };
const free = async () => { const s = net.createServer().listen(0, '127.0.0.1'); await once(s, 'listening'); const { port } = s.address(); await new Promise((r) => { s.close(r); }); return port; };

const port = await free();
const relayPort = await free();
const relay = new Turn({ listeningPort: relayPort, listeningIps: ['127.0.0.1'], relayIps: ['127.0.0.1'], authMech: 'long-term', credentials: { lab: 'lab' }, debugLevel: 'OFF' });
relay.start();
const base = `http://localhost:${port}`;
let cookie = '', log = '';
const ask = (p, o = {}) => fetch(base + p, { redirect: 'manual', ...o, headers: { cookie, ...o.headers } });
const form = (p, body) => ask(p, { method: 'POST', body: new URLSearchParams(body) });

async function startServer() {
  const server = spawn(process.execPath, ['src/server.js'], { cwd: root, stdio: ['ignore', 'pipe', 'pipe'], env: { ...process.env, NODE_ENV: 'development', HOST: '127.0.0.1', PORT: String(port), PUBLIC_BASE_URL: base, KLONKT_MODE: '', KLONKT_PREMIUM_ENABLED: 'off', KLONKT_SETUP_CODE: 'MEET-MEET-MEET', DOTENV_CONFIG_PATH: path.join(dir, '.env'), SESSION_SECRET: 'm'.repeat(40), DATABASE_PATH: path.join(dir, 'db.sqlite'), MEDIA_PATH: path.join(dir, 'media'), AUDIO_PATH: path.join(dir, 'audio'), VIDEO_PATH: '', VIDEO_STUN: 'off' } });
  children[0] = server;
  for (const s of [server.stdout, server.stderr]) s.on('data', (d) => { log += d; });
  await until(() => fetch(base + '/nodeinfo/2.1'));
}

async function site() {
  const film = path.join(dir, 'film.mp4');
  const r = spawnSync(ffmpeg, ['-hide_banner', '-loglevel', 'error', '-y', '-f', 'lavfi', '-i', 'testsrc2=s=1280x720:r=30:d=70', '-f', 'lavfi', '-i', 'sine=d=70', '-vf', 'noise=alls=12:allf=t', '-c:v', 'libx264', '-preset', 'ultrafast', '-pix_fmt', 'yuv420p', '-b:v', '3M', '-maxrate', '3M', '-bufsize', '6M', '-c:a', 'aac', film]);
  if (r.status) throw new Error(String(r.stderr));
  await startServer();
  const reg = await form('/auth/register', { username: 'maker', email: 'm@example.test', password: 'example-password', siteName: 'Maker', setupCode: 'MEET-MEET-MEET' });
  cookie = reg.headers.getSetCookie().map((c) => c.split(';')[0]).join('; ');
  await form('/admin/media/videos/sharing', { on: '1' });
  const bytes = fs.readFileSync(film);
  const up = await (await ask('/posts/video-upload', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ name: 'film.mp4', size: bytes.length }) })).json();
  let v;
  for (let at = 0; at < bytes.length; at += up.chunk) v = await (await ask(`/posts/video-upload/${up.id}`, { method: 'PATCH', headers: { 'upload-offset': String(at), 'content-type': 'application/offset+octet-stream' }, body: bytes.subarray(at, at + up.chunk) })).json();
  await form('/posts/create', { title: 'Film', status: 'published', type: 'video', language: 'nl', content: `<p><video controls playsinline preload="metadata" poster="${v.poster}" src="${v.url}"></video></p>` });
  await until(async () => (await fetch(`${base}${v.url}.torrent`)).ok);
  console.log(`${base}/film, ${(fs.statSync(path.join(dir, 'video', `${v.id}.mp4`)).size / 1e6).toFixed(1)} MB`);
}

/** Een eigen Firefox, bestuurd over WebDriver BiDi. */
async function viewer(name) {
  const profile = path.join(dir, name);
  fs.mkdirSync(profile);
  const prefs = { 'media.autoplay.default': 0, 'media.peerconnection.ice.loopback': true, 'media.peerconnection.ice.obfuscate_host_addresses': false, 'app.update.enabled': false, 'browser.shell.checkDefaultBrowser': false, 'datareporting.policy.dataSubmissionEnabled': false, 'toolkit.telemetry.enabled': false, 'app.normandy.enabled': false, 'browser.aboutwelcome.enabled': false, 'remote.active-protocols': 1 };
  fs.writeFileSync(path.join(profile, 'user.js'), Object.entries(prefs).map(([k, x]) => `user_pref(${JSON.stringify(k)}, ${JSON.stringify(x)});`).join('\n'));
  const child = spawn(FIREFOX, ['--headless', '--no-remote', '--profile', profile, '--remote-debugging-port', '0', 'about:blank'], { stdio: ['ignore', 'pipe', 'pipe'] });
  children.push(child);
  const address = await new Promise((ok, no) => { let out = ''; child.stderr.on('data', (d) => { out += d; const m = /WebDriver BiDi listening on (ws:\/\/\S+)/.exec(out); if (m) ok(m[1]); }); child.on('exit', () => no(new Error('Firefox startte niet: ' + out.slice(-300)))); });
  const ws = new WebSocket(address + '/session');
  await once(ws, 'open');
  const open = new Map();
  let n = 0;
  ws.on('message', (d) => { const m = JSON.parse(d); const p = open.get(m.id); if (!p) return; open.delete(m.id); if (m.type === 'error') p[1](new Error(`${m.error}: ${m.message}`)); else p[0](m.result); });
  const send = (method, params = {}) => new Promise((ok, no) => { open.set(++n, [ok, no]); ws.send(JSON.stringify({ id: n, method, params })); });
  await send('session.new', { capabilities: {} });
  // Alles via het relais, en meten hoe lang het beeld stilstaat.
  await send('script.addPreloadScript', { functionDeclaration: `() => { const Own = RTCPeerConnection; window.RTCPeerConnection = class extends Own { constructor(config) { super({ ...config, iceServers: [{ urls: 'turn:127.0.0.1:${relayPort}', username: 'lab', credential: 'lab' }], iceTransportPolicy: 'relay' }); } }; }` });
  const { contexts: [{ context }] } = await send('browsingContext.getTree');
  const run = async (js) => { const r = await send('script.evaluate', { expression: `(async () => JSON.stringify(await (${js})))()`, target: { context }, awaitPromise: true, userActivation: true }); if (r.type === 'exception') throw new Error(r.exceptionDetails.text); return JSON.parse(r.result.value ?? 'null'); };
  return { name, run, go: (url) => send('browsingContext.navigate', { context, url, wait: 'complete' }), child };
}

const V = 'document.querySelector("video[data-share]")';
const look = (v) => v.run(`(() => { const v = ${V}; return { t: v.currentTime, stream: v.src.includes('/webtorrent/'), note: !document.querySelector('.video-share').hidden, waits: Math.round(window.__w || 0), first: window.__f || null, ...JSON.parse(v.dataset.shareState || '{}') }; })()`);
const MB = (x) => ((x || 0) / 1e6).toFixed(1).padStart(6);
let failed = 0;
const check = (ok, what) => { console.log(`${ok ? 'ok  ' : 'FOUT'} ${what}`); if (!ok) failed++; };

try {
  await site();
  const viewers = [];
  for (let i = 0; i < COUNT; i++) {
    if (i) await wait(LATER * 1000);
    const v = await viewer('ABCDEFGH'[i]);
    await v.go(`${base}/film`);
    await until(() => v.run(`${V}?.src.includes('/webtorrent/')`), 15000).catch(() => console.log(`${v.name}: blijft bij het bestand`));
    await v.run(`(() => { const v = ${V}, t0 = performance.now(); v.muted = true; let stil = 0; v.requestVideoFrameCallback(() => { window.__f = Math.round(performance.now() - t0); }); v.addEventListener('waiting', () => { if (window.__f && !v.seeking) stil = performance.now(); }); v.addEventListener('playing', () => { if (stil) window.__w = (window.__w || 0) + performance.now() - stil; stil = 0; }); return v.play().then(() => 1); })()`);
    viewers.push(v);
    if (!i) { await wait(2500); const alone = await look(v); check(alone.stream && !alone.samen && !alone.note, 'wie alleen kijkt verbindt met niemand'); }
  }
  for (let s = 0; s < SECONDS; s++) {
    await wait(1000);
    for (const v of viewers) { const x = await look(v); if (x.met) v.met ??= x; if (process.env.LOG && s % 5 === 4) console.log(v.name, JSON.stringify(x)); }
  }
  console.log('kijker  op      1e beeld  stilstand  van server  van kijkers  doorgegeven  verbonden  na het ontmoeten van kijkers');
  const end = [];
  for (const v of viewers) { const x = await look(v); end.push(x); const m = v.met || x; x.part = Math.round(100 * (x.peers - m.peers) / Math.max(1, x.peers - m.peers + x.server - m.server)); console.log(`${v.name}      ${x.t.toFixed(1).padStart(5)}s  ${String(x.first).padStart(5)}ms  ${String(x.waits).padStart(7)}ms  ${MB(x.server)} MB  ${MB(x.peers)} MB   ${MB(x.gegeven)} MB  ${String(x.met).padStart(9)}  ${x.part}%`); }
  check(end.every((x) => x.met >= 1), 'iedereen is met een ander verbonden');
  check(end.slice(1).every((x) => x.part > 50), 'wie later kwam kreeg daarna het meeste van kijkers');
  check(end.every((x) => x.waits < 300 && x.t > SECONDS - 5), 'zonder haperingen');
  check(end.every((x) => x.note), 'en iedereen krijgt te zien dat hij samen kijkt');

  // De server valt even weg: de video loopt door, en wie daarna komt vindt de anderen.
  children[0].kill(); await once(children[0], 'exit');
  await startServer();
  const late = await viewer('Z');
  await late.go(`${base}/film`);
  await until(() => late.run(`${V}?.src.includes('/webtorrent/')`), 15000);
  await late.run(`(() => { const v = ${V}; v.muted = true; return v.play().then(() => 1); })()`);
  await until(async () => (await look(late)).met >= 1, 20000).catch(() => {});
  check((await look(late)).met >= 1, 'na een herstart van de server vindt een nieuwe kijker de anderen');
  const through = await look(viewers[0]);
  check(through.waits < 300, 'en wie al keek merkte er niets van');

  const last = viewers.at(-1);
  await last.run('document.querySelector("[data-share-choice=off]").click()');
  await wait(1500);
  const off = await look(last);
  check(!off.samen && off.met === 0 && off.stream, 'niet meedoen: verbinding weg, video loopt door');
  const t1 = off.t; await wait(3000);
  check((await look(last)).t > t1 + 2, 'en blijft lopen');
  check(await last.run('!document.querySelector("[data-share-off]").hidden'), 'met een weg terug');

  // De tweede keer kijken: de service worker is er al, en er blijft een video bewaard.
  const kept = await viewers[0].run('(async () => { const n = []; for await (const k of (await navigator.storage.getDirectory()).keys()) n.push(k); return n; })()');
  check(kept.length === 1, `in de browser staat een video (${kept.join(', ')})`);

  // Midden in het kijken mag hij niet meer gedeeld worden.
  await form('/admin/media/videos/sharing', { on: '0' });
  await until(async () => !(await look(viewers[0])).samen, 25000).catch(() => {});
  const stopped = await look(viewers[0]);
  check(!stopped.samen && stopped.met === 0, 'zet de eigenaar het uit, dan houdt het delen op');
  const t2 = stopped.t; await wait(3000);
  check((await look(viewers[0])).t > t2 + 2, 'en ook dan loopt de video door');
} catch (e) { failed++; console.log('FOUT', e.message, log.split('\n').filter((l) => /error|fout|⚠|❌/i.test(l)).slice(-5).join('\n')); }
finally {
  await Promise.all(children.map(async (c) => { if (c.exitCode !== null) return; c.kill(); await Promise.race([once(c, 'exit'), wait(4000)]); if (c.exitCode === null && c.signalCode === null) c.kill('SIGKILL'); }));
  relay.stop();
  if (process.env.KEEP) console.log(dir); else fs.rmSync(dir, { recursive: true, force: true, maxRetries: 5, retryDelay: 300 });
}
console.log(failed ? `${failed} FOUT` : 'ALLES GOED');
process.exit(failed ? 1 : 0);
