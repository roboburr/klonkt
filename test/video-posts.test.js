// Een eigen video in een post, van upload tot volger (shaer-3y5a.1). Tegen de
// echte server en met echte bestanden uit de meegeleverde ffmpeg: een video van
// een telefoon met HDR en een locatie, een die al goed is, en iets dat geen video is.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import http from 'node:http';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { spawn, spawnSync } from 'node:child_process';
import { once } from 'node:events';
import Database from 'better-sqlite3';
import ffmpeg from 'ffmpeg-static';
import { t as tekst } from '../src/services/i18n.js';

const root = path.resolve(path.dirname(new URL(import.meta.url).pathname), '..');
const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'klonkt-video-'));
const in_ = (f) => path.join(dir, f);
const ff = (...args) => { const r = spawnSync(ffmpeg, ['-hide_banner', '-loglevel', 'error', '-y', ...args]); assert.equal(r.status, 0, String(r.stderr)); };
const info = (file) => String(spawnSync(ffmpeg, ['-hide_banner', '-i', file]).stderr);
const PLEK = '+52.0907+005.1214/';
const wacht = async (wat, ms = 30000) => { const eind = Date.now() + ms; for (;;) { const r = await wat(); if (r) return r; if (Date.now() > eind) throw new Error('te lang gewacht op ' + wat); await new Promise((k) => setTimeout(k, 100)); } };

const vrij = async () => { const s = net.createServer().listen(0, '127.0.0.1'); await once(s, 'listening'); const { port } = s.address(); await new Promise((r) => s.close(r)); return port; };
const ontvangen = [];
const volger = http.createServer(async (req, res) => { let b = ''; for await (const d of req) b += d; if (req.method === 'POST') ontvangen.push(JSON.parse(b)); res.writeHead(202).end(); }).listen(0, '127.0.0.1');
await once(volger, 'listening');
const HOST = `127.0.0.1:${volger.address().port}`;

const port = await vrij();
const base = `http://127.0.0.1:${port}`;
let child; let log = '';
async function start() {
  child = spawn(process.execPath, ['src/server.js'], { cwd: root, stdio: ['ignore', 'pipe', 'pipe'], env: {
    ...process.env, NODE_ENV: 'development', NODE_TEST_CONTEXT: '', HOST: '127.0.0.1', PORT: String(port), PUBLIC_BASE_URL: base, KLONKT_MODE: '',
    KLONKT_PREMIUM_ENABLED: 'off', KLONKT_SETUP_CODE: 'TEST-TEST-TEST', DOTENV_CONFIG_PATH: in_('.env'), AP_ALLOW_HOSTS: HOST, SESSION_SECRET: 'x'.repeat(40),
    DATABASE_PATH: in_('db.sqlite'), MEDIA_PATH: in_('media'), AUDIO_PATH: in_('audio'), VIDEO_PATH: '', VIDEO_MAX_MB: '20', VIDEO_SITE_MB: '40' } });
  for (const s of [child.stdout, child.stderr]) s.on('data', (d) => { log += d; });
  await wacht(async () => { if (child.exitCode !== null) throw new Error(log.slice(-900)); return fetch(base + '/nodeinfo/2.1').catch(() => null); });
}
const stop = async (signal = 'SIGTERM') => { if (child && child.exitCode === null && child.signalCode === null) { child.kill(signal); await once(child, 'exit'); } };
test.after(async () => { await stop(); volger.close(); fs.rmSync(dir, { recursive: true, force: true }); });

let cookie = '';
const vraag = (pad, { anoniem, ...opts } = {}) => fetch(base + pad, { redirect: 'manual', signal: AbortSignal.timeout(20000), ...opts, headers: { ...(anoniem ? {} : { cookie }), ...opts.headers } });
const db = (fn, opts = { readonly: true }) => { const d = new Database(in_('db.sqlite'), opts); try { return fn(d); } finally { d.close(); } };
const begin = (size, name = 'film.mov') => vraag('/posts/video-upload', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ name, size }) });
const stuk = (id, offset, body, opts = {}) => vraag('/posts/video-upload/' + id, { method: 'PATCH', headers: { 'upload-offset': String(offset), 'content-type': 'application/offset+octet-stream' }, body, ...opts });
const stand = async (id) => (await vraag('/posts/video-upload/' + id)).json();
async function upload(file) {
  const bytes = fs.readFileSync(file);
  const up = await (await begin(bytes.length, path.basename(file))).json();
  const r = await stuk(up.id, 0, bytes);
  assert.equal(r.status, 200, await r.clone().text());
  return r.json();
}
const klaar = (id) => wacht(async () => { const s = await stand(id); return ['ready', 'failed'].includes(s.status) && s; });
const tag = (v) => `<p><video controls playsinline preload="metadata" poster="${v.poster}" src="${v.url}"></video></p>`;
const plaats = async (velden) => { const r = await vraag('/posts/create', { method: 'POST', body: new URLSearchParams({ status: 'published', type: 'video', language: 'nl', ...velden }) }); assert.ok(r.status < 400, `${r.status} ${await r.text()}`); };
const post = (slug) => db((d) => d.prepare('SELECT * FROM posts WHERE slug = ?').get(slug));

test('een video uit de webeditor', { timeout: 180000 }, async (t) => {
  ff('-f', 'lavfi', '-i', 'testsrc2=s=2560x1440:r=30:d=3', '-f', 'lavfi', '-i', 'sine=d=3', '-vf', 'format=yuv420p10le', '-c:v', 'libx265', '-preset', 'ultrafast',
    '-x265-params', 'log-level=error:colorprim=bt2020:transfer=arib-std-b67:colormatrix=bt2020nc', '-color_primaries', 'bt2020', '-color_trc', 'arib-std-b67', '-colorspace', 'bt2020nc',
    '-tag:v', 'hvc1', '-c:a', 'pcm_s16le', '-metadata', `location=${PLEK}`, in_('telefoon.mov'));
  ff('-f', 'lavfi', '-i', 'testsrc2=s=640x360:r=30:d=4', '-f', 'lavfi', '-i', 'sine=d=4', '-c:v', 'libx264', '-pix_fmt', 'yuv420p', '-c:a', 'aac', '-metadata', `location=${PLEK}`, in_('liggend.mp4'));
  ff('-display_rotation', '90', '-i', in_('liggend.mp4'), '-c', 'copy', '-metadata', `location=${PLEK}`, in_('staand.mov'));
  assert.ok(fs.readFileSync(in_('telefoon.mov')).includes('52.0907') && fs.readFileSync(in_('staand.mov')).includes('52.0907'), 'de proefbestanden dragen een plek');
  await start();
  const reg = await vraag('/auth/register', { method: 'POST', body: new URLSearchParams({ username: 'maker', email: 'm@example.test', password: 'example-password', siteName: 'Maker', setupCode: 'TEST-TEST-TEST' }) });
  cookie = (reg.headers.getSetCookie() || []).map((c) => c.split(';')[0]).join('; ');
  assert.match(cookie, /pcms\.sid/, `${reg.status}`);
  db((d) => d.prepare('INSERT INTO ap_followers (slug, actor_uri, inbox) SELECT slug, ?, ? FROM sites').run(`http://${HOST}/actor`, `http://${HOST}/inbox`), {});
  let telefoon; let staand;

  await t.test('alleen de maker, en niet meer dan er past', async () => {
    assert.equal((await vraag('/posts/video-upload', { method: 'POST', anoniem: true, headers: { 'content-type': 'application/json' }, body: '{"size":5}' })).status, 401);
    assert.equal((await begin(0)).status, 400);
    const groot = await begin(21 * 1024 * 1024);
    assert.deepEqual([groot.status, await groot.json()], [413, { error: 'too_large', limit: 20 * 1024 * 1024 }]);
    const a = await (await begin(20 * 1024 * 1024)).json(); const b = await (await begin(20 * 1024 * 1024)).json();
    assert.equal((await (await begin(1000)).json()).error, 'site_full', 'wat nog binnenkomt telt al mee');
    for (const { id } of [a, b]) assert.equal((await vraag('/posts/video-upload/' + id, { method: 'DELETE' })).status, 200);
    assert.deepEqual(fs.readdirSync(in_('video')), []);
  });

  await t.test('gaat na een haperende verbinding verder waar hij was', async () => {
    const bytes = fs.readFileSync(in_('telefoon.mov'));
    const { id } = await (await begin(bytes.length, 'telefoon.mov')).json();
    const deel = Math.floor(bytes.length / 3);
    assert.equal((await (await stuk(id, 0, bytes.subarray(0, deel))).json()).offset, deel);
    // Halverwege weg: de kop belooft een derde, er komt maar een deel van.
    const s = net.connect(port, '127.0.0.1'); await once(s, 'connect');
    s.write(`PATCH /posts/video-upload/${id} HTTP/1.1\r\nHost: 127.0.0.1:${port}\r\nCookie: ${cookie}\r\nUpload-Offset: ${deel}\r\nContent-Type: application/offset+octet-stream\r\nContent-Length: ${deel}\r\n\r\n`);
    s.write(bytes.subarray(deel, deel + 5000)); await new Promise((r) => setTimeout(r, 300)); s.destroy();
    const nu = await wacht(async () => { const x = await stand(id); return x.offset === deel + 5000 && x; });
    const mis = await stuk(id, deel, bytes.subarray(deel));
    assert.deepEqual([mis.status, (await mis.json()).offset], [409, deel + 5000], 'de server zegt waar hij is');
    assert.equal((await stuk(id, nu.offset, Buffer.concat([bytes.subarray(nu.offset), Buffer.from('extra')]))).status, 413, 'meer dan aangekondigd komt er niet in');
    const nog = (await stand(id)).offset;
    const r = await wacht(async () => { const x = await stuk(id, nog, bytes.subarray(nog)); return x.status === 200 && x; });
    telefoon = await r.json();
    assert.notEqual(telefoon.status, 'uploading');
    assert.equal((await vraag(`/media/video/${id}.upload`)).status, 404, 'het origineel is nooit op te vragen');
  });

  await t.test('de post wacht op zijn video en gaat dan vanzelf live', async () => {
    await plaats({ title: 'Telefoon', content: `<p>Kijk.</p>${tag(telefoon)}` });
    assert.equal(post('telefoon').status, 'scheduled');
    assert.match(await (await vraag('/telefoon')).text(), /class="video-wait"[^>]*>[^<]*(vanzelf live|by itself)/);
    assert.doesNotMatch(await (await vraag('/telefoon', { anoniem: true })).text(), /video-wait|Kijk\./, 'een bezoeker ziet nog niets');
    assert.equal(ontvangen.length, 0);
    assert.equal((await klaar(telefoon.id)).status, 'ready');
    assert.equal(post('telefoon').status, 'published');
    const { object: note } = await wacht(() => ontvangen.find((a) => a.type === 'Create'));
    assert.deepEqual(note.attachment, [{ type: 'Video', mediaType: 'video/mp4', url: base + telefoon.url, icon: { type: 'Image', url: base + telefoon.poster }, duration: 'PT3S', width: 1920, height: 1080 }]);
    assert.doesNotMatch(note.content, /<video/);
  });

  await t.test('speelt overal, begint meteen, en vertelt niet waar hij gemaakt is', async () => {
    const r = await vraag(telefoon.url, { anoniem: true, headers: { range: 'bytes=0-99' } });
    assert.deepEqual([r.status, r.headers.get('content-type'), (await r.arrayBuffer()).byteLength], [206, 'video/mp4', 100]);
    const file = in_(`video/${telefoon.id}.mp4`); const bytes = fs.readFileSync(file); const wat = info(file);
    assert.match(wat, /Video: h264 .*yuv420p\(tv, .*bt709.*1920x1080/);
    assert.match(wat, /Audio: aac/);
    assert.ok(bytes.indexOf('moov') < bytes.indexOf('mdat'), 'de inhoudsopgave staat vooraan');
    assert.ok(!bytes.includes('52.0907') && !/location/i.test(wat));
    assert.equal((await vraag(telefoon.poster, { anoniem: true })).headers.get('content-type'), 'image/jpeg');
    const html = await (await vraag('/telefoon', { anoniem: true })).text();
    assert.match(html, new RegExp(`<video width="1920" height="1080"[^>]*src="${telefoon.url}"`));
    assert.ok(!fs.existsSync(in_(`video/${telefoon.id}.upload`)));
  });

  await t.test('wat al goed is wordt niet opnieuw gecodeerd, en staand blijft staand', async () => {
    staand = await upload(in_('staand.mov'));
    assert.equal((await klaar(staand.id)).status, 'ready');
    const rij = db((d) => d.prepare('SELECT width, height FROM videos WHERE id = ?').get(staand.id));
    assert.deepEqual(rij, { width: 360, height: 640 });
    const bytes = fs.readFileSync(in_(`video/${staand.id}.mp4`));
    assert.ok(!bytes.includes('52.0907'));
    const beeld = (f) => spawnSync(ffmpeg, ['-loglevel', 'error', '-i', f, '-map', '0:v', '-c', 'copy', '-f', 'md5', '-']).stdout.toString();
    assert.equal(beeld(in_(`video/${staand.id}.mp4`)), beeld(in_('staand.mov')));
  });

  await t.test('in een betaalde post alleen met een kaartje', async () => {
    const mag = async (pad, opts) => (await vraag(pad, opts)).status;
    assert.equal(await mag(staand.url, { anoniem: true }), 403, 'nog in geen enkele post');
    assert.equal(await mag(staand.url), 200, 'de maker wel');
    ontvangen.length = 0;
    await plaats({ title: 'Betaald', content: `<p>Teaser.</p>${tag(staand)}`, paid: '1', paid_min_eur: '5' });
    const { object } = await wacht(() => ontvangen.find((a) => a.type === 'Create'));
    assert.ok(!JSON.stringify(object).includes(staand.id));
    for (const pad of [staand.url, staand.poster, `/media/thumb/480/video/${staand.id}.mp4`, `/media/avatars/..%2fvideo%2f${staand.id}.mp4`, `/media/avatars/..%2f..%2fvideo%2f${staand.id}.mp4`, `/media/Video/${staand.id}.mp4`]) {
      const r = await vraag(pad, { anoniem: true, redirect: 'follow' });
      assert.ok(r.status >= 400, `${pad}: ${r.status}`);
    }
    for (const pad of ['/betaald', '/']) assert.ok(!(await (await vraag(pad, { anoniem: true })).text()).includes(staand.id), pad);
    const kaart = /src="(\/media\/video\/[^"]+)"/.exec(await (await vraag('/betaald')).text())[1].replace('&amp;', '&');
    const goed = await vraag(kaart, { anoniem: true });
    assert.deepEqual([goed.status, goed.headers.get('cache-control')], [200, 'private, max-age=3600']);
    await goed.arrayBuffer();
    assert.equal(await mag(kaart.replace(staand.id, telefoon.id).replace(/s=.*/, 's=x'), { anoniem: true }), 200, 'een open video heeft geen kaartje nodig');
    assert.equal(await mag(kaart.replace(/e=(\d+)/, (_, e) => `e=${Number(e) + 43200}`), { anoniem: true }), 403, 'zelf verlengen kan niet');
    assert.equal(await mag(kaart.replace(/e=\d+/, 'e=1700000000'), { anoniem: true }), 403);
  });

  await t.test('een nieuwe video haalt een post die al live is niet offline', async () => {
    const bezig = await upload(in_('telefoon.mov'));
    ontvangen.length = 0;
    const r = await vraag('/posts/telefoon/save', { method: 'POST', body: new URLSearchParams({ title: 'Telefoon', status: 'published', language: 'nl', content: tag(telefoon) + tag(bezig) }) });
    assert.ok(r.status < 400);
    assert.equal(post('telefoon').status, 'published');
    assert.equal((await klaar(bezig.id)).status, 'ready');
    const update = await wacht(() => ontvangen.filter((a) => a.type === 'Update').find((a) => a.object.attachment?.length === 2));
    assert.deepEqual(update.object.attachment.map((a) => a.url), [base + telefoon.url, base + bezig.url]);
  });

  await t.test('na een herstart gaat het omzetten verder; ook midden in een video', async () => {
    const v = await upload(in_('telefoon.mov'));
    await plaats({ title: 'Herstart', content: tag(v) });
    await wacht(() => fs.readdirSync(in_('video')).some((f) => f.endsWith('.tmp.mp4')));
    await stop();
    assert.equal(child.signalCode, 'SIGTERM');
    assert.equal(spawnSync('pgrep', ['-f', `${v.id}.*tmp`]).status, 1, 'ffmpeg stopt mee');
    assert.equal(post('herstart').status, 'scheduled');
    await start();
    assert.equal((await klaar(v.id)).status, 'ready');
    assert.equal(post('herstart').status, 'published');
    assert.deepEqual(fs.readdirSync(in_('video')).filter((f) => /tmp|upload$/.test(f)), []);
  });

  await t.test('wat geen video is wordt een concept, en neemt geen ruimte in', async () => {
    fs.writeFileSync(in_('nep.mp4'), 'dit is geen video'.repeat(500));
    const v = await upload(in_('nep.mp4'));
    await plaats({ title: 'Nep', content: tag(v) });
    assert.equal((await klaar(v.id)).status, 'failed');
    assert.notEqual(post('nep').status, 'scheduled');
    assert.match(await (await vraag('/nep')).text(), /class="video-wait"/);
    // In de taal van de lezer, niet altijd in het Nederlands.
    for (const taal of ['en', 'de', 'nl']) {
      await vraag(`/lang/${taal}?r=%2F`);
      assert.equal(/class="video-wait"[^>]*>([^<]+)/.exec(await (await vraag('/nep')).text())?.[1], tekst(taal, 'video.failed'));
    }
    assert.deepEqual(fs.readdirSync(in_('video')).filter((f) => f.startsWith(v.id)), []);
  });

  await t.test('beheer: gebruikte video\'s blijven, de rest mag weg', async () => {
    const los = await upload(in_('staand.mov')); await klaar(los.id);
    const html = await (await vraag('/admin/media/videos')).text();
    assert.ok(html.includes(los.id) && html.includes(telefoon.id) && /GB/.test(html));
    const weg = (id) => vraag('/admin/media/videos/delete', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ file: `${id}.mp4` }) });
    assert.equal((await weg(telefoon.id)).status, 409);
    assert.equal((await weg(los.id)).status, 200);
    assert.deepEqual(fs.readdirSync(in_('video')).filter((f) => f.startsWith(los.id)), []);
    assert.equal((await stand(los.id)).error, 'not_found');
  });
});
