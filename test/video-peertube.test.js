// PeerTube verstaat onze video's (shaer-3y5a.4).
//
// De eisen hieronder zijn die van PeerTube 9.0.1 zelf, uit zijn bron overgenomen
// (sanitizeAndCheckVideoTorrentObject, sanitizeAndCheckActorObject, findOwner,
// processAnnounce, processDelete). Voldoen we ergens niet aan, dan laat het de
// video zonder melding vallen. Daarnaast: alleen wat openbaar is, en wat er daar
// gezegd wordt komt hier onder de post.
import { test, before, after, beforeEach } from 'node:test';
import assert from 'node:assert/strict';
import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { once } from 'node:events';

const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'klonkt-peertube-'));
process.env.DATABASE_PATH = ':memory:';
process.env.VIDEO_PATH = dir;
const BASE = 'https://klonkt.test';
process.env.PUBLIC_BASE_URL = BASE;

const { default: db, initializeDatabase } = await import('../src/config/database.js');
initializeDatabase();
const { default: AP } = await import('../src/services/ActivityPubService.js');
const VideoChannel = await import('../src/services/VideoChannel.js');
const express = (await import('express')).default;

const uuid = (n) => `${String(n).padStart(8, '0')}-0000-4000-8000-000000000000`;
const PUBLIC = 'https://www.w3.org/ns/activitystreams#Public';
const CHANNEL = `${BASE}/ap/users/maker/videos`;
const PT = 'https://203.0.113.40';
const VIEWER = `${PT}/accounts/kijker`;
const vid = (id) => `${BASE}/ap/videos/${id}`;

// ── Wat er de deur uit gaat ──
let sent = [], status = 204;
const realFetch = globalThis.fetch;
globalThis.fetch = async (url, opts) => {
  if (String(url).startsWith('http://127.0.0.1:')) return realFetch(url, opts);
  if (opts?.method === 'POST') {
    const key = /keyId="([^"]+)"/.exec(new Headers(opts.headers).get('signature') || '')?.[1];
    if (status < 300) sent.push({ inbox: String(url), key, ...JSON.parse(opts.body) });
    return new Response(null, { status });
  }
  const id = String(url).split('#')[0];
  return new Response(JSON.stringify({ id, type: 'Person', preferredUsername: 'kijker', inbox: `${id}/inbox`, endpoints: { sharedInbox: `${PT}/inbox` } }),
    { status: 200, headers: { 'content-type': 'application/activity+json' } });
};
const settle = async () => { for (let i = 0; i < 20; i++) await new Promise((r) => setImmediate(r)); };

let server, base, n = 0;
const video = (extra = {}) => {
  const id = uuid(++n);
  const v = { site: 's-maker', width: 1920, height: 1080, duration: 12.4, poster: true, status: 'ready', ...extra };
  fs.writeFileSync(path.join(dir, `${id}.mp4`), 'film');
  if (v.poster) fs.writeFileSync(path.join(dir, `${id}.mp4.poster.jpg`), 'beeld');
  db.prepare("INSERT INTO videos (id, site_id, user_id, name, status, upload_size, size, duration, width, height, created_at, updated_at) VALUES (?,?,'u1','x',?,4,4,?,?,?,'2026-12-24','2026-12-24')")
    .run(id, v.site, v.status, v.duration, v.width, v.height);
  return id;
};
const tag = (id) => `<video controls src="/media/video/${id}.mp4"></video>`;
const post = (id, extra = {}) => {
  const p = { site: 's-maker', status: 'published', paid: 0, fan: 0, seen: null, title: 'Warrig haar', text: '<p>Maar wel <b>lachen</b> &amp; zingen.</p><p>Tweede alinea.</p>', tags: null, nsfw: 0, at: `2026-12-2${n % 10} 10:00:00`, ...extra };
  const key = `p-${id}-${p.key || 1}`;
  db.prepare("INSERT INTO posts (id, site_id, slug, title, content, tags, status, author_id, paid, fan_only, ap_visibility, nsfw, language, published_at) VALUES (?,?,?,?,?,?,?,'u1',?,?,?,?,'nl',?)")
    .run(key, p.site, key, p.title, p.text + tag(id), p.tags, p.status, p.paid, p.fan, p.seen, p.nsfw, p.at);
  return db.prepare('SELECT * FROM posts WHERE id = ?').get(key);
};
const maker = () => db.prepare("SELECT * FROM sites WHERE slug = 'maker'").get();
const get = (url, headers = {}) => fetch(base + url, { redirect: 'manual', headers: { accept: 'application/activity+json, application/ld+json', ...headers } });
const json = async (url) => { const r = await get(url); assert.equal(r.status, 200, url); return r.json(); };
const inbox = (body, slug = 'maker') => AP.handleInbox({ body, headers: {}, get: () => undefined, socket: {} }, slug, { id: body.actor, preferredUsername: 'kijker', name: 'Kijker' });
const followChannel = () => inbox({ id: `${VIEWER}/follows/1`, type: 'Follow', actor: VIEWER, object: CHANNEL });

before(async () => {
  for (const [u, slug] of [['u1', 'maker'], ['u2', 'kind']]) {
    db.prepare('INSERT INTO users (id, username, email, password_hash, role) VALUES (?,?,?,?,?)').run(u, u, `${u}@t`, 'x', 'god');
    db.prepare('INSERT INTO sites (id, slug, title, owner_id, is_public, profile_photo) VALUES (?,?,?,?,1,?)').run(`s-${slug}`, slug, slug, u, '/media/foto.webp');
  }
  db.prepare("INSERT INTO ap_guardianships (slug, other_uri, role, status) VALUES ('kind', 'https://elders/u/oma', 'ward', 'accepted')").run();
  const app = express();
  // Wat server.js ook doet: de site hoort bij de host, en de host is die van buiten.
  app.use((req, res, next) => { req.headers.host = 'klonkt.test'; next(); });
  app.use((await import('../src/routes/activitypub.js')).default);
  server = app.listen(0, '127.0.0.1');
  await once(server, 'listening');
  base = `http://127.0.0.1:${server.address().port}`;
});
after(() => { globalThis.fetch = realFetch; server.closeAllConnections(); server.close(); fs.rmSync(dir, { recursive: true, force: true }); });
beforeEach(() => { sent = []; status = 204; db.exec('DELETE FROM posts; DELETE FROM videos; DELETE FROM ap_video_followers; DELETE FROM ap_video_announced; DELETE FROM ap_interactions; DELETE FROM ap_delivery'); });

// ── De eisen van PeerTube ──
const urlOk = (u) => { try { return ['http:', 'https:'].includes(new URL(u).protocol) && u.length >= 3 && u.length <= 2000; } catch { return false; } };
const int = (v) => /^\d+$/.test(String(v));
function assertVideoForPeerTube(v) {
  assert.equal(v.type, 'Video');
  for (const u of [v.id, ...v.attributedTo.map((a) => a.id)]) assert.ok(urlOk(u), u);
  assert.ok(v.name.length >= 3 && v.name.length <= 120, `titel: ${v.name}`);
  assert.match(v.duration, /^PT\d+S$/);
  assert.match(v.uuid, /^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/);
  assert.ok(int(v.views));
  for (const d of [v.published, v.updated]) assert.ok(!Number.isNaN(Date.parse(d)), d);
  if (v.content !== undefined) { assert.ok(['text/markdown', 'text/html'].includes(v.mediaType)); assert.ok(v.content.length >= 3 && v.content.length <= 10000); }
  if (v.language) assert.equal(typeof v.language.identifier, 'string');
  const icons = v.icon.filter((i) => i.type === 'Image' && urlOk(i.url) && ['image/png', 'image/jpeg', 'image/webp'].includes(i.mediaType) && int(i.width) && int(i.height));
  assert.ok(icons.length, 'zonder geldig beeld valt hij weg');
  const files = v.url.filter((u) => u.type === 'Link' && u.mediaType === 'video/mp4' && urlOk(u.href) && int(u.height) && int(u.size));
  assert.equal(files.length, 1);
  assert.ok(v.to.includes(PUBLIC), 'anders staat hij daar verborgen');
}
function assertActorForPeerTube(a, type) {
  assert.equal(a.type, type);
  assert.match(a.preferredUsername, /^[A-Za-z0-9\-_.:]+$/);
  assert.equal(a.publicKey.owner, a.id);
  assert.match(a.publicKey.publicKeyPem, /^-----BEGIN PUBLIC KEY-----/);
  for (const u of [a.id, a.inbox, a.outbox, a.followers, a.endpoints.sharedInbox, a.publicKey.id]) assert.ok(urlOk(u), u);
  for (const u of [a.outbox, a.followers]) assert.equal(new URL(u).host, new URL(a.id).host);
  if (type === 'Group') assert.ok(a.attributedTo.some((o) => o.type === 'Person' && urlOk(o.id)));
}

test('een kijker op PeerTube zoekt het kanaal, en vindt video, kanaal en maker', async () => {
  const id = video();
  post(id, { tags: '["muziek","x"]' });
  const found = await json('/.well-known/webfinger?resource=acct:maker.video@klonkt.test');
  assert.equal(found.subject, 'acct:maker.video@klonkt.test');
  assert.equal(found.links.find((l) => l.rel === 'self').href, CHANNEL);

  const channel = await json('/ap/users/maker/videos');
  assertActorForPeerTube(channel, 'Group');
  assert.notEqual(channel.preferredUsername, 'maker', 'PeerTube houdt namen per server uniek');
  const owner = await json(new URL(channel.attributedTo[0].id).pathname);
  assertActorForPeerTube(owner, 'Person');
  assert.equal(owner.preferredUsername, 'maker');

  const outbox = await json('/ap/users/maker/videos/outbox?page=1');
  assert.deepEqual(outbox.orderedItems.map((a) => [a.type, a.actor, a.object]), [['Announce', CHANNEL, vid(id)]]);
  assert.equal(new URL(outbox.orderedItems[0].id).host, new URL(CHANNEL).host);

  const v = await json(`/ap/videos/${id}`);
  assertVideoForPeerTube(v);
  assert.deepEqual(v.attributedTo, [{ type: 'Person', id: owner.id }, { type: 'Group', id: CHANNEL }]);
  assert.deepEqual([v.name, v.content, v.duration], ['Warrig haar', 'Maar wel lachen &amp; zingen.\n\nTweede alinea.', 'PT12S']);
  assert.deepEqual(v.icon.map((i) => [i.width, i.height]), [[1280, 720]]);
  assert.deepEqual(v.tag.map((t) => t.name), ['muziek'], 'tags van 2 tot 30 tekens, zonder hekje');
  assert.equal(JSON.stringify(v).includes('torrent'), false);
});

test('titels en maten die PeerTube zou weigeren, worden passend gemaakt', async () => {
  for (const extra of [{ title: '', text: '' }, { title: 'ab', text: '<p>ok</p>' }, { title: 'x'.repeat(300) }, { title: '', text: `<p>${'woord '.repeat(3000)}</p>` }]) {
    const id = video({ width: 607, height: 1080 });
    post(id, extra);
    const v = await json(`/ap/videos/${id}`);
    assertVideoForPeerTube(v);
    assert.deepEqual([v.icon[0].width, v.icon[0].height % 2], [607, 0]);
  }
});

test('gevoelig blijft gevoelig', async () => {
  const id = video(); post(id, { nsfw: 1 });
  const v = await json(`/ap/videos/${id}`);
  assert.equal(v.sensitive, true);
  assert.ok(v.summary);
});

test('alleen wat echt openbaar is, en nooit iets van een ward', async () => {
  const closed = [post(video(), { paid: 1 }), post(video(), { fan: 1 }), post(video(), { seen: 'friends' }), post(video(), { seen: 'quiet' }), post(video(), { seen: 'direct' }),
    post(video(), { status: 'draft' }), post(video({ site: 's-kind' }), { site: 's-kind' }), post(video({ poster: false })), post(video({ status: 'converting' }))];
  for (const p of closed) assert.equal((await get(`/ap/videos/${p.id.slice(2, 38)}`)).status, 404, p.id);
  assert.deepEqual((await json('/ap/users/maker/videos/outbox?page=1')).orderedItems, []);
  for (const url of ['/ap/users/kind/videos', '/ap/users/kind/videos/outbox', '/ap/users/kind/videos/followers', '/.well-known/webfinger?resource=acct:kind.video@klonkt.test']) assert.equal((await get(url)).status, 404, url);
  assert.equal(await inbox({ id: `${VIEWER}/follows/2`, type: 'Follow', actor: VIEWER, object: `${BASE}/ap/users/kind/videos` }, 'kind'), 404);
  assert.equal(db.prepare("SELECT COUNT(*) FROM ap_followers").pluck().get(), 0, 'en het wordt geen volgverzoek aan het kind zelf');
  assert.equal(db.prepare('SELECT COUNT(*) FROM ap_pending_follows').pluck().get(), 0);
});

test('volgen: het kanaal antwoordt zelf, en alleen video komt aan', async () => {
  assert.equal(await followChannel(), 202);
  await settle();
  assert.deepEqual(sent.map((a) => [a.type, a.actor, a.key, a.object.id]), [['Accept', CHANNEL, `${CHANNEL}#main-key`, `${VIEWER}/follows/1`]]);
  assert.equal((await json('/ap/users/maker/videos/followers')).totalItems, 1);
  assert.equal(db.prepare('SELECT COUNT(*) FROM ap_followers').pluck().get(), 0);

  sent = [];
  const id = video();
  const p = post(id);
  await AP.deliverCreate(maker(), p); await settle();
  assert.deepEqual(sent.map((a) => [a.type, a.actor, a.key, a.object, a.inbox]), [['Announce', CHANNEL, `${CHANNEL}#main-key`, vid(id), `${PT}/inbox`]]);

  sent = [];
  db.prepare("INSERT INTO posts (id, site_id, slug, title, content, status, author_id) VALUES ('kaal','s-maker','kaal','Zonder video','<p>hoi</p>','published','u1')").run();
  await AP.deliverCreate(maker(), db.prepare("SELECT * FROM posts WHERE id = 'kaal'").get()); await settle();
  assert.deepEqual(sent, []);

  await inbox({ id: `${VIEWER}/undo/1`, type: 'Undo', actor: VIEWER, object: { id: `${VIEWER}/follows/1`, type: 'Follow', actor: VIEWER, object: CHANNEL } });
  assert.equal(VideoChannel.followerCount('maker'), 0);
});

test('bewerken werkt bij, en wat niet meer openbaar is wordt ingetrokken', async () => {
  await followChannel(); await settle();
  const id = video(); const p = post(id);
  const site = `${BASE}/ap/users/maker`;
  await AP.deliverCreate(maker(), p); await settle(); sent = [];
  const change = async (sql) => { db.prepare(`UPDATE posts SET ${sql} WHERE id = ?`).run(p.id); await AP.deliverUpdate(maker(), db.prepare('SELECT * FROM posts WHERE id = ?').get(p.id)); await settle(); const out = sent; sent = []; return out; };

  const [update, ...more] = await change("title = 'Nieuwe titel'");
  assert.deepEqual(more, []);
  assert.deepEqual([update.type, update.actor, update.key, update.object.name], ['Update', site, `${site}#main-key`, 'Nieuwe titel']);
  assertVideoForPeerTube(update.object);

  // PeerTube wist alleen op gezag van het account, niet van het kanaal.
  assert.deepEqual((await change('paid = 1')).map((a) => [a.type, a.actor, a.object]), [['Delete', site, vid(id)]]);
  assert.deepEqual(await change("title = 'Nog steeds dicht'"), []);
  assert.deepEqual((await change('paid = 0')).map((a) => a.type), ['Announce', 'Update']);

  // Dezelfde video in een tweede post: dan blijft hij, ook als de eerste weg is.
  const twin = post(id, { key: 2 });
  await AP.deliverDelete(maker(), p); db.prepare('DELETE FROM posts WHERE id = ?').run(p.id); await settle();
  assert.deepEqual(sent, []);
  await AP.deliverDelete(maker(), twin); await settle();
  assert.deepEqual(sent.map((a) => a.type), ['Delete']);
});

test('uit de wachtrij tekent het kanaal ook zelf', async () => {
  await followChannel(); await settle(); sent = [];
  status = 503;
  const p = post(video());
  await AP.deliverCreate(maker(), p); await settle();
  assert.equal(db.prepare('SELECT COUNT(*) FROM ap_delivery').pluck().get(), 1);
  status = 204;
  await AP.processDeliveryQueue();
  assert.deepEqual(sent.map((a) => [a.type, a.key]), [['Announce', `${CHANNEL}#main-key`]]);
});

test('een like en een reactie daar komen hier onder de post', async () => {
  const id = video(); const p = post(id);
  await inbox({ id: `${VIEWER}/likes/1`, type: 'Like', actor: VIEWER, object: vid(id) });
  const comment = `${PT}/videos/watch/x/comments/1`;
  await inbox({ id: `${comment}/activity`, type: 'Create', actor: VIEWER, object: { id: comment, type: 'Note', attributedTo: VIEWER, content: '<p>mooi!</p>', inReplyTo: vid(id), to: [PUBLIC], published: '2026-12-24T10:00:00Z' } });
  assert.deepEqual(db.prepare('SELECT kind, post_id, parent_uri FROM ap_interactions ORDER BY kind').all(), [
    { kind: 'like', post_id: p.id, parent_uri: null },
    { kind: 'reply', post_id: p.id, parent_uri: `${BASE}/ap/notes/${p.id}` },
  ]);
  await inbox({ id: `${VIEWER}/undo/2`, type: 'Undo', actor: VIEWER, object: { id: `${VIEWER}/likes/1`, type: 'Like', actor: VIEWER, object: vid(id) } });
  assert.equal(db.prepare("SELECT COUNT(*) FROM ap_interactions WHERE kind = 'like'").pluck().get(), 0);
});

test('de link van de post plakken werkt in PeerTube, en verandert niets voor een ander', async () => {
  const id = video(); const p = post(id);
  const pt = { 'user-agent': 'PeerTube/9.0.1 (+https://tube.example)' };
  // De postpagina stuurt elke ActivityPub-lezer al door naar de Note (server.js); hier splitst het.
  assert.equal((await get(`/ap/notes/${p.id}`, pt)).headers.get('location'), `/ap/videos/${id}`);
  assert.equal((await json(`/ap/notes/${p.id}`)).type, 'Note');
  const dicht = post(video(), { paid: 1 });
  assert.notEqual((await get(`/ap/notes/${dicht.id}`, pt)).status, 302);
  // Een mens met een browser komt gewoon op de post uit.
  const mens = await get(`/ap/videos/${id}`, { accept: 'text/html' });
  assert.equal(mens.headers.get('location'), `${BASE}/${p.slug}`);
});

test('wie geblokkeerd wordt, krijgt ook geen video meer', async () => {
  await followChannel();
  const { default: Blocklist } = await import('../src/services/BlocklistService.js');
  assert.ok(Object.keys(Blocklist).length);
  await AP.blockTarget(maker(), VIEWER); await settle();
  assert.equal(VideoChannel.followerCount('maker'), 0);
});
