// De 'bewust anders'-gevallen uit de Rust-port (rust/tools/parity.mjs op Robins
// tak), naar Node overgezet (shaer-oeru). Per kwestie de kleinste toets die de
// oude fout laat zien.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { once } from 'node:events';
import { createServer } from 'node:http';

process.env.DATABASE_PATH = ':memory:';
process.env.TZ = 'Europe/Amsterdam';
await import('../src/middleware/async-errors.js');
const { default: express } = await import('express');
const { default: db, initializeDatabase } = await import('../src/config/database.js');
const { jsonScript } = await import('../src/services/JsonScript.js');
const { parseProfileLinks } = await import('../src/services/PlatformIcons.js');
const { cirkelCard } = await import('../src/services/cirkel-card.js');
const { formText } = await import('../src/services/FormInput.js');
const { owaMiddleware } = await import('../src/routes/openwebauth.js');
const { dbDate, dbTime } = await import('../src/services/DbTime.js');
initializeDatabase();

const root = path.resolve(path.dirname(new URL(import.meta.url).pathname), '..');
const walk = (dir) => fs.readdirSync(dir, { withFileTypes: true })
  .flatMap((e) => e.isDirectory() ? walk(path.join(dir, e.name)) : [path.join(dir, e.name)]);

test('1. JSON in een script breekt niet uit, ook niet met </script>', () => {
  const titel = 'Lied </script><img src=x onerror=alert(1)> \u2028 klaar';
  const uit = jsonScript([{ title: titel }]);
  assert.doesNotMatch(uit, /<\/script/i);
  assert.doesNotMatch(uit, /[\u2028\u2029]/);
  assert.deepEqual(JSON.parse(uit), [{ title: titel }]);
  assert.equal(jsonScript(undefined), 'null');
  // Geen enkele view zet nog kale JSON in een script.
  const kaal = walk(path.join(root, 'src/views')).filter((f) => f.endsWith('.ejs')).flatMap((f) =>
    fs.readFileSync(f, 'utf8').split('<%-').slice(1)
      .filter((stuk) => /^\s*JSON\.stringify\(/.test(stuk) && !/\.replace\(\/<\/g/.test(stuk.split('%>')[0].concat(stuk.slice(0, 600))))
      .map(() => path.relative(root, f)));
  assert.deepEqual(kaal, []);
});

test('2. profile_links: alleen echte regels, geen 500 op null', () => {
  assert.deepEqual(parseProfileLinks('[null, 5, "x", [1], {"platform":"site","url":"https://a.test"}]'),
    [{ platform: 'site', url: 'https://a.test' }]);
  assert.deepEqual(parseProfileLinks('{"platform":"site"}'), []);
  assert.deepEqual(parseProfileLinks('kapot'), []);
  assert.match(fs.readFileSync(path.join(root, 'src/routes/linkbio.js'), 'utf8'), /parseProfileLinks\(site\.profile_links\)/);
  assert.match(fs.readFileSync(path.join(root, 'src/views/partials/profile-header.ejs'), 'utf8'), /_pl\.filter\(/);
});

test('3. Cirkel: een null in media_json breekt de kaart niet', () => {
  const card = cirkelCard({ id: 'x', content: '<p>Hoi</p>', media_json: '[null, {"type":"image/png","url":"https://a.test/p.png"}]' });
  assert.equal(card.id, 'ap-x');
  assert.doesNotThrow(() => cirkelCard({ id: 'y', content: '', media_json: '[null]' }));
});

test('4. een gooiende async route geeft een foutpagina, geen hangend verzoek', async (t) => {
  assert.equal(formText(['a', 'b']), '');
  assert.equal(formText(5), '');
  assert.equal(formText(' a@b.nl '), ' a@b.nl ');
  const app = express();
  app.use(express.urlencoded({ extended: true }));
  app.post('/nieuwsbrief', async (req) => { (req.body.email || '').trim(); });
  app.get('/leeg', async () => { throw undefined; });
  app.get('/sync', (req, res) => res.send('ok'));
  app.get('/later', async (req, res) => { await null; res.send('later'); });
  app.use((err, req, res, next) => res.status(500).send('fout: ' + (err && err.message)));  // eslint-disable-line no-unused-vars
  const server = createServer(app).listen(0, '127.0.0.1');
  await once(server, 'listening');
  t.after(() => server.close());
  const base = 'http://127.0.0.1:' + server.address().port;
  const kort = { signal: AbortSignal.timeout(3000) };
  const r1 = await fetch(base + '/nieuwsbrief', { ...kort, method: 'POST', body: 'email=a&email=b', headers: { 'content-type': 'application/x-www-form-urlencoded' } });
  assert.equal(r1.status, 500);
  assert.match(await r1.text(), /trim is not a function/);
  assert.equal((await fetch(base + '/leeg', kort)).status, 500);
  assert.equal(await (await fetch(base + '/sync', kort)).text(), 'ok');
  assert.equal(await (await fetch(base + '/later', kort)).text(), 'later');
  // Geen route roept nog .trim() aan op kale invoer.
  const kaal = walk(path.join(root, 'src/routes')).flatMap((f) => fs.readFileSync(f, 'utf8').split('\n')
    .filter((l) => /(?<!String)\(req\.(body|query)\.\w+ \|\| ''\)\.(trim|toLowerCase|slice|split)/.test(l)).map((l) => path.relative(root, f) + ': ' + l.trim()));
  assert.deepEqual(kaal, []);
});

test('5. owt[] en zid[] sturen niet naar zichzelf door', () => {
  const run = (url) => {
    const u = new URL(url, 'https://site.test');
    const query = {};
    for (const [k, v] of u.searchParams) {
      const m = /^(\w+)\[\d*\]$/.exec(k);
      if (m) (query[m[1]] ||= []).push(v); else query[k] = v;
    }
    let redirect = null, nexted = false;
    owaMiddleware({ method: 'GET', query, originalUrl: url, session: {} }, { redirect: (to) => { redirect = to; } }, () => { nexted = true; });
    return { redirect, nexted };
  };
  assert.deepEqual(run('/a?owt[]=x&b=1'), { redirect: '/a?b=1', nexted: false });
  assert.deepEqual(run('/a?zid[0]=x&owt[]=y'), { redirect: '/a', nexted: false });
  assert.deepEqual(run('/a?b=1'), { redirect: null, nexted: true });
  // Een gewoon token: weg uit de URL, samen met elke lijstvorm.
  assert.equal(run('/a?owt=ongeldig&zid[]=x&c=2').redirect, '/a?c=2');
});

test('6. fans-only en betaalde posts lenen niets weg aan publieke collecties', async () => {
  const music = await import('../src/services/music/index.js');
  db.prepare("INSERT INTO users (id, username, email, password_hash) VALUES ('u6', 'u6', 'u6@example.test', 'x')").run();
  db.prepare("INSERT INTO sites (id, owner_id, slug, title, is_primary) VALUES ('s6', 'u6', 'zes', 'Zes', 0)").run();
  db.prepare("INSERT INTO playlists (id, site_id, title, kind) VALUES ('pl6', 's6', 'Eigen naam', 'album')").run();
  const post = db.prepare(`INSERT INTO posts (id, site_id, author_id, slug, title, content, excerpt, status, fan_only, paid, cover_image_url, published_at)
    VALUES (?, 's6', 'u6', ?, ?, ?, ?, 'published', ?, ?, ?, ?)`);
  post.run('pub6', 'pub6', 'Openbaar', '[[playlist:pl6]]', '', 0, 0, '/media/open.jpg', '2026-01-01 10:00:00');
  post.run('fans6', 'fans6', 'Alleen fans', '[[playlist:pl6]]', 'geheim', 1, 0, '/media/fans.jpg', '2026-02-01 10:00:00');
  assert.equal(music.uitgavePost('s6', 'pl6')?.id, 'pub6', 'de nieuwere fans-only post leent niets uit');

  // Geen excerpt: dan las de oude code het hele lijf voor.
  post.run('paid6', 'paid6', 'Betaald', '<p>Eerste alinea</p><p>De hele tekst achter de muur</p>[[playlist:pl6]]', '', 0, 1, '/media/paid.jpg', '2026-03-01 10:00:00');
  const site = db.prepare("SELECT * FROM sites WHERE id = 's6'").get();
  const pl = db.prepare("SELECT * FROM playlists WHERE id = 'pl6'").get();
  const col = music.buildPlaylistCollection('https://k.test', site, pl, []);
  assert.equal(col.name, 'Betaald');
  assert.equal(col.content, 'Eerste alinea');
  assert.equal(col.image, undefined, 'de hoes van een betaalde post blijft thuis');
  assert.doesNotMatch(JSON.stringify(col), /hele tekst achter de muur/);
  const route = fs.readFileSync(path.join(root, 'src/routes/activitypub.js'), 'utf8');
  assert.match(route.slice(route.indexOf("router.get('/ap/users/:slug/posts/:id/tracks'")).slice(0, 900), /fan_only IS NULL OR fan_only = 0/);
});

test('7. de byline van de hoofdsite wijst naar /, niet naar /user/<slug>', async () => {
  const AP = await import('../src/services/ActivityPubService.js');
  db.prepare("INSERT INTO users (id, username, email, password_hash) VALUES ('u7', 'u7', 'u7@example.test', 'x')").run();
  db.prepare("INSERT INTO sites (id, owner_id, slug, title, is_primary) VALUES ('s7', 'u7', 'hoofd', 'Hoofd', 1)").run();
  const site = db.prepare("SELECT * FROM sites WHERE id = 's7'").get();
  assert.equal(site.primary_slug, undefined);
  assert.equal(AP.selfAuthor('https://k.test', site).url, 'https://k.test/');
  assert.equal(AP.channelUrls('https://k.test', { ...site, slug: 'ander', primary_slug: 'hoofd' })[0].href, 'https://k.test/user/ander');
});

test('8. een databasetijd zonder zone is UTC, ook als de server in Amsterdam staat', () => {
  assert.notEqual(new Date('2026-12-22 00:19:16').toISOString(), '2026-12-22T00:19:16.000Z', 'de oude lezing schoof');
  assert.equal(dbDate('2026-12-22 00:19:16').toISOString(), '2026-12-22T00:19:16.000Z');
  assert.equal(dbDate('2026-07-01T12:00').toISOString(), '2026-07-01T12:00:00.000Z');
  assert.equal(dbDate('2026-12-22T00:19:16Z').toISOString(), '2026-12-22T00:19:16.000Z');
  assert.equal(dbDate('2026-12-22T01:19:16+01:00').toISOString(), '2026-12-22T00:19:16.000Z');
  assert.equal(dbTime('2026-12-22 00:19:16.5'), Date.UTC(2026, 11, 22, 0, 19, 16, 500));
  assert.ok(Number.isNaN(dbTime('onzin')));
  const over = walk(path.join(root, 'src')).filter((f) => /\.(js|ejs)$/.test(f)).flatMap((f) => fs.readFileSync(f, 'utf8').split('\n')
    .filter((l) => /(new Date|Date\.parse)\([a-zA-Z_]+\.(created_at|published_at|updated_at|confirmed_at|last_used_at|deleted_at|expires_at)\)/.test(l))
    .map((l) => path.relative(root, f) + ': ' + l.trim()));
  assert.deepEqual(over, []);
});
