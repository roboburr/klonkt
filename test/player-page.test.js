// /player: de speler in een eigen venster, en verder spelen wat een andere Klonkt of de
// Hub doorgeeft (shaer-fz0t). De buurserver is hier nagebouwd.
import { test, before, after } from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';
import { once } from 'node:events';

process.env.DATABASE_PATH = ':memory:';
process.env.PUBLIC_BASE_URL = 'https://klonkt.test';
let asked = [];
const peer = http.createServer((req, res) => {
  asked.push(req.url);
  const song = /^\/(een|twee)\.mp3$/.exec(req.url);
  if (song) { res.setHeader('content-type', 'audio/mpeg'); return res.end(song[1]); }
  const doc = docs()[req.url];
  if (!doc) return res.writeHead(404).end();
  res.setHeader('content-type', 'application/activity+json');
  res.end(JSON.stringify(doc));
}).listen(0, '127.0.0.1');
await once(peer, 'listening');
process.env.AP_ALLOW_HOSTS = `127.0.0.1:${peer.address().port}`;
const PT = `http://127.0.0.1:${peer.address().port}`;
const PUBLIC = 'https://www.w3.org/ns/activitystreams#Public';
function docs() {
  const maker = { id: `${PT}/ap/users/maker`, type: 'Person', preferredUsername: 'maker', name: 'Maker', inbox: `${PT}/inbox` };
  const note = { id: `${PT}/ap/notes/1`, type: 'Note', url: `${PT}/liedjes`, attributedTo: maker.id, to: [PUBLIC], content: '<p><strong>Liedjes</strong></p>',
    attachment: ['een', 'twee'].map((n) => ({ type: 'Audio', mediaType: 'audio/mpeg', name: n === 'een' ? 'Een </script>' : 'Twee', url: `${PT}/${n}.mp3` })) };
  return { '/ap/users/maker': maker, '/ap/notes/1': note, '/liedjes': note,
    '/tekst': { ...note, id: `${PT}/ap/notes/2`, attachment: [] } };
}
const { default: db, initializeDatabase } = await import('../src/config/database.js');
initializeDatabase();

let app, base;
before(async () => {
  for (const [u, slug] of [['u1', 'luister'], ['u2', 'kind']]) {
    db.prepare('INSERT INTO users (id, username, email, password_hash, role) VALUES (?,?,?,?,?)').run(u, u, `${u}@t`, 'x', 'god');
    db.prepare('INSERT INTO sites (id, slug, title, owner_id, is_public) VALUES (?,?,?,?,1)').run(`s-${slug}`, slug, slug, u);
  }
  db.prepare("INSERT INTO ap_guardianships (slug, other_uri, role, status) VALUES ('kind', 'https://elders.test/u/oma', 'ward', 'accepted')").run();
  const express = (await import('express')).default;
  const { default: posts } = await import('../src/routes/posts.js');
  app = express();
  app.use((req, res, next) => {
    const slug = req.get('Test-Site') || 'luister';
    req.session = req.get('Test-Visitor') ? {} : { user: { id: slug === 'kind' ? 'u2' : 'u1', role: 'god', username: 'x' }, lang: 'nl' };
    res.locals.site = db.prepare('SELECT * FROM sites WHERE slug = ?').get(slug);
    res.locals.siteUrlBase = '';
    next();
  });
  app.use(express.json());
  app.use(posts);
  app = app.listen(0, '127.0.0.1');
  await once(app, 'listening');
  base = `http://127.0.0.1:${app.address().port}`;
});
after(() => { for (const s of [peer, app]) { s.closeAllConnections(); s.close(); } });

const get = (path, headers = {}) => fetch(base + path, { redirect: 'manual', headers });
const given = async (query, headers) => {
  const html = await (await get('/player?' + new URLSearchParams(query), headers)).text();
  const m = /id="player-handover">(.*?)<\/script>/.exec(html);
  return { html, queue: m && JSON.parse(m[1]) };
};

test('iedere bezoeker mag de speler in een eigen venster zetten', async () => {
  const r = await get('/player', { 'Test-Visitor': '1' });
  assert.equal(r.status, 200);
  const html = await r.text();
  assert.ok(/<body class="[^"]*on-player/.test(html));
  assert.ok(/name="robots" content="noindex/.test(html), 'niet in zoekmachines');
  assert.ok(!/id="player-handover"|player-page-note"/.test(html));
  assert.ok(!/<body[^>]* data-manages/.test(html));
});

test('een nummer van elders: alleen voor wie deze Klonkt beheert', async () => {
  asked = [];
  const r = await get('/player?uri=' + encodeURIComponent(`${PT}/liedjes`), { 'Test-Visitor': '1' });
  assert.equal(r.status, 302);
  assert.match(r.headers.get('location'), /^\/auth\/login\?next=%2Fplayer/);
  assert.deepEqual(asked, [], 'en er wordt niets opgehaald');
});

test('het adres dat elke fediverse-server kent stuurt door naar de speler', async () => {
  const r = await get('/authorize_interaction?' + new URLSearchParams({ uri: `${PT}/liedjes`, play: 1, title: 'Twee', at: 21 }));
  const to = new URL(r.headers.get('location'), base);
  assert.equal(to.pathname, '/player');
  assert.deepEqual(Object.fromEntries(to.searchParams), { uri: `${PT}/liedjes`, play: '1', title: 'Twee', at: '21' });
});

test('het speelt verder bij het genoemde nummer, op de seconde, via de eigen server', async () => {
  const { queue, html } = await given({ uri: `${PT}/liedjes`, play: 1, title: 'Twee', at: 21 });
  assert.equal(queue.index, 1);
  assert.equal(queue.at, 21);
  assert.equal(queue.tracks.length, 2);
  assert.ok(!/Een <\/script>/.test(html), 'een titel van elders breekt het script niet open');
  for (const t of queue.tracks) assert.match(t.url, /^\/news\/media\?note=/);
  assert.equal(await (await get(queue.tracks[1].url)).text(), 'twee', 'ook al staat de post niet in de tijdlijn');
});

test('de titel wint van het nummer, en onzin begint gewoon vooraan', async () => {
  assert.equal((await given({ uri: `${PT}/liedjes`, play: 0, title: 'Twee' })).queue.index, 1);
  const odd = (await given({ uri: `${PT}/liedjes`, play: '-3', title: 'Bestaat niet', at: 'nu' })).queue;
  assert.deepEqual([odd.index, odd.at], [0, 0]);
});

test('is er niets te spelen, dan staat dat er, met een weg naar de post', async () => {
  for (const uri of [`${PT}/tekst`, `${PT}/weg`, 'javascript:alert(1)']) {
    const { html, queue } = await given({ uri });
    assert.equal(queue, null);
    assert.ok(/In deze post staat niets dat je Klonkt kan afspelen/.test(html), uri);
  }
});

test('een ward speelt niets van buiten zonder dat het mag', async () => {
  asked = [];
  const { html, queue } = await given({ uri: `${PT}/liedjes` }, { 'Test-Site': 'kind' });
  assert.equal(queue, null);
  assert.ok(/Afspelen van andere sites staat uit/.test(html));
  const r = await get('/news/media?note=' + encodeURIComponent(`${PT}/ap/notes/1`), { 'Test-Site': 'kind' });
  assert.equal(r.status, 404);
  assert.deepEqual(asked, []);
});

// ── Op bezoek bij een andere Klonkt start je iets, en het klinkt in je kamer (shaer-z8fl.2) ──
const from = async (body, headers = {}) => {
  const r = await fetch(base + '/player/from', { method: 'POST', redirect: 'manual', headers: { 'content-type': 'application/json', ...headers }, body: JSON.stringify(body) });
  return { status: r.status, body: r.headers.get('content-type')?.includes('json') ? await r.json() : null };
};

test('de kamer vraagt wat er op die pagina is gestart: alleen de aangeklikte nummers', async () => {
  const one = await from({ uris: [`${PT}/liedjes`], titles: ['Twee'], title: 'Twee', index: 0, at: 9 });
  assert.equal(one.status, 200);
  assert.deepEqual([one.body.tracks.map((t) => t.title), one.body.index, one.body.at], [['Twee'], 0, 9]);
  assert.match(one.body.tracks[0].url, /^\/news\/media\?note=/);
  const all = await from({ uris: [`${PT}/liedjes`], titles: ['Een </script>', 'Twee'], title: 'Twee', index: 1 });
  assert.deepEqual([all.body.tracks.length, all.body.index], [2, 1]);
  assert.equal((await from({ uris: [`${PT}/liedjes`], titles: ['Een </script>', 'Twee'], title: 'Twee', index: 1, add: true })).body.index, 0);
});

test('het tweede adres telt als het eerste niets oplevert, en anders komt er geen ander nummer', async () => {
  assert.equal((await from({ uris: [`${PT}/tekst`, `${PT}/liedjes`], titles: ['Twee'] })).body.tracks[0].title, 'Twee');
  assert.deepEqual(await from({ uris: [`${PT}/liedjes`], titles: ['Niet gedeeld'], title: 'Niet gedeeld', index: 0 }), { status: 404, body: { why: 'nothing' } });
  for (const body of [{}, { uris: 'x' }, { uris: ['javascript:alert(1)'] }]) assert.equal((await from(body)).status, 404);
});

test('niet voor een bezoeker, en niet op een ward zonder toestemming', async () => {
  asked = [];
  assert.equal((await from({ uris: [`${PT}/liedjes`], titles: ['Twee'] }, { 'Test-Visitor': '1' })).body, null);
  assert.deepEqual(await from({ uris: [`${PT}/liedjes`], titles: ['Twee'] }, { 'Test-Site': 'kind' }), { status: 403, body: { why: 'not_allowed' } });
  assert.deepEqual(asked, []);
});
