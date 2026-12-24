// PeerTube-video's in het Nieuws (shaer-t5o8). De vorm van de objecten is die van
// spectra.video (PeerTube 8.3.2), nagekeken op 24-12-2026, met zijn eigenaardigheden:
// een los geluidsbestand dat ook video/mp4 heet, een kanaal dat alleen aankondigt,
// een account dat tekent, en een Update bij elke paar kijkers.
import { test, before, after, beforeEach } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { execFile, execFileSync } from 'node:child_process';
import { once } from 'node:events';
import { promisify } from 'node:util';
import ffmpeg from 'ffmpeg-static';

const run = promisify(execFile);
const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'klonkt-pt-in-'));
process.env.DATABASE_PATH = ':memory:';
process.env.PUBLIC_BASE_URL = 'https://klonkt.test';
const ff = (...a) => execFileSync(ffmpeg, ['-hide_banner', '-loglevel', 'error', '-y', ...a], { cwd: dir });

// Een film zoals PeerTube hem klaarzet: een gefragmenteerd bestand per kwaliteit.
ff('-f', 'lavfi', '-i', 'testsrc2=s=640x360:r=25:d=11', '-f', 'lavfi', '-i', 'sine=d=11', '-c:v', 'libx264', '-preset', 'ultrafast', '-g', '50', '-pix_fmt', 'yuv420p', '-c:a', 'aac', 'bron.mp4');
for (const h of [360, 144]) ff('-i', 'bron.mp4', '-vf', `scale=-2:${h}`, '-c:v', 'libx264', '-preset', 'ultrafast', '-g', '50', '-c:a', 'copy', '-f', 'hls', '-hls_time', '2', '-hls_playlist_type', 'vod', '-hls_segment_type', 'fmp4', '-hls_flags', 'single_file', '-hls_segment_filename', `${h}-fragmented.mp4`, `${h}.m3u8`);
const variant = (h, extra = '') => `#EXT-X-STREAM-INF:BANDWIDTH=${h}000,RESOLUTION=${Math.round(h * 16 / 9)}x${h},CODECS="avc1.64001f,mp4a.40.2"${extra}\n${h}.m3u8\n`;
fs.writeFileSync(path.join(dir, 'master.m3u8'), `#EXTM3U\n#EXT-X-VERSION:3\n${variant(144)}${variant(360)}`);
fs.writeFileSync(path.join(dir, 'split.m3u8'), `#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="a",NAME="x",URI="360.m3u8"\n${variant(360, ',AUDIO="a"')}`);
fs.writeFileSync(path.join(dir, 'live.m3u8'), `#EXTM3U\n${variant(1)}`);
fs.writeFileSync(path.join(dir, '1.m3u8'), fs.readFileSync(path.join(dir, '360.m3u8'), 'utf8').replace('#EXT-X-ENDLIST', ''));

// De buurserver draait voor Klonkt laadt: dat leest AP_ALLOW_HOSTS maar een keer.
const objects = new Map();
let app, base, asked = [];
const peer = http.createServer((req, res) => {
  const name = req.url.slice(1);
  if (objects.has(PT + req.url)) { res.setHeader('content-type', 'application/activity+json'); return res.end(JSON.stringify(objects.get(PT + req.url))); }
  const file = path.join(dir, path.basename(name));
  if (!/\.(m3u8|mp4)$/.test(name) || !fs.existsSync(file)) return res.writeHead(404).end();
  asked.push([name, req.headers.range]);
  const all = fs.readFileSync(file);
  const m = /^bytes=(\d+)-(\d+)$/.exec(req.headers.range || '');
  if (!m) return res.end(all);
  const part = all.subarray(Number(m[1]), Number(m[2]) + 1);
  res.writeHead(206, { 'content-length': part.length }).end(part);
}).listen(0, '127.0.0.1');
await once(peer, 'listening');
process.env.AP_ALLOW_HOSTS = `127.0.0.1:${peer.address().port}`;
const PT = `http://127.0.0.1:${peer.address().port}`;
const { default: db, initializeDatabase } = await import('../src/config/database.js');
initializeDatabase();
const { default: AP, storeOwnVideo } = await import('../src/services/ActivityPubService.js');
const Remote = await import('../src/services/RemoteVideo.js');

before(async () => {
  for (const [u, slug] of [['u1', 'kijker'], ['u2', 'kind']]) {
    db.prepare('INSERT INTO users (id, username, email, password_hash, role) VALUES (?,?,?,?,?)').run(u, u, `${u}@t`, 'x', 'god');
    db.prepare('INSERT INTO sites (id, slug, title, owner_id, is_public) VALUES (?,?,?,?,1)').run(`s-${slug}`, slug, slug, u);
  }
  db.prepare("INSERT INTO ap_guardianships (slug, other_uri, role, status) VALUES ('kind', 'https://elders.test/u/oma', 'ward', 'accepted')").run();
  const express = (await import('express')).default;
  const { default: posts } = await import('../src/routes/posts.js');
  app = express();
  app.use((req, res, next) => {
    const slug = req.get('Test-Site') || 'kijker';
    req.session = { user: { id: slug === 'kind' ? 'u2' : 'u1', role: 'god', username: 'x' }, lang: 'nl' };
    res.locals.site = db.prepare('SELECT * FROM sites WHERE slug = ?').get(slug); res.locals.siteUrlBase = '';
    next();
  });
  app.use(posts);
  app = app.listen(0, '127.0.0.1'); await once(app, 'listening');
  base = `http://127.0.0.1:${app.address().port}`;
});
after(() => { for (const s of [peer, app]) { s.closeAllConnections(); s.close(); } fs.rmSync(dir, { recursive: true, force: true }); });
beforeEach(() => { db.exec('DELETE FROM ap_timeline; DELETE FROM ap_following'); objects.clear(); asked = []; });

const PUBLIC = 'https://www.w3.org/ns/activitystreams#Public';
const ACCOUNT = () => `${PT}/accounts/hotel`;
const CHANNEL = () => `${PT}/video-channels/review`;
const kinds = (...v) => v.map((value) => ({ type: 'PropertyValue', name: 'ffprobe_codec_type', value }));
const film = (n, extra = {}) => ({
  id: `${PT}/videos/watch/${n}`, type: 'Video', name: `Ontbijt ${n}`, duration: 'PT11S', sensitive: false, summary: null, published: '2026-12-04T14:32:01.388Z',
  mediaType: 'text/markdown', content: 'Met **spek** van @robo@geluid.test\r\n\r\nen <script>alert(1)</script>ei', to: [PUBLIC], cc: [`${ACCOUNT()}/followers`],
  icon: [{ type: 'Image', url: `${PT}/klein.jpg`, width: 280, height: 157 }, { type: 'Image', url: `${PT}/groot.jpg`, width: 850, height: 480 }],
  attributedTo: [{ type: 'Person', id: ACCOUNT() }, { type: 'Group', id: CHANNEL() }],
  url: [
    { type: 'Link', mediaType: 'text/html', href: `${PT}/w/kort${n}` },
    { type: 'Link', mediaType: 'video/mp4', href: `${PT}/geluid.mp4`, height: 0, width: 0, size: 5, attachment: kinds('audio') },
    { type: 'Link', mediaType: 'application/x-mpegURL', href: `${PT}/master.m3u8`, tag: [
      { type: 'Infohash', name: 'x' },
      { type: 'Link', mediaType: 'video/mp4', href: `${PT}/1080-fragmented.mp4`, height: 1080, width: 1920, attachment: kinds('audio', 'video') },
      { type: 'Link', mediaType: 'video/mp4', href: `${PT}/360-fragmented.mp4`, height: 360, width: 640, attachment: kinds('audio', 'video') }] },
  ], ...extra,
});
const person = (id, type = 'Person') => ({ id, type, preferredUsername: id.split('/').pop(), name: id.split('/').pop(), inbox: `${id}/inbox`, outbox: `${id}/outbox` });
const follow = (uri, slug = 'kijker', status = 'accepted') => db.prepare("INSERT INTO ap_following (slug, actor_uri, handle, name, inbox, follow_id, status) VALUES (?,?,?,?,?,?,?)").run(slug, uri, '@x@y', 'x', `${uri}/inbox`, `x#follow-1785509145863-${slug}`, status);
const inbox = (body, by) => AP.handleInbox({ body: { ...body, actor: by.id }, headers: {}, get: () => undefined, socket: {} }, null, by);
const rows = (slug = 'kijker') => db.prepare('SELECT * FROM ap_timeline WHERE slug = ? ORDER BY published').all(slug);
let n = 0;
const act = (type, object) => ({ id: `${PT}/act/${++n}`, type, object, to: [PUBLIC] });

test('uit een Video-object komt het bestand met beeld, niet het losse geluid', () => {
  const [m, ...rest] = Remote.videoMedia(film(1));
  assert.deepEqual(rest, []);
  assert.deepEqual(m, { url: `${PT}/360-fragmented.mp4`, type: 'video/mp4', hls: `${PT}/master.m3u8`, film: true, name: 'Ontbijt 1', poster: `${PT}/groot.jpg`, duration: 'PT11S' });
  // Een gewoon MP4 (oudere PeerTube, en Klonkt zelf) gaat voor: dat speelt overal zo.
  const plain = film(2); plain.url.push({ type: 'Link', mediaType: 'video/mp4', href: `${PT}/heel.mp4`, width: 1280, height: 720 });
  assert.deepEqual([Remote.videoMedia(plain)[0].url, Remote.videoMedia(plain)[0].hls], [`${PT}/heel.mp4`, undefined]);
  // Beeld en geluid apart, of live: alleen de lijst, en dus de speler van PeerTube.
  const split = film(3); split.url[2].tag = split.url[2].tag.map((l) => ({ ...l, attachment: kinds('video') }));
  assert.equal(Remote.videoMedia(split)[0].type, Remote.HLS_TYPE);
  assert.deepEqual(Remote.videoMedia({ type: 'Video', url: 'https://x.test/w/1' }), []);
  assert.deepEqual(Remote.videoMedia({ type: 'Video', url: [{ type: 'Link', mediaType: 'video/mp4', href: 'javascript:alert(1)', height: 5, width: 5 }] }), []);
});

test('een kanaal kondigt zijn nieuwe video aan: die staat er als zijn eigen post', async () => {
  follow(CHANNEL()); objects.set(film(1).id, film(1)); objects.set(CHANNEL(), person(CHANNEL(), 'Group'));
  await inbox(act('Announce', film(1).id), person(CHANNEL(), 'Group'));
  const [r, ...rest] = rows();
  assert.deepEqual(rest, []);
  assert.deepEqual([r.author_uri, r.also_by, r.reblog_name, r.url, r.published], [CHANNEL(), ACCOUNT(), null, `${PT}/w/kort1`, '2026-12-04T14:32:01.388Z']);
  assert.match(r.content, /<strong>Ontbijt 1<\/strong>[\s\S]*<strong>spek<\/strong>/);
  assert.doesNotMatch(r.content, /script|mailto/);
  assert.match(r.content, /<a href="https:\/\/geluid\.test\/@robo"[^>]*>@robo@geluid\.test<\/a>/);
  assert.equal(JSON.parse(r.media_json)[0].hls, `${PT}/master.m3u8`);
});

test('een account plaatst hem zelf, en andermans video blijft een boost', async () => {
  follow(ACCOUNT());
  await inbox(act('Create', film(1)), person(ACCOUNT()));
  assert.deepEqual(rows().map((r) => [r.author_uri, r.reblog_name]), [[ACCOUNT(), null]]);
  const fan = `${PT}/users/fan`; follow(fan);
  objects.set(film(2).id, film(2)); objects.set(ACCOUNT(), person(ACCOUNT()));
  await inbox(act('Announce', film(2).id), person(fan));
  const boost = rows().find((r) => r.id === film(2).id);
  assert.deepEqual([boost.author_uri, boost.reblog_name, boost.url], [ACCOUNT(), 'fan', `${PT}/w/kort2`]);
  assert.equal(JSON.parse(boost.media_json)[0].film, true);
});

test('bewerken en wissen doet het account, ook onder het kanaal; een ander niet', async () => {
  follow(CHANNEL()); objects.set(film(1).id, film(1));
  await inbox(act('Announce', film(1).id), person(CHANNEL(), 'Group'));
  const live = () => db.prepare("SELECT COALESCE(SUM(rev), 0) FROM live_revisions WHERE topic LIKE 'dashboard-feed:%'").pluck().get();
  const quiet = live();
  await inbox(act('Update', film(1, { views: 99 })), person(ACCOUNT()));
  assert.equal(live(), quiet, 'alleen meer kijkers: niets te verversen');
  await inbox(act('Update', film(1, { name: 'Gekaapt' })), person(`${PT}/accounts/ander`));
  assert.match(rows()[0].content, /Ontbijt 1/);
  await inbox(act('Update', film(1, { name: 'Lunch' })), person(ACCOUNT()));
  assert.match(rows()[0].content, /Lunch/);
  await inbox(act('Delete', film(1).id), person(`${PT}/accounts/ander`));
  assert.equal(rows().length, 1);
  await inbox(act('Delete', film(1).id), person(ACCOUNT()));
  assert.equal(rows().length, 0);
});

test('een kanaal kan andermans video niet als de zijne tonen', () => {
  const elders = film(1, { id: 'https://elders.test/videos/watch/1' });
  const info = { name: 'x', handle: '@x@y', icon: null, url: null };
  assert.equal(storeOwnVideo(elders, CHANNEL(), info, ['kijker']), 0);
  assert.equal(storeOwnVideo(film(1, { attributedTo: ACCOUNT() }), CHANNEL(), info, ['kijker']), 0);
  assert.equal(storeOwnVideo(film(1, { to: [`${PT}/users/iemand`], cc: [] }), CHANNEL(), info, ['kijker']), 0, 'prive hoort niet in het Nieuws');
});

test('na het volgen komen de laatste video\'s mee', async () => {
  for (const i of [1, 2]) objects.set(film(i).id, film(i));
  objects.set(CHANNEL(), person(CHANNEL(), 'Group'));
  objects.set(`${CHANNEL()}/outbox`, { type: 'OrderedCollection', orderedItems: [1, 2].map((i) => ({ type: 'Announce', actor: CHANNEL(), object: film(i).id })) });
  follow(CHANNEL());
  assert.equal(await AP.backfillFromOutbox('kijker', CHANNEL()), 2);
  assert.deepEqual(rows().map((r) => r.author_uri), [CHANNEL(), CHANNEL()]);
  assert.equal(await AP.backfillFromOutbox('kijker', CHANNEL()), 0);
});

// ── Afspelen ──
const media = (extra = '') => `${base}/news/media?note=${encodeURIComponent(film(1).id)}&track=0${extra}`;
const store = (slug = 'kijker', f = film(1)) => storeOwnVideo(f, CHANNEL(), { name: 'review', handle: '@x@y', icon: null, url: null }, [slug]);
const probe = async (...a) => { const { stderr } = await run(ffmpeg, ['-hide_banner', ...a, '-f', 'null', '-']).catch((e) => e); return stderr; };
const frames = async (input) => (await run(ffmpeg, ['-hide_banner', '-loglevel', 'error', '-i', input, '-map', '0:v', '-c', 'copy', '-f', 'framemd5', '-'], { maxBuffer: 1e7 })).stdout.split('\n').filter((l) => !l.startsWith('#')).map((l) => l.split(',').at(-1)?.trim());

test('het bestand zegt nu zelf hoe lang het duurt, en elk beeld klopt', async () => {
  store();
  assert.match(await probe('-t', '0.1', '-i', media()), /Duration: 00:00:1[01]\./);
  const original = await frames(path.join(dir, '360.m3u8'));
  assert.ok(original.length > 270);
  assert.deepEqual(await frames(media()), original);
  // Ver vooruit: zonder inhoudsopgave las ffmpeg alles wat ervoor zit.
  asked = [];
  assert.match(await probe('-ss', '9', '-i', media(), '-t', '0.2'), /frame=\s*[1-9]/);
  const size = fs.statSync(path.join(dir, '360-fragmented.mp4')).size;
  assert.ok(asked.some(([, r]) => Number(/bytes=(\d+)/.exec(r)?.[1]) > size / 2), JSON.stringify(asked));
});

test('Safari krijgt dezelfde bytes als speellijst', async () => {
  store();
  const r = await fetch(media('&hls=1'));
  assert.equal(r.headers.get('content-type').split(';')[0], Remote.HLS_TYPE);
  const list = (await r.text()).replaceAll('/news/media', `${base}/news/media`);
  const file = path.join(dir, 'safari.m3u8'); fs.writeFileSync(file, list);
  const out = (await run(ffmpeg, ['-hide_banner', '-loglevel', 'error', '-protocol_whitelist', 'file,http,tcp', '-allowed_extensions', 'ALL', '-i', file, '-map', '0:v', '-c', 'copy', '-f', 'framemd5', '-'], { maxBuffer: 1e7 })).stdout;
  assert.deepEqual(out.split('\n').filter((l) => !l.startsWith('#')).map((l) => l.split(',').at(-1)?.trim()), await frames(path.join(dir, '360.m3u8')));
});

test('elk gevraagd stuk is precies dat stuk', async () => {
  store();
  const whole = Buffer.from(await (await fetch(media())).arrayBuffer());
  const video = await Remote.openRemoteVideo(`${PT}/master.m3u8`);
  assert.equal(whole.length, video.total);
  for (const [a, b] of [[0, 0], [0, 99], [video.head.length - 5, video.head.length + 5], [video.head.length, video.head.length + 50], [whole.length - 10, whole.length - 1]]) {
    const r = await fetch(media(), { headers: { range: `bytes=${a}-${b}` } });
    assert.deepEqual([r.status, r.headers.get('content-range')], [206, `bytes ${a}-${b}/${whole.length}`]);
    assert.ok(Buffer.from(await r.arrayBuffer()).equals(whole.subarray(a, b + 1)), `${a}-${b}`);
  }
  const tail = await fetch(media(), { headers: { range: 'bytes=-7' } });
  assert.ok(Buffer.from(await tail.arrayBuffer()).equals(whole.subarray(-7)));
  assert.equal((await fetch(media(), { headers: { range: `bytes=${whole.length}-` } })).status, 416);
});

test('live en gesplitst gaan niet langs deze weg', async () => {
  assert.equal(await Remote.openRemoteVideo(`${PT}/split.m3u8`), null);
  assert.equal(await Remote.openRemoteVideo(`${PT}/live.m3u8`), null);
  assert.equal(await Remote.openRemoteVideo(`${PT}/weg.m3u8`), null);
});

test('een ward ziet hem alleen als de videopoort open is', async () => {
  store('kind'); store();
  const kind = { headers: { 'Test-Site': 'kind' } };
  const page = async (o) => (await (await fetch(`${base}/news`, o)).text());
  assert.match(await page(), /class="tl-film"[\s\S]*0:11/);
  db.prepare("UPDATE ap_timeline SET nsfw = 1, cw = 'ontbijt'").run();
  assert.equal((await page()).split('ontbijt').length, 2, 'een waarschuwing, niet twee');
  assert.equal((await fetch(media(), kind)).status, 403);
  assert.doesNotMatch(await page(kind), /class="tl-film"|news\/media/);
  db.prepare("UPDATE sites SET gate_video = 1 WHERE slug = 'kind'").run();
  assert.equal((await fetch(media(), { headers: { 'Test-Site': 'kind', range: 'bytes=0-9' } })).status, 206);
  assert.match(await page(kind), /class="tl-film"/);
  // En in de app: een `Video`, zodat zijn poort hem herkent.
  const { gateAttachments, timelineAttachments } = await import('../src/services/ap-timeline.js');
  const [a] = timelineAttachments(rows()[0].media_json);
  assert.deepEqual([a.type, a.mediaType, a.url, a.icon.url], ['Video', Remote.HLS_TYPE, `${PT}/master.m3u8`, `${PT}/groot.jpg`]);
  assert.equal(gateAttachments([a], { video: false }), undefined);
});

test('in de openbare Cirkel staat het plaatje, niet de film', async () => {
  store();
  const { cirkelCard } = await import('../src/services/cirkel-card.js');
  const card = cirkelCard(rows()[0]);
  assert.deepEqual([card.title, card.cover_image_url, card.cover_video_url], ['Ontbijt 1', `${PT}/groot.jpg`, null]);
});
