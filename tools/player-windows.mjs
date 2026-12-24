// Een speler over alle vensters, in een echte Firefox met meer tabbladen (shaer-fz0t).
//
//   node tools/player-windows.mjs            alles (of: windows ownWindow handOver strict queued roomed strictRoom visited)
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
import Database from 'better-sqlite3';
import ffmpeg from 'ffmpeg-static';

const FIREFOX = process.env.FIREFOX || ['/Applications/Firefox.app', '/Applications/Firefox Nightly.app'].map((a) => `${a}/Contents/MacOS/firefox`).find(fs.existsSync) || 'firefox';
const root = path.resolve(path.dirname(new URL(import.meta.url).pathname), '..');
const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'klonkt-windows-'));
const children = [];
const wait = (ms) => new Promise((r) => { setTimeout(r, ms); });
const until = async (fn, ms = 8000) => { const end = Date.now() + ms; for (;;) { const r = await fn().catch(() => null); if (r) return r; if (Date.now() > end) return null; await wait(100); } };
const free = async () => { const s = net.createServer().listen(0, '127.0.0.1'); await once(s, 'listening'); const { port } = s.address(); await new Promise((r) => { s.close(r); }); return port; };
let failed = 0;
for (const sign of ['SIGINT', 'SIGTERM']) process.on(sign, () => { for (const c of children) c.kill(); process.exit(1); });
const began = Date.now();
const check = (ok, what, more) => { console.log(`${String(Math.round((Date.now() - began) / 1000)).padStart(3)}s ${ok ? 'ok  ' : 'FOUT'} ${what}${ok || more === undefined ? '' : ' ' + JSON.stringify(more)}`); if (!ok) failed++; };

async function klonkt(name, host, port, allow) {
  const base = `http://${host}:${port}`;
  const home = path.join(dir, name);
  fs.mkdirSync(home);
  const start = () => {
  const server = spawn(process.execPath, ['src/server.js'], { cwd: root, stdio: ['ignore', 'pipe', 'pipe'], env: { ...process.env, NODE_ENV: 'development', HOST: '127.0.0.1', PORT: String(port), PUBLIC_BASE_URL: base, AP_ALLOW_HOSTS: allow, KLONKT_MODE: '', KLONKT_PREMIUM_ENABLED: 'off', KLONKT_SETUP_CODE: 'MEET-MEET-MEET', DOTENV_CONFIG_PATH: path.join(home, '.env'), SESSION_SECRET: 'm'.repeat(40), DATABASE_PATH: path.join(home, 'db.sqlite'), MEDIA_PATH: path.join(home, 'media'), AUDIO_PATH: path.join(home, 'audio'), VIDEO_PATH: '', VIDEO_STUN: 'off' } });
  children.push(server);
  for (const s of [server.stdout, server.stderr]) s.on('data', (d) => { site.log += d; });
  return server;
  };
  const site = { base, cookie: '', log: '' };
  let running = start();
  site.restart = async () => { running.kill('SIGKILL'); await once(running, 'exit'); running = start(); await until(() => fetch(base + '/nodeinfo/2.1'), 20000); };
  if (!await until(() => fetch(base + '/nodeinfo/2.1'), 40000)) throw new Error('Klonkt startte niet: ' + site.log.slice(-800));
  site.ask = (p, o = {}) => fetch(base + p, { redirect: 'manual', ...o, headers: { cookie: site.cookie, ...o.headers } });
  site.form = (p, body) => site.ask(p, { method: 'POST', body: new URLSearchParams(body) });
  const reg = await site.form('/auth/register', { username: name, email: `${name}@example.test`, password: 'example-password', siteName: name, setupCode: 'MEET-MEET-MEET' });
  site.cookie = reg.headers.getSetCookie().map((c) => c.split(';')[0]).join('; ');
  return site;
}

async function song(site, title, hertz, open = true) {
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
  if (open) await site.form(`/admin/audio/${id}/fedi-open`, { fedi_open: '1' });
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
      front: () => send('browsingContext.activate', { context }),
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
  // Niet voor de fediverse: dat kan een andere Klonkt dus niet ophalen.
  await here.form('/posts/create', { title: 'Alleen hier', status: 'published', type: 'music', language: 'nl', content: `<p>[[track:${await song(here, 'Vier', 660, false)}]]</p>` });
  for (const [owner, other] of [['maker', 'ander'], ['luisteraar', 'gast']]) {
    const db = new Database(path.join(dir, owner, 'db.sqlite'));
    const add = (table, row) => db.prepare(`INSERT INTO ${table} (${Object.keys(row)}) VALUES (${Object.keys(row).map((k) => '@' + k)})`).run(row);
    add('users', { ...db.prepare('SELECT * FROM users WHERE username = ?').get(owner), id: other, username: other, email: `${other}@example.test` });
    // De luisteraar heeft de maker in de Cirkel.
    if (owner === 'luisteraar') add('ap_following', { slug: db.prepare('SELECT slug FROM sites').get().slug, actor_uri: `${here.base}/ap/users/maker`, name: 'Maker', url: here.base, status: 'accepted', auto_boost: 1 });
    db.close();
  }
  const queue = `[...document.querySelectorAll('[data-pcms-track]')].map((e) => JSON.parse(e.dataset.pcmsTrack)).filter((t, i, all) => all.findIndex((x) => x.id === t.id) === i)`;

  // Elk deel heeft een eigen Firefox, of meer: dat getal staat erachter. Naast elkaar,
  // maar nooit meer dan vier browsers tegelijk, anders meet je vooral een drukke computer.
  const parts = [[roomed, 3], [windows, 1], [queued, 1], [strictRoom, 2], [ownWindow, 1], [handOver, 1], [strict, 1], [visited, 1]];
  const only = process.argv.slice(2);
  const todo = parts.filter(([part]) => !only.length || only.includes(part.name));
  let slots = 4;
  await new Promise((done, fail) => {
    const next = () => {
      if (!todo.length && slots === 4) return done();
      for (const job of [...todo]) {
        const [part, size] = job;
        if (size > slots) continue;
        todo.splice(todo.indexOf(job), 1);
        slots -= size;
        part().then(() => { slots += size; next(); }, fail);
      }
    };
    next();
  });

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
  await see(quiet, (y) => y.playing && y.cur > 1);
  await ff.first.close();
  await wait(2500);
  const x = await quiet.look();
  check(!x.playing && x.title === 'Een' && x.cur > 0.5, 'streng: niet vanzelf verder, wel klaar op de plek', x);
  await quiet.run(`${P}.play()`);
  check(await see(quiet, (y) => y.sounds && y.cur > 0.5), 'streng: een klik en het speelt', await quiet.look());
  ff.quit();
  }
  // De wachtrij veranderen terwijl het doorspeelt. Korte nummers, want het gaat om de overgang.
  async function queued() {
  const ff = await firefox();
  const w = ff.first;
  await w.go(post);
  const titles = () => w.run(`${P}.getState().queue.map((t) => t.title).join(' ')`, false);
  const list = await w.run(queue).then(JSON.stringify);
  await w.run(`${P}.setQueue(${list}, 0)`);
  await see(w, (y) => y.sounds && y.cur > 1);
  await wait(700);     // Twee staat nu al klaar in de buffer
  await w.run(`${P}.enqueue([{ ...${list}[2], title: 'Extra' }])`);
  check(await titles() === 'Een Extra Twee Drie', 'toevoegen komt na het lopende nummer', await titles());
  await w.run(`${P}.enqueue([{ ...${list}[1], title: 'Nog een' }])`);
  check(await titles() === 'Een Extra Nog een Twee Drie', 'en achter wat je al toevoegde', await titles());
  const going = await w.look();
  await w.run(`document.getElementById('audio-element').currentTime = 88`);
  let x = await see(w, (y) => y.title === 'Extra' && y.sounds && y.cur > 1, 9000);
  check(going.sounds && x, 'het nummer loopt door en daarna klinkt het toegevoegde', { going, now: await w.look() });
  check(x && Math.abs(x.dur - 90) < 1, 'zonder gat: de lengte klopt', x);
  await w.run(`${P}.enqueue([{ ...${list}[1], title: 'Nog een' }], { first: true })`);
  check(await titles() === 'Een Extra Nog een Twee Drie', '"als eerste" zet niets dubbel', await titles());
  await w.run(`${P}.removeFromQueue(2)`);
  check(await titles() === 'Een Extra Twee Drie', 'eruit halen kan ook', await titles());
  await w.run(`${P}.setQueue(${list}.slice(2), 0)`);
  check(await titles() === 'Drie', 'iets anders starten vervangt de rij', await titles());
  await w.run(`${P}.enqueue(${list}.slice(0, 1))`);
  await w.run(`${P}.setQueue(${list}.slice(1), 0)`);
  check(await titles() === 'Twee Een Drie', 'maar wat je zelf toevoegde blijft', await titles());

  // Een bandje onderbreek je niet, en een bandje begint pas na de rij.
  await w.run(`${P}.setQueue(${list}.slice(0, 1), 0)`);
  await see(w, (y) => y.sounds && y.cur > 0.5);
  await w.run(`${P}.removeFromQueue(1)`);
  await w.run(`${P}.enqueue(${list}, { albumName: 'Bandje', asTape: true })`);
  await wait(300);
  await w.run(`document.getElementById('audio-element').currentTime = 88.5`);
  x = await see(w, (y) => y.of === 3 && y.sounds && y.dur > 260, 9000);
  check(x, 'na de rij begint het bandje', await w.look());
  await w.run(`${P}.enqueue(${list}.slice(1, 2))`);
  check(await w.run(`${P}.getState().queue.length`, false) === 3, 'toevoegen tijdens een bandje laat het bandje heel');
  await w.run(`${P}.seekToRatio(0.997)`);
  check(await see(w, (y) => y.of === 1 && y.title === 'Twee' && y.sounds, 9000), 'en speelt erna', await w.look());

  await w.run(CLICK(0));
  const button = `document.querySelectorAll('.post-audio-track .queue-add')`;
  check(await w.run(`getComputedStyle(${button}[1]).display`, false) !== 'none', 'speelt er iets, dan staat er een knop bij elk nummer');
  await w.run(`${button}[1].click()`);
  await w.run(`${button}[2].click()`);
  await w.run(`document.querySelector('.queue-note button').click()`);
  check(await titles() === 'Een Drie Twee', 'met de knoppen: Twee erbij, en Drie als eerste', await titles());
  if (process.env.SHOTS) { await w.size(1280, 800); await w.run(`${button}[1].click()`); await wait(300); await w.shot(path.join(process.env.SHOTS, 'queue.png')); }
  ff.quit();
  }

  /** Een Firefox die is ingelogd: elke is een eigen browser, met eigen opslag. Een kamer
   *  hoort bij een gebruiker, dus delen die naast elkaar lopen hebben elk een eigen. */
  async function signedIn(who, prefs, at = here.base) {
    const ff = await firefox(prefs);
    await ff.first.go(at + '/');
    await ff.first.run(`fetch('/auth/login', { method: 'POST', body: new URLSearchParams({ username: '${who}', email: '${who}@example.test', password: 'example-password' }) }).then((r) => r.status)`);
    await ff.first.go(at === here.base ? post : at + '/');
    return ff;
  }
  function place(t) { return t.run(`document.getElementById('audio-sheet-place').textContent`, false); }
  function mayMove(t) { return t.run(`!document.querySelector('.audio-sheet [data-player-here]').hidden`, false); }

  // Twee browsers, een kamer.
  async function roomed() {
  const [living, desk] = await Promise.all([signedIn('maker'), signedIn('maker')]);
  await desk.first.run(CLICK(0));
  await see(desk.first, (y) => y.sounds && y.cur > 1.5);
  const room = await living.open(here.base + '/player');
  await room.size(400, 720);
  let x = await see(room, (y) => y.sounds && y.title === 'Een');
  check(x && x.cur > 1.5 && x.cur < 12, 'wie het eerst /player opent is de kamer, en neemt over wat er speelt', await room.look());
  check(await see(desk.first, (y) => !y.sounds && y.playing && y.title === 'Een'), 'de andere browser wordt afstandsbediening', await desk.first.look());
  check(/Firefox \((Mac|Linux|Windows)\)/.test(await place(desk.first)), 'en zegt waar het klinkt', await place(desk.first));
  await desk.first.run(CLICK(1));
  check(await see(room, (y) => y.sounds && y.title === 'Twee') && !(await desk.first.look()).sounds, 'wat je daar start klinkt in de kamer', await room.look());
  await desk.first.run(`document.querySelectorAll('.post-audio-track .queue-add')[2].click()`);
  check(await see(room, (y) => y.of === 2) && await see(desk.first, (y) => y.of === 2), 'in de wachtrij zetten ook', await room.look());
  await desk.first.run(`${P}.pause()`);
  check(await see(room, (y) => !y.playing) && await see(desk.first, (y) => !y.playing), 'pauze');
  await desk.first.run(`${P}.play()`);
  check(await see(room, (y) => y.sounds) && !(await desk.first.look()).sounds, 'verder: nog steeds in de kamer');
  await desk.first.run(`${P}.seekToRatio(0.5)`);
  check(await see(room, (y) => y.cur > 44) && await see(desk.first, (y) => y.cur > 44), 'spoelen');

  // Zolang er niets verandert hoort het stil te zijn op de lijn: een bericht per seconde.
  const count = `(async () => { let n = 0; const a = WebSocket.prototype.send, b = BroadcastChannel.prototype.postMessage; WebSocket.prototype.send = function (m) { n++; return a.call(this, m); }; BroadcastChannel.prototype.postMessage = function (m) { n++; return b.call(this, m); }; await new Promise((r) => setTimeout(r, 4000)); WebSocket.prototype.send = a; BroadcastChannel.prototype.postMessage = b; return n; })()`;
  const talk = await Promise.all([room.run(count), desk.first.run(count)]);
  check(talk[0] <= 12 && talk[1] <= 8, `de vensters praten niet meer dan nodig (${talk} berichten in vier seconden)`);

  // Een tweede venster in die browser hoort het via het eerste, ook als dat dichtgaat.
  const second = await desk.open(post);
  check(await see(second, (y) => y.playing && y.title === 'Twee'), 'een tweede venster in de andere browser weet het ook', await second.look());
  await second.run(`${P}.next()`);
  check(await see(room, (y) => y.title === 'Drie' && y.sounds), 'en kan bedienen', await room.look());
  await desk.first.close();
  await wait(600);
  await second.run(`${P}.pause()`);
  check(await see(room, (y) => !y.playing) && (await second.look()).bar, 'gaat het eerste venster dicht, dan praat het tweede met de kamer');
  await second.run(`${P}.play()`);
  await see(room, (y) => y.sounds);

  // Wie later /player opent is afstandsbediening, tot hij 'hier luisteren' kiest.
  const later = await desk.open(here.base + '/player');
  await later.size(400, 720);
  check(await see(later, (y) => y.playing && !y.sounds && y.title === 'Drie') && await until(() => mayMove(later)), 'een tweede /player is een afstandsbediening', await later.look());
  if (process.env.SHOTS) { await wait(300); await later.shot(path.join(process.env.SHOTS, 'remote.png')); }
  const at = (await room.look()).cur;
  await later.run(`document.querySelector('.audio-sheet [data-player-here]').click()`);
  x = await see(later, (y) => y.sounds && y.title === 'Drie');
  check(x && x.cur > at - 0.5 && x.cur < at + 5, "'hier luisteren' verhuist de kamer, op dezelfde seconde", { at, x });
  check(await see(room, (y) => !y.sounds && y.playing) && await mayMove(room), 'de vorige kamer is nu afstandsbediening', await room.look());
  await see(later, (y) => y.cur > at + 1);

  // Ook een gewone pagina kan de kamer zijn, en blijft dat na een herlaad.
  await second.run(`document.querySelector('.audio-player [data-player-here]').click()`);
  check(await see(second, (y) => y.sounds && y.title === 'Drie') && await see(later, (y) => !y.sounds && y.playing), "'hier luisteren' vanaf een gewone pagina", await second.look());
  await second.reload();
  check(await see(second, (y) => y.sounds) && await see(room, (y) => y.playing && !y.sounds), 'na een herlaad is die pagina nog steeds de kamer', await second.look());
  await later.run(`document.querySelector('.audio-sheet [data-player-here]').click()`);
  await see(later, (y) => y.sounds);

  // De server valt even weg: de muziek niet.
  await here.restart();
  await wait(500);
  check((await later.look()).sounds, 'de server start opnieuw: de muziek speelt door');
  const paused = await until(async () => { await room.run(`${P}.pause()`); await wait(300); return !(await later.look()).playing; }, 9000);
  check(paused, 'en de bediening doet het weer', await later.look());
  await room.run(`${P}.play()`);
  await see(later, (y) => y.sounds);

  await later.close();
  x = await see(room, (y) => !y.playing, 6000);
  check(x && x.bar && x.title === 'Drie' && !x.sounds, 'de kamer sluiten stopt de muziek, het nummer blijft staan', x);
  check(await until(async () => !await place(second), 6000), 'en nergens staat nog dat het elders klinkt');
  await second.run(`${P}.play()`);
  check(await see(second, (y) => y.sounds && y.title === 'Drie'), 'zonder kamer speelt een venster weer zelf', await second.look());

  // Uitgelogd hoort niets.
  const guest = await firefox();
  await guest.first.go(post);
  await wait(500);
  x = await guest.first.look();
  check(!x.bar, 'wie niet is ingelogd merkt er niets van', x);
  for (const f of [living, desk, guest]) f.quit();
  }

  // Op bezoek: van je eigen Klonkt via de Cirkel naar een andere, en daar je speler bedienen.
  async function visited() {
  const ff = await signedIn('gast', {}, mine.base);
  const home = ff.first;
  const kept = (t) => t.run(`localStorage.getItem('klonkt-player-visit')`, false);
  const note = (t) => t.run(`document.querySelector('.queue-note').hidden ? '' : document.querySelector('.queue-note span').textContent`, false);
  const visit = async () => { const before = await ff.tabs(); await home.go(mine.base + '/cirkel'); await home.run(`document.querySelector('.cirkel-member').click()`); return until(async () => (await ff.tabs()).length > before.length && ff.find(here.base + '/')); };
  let there = await visit();
  check(there && !await kept(there), 'zonder kamer gaat er niets mee');
  await there.close();

  let room = await ff.open(mine.base + '/player');
  await see(room, () => true);
  await wait(800);
  there = await visit();
  check(there && await until(async () => JSON.parse(await kept(there) || '{}').key), 'met een kamer wel, en het adres blijft schoon', { tabs: await ff.tabs(), kept: there && await kept(there) });
  check(await until(() => home.run(`document.querySelector('.cirkel-member').getAttribute('href') === '${here.base}'`, false)), 'de link zelf is niet veranderd');
  await there.go(post);
  await wait(800);
  await there.run(CLICK(1));
  let x = await see(room, (y) => y.sounds && y.title === 'Twee');
  check(x && x.of === 1, 'een nummer daar klinkt in je eigen speler', await room.look());
  check(await see(there, (y) => y.bar && y.playing && !y.sounds && y.title === 'Twee' && y.dur > 80), 'en die pagina toont het, zonder geluid', await there.look());
  check(/127\.0\.0\.1/.test(await place(there)), 'met waar het klinkt', await place(there));
  if (process.env.SHOTS) { await there.size(1280, 800); await there.front(); await there.run(CLICK(1)); await wait(700); await there.shot(path.join(process.env.SHOTS, 'visit.png')); await see(room, (y) => y.sounds); }
  await there.run(`document.querySelectorAll('.post-audio-track .queue-add')[2].click()`);
  check(await see(room, (y) => y.of === 2 && y.title === 'Twee'), 'in de wachtrij zetten', await room.look());
  await there.run(`${P}.seekToRatio(0.5)`);
  check(await see(room, (y) => y.cur > 44) && await see(there, (y) => y.cur > 44), 'spoelen');
  await there.run(`${P}.next()`);
  check(await see(room, (y) => y.title === 'Drie') && await see(there, (y) => y.title === 'Drie'), 'volgende', await there.look());
  await there.run(`${P}.pause()`);
  check(await see(room, (y) => !y.playing) && await see(there, (y) => !y.playing), 'pauze');
  await there.run(`${P}.setQueue(${queue}, 1)`);
  check(await see(room, (y) => y.sounds && y.of === 3 && y.index === 1), 'een heel album, vanaf het gekozen nummer', await room.look());

  const second = await ff.open(here.base + '/');
  check(await see(second, (y) => y.playing && !y.sounds && y.title === 'Twee'), 'een tweede venster van die site weet het ook', await second.look());
  await second.run(`${P}.next()`);
  check(await see(room, (y) => y.title === 'Drie'), 'en kan bedienen', await room.look());
  await second.close();

  // Wat je thuis speelt gaat die site niet aan.
  await room.run(`(() => { const t = ${P}.getState().queue[0]; ${P}.setQueue([{ ...t, via: undefined, title: 'Geheim', artist: 'Niemand' }], 0); })()`);
  await see(room, (y) => y.sounds && y.title === 'Geheim');
  x = await see(there, (y) => y.playing && y.title !== 'Drie');
  check(x && x.title === 'Je eigen speler' && !/Geheim|Niemand/.test(await there.run(`document.documentElement.outerHTML + JSON.stringify(${P}.getState())`, false)), 'wat je thuis start heeft daar geen naam', await there.look());

  await room.reload();
  check(await see(room, (y) => y.sounds, 9000), 'het spelervenster herladen');
  check(await until(async () => { await there.run(CLICK(0)); await wait(700); return (await room.look()).title === 'Een'; }, 9000), 'en het blijft dezelfde kamer', { room: await room.look(), kept: await kept(there) });
  await mine.restart();
  check(await until(async () => { await there.run(`${P}.pause()`); await wait(400); return !(await room.look()).playing; }, 15000), 'ook na een herstart van je Klonkt', await room.look());
  await there.reload();
  check(await see(there, (y) => y.bar && y.title === 'Een'), 'en na een herlaad van die pagina', await there.look());

  // Wat die site niet deelt kan thuis niet spelen. Dan hier.
  await there.go(here.base + '/alleen-hier');
  await wait(600);
  await room.run(`${P}.play()`);
  await see(room, (y) => y.sounds);
  await there.front();    // een melding komt alleen in een venster dat je ziet
  await there.run(CLICK(0));
  check(await until(async () => /kan dit niet afspelen/.test(await note(there))), 'kan het niet, dan staat dat er', await note(there));
  if (process.env.SHOTS) await there.shot(path.join(process.env.SHOTS, 'refused.png'));
  await there.run(`document.querySelector('.queue-note button').click()`);
  check(await see(there, (y) => y.sounds && y.title === 'Vier') && !(await room.look()).playing, "'hier luisteren': het klinkt hier, en thuis is het stil", { there: await there.look(), room: await room.look() });
  check(!await kept(there) && !await place(there), 'en deze pagina staat weer op zichzelf');
  await there.close();

  // De kamer sluiten is het einde.
  there = await visit();
  await until(async () => JSON.parse(await kept(there) || '{}').key);
  await there.go(post);
  await wait(500);
  await there.run(CLICK(2));
  await see(room, (y) => y.sounds && y.title === 'Drie');
  await room.close();
  check(await see(there, (y) => !y.playing, 9000) && await until(async () => !await place(there), 9000), 'de kamer sluiten stopt de muziek', await there.look());
  await there.run(`${P}.play()`);
  check(await see(there, (y) => y.sounds && y.title === 'Drie'), 'daarna speelt die pagina weer zelf', await there.look());
  check(await until(async () => !await kept(there), 45000), 'en de sleutel is weg');
  ff.quit();
  }

  // Een browser die geluid zonder klik tegenhoudt: dan pas een kamer na de klik.
  async function strictRoom() {
  const [living, desk] = await Promise.all([signedIn('ander', { 'media.autoplay.default': 1, 'media.autoplay.blocking_policy': 0 }), signedIn('ander')]);
  await desk.first.run(CLICK(0));
  await see(desk.first, (y) => y.sounds && y.cur > 1);
  const room = living.first;
  await room.size(400, 720);
  await room.go(here.base + '/player');
  check(await until(() => mayMove(room)), 'streng: eerst de knop');
  let x = await room.look();
  check(!x.sounds && (await desk.first.look()).sounds, 'zolang speelt de andere browser door', { x, desk: await desk.first.look() });
  if (process.env.SHOTS) await room.shot(path.join(process.env.SHOTS, 'waiting.png'));
  await room.run(`document.querySelector('.audio-sheet [data-player-here]').click()`);
  check(await see(room, (y) => y.sounds && y.title === 'Een' && y.cur > 1) && await see(desk.first, (y) => !y.sounds), 'een klik en het klinkt hier', await room.look());
  await desk.first.run(CLICK(2));
  check(await see(room, (y) => y.sounds && y.title === 'Drie'), 'daarna start de andere browser hier muziek zonder klik', await room.look());
  for (const f of [living, desk]) f.quit();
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
