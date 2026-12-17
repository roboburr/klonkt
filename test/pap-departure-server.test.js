// Je account opheffen van begin tot eind (shaer-5k8g), op TWEE echte servers:
// Anna en Ben wonen op de ene, Vera op de andere en zij volgt Anna. Alles gaat
// over HTTP, zoals een browser, een app en een andere server het doen.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createHash, randomBytes } from 'node:crypto';
import { once } from 'node:events';
import { existsSync } from 'node:fs';
import { mkdtemp, rm } from 'node:fs/promises';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import bcrypt from 'bcryptjs';
import Database from 'better-sqlite3';
import { readArchiveZip } from '../src/services/ArchiveImportService.js';

const PUBLIC = 'https://www.w3.org/ns/activitystreams#Public';
const AP = 'application/activity+json';
const PASSWORD = 'example-password';
const PNG = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVQIHWP4z8DwHwAFgAI/ScLttAAAAABJRU5ErkJggg==', 'base64');

async function freePort() {
  const s = net.createServer().listen(0, '127.0.0.1');
  await once(s, 'listening');
  const { port } = s.address();
  await new Promise((r) => s.close(r));
  return port;
}

async function startPap(t, port, peer) {
  const root = await mkdtemp(path.join(os.tmpdir(), 'klonkt-pap-weg-'));
  const base = `http://127.0.0.1:${port}`;
  const database = path.join(root, 'db.sqlite');
  const child = spawn(process.execPath, ['src/server-pap.js'], { env: {
    ...process.env, NODE_ENV: 'development', HOST: '127.0.0.1', PORT: String(port), PUBLIC_BASE_URL: base,
    DOTENV_CONFIG_PATH: path.join(root, '.env.pap'), DATABASE_PATH: database, KLONKT_DEFAULT_LANG: 'en',
    MEDIA_PATH: path.join(root, 'media'), AUDIO_PATH: path.join(root, 'audio'),
    AP_ALLOW_HOSTS: `127.0.0.1:${peer}`, KLONKT_SIGNER_GUARD: 'enforce',
  } });
  const server = { base, root, log: '' };
  child.stdout.on('data', (d) => { server.log += d; });
  child.stderr.on('data', (d) => { server.log += d; });
  t.after(async () => {
    server.db?.close();
    if (child.exitCode === null && child.signalCode === null) { const done = once(child, 'exit'); child.kill(); await done; }
    await rm(root, { recursive: true, force: true });
  });
  let up = null;
  for (let i = 0; i < 100 && !up && child.exitCode === null; i++) {
    up = await fetch(base, { redirect: 'manual' }).catch(() => null);
    if (!up) await new Promise((r) => setTimeout(r, 50));
  }
  assert.ok(up, server.log);
  const db = server.db = new Database(database);
  db.pragma('busy_timeout = 5000');
  server.account = (name, role = 'member') => {
    db.prepare("INSERT INTO users (id, username, email, password_hash, role, pap_status) VALUES (?,?,?,?,?,'approved')")
      .run(`u-${name}`, name, `${name}@example.test`, bcrypt.hashSync(PASSWORD, 4), role);
    db.prepare('INSERT INTO sites (id, slug, title, owner_id) VALUES (?,?,?,?)').run(`s-${name}`, name, `Naam van ${name}`, `u-${name}`);
    const token = randomBytes(24).toString('base64url');
    db.prepare("INSERT INTO oauth_tokens (token_hash, client_id, user_id, site_slug, scope) VALUES (?,'toets',?,?,'c2s')")
      .run(createHash('sha256').update(token).digest('base64url'), `u-${name}`, name);
    return { Authorization: `Bearer ${token}`, 'Content-Type': AP, Accept: AP };
  };
  server.get = (url, headers = {}) => fetch(new URL(url, base), { redirect: 'manual', headers });
  server.form = (url, fields, headers = {}) => fetch(new URL(url, base), { method: 'POST', redirect: 'manual', headers, body: new URLSearchParams(fields) });
  server.signIn = async (name, next) => {
    const r = await server.form('/auth/login', { username: name, password: PASSWORD, ...(next ? { next } : {}) });
    assert.equal(r.status, 302, 'inloggen');
    return { to: r.headers.get('location'), Cookie: r.headers.get('set-cookie').split(';')[0] };
  };
  return server;
}

const until = async (what, check) => {
  for (let i = 0; i < 100; i++) { if (await check()) return; await new Promise((r) => setTimeout(r, 50)); }
  assert.fail(what);
};
const ALL = { saved: '1', moved: '1', final: '1', password: PASSWORD };

test('een lid neemt zijn gegevens mee en heft zijn account op', { timeout: 40000 }, async (t) => {
  const [portA, portB] = [await freePort(), await freePort()];
  const a = await startPap(t, portA, portB);
  const b = await startPap(t, portB, portA);
  a.account('baas', 'god');
  const anna = a.account('anna');
  const ben = a.account('ben');
  b.account('vera');
  const annaUri = `${a.base}/ap/users/anna`;
  const veraUri = `${b.base}/ap/users/vera`;
  a.db.prepare("INSERT INTO ap_followers (slug, actor_uri, inbox, shared_inbox, handle) VALUES ('anna',?,?,?,'@vera@ver')").run(veraUri, `${veraUri}/inbox`, `${b.base}/ap/inbox`);
  for (const [server, slug] of [[a, 'ben'], [b, 'vera']]) {
    server.db.prepare("INSERT INTO ap_following (slug, actor_uri, handle, inbox, status) VALUES (?,?,'@anna@hier',?,'accepted')").run(slug, annaUri, `${annaUri}/inbox`);
  }

  // Anna plaatst iets met een foto, en antwoordt op Ben.
  const upload = new FormData();
  upload.set('file', new Blob([PNG], { type: 'image/png' }), 'foto.png');
  const uploaded = await fetch(`${annaUri}/uploadMedia`, { method: 'POST', headers: { Authorization: anna.Authorization }, body: upload });
  assert.ok(uploaded.ok, a.log);
  const { path: photoPath } = a.db.prepare("SELECT path FROM pap_media_owners WHERE user_id = 'u-anna'").get();
  const photo = path.join(a.root, 'media', photoPath);
  const photoUrl = `/media/${photoPath}`;
  const create = async (name, headers, object) => {
    const r = await fetch(`${a.base}/ap/users/${name}/outbox`, { method: 'POST', headers, body: JSON.stringify({ '@context': 'https://www.w3.org/ns/activitystreams', type: 'Create', object: { type: 'Note', to: [PUBLIC], cc: [`${a.base}/ap/users/${name}/followers`], ...object } }) });
    assert.ok(r.ok, `${r.status} ${await r.clone().text()}\n${a.log}`);
    return r.headers.get('location');
  };
  await create('anna', anna, { content: '<p>Kijk, mijn foto</p>', attachment: [{ type: 'Image', mediaType: 'image/png', url: photoUrl }] });
  await create('ben', ben, { content: '<p>Wie komt er eten?</p>' });
  const benPost = a.db.prepare("SELECT id FROM posts WHERE site_id = 's-ben'").get().id;
  await create('anna', anna, { content: '<p>Ik neem taart mee</p>', inReplyTo: `${a.base}/ap/notes/${benPost}` });
  const annaPost = a.db.prepare("SELECT id FROM posts WHERE site_id = 's-anna'").get().id;
  const atVera = () => b.db.prepare('SELECT COUNT(*) n FROM ap_timeline WHERE author_uri = ?').get(annaUri).n;
  await until(`Vera kreeg het bericht niet\n${b.log}`, () => atVera() > 0);

  // Een app vindt de pagina zonder hem te raden, en komt na inloggen goed uit.
  const metadata = await (await a.get('/.well-known/oauth-authorization-server')).json();
  assert.equal(metadata.account_deletion_endpoint, `${a.base}/account/delete`);
  const link = `/account/delete?account=${encodeURIComponent(annaUri)}`;
  assert.match((await a.get(link)).headers.get('location'), /^\/auth\/login\?next=/);
  const wrong = await a.signIn('ben');
  assert.match((await a.get(link, wrong)).headers.get('location'), /^\/auth\/login\?switch=1/, 'Ben is ingelogd, maar het gaat om Anna');
  const me = await a.signIn('anna', link);
  assert.equal(me.to, link);
  const page = await (await a.get(link, me)).text();
  assert.match(page, /Your account lives on 127\.0\.0\.1/);
  for (const name of ['saved', 'moved', 'final', 'password']) assert.match(page, new RegExp(`name="${name}"`));

  // Alles meenemen: twee bestanden, en het eerste leest een andere Klonkt in.
  const download = async (what, headers = me) => {
    const r = await a.get(`/account/download/${what}`, headers);
    assert.equal(r.status, 200, a.log);
    const zip = Buffer.from(await r.arrayBuffer());
    assert.equal(zip.length, Number(r.headers.get('content-length')));
    return readArchiveZip(zip);
  };
  const posts = await download('posts');
  assert.ok([...posts.values()].some((f) => f.equals(PNG)), 'de foto zelf, niet alleen een verwijzing');
  assert.equal(JSON.parse(posts.get('manifest.json')).counts.posts, 1);
  const data = await download('data');
  assert.equal(JSON.parse(data.get('account.json')).email, 'anna@example.test');
  assert.match(JSON.parse(data.get('replies.json')).orderedItems[0].content, /taart/);
  assert.match(data.get('followers.csv').toString(), /vera/);
  assert.equal((await a.get('/account/download/posts')).status, 302, 'zonder inloggen niet');

  // Zonder alle drie de verklaringen, of zonder het wachtwoord, gebeurt er niets.
  const state = () => a.db.prepare("SELECT pap_closing_at AS since FROM users WHERE id = 'u-anna'").get();
  for (const missing of ['saved', 'moved', 'final']) assert.equal((await a.form('/account/delete', { ...ALL, [missing]: '' }, me)).status, 400);
  assert.equal((await a.form('/account/delete', { ...ALL, password: 'fout' }, me)).status, 403);
  assert.equal(state().since, null);
  assert.equal((await a.get(`/ap/notes/${annaPost}`, { Accept: AP })).status, 200);

  // Dicht.
  assert.equal((await a.form('/account/delete', ALL, me)).status, 303, a.log);
  assert.ok(state().since);
  assert.equal((await a.get(`/ap/notes/${annaPost}`, { Accept: AP })).status, 404);
  assert.equal((await a.get(photoUrl)).status, 404);
  assert.equal((await a.get('/ap/users/anna/outbox', { Accept: AP })).status, 404);
  for (const url of ['/ap/users/anna', '/ap/users/anna/inbox']) assert.equal((await a.get(url, anna)).status, 401, 'de app hoort dat hij eruit ligt');
  const bare = await (await a.get('/ap/users/anna', { Accept: AP })).json();
  assert.equal(bare.id, annaUri);
  assert.ok(bare.publicKey.publicKeyPem);
  assert.equal(bare.name, undefined);
  const finger = `/.well-known/webfinger?resource=acct:anna@127.0.0.1:${portA}`;
  assert.equal((await a.get(finger)).status, 200, 'haar nieuwe account moet het oude nog kunnen aanwijzen');
  const benFeed = await (await a.get('/ap/users/ben/inbox', ben)).text();
  assert.ok(!benFeed.includes('taart'), 'ook Ben ziet haar antwoord niet meer');

  // De sessie komt alleen nog op de ene pagina, ook via een app die om toegang vraagt.
  for (const url of ['/account', '/', '/oauth/authorize?client_id=x']) assert.equal((await a.get(url, me)).headers.get('location'), '/account/delete', url);
  const closed = await (await a.get('/account/delete', me)).text();
  assert.match(closed, /Your account is closed/);
  assert.ok((await download('posts')).size, 'downloaden kan nog');

  // Verhuizen kan nog, en Vera gaat mee naar het nieuwe account.
  b.account('nieuw');
  const move = { target: `${b.base}/ap/users/nieuw`, confirm: '1' };
  const tooSoon = await a.form('/account/delete/move', move, me);
  assert.equal(tooSoon.status, 400);
  assert.match(await tooSoon.text(), /Add this account as an alias/);
  b.db.prepare("UPDATE sites SET ap_aliases = ? WHERE slug = 'nieuw'").run(JSON.stringify([annaUri]));
  const moved = await a.form('/account/delete/move', move, me);
  assert.equal(moved.status, 200, a.log);
  await until(`Vera volgt het nieuwe account niet\n${b.log}`, () => b.db.prepare("SELECT 1 FROM ap_following WHERE slug = 'vera' AND actor_uri = ?").get(move.target));
  assert.equal((await (await a.get('/ap/users/anna', { Accept: AP })).json()).movedTo, move.target);

  // Bedacht, en dan toch.
  assert.equal((await a.form('/account/delete/cancel', {}, me)).status, 303);
  assert.equal((await a.get(`/ap/notes/${annaPost}`, { Accept: AP })).status, 200, 'alles is terug');
  assert.equal((await a.form('/account/delete/now', { final: '1' }, me)).headers.get('location'), '/account/delete', 'een open account wist zich niet');
  assert.ok(a.db.prepare("SELECT 1 FROM users WHERE id = 'u-anna'").get());
  await a.form('/account/delete', ALL, me);
  assert.equal((await a.form('/account/delete/now', {}, me)).status, 400);
  const done = await a.form('/account/delete/now', { final: '1' }, me);
  assert.equal(done.status, 200, a.log);
  assert.match(await done.text(), /Your account has been deleted/);

  // Weg hier...
  assert.equal(a.db.prepare("SELECT 1 FROM users WHERE id = 'u-anna'").get(), undefined);
  assert.equal(existsSync(photo), false);
  assert.equal(a.db.prepare("SELECT COUNT(*) n FROM ap_following WHERE slug = 'ben'").get().n, 0);
  assert.equal((await a.get(finger)).status, 410);
  const login = await a.form('/auth/login', { username: 'anna', password: PASSWORD });
  assert.equal(login.status, 410);
  assert.match(await login.text(), /This account has been deleted/);
  assert.equal((await a.form('/auth/enroll', { username: 'anna', email: 'ander@example.test', password: PASSWORD })).status, 409, 'niemand neemt haar adres over');

  assert.equal((await a.get('/ap/users/anna/inbox', anna)).status, 401, 'ook daarna');

  // ...en bij Vera, die op een andere server woont. Die vraagt pas NA het wissen
  // naar de sleutel, en moet hem dan nog krijgen.
  await until(`Vera's server vergat Anna niet\n${b.log}\n${a.log}`, () => atVera() === 0
    && b.db.prepare('SELECT COUNT(*) n FROM ap_following WHERE actor_uri = ?').get(annaUri).n === 0);
  assert.ok(!/REJECTED/.test(b.log), b.log);

  // De sleutel mag weg als de Delete bezorgd is; dan is ook het adres weg.
  a.db.prepare("DELETE FROM ap_keys WHERE slug = 'anna'").run();
  assert.equal((await a.get('/ap/users/anna', { Accept: AP })).status, 410);
});

test('een kind vraagt het eerst aan zijn guardians, en die zetten de poort open', { timeout: 20000 }, async (t) => {
  const a = await startPap(t, await freePort(), 1);
  a.account('kid');
  const oma = a.account('oma');
  const [kidUri, omaUri] = ['kid', 'oma'].map((n) => `${a.base}/ap/users/${n}`);
  const relation = a.db.prepare("INSERT INTO ap_guardianships (slug, role, other_uri, status) VALUES (?,?,?,'accepted')");
  relation.run('kid', 'ward', omaUri); relation.run('oma', 'guardian', kidUri);

  const me = await a.signIn('kid');
  const page = await (await a.get('/account/delete', me)).text();
  assert.match(page, /Ask my guardians/);
  assert.ok(!/name="password"/.test(page), 'geen knop die toch niet werkt');
  assert.equal((await a.form('/account/delete', ALL, me)).status, 409);
  assert.equal((await a.form('/account/delete/ask', {}, me)).headers.get('location'), '/account/delete?asked=1', a.log);
  assert.deepEqual(a.db.prepare('SELECT slug, ward_uri, feature FROM ap_gate_requests').all(), [{ slug: 'oma', ward_uri: kidUri, feature: 'shaer:accountDelete' }]);

  // Oma beslist vanuit haar app, met hetzelfde voorstel als bij elke andere poort.
  const r = await fetch(`${omaUri}/outbox`, { method: 'POST', headers: oma, body: JSON.stringify({
    '@context': 'https://www.w3.org/ns/activitystreams', type: 'Offer', to: [kidUri],
    object: { type: 'shaer:GatedSetting', 'shaer:ward': kidUri, 'shaer:feature': 'shaer:accountDelete', 'shaer:value': true },
  }) });
  assert.ok(r.ok, `${r.status} ${await r.clone().text()}\n${a.log}`);
  await until(`de poort ging niet open\n${a.log}`, () => a.db.prepare("SELECT gate_account_delete AS g FROM sites WHERE slug = 'kid'").get().g === 1);
  assert.match(await (await a.get('/account/delete', me)).text(), /name="password"/);
  assert.equal((await a.form('/account/delete', ALL, me)).status, 303);
});

test('een privégesprek met iemand op een andere server overleeft het', { timeout: 40000 }, async (t) => {
  const [portA, portB] = [await freePort(), await freePort()];
  const a = await startPap(t, portA, portB);
  const b = await startPap(t, portB, portA);
  const anna = a.account('anna');
  const vera = b.account('vera');
  const [annaUri, veraUri] = [`${a.base}/ap/users/anna`, `${b.base}/ap/users/vera`];
  const follows = (server, who, whom, of) => {
    of.db.prepare('INSERT INTO ap_followers (slug, actor_uri, inbox, shared_inbox) VALUES (?,?,?,?)').run(whom.split('/').pop(), who, `${who}/inbox`, `${server.base}/ap/inbox`);
    server.db.prepare("INSERT INTO ap_following (slug, actor_uri, inbox, follow_id, status) VALUES (?,?,?,?,'accepted')").run(who.split('/').pop(), whom, `${whom}/inbox`, `${who}#follow-1`);
  };
  follows(b, veraUri, annaUri, a); follows(a, annaUri, veraUri, b);
  const create = async (server, name, headers, object) => {
    const r = await fetch(`${server.base}/ap/users/${name}/outbox`, { method: 'POST', headers, body: JSON.stringify({ '@context': 'https://www.w3.org/ns/activitystreams', type: 'Create', object: { type: 'Note', ...object } }) });
    assert.ok(r.ok, `${r.status} ${await r.clone().text()}\n${server.log}`);
  };
  for (const n of [1, 2, 3]) await create(a, 'anna', anna, { content: `<p>Voor iedereen ${n}</p>`, to: [PUBLIC], cc: [`${annaUri}/followers`] });
  await create(a, 'anna', anna, { content: '<p>Dit blijft tussen ons</p>', to: [veraUri] });
  await create(b, 'vera', vera, { content: '<p>Natuurlijk</p>', to: [annaUri] });
  const public_ = () => b.db.prepare('SELECT COUNT(*) n FROM ap_timeline WHERE author_uri = ?').get(annaUri).n;
  const private_ = async () => {
    const r = await b.get(`/ap/users/vera/messages?with=${encodeURIComponent(annaUri)}`, vera);
    return (await r.json()).orderedItems.map((i) => i.object.content.replace(/<[^>]+>/g, '').replace(/^@\S+\s*/, '')).sort();
  };
  await until(`niet aangekomen\n${b.log}`, async () => public_() === 3 && (await private_()).length === 2);

  const me = await a.signIn('anna');
  await a.form('/account/delete', ALL, me);
  assert.equal((await a.form('/account/delete/now', { final: '1' }, me)).status, 200, a.log);
  // Ruim onder de minuut per bezorging van de gewone ronde.
  await until(`de openbare berichten staan er nog\n${a.log}\n${b.log}`, () => public_() === 0
    && !b.db.prepare('SELECT 1 FROM ap_following UNION SELECT 1 FROM ap_followers').get());
  assert.deepEqual(await private_(), ['Dit blijft tussen ons', 'Natuurlijk']);
  assert.ok(!/REJECTED|actor opgeheven/.test(b.log), b.log);

  a.db.prepare("DELETE FROM ap_keys WHERE slug = 'anna'").run();
  assert.equal((await a.get('/ap/users/anna', { Accept: AP })).status, 404);
  assert.equal((await a.get(`/.well-known/webfinger?resource=acct:anna@127.0.0.1:${portA}`)).status, 404);
});
