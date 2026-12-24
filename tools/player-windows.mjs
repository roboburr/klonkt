// Een speler over alle vensters, in een echte Firefox met meer tabbladen (shaer-fz0t).
//
//   node tools/player-windows.mjs            alles (of: windows ownWindow handOver strict)
//   SHOTS=/pad node tools/player-windows.mjs en schermafbeeldingen van het spelervenster
//
// Draai dit als player-windows.js of het bewaren in audio-player.js verandert. Hoort niet
// bij `npm test`: het vraagt een Firefox (FIREFOX=/pad/naar/firefox) en duurt een minuut.
// Er draaien twee wegwerp-Klonkts: http://localhost:x (hier speelt het) en
// http://127.0.0.1:y (de eigen Klonkt van de luisteraar, voor het doorgeven).
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { spawn, spawnSync } from 'node:child_process';
import { once } from 'node:events';
import WebSocket from 'ws';
import ffmpeg from 'ffmpeg-static';

const FIREFOX = process.env.FIREFOX || ['/Applications/Firefox.app', '/Applications/Firefox Nightly.app'].map((a) => `${a}/Contents/MacOS/firefox`).find(fs.existsSync) || 'firefox';
const root = path.resolve(path.dirname(new URL(import.meta.url).pathname), '..');
const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'klonkt-windows-'));
const children = [];
const wait = (ms) => new Promise((r) => { setTimeout(r, ms); });
const until = async (fn, ms = 8000) => { const end = Date.now() + ms; for (;;) { const r = await fn().catch(() => null); if (r) return r; if (Date.now() > end) return null; await wait(100); } };
const free = async () => { const s = net.createServer().listen(0, '127.0.0.1'); await once(s, 'listening'); const { port } = s.address(); await new Promise((r) => { s.close(r); }); return port; };
let failed = 0;
const check = (ok, what, more) => { console.log(`${ok ? 'ok  ' : 'FOUT'} ${what}${ok || more === undefined ? '' : ' ' + JSON.stringify(more)}`); if (!ok) failed++; };

async function klonkt(name, host, port, allow) {
  const base = `http://${host}:${port}`;
  const home = path.join(dir, name);
  fs.mkdirSync(home);
  const server = spawn(process.execPath, ['src/server.js'], { cwd: root, stdio: ['ignore', 'pipe', 'pipe'], env: { ...process.env, NODE_ENV: 'development', HOST: '127.0.0.1', PORT: String(port), PUBLIC_BASE_URL: base, AP_ALLOW_HOSTS: allow, KLONKT_MODE: '', KLONKT_PREMIUM_ENABLED: 'off', KLONKT_SETUP_CODE: 'MEET-MEET-MEET', DOTENV_CONFIG_PATH: path.join(home, '.env'), SESSION_SECRET: 'm'.repeat(40), DATABASE_PATH: path.join(home, 'db.sqlite'), MEDIA_PATH: path.join(home, 'media'), AUDIO_PATH: path.join(home, 'audio'), VIDEO_PATH: '', VIDEO_STUN: 'off' } });
  children.push(server);
  const site = { base, cookie: '', log: '' };
  for (const s of [server.stdout, server.stderr]) s.on('data', (d) => { site.log += d; });
  if (!await until(() => fetch(base + '/nodeinfo/2.1'), 40000)) throw new Error('Klonkt startte niet: ' + site.log.slice(-800));
  site.ask = (p, o = {}) => fetch(base + p, { redirect: 'manual', ...o, headers: { cookie: site.cookie, ...o.headers } });
  site.form = (p, body) => site.ask(p, { method: 'POST', body: new URLSearchParams(body) });
  const reg = await site.form('/auth/register', { username: name, email: `${name}@example.test`, password: 'example-password', siteName: name, setupCode: 'MEET-MEET-MEET' });
  site.cookie = reg.headers.getSetCookie().map((c) => c.split(';')[0]).join('; ');
  return site;
}

async function song(site, title, hertz) {
  const file = path.join(dir, `${title}.mp3`);
  const r = spawnSync(ffmpeg, ['-hide_banner', '-loglevel', 'error', '-y', '-f', 'lavfi', '-i', `sine=frequency=${hertz}:d=90`, file]);
  if (r.status) throw new Error(String(r.stderr));
  const body = new FormData();
  body.set('audio', new Blob([fs.readFileSync(file)], { type: 'audio/mpeg' }), `${title}.mp3`);
  body.set('title', title);
  body.set('artist', 'Maker');
  const j = await (await site.ask('/admin/audio/upload', { method: 'POST', headers: { accept: 'application/json' }, body })).json();
  const id = j.trackId || j.id || j.track?.id;
  if (!id) throw new Error('upload: ' + JSON.stringify(j));
  await site.form(`/admin/audio/${id}/fedi-open`, { fedi_open: '1' });
  return id;
}

/** Een Firefox met tabbladen, bestuurd over WebDriver BiDi. */
async function firefox(prefs = {}) {
  const profile = fs.mkdtempSync(path.join(dir, 'ff-'));
  const all = { 'media.autoplay.default': 0, 'app.update.enabled': false, 'browser.shell.checkDefaultBrowser': false, 'datareporting.policy.dataSubmissionEnabled': false, 'toolkit.telemetry.enabled': false, 'app.normandy.enabled': false, 'browser.aboutwelcome.enabled': false, 'dom.disable_open_during_load': false, 'remote.active-protocols': 1, ...prefs };
  fs.writeFileSync(path.join(profile, 'user.js'), Object.entries(all).map(([k, x]) => `user_pref(${JSON.stringify(k)}, ${JSON.stringify(x)});`).join('\n'));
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
  const tab = (context) => {
    const run = async (js, click = true) => { const r = await send('script.evaluate', { expression: `(async () => JSON.stringify(await (${js})))()`, target: { context }, awaitPromise: true, userActivation: click }); if (r.type === 'exception') throw new Error(r.exceptionDetails.text); return JSON.parse(r.result.value ?? 'null'); };
    return {
      context, run,
      go: (url) => send('browsingContext.navigate', { context, url, wait: 'complete' }),
      reload: () => send('browsingContext.reload', { context, wait: 'complete' }),
      close: () => send('browsingContext.close', { context }),
      size: (width, height) => send('browsingContext.setViewport', { context, viewport: { width, height } }),
      shot: async (file) => fs.writeFileSync(file, Buffer.from((await send('browsingContext.captureScreenshot', { context })).data, 'base64')),
      /** Wat dit venster toont, en of het geluid hier vandaan komt. */
      look: () => run(`(() => { const s = pcmsAudioPlayer.getState(), a = document.getElementById('audio-element'); return { title: s.queue[s.currentIndex]?.title || '', index: s.currentIndex, of: s.queue.length, playing: s.isPlaying, cur: s.cur, dur: s.dur, sounds: (!!a.getAttribute('src') && !a.paused) || [...document.querySelectorAll('#audio-embed-mount video')].some((v) => !v.paused), bar: !document.getElementById('pcms-audio-player').classList.contains('audio-player-hidden'), tap: document.getElementById('pcms-audio-player').classList.contains('audio-needs-tap') }; })()`, false),
    };
  };
  const first = tab((await send('browsingContext.getTree')).contexts[0].context);
  return {
    first, send,
    open: async (url) => { const t = tab((await send('browsingContext.create', { type: 'tab' })).context); if (url) await t.go(url); return t; },
    find: async (end) => { const c = (await send('browsingContext.getTree')).contexts.find((x) => x.url.endsWith(end)); return c && tab(c.context); },
    tabs: async () => (await send('browsingContext.getTree')).contexts.map((c) => c.url),
    quit: () => child.kill(),
  };
}
const CLICK = (n) => `document.querySelectorAll('.post-audio-track .pat-play')[${n}].click()`;
const see = (t, want, ms) => until(async () => { const x = await t.look(); return want(x) && x; }, ms);
const P = 'pcmsAudioPlayer';

try {
  const [a, b] = [await free(), await free()];
  const hosts = `localhost:${a},127.0.0.1:${b}`;
  const here = await klonkt('maker', 'localhost', a, hosts);
  const mine = await klonkt('luisteraar', '127.0.0.1', b, hosts);
  const ids = [await song(here, 'Een', 330), await song(here, 'Twee', 440), await song(here, 'Drie', 550)];
  const made = await here.form('/posts/create', { title: 'Liedjes', status: 'published', type: 'music', language: 'nl', content: ids.map((id) => `<p>[[track:${id}]]</p>`).join('') });
  const post = `${here.base}/liedjes`;
  if (process.env.LOG) {
    const n = await (await fetch(post, { headers: { accept: 'application/activity+json' } })).json().catch(String);
    console.log('de post:', JSON.stringify(n.attachment || n));
    console.log('het venster:', (await (await mine.ask(`/player?uri=${encodeURIComponent(post)}&play=1`)).text()).match(/player-handover.*|player-page-note[\s\S]{0,200}/)?.[0]);
    console.log(mine.log.split('\n').slice(-8).join('\n'));
  }
  if ((await fetch(post)).status !== 200) throw new Error('geen post: ' + made.status + ' ' + made.headers.get('location'));
  const queue = `[...document.querySelectorAll('[data-pcms-track]')].map((e) => JSON.parse(e.dataset.pcmsTrack)).filter((t, i, all) => all.findIndex((x) => x.id === t.id) === i)`;

  // Vier delen, elk met een eigen Firefox en dus eigen vensters, naast elkaar.
  const parts = { windows, ownWindow, handOver, strict };
  const only = process.argv.slice(2);
  await Promise.all(Object.entries(parts).filter(([name]) => !only.length || only.includes(name)).map(([, part]) => part()));

  async function windows() {
  const ff = await firefox();
  const one = ff.first;
  await one.go(post);
  await one.run(CLICK(0));
  check(await see(one, (x) => x.sounds && x.cur > 0.5 && x.title === 'Een'), 'een nummer speelt in het eerste venster', await one.look());

  const two = await ff.open(here.base + '/');
  let x = await see(two, (y) => y.playing && y.bar && y.title === 'Een' && y.cur > 0.5);
  check(x && !x.sounds, 'een tweede venster toont hetzelfde nummer, zonder geluid', await two.look());
  await two.run(`${P}.pause()`);
  check(await see(one, (y) => !y.sounds && !y.playing) && await see(two, (y) => !y.playing), 'pauze in het tweede stopt het eerste');
  const at = (await two.look()).cur;
  await two.run(`${P}.play()`);
  x = await see(two, (y) => y.sounds && y.cur >= at);
  check(x && x.cur < at + 3, 'afspelen speelt daar verder waar het was', { at, x });
  check(await see(one, (y) => y.playing && !y.sounds), 'en het eerste is nu stil');

  await one.run(`${P}.setQueue(${queue}, 0)`);
  check(await see(one, (y) => y.sounds && y.of === 3) && await see(two, (y) => !y.sounds && y.playing && y.of === 3), 'iets nieuws starten verplaatst het geluid');
  await two.run(`${P}.next()`);
  check(await see(one, (y) => y.sounds && y.title === 'Twee') && await see(two, (y) => y.title === 'Twee' && !y.sounds), 'volgende vanuit het stille venster', await two.look());
  await two.run(`${P}.seekToRatio(0.5)`);
  check(await see(one, (y) => y.cur > 44) && await see(two, (y) => y.cur > 44), 'spoelen ook', await two.look());

  // Een bandje: de teller loopt over het geheel, en spoelen werkt van daar.
  await one.run(`${P}.setQueue(${queue}, 0, { albumName: 'Bandje', asTape: true })`);
  const band = await see(two, (y) => y.playing && y.of === 3 && Math.abs(y.dur - 270) < 2);
  check(band, 'een bandje heeft in elk venster de lengte van het geheel', await two.look());
  await two.run(`(async () => { ${P}.startWind(1); await new Promise((r) => setTimeout(r, 900)); })()`);
  const wound = await two.run(`${P}.isWinding()`, false);
  await two.run(`${P}.stopWind()`);
  await wait(400);
  check(wound && !await two.run(`${P}.isWinding()`, false) && !await one.run(`${P}.isWinding()`, false) && (await one.look()).cur > 4, 'spoelen en weer loslaten vanuit het andere venster', await one.look());

  // Een video hoort bij het venster waar hij te zien is.
  fs.mkdirSync(path.join(dir, 'maker', 'media'), { recursive: true });
  spawnSync(ffmpeg, ['-loglevel', 'error', '-y', '-f', 'lavfi', '-i', 'testsrc2=s=320x180:r=15:d=60', '-f', 'lavfi', '-i', 'sine=d=60', '-pix_fmt', 'yuv420p', '-movflags', '+faststart', path.join(dir, 'maker', 'media', 'film.mp4')]);
  const film = `(document.querySelector('#audio-embed-mount video') || {})`;
  await one.run(`${P}.setQueue([{ title: 'Film', isVideo: true, embed: { provider: 'video', url: '/media/film.mp4' } }], 0)`);
  await until(() => one.run(`${film}.currentTime > 1.5`, false));
  check(await see(two, (y) => y.title === 'Film' && y.playing && y.cur > 1) && await two.run(`document.getElementById('pcms-embed-stage').hidden`, false), 'een video: het andere venster toont alleen titel en knoppen', await two.look());
  await two.run(`${P}.pause()`);
  await until(() => one.run(`${film}.paused`, false));
  const stopped = await one.run(`${film}.currentTime`, false);
  await two.run(`${P}.play()`);
  check(await until(() => two.run(`${film}.currentTime >= ${stopped}`, false)) && await one.run(`!document.querySelector('#audio-embed-mount video')`, false), 'afspelen haalt de video hierheen, op dezelfde plek', { stopped, now: await two.run(`${film}.currentTime`, false) });

  // Drie vensters: er klinkt er steeds een.
  const three = await ff.open(post);
  await see(three, (y) => y.playing);
  const loud = async (...tabs) => (await Promise.all(tabs.map((t) => t.look()))).filter((y) => y.sounds).length;
  check(await loud(one, two, three) === 1, 'met drie vensters klinkt er een');
  await Promise.all([two.run(`${P}.setQueue(${'[]'}.concat(${P}.getState().queue), 2)`), three.run(`${P}.setQueue(${queue}, 1)`)]);
  await wait(1500);
  check(await loud(one, two, three) === 1, 'ook als twee tegelijk beginnen', await Promise.all([one, two, three].map((t) => t.look())));

  // Het venster met het geluid gaat dicht: een ander speelt verder.
  const speaker = (await two.look()).sounds ? two : three;
  const others = [one, two, three].filter((t) => t !== speaker);
  const was = await speaker.look();
  await speaker.close();
  await until(async () => await loud(...others) === 1);
  const heirs = await Promise.all(others.map((t) => t.look()));
  const heir = heirs.find((y) => y.sounds);
  check(heir && heir.title === was.title && Math.abs(heir.cur - was.cur) < 3, 'dicht: een ander venster speelt verder op dezelfde plek', { was, heirs });

  // Herladen: het venster zelf speelt verder, of het andere nam het over.
  const [h, idle] = heirs[0].sounds ? others : [others[1], others[0]];
  await h.reload();
  await wait(1800);
  check(await loud(h, idle) === 1 && (await h.look()).playing && (await idle.look()).playing, 'na een herlaad speelt er weer precies een');

  // Alles dicht, en later weer open.
  await ff.open('about:blank');
  await until(async () => (await h.look()).cur > 3);
  const before = await h.look();
  await idle.close();
  await h.close();
  const later = await ff.open(here.base + '/');
  x = await see(later, (y) => y.bar && y.title === before.title);
  check(x && !x.playing && !x.sounds && Math.abs(x.cur - before.cur) < 6, 'alles dicht en weer open: stil, op dezelfde plek', { before, now: await later.look() });
  const saved = x?.cur;
  await later.run(`${P}.play()`);
  check(await see(later, (y) => y.sounds && y.cur >= saved && y.cur < saved + 3), 'en een klik speelt verder', await later.look());

  ff.quit();
  }

  // Een eigen venster voor de speler.
  async function ownWindow() {
  const ff = await firefox();
  const later = ff.first;
  await later.go(post);
  await later.run(CLICK(0));
  const saved = (await see(later, (y) => y.sounds && y.cur > 1))?.cur;
  await later.size(1280, 800);
  if (process.env.SHOTS) {
    await later.run(`localStorage.setItem('pcmsFediServer', 'mijn.klonkt.nl')`, false);
    await later.run(`${P}.jumpTo(0)`);
    await see(later, (y) => y.sounds && y.cur > 0.5);
    await later.shot(path.join(process.env.SHOTS, 'bar.png'));
  }
  await later.run(`document.querySelector('.audio-player [data-player-out]').click()`);
  const win = await until(() => ff.find('/player'));
  check(win, 'de knop opent het spelervenster');
  await win.size(400, 720);
  let x = await see(win, (y) => y.sounds);
  check(x && (process.env.SHOTS || x.cur >= saved), 'het spelervenster neemt over', await win.look());
  check(await see(later, (y) => y.playing && !y.sounds), 'en de pagina is stil');
  await later.go(post);
  await see(later, (y) => y.playing);
  await later.run(CLICK(2));
  check(await see(win, (y) => y.sounds && y.title === 'Drie') && !(await later.look()).sounds, 'wat je op een pagina start speelt in het spelervenster', await win.look());
  await win.run(`${P}.setQueue(${'[]'}.concat(${await later.run(queue).then(JSON.stringify)}), 1, { albumName: 'Liedjes' })`);
  await see(win, (y) => y.sounds && y.of === 3);
  if (process.env.SHOTS) {
    await win.shot(path.join(process.env.SHOTS, 'player.png'));
    await win.size(1300, 800); await wait(300);
    await win.shot(path.join(process.env.SHOTS, 'player-wide.png'));
    await later.size(1280, 800); await wait(600);
    await later.shot(path.join(process.env.SHOTS, 'page.png'));
  }
  await win.close();
  await wait(2500);
  x = await later.look();
  check(!x.sounds && !x.playing && x.bar && x.title === 'Twee', 'het spelervenster sluiten stopt de muziek, het nummer blijft staan', x);

  ff.quit();
  }

  // Doorgeven aan de eigen Klonkt van de luisteraar.
  async function handOver() {
  const ff = await firefox();
  const other = ff.first;
  // De knop op de Klonkt waar het speelt. Het adres is altijd https, dus hier alleen kijken.
  await other.go(post);
  const home = `document.querySelector('.audio-player [data-player-home]')`;
  await other.run(CLICK(1));
  await see(other, (y) => y.sounds && y.cur > 1);
  check(await other.run(`${home}.hidden`, false), 'zonder bekende server geen knop in de balk');
  const to = await other.run(`(async () => { localStorage.setItem('pcmsFediServer', 'mijn.test'); ${P}.jumpTo(0); await new Promise((r) => setTimeout(r, 1800)); const w = { location: {} }; window.open = () => w; ${home}.click(); await new Promise((r) => setTimeout(r, 700)); return { to: w.location.href, hidden: ${home}.hidden, title: ${home}.title }; })()`);
  const u = new URL(to.to || 'x:');
  check(!to.hidden && u.host === 'mijn.test' && u.pathname === '/authorize_interaction' && u.searchParams.get('uri') === post && u.searchParams.get('title') === 'Twee' && Number(u.searchParams.get('at')) >= 1, 'de knop geeft de post, het nummer en de seconde mee', to);
  check(!(await other.look()).playing, 'en hier wordt het stil');
  await other.go(mine.base + '/');
  const link = `${mine.base}/authorize_interaction?${new URLSearchParams({ uri: post, play: 1, title: 'Twee', at: 21 })}`;
  await other.go(link);
  check((await ff.tabs()).some((u) => u.includes('/auth/login')), 'doorgeven vraagt eerst wie je bent', await ff.tabs());
  await other.run(`fetch('/auth/login', { method: 'POST', body: new URLSearchParams({ username: 'luisteraar', email: 'luisteraar@example.test', password: 'example-password' }) }).then((r) => r.status)`);
  await other.go(link);
  let x = await see(other, (y) => y.sounds && y.cur > 20.5);
  check(x && x.title === 'Twee' && x.of === 3 && x.cur < 25, 'de eigen Klonkt speelt verder op dezelfde seconde', { x, now: await other.look().catch(String), tabs: await ff.tabs() });
  check(await other.run('location.pathname + location.search', false) === '/player', 'en het adres is weer gewoon /player');
  await other.reload();
  check(await see(other, (y) => y.sounds && y.title === 'Twee' && y.cur > 21), 'herladen begint niet opnieuw', await other.look());
  await other.go(`${mine.base}/player?uri=${encodeURIComponent(here.base + '/')}&play=0`);
  check(await other.run(`!!document.querySelector('.player-page-note')`, false), 'niets te spelen: dat staat er dan');
  ff.quit();
  }

  // Een browser die geluid zonder klik tegenhoudt.
  async function strict() {
  const ff = await firefox({ 'media.autoplay.default': 1, 'media.autoplay.blocking_policy': 0 });
  await ff.first.go(post);
  await ff.first.run(CLICK(0));
  check(await see(ff.first, (y) => y.sounds), 'streng: een klik speelt', await ff.first.look());
  const quiet = await ff.open(here.base + '/');
  await see(quiet, (y) => y.playing);
  await ff.first.close();
  await wait(2500);
  const x = await quiet.look();
  check(!x.playing && x.title === 'Een' && x.cur > 0.5, 'streng: niet vanzelf verder, wel klaar op de plek', x);
  await quiet.run(`${P}.play()`);
  check(await see(quiet, (y) => y.sounds && y.cur > 0.5), 'streng: een klik en het speelt', await quiet.look());
  ff.quit();
  }
} catch (e) {
  console.error(e);
  failed++;
} finally {
  for (const c of children) c.kill();
  await wait(300);
  fs.rmSync(dir, { recursive: true, force: true });
}
console.log(failed ? `${failed} mis` : 'alles goed');
process.exit(failed ? 1 : 0);
