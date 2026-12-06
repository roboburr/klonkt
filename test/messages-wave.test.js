// Zwaaien ter plekke: de route moet twee soorten bezoekers bedienen.
//
// Met X-Requested-With: fetch antwoordt hij JSON en blijft de pagina staan;
// zonder dat blijft het een gewoon formulier dat post en omleidt. Dat tweede
// pad is geen restant maar de no-JS-weg, en het moet werken blijven.
import { test } from 'node:test';
import assert from 'node:assert/strict';

process.env.DATABASE_PATH = ':memory:';
process.env.PUBLIC_BASE_URL = 'https://test.example';

const dbMod = await import('../src/config/database.js');
const db = dbMod.default;
dbMod.initializeDatabase();

// De aflevering onderscheppen: deze test gaat over het HTTP-gedrag van de
// route, niet over federatie. Wat er de deur uit gaat leggen we wel vast.
const APmod = await import('../src/services/ActivityPubService.js');
const AP = APmod.default;
let bezorgd = [];
let bezorgingLukt = true;
let sequence = 0;
AP.deliverDirectNote = async (site, opts) => {
  bezorgd.push(opts);
  if (!bezorgingLukt) return null;
  const id = 'zwaai-' + ++sequence;
  db.prepare("INSERT INTO ap_outbox (id, site_slug, post_id, to_actor, to_handle, content, visibility, wave) VALUES (?, ?, '', ?, ?, ?, 'direct', 1)")
    .run(id, site.slug, opts.recipients[0], opts.toHandle, opts.text);
  return { id };
};

const express = (await import('express')).default;
const session = (await import('express-session')).default;
const routes = (await import('../src/routes/posts.js')).default;

db.prepare('INSERT INTO users (id, username, email, password_hash, role) VALUES (?,?,?,?,?)')
  .run('u1', 'u1', 'u1@t', 'x', 'god');
db.prepare('INSERT INTO sites (id, slug, title, owner_id, is_public, is_primary) VALUES (?,?,?,?,1,1)')
  .run('s1', 'band', 'De Band', 'u1');

const app = express();
app.use(session({ secret: 't', resave: false, saveUninitialized: false }));
app.use((req, res, next) => {
  req.session.userId = 'u1';
  req.session.user = { id: 'u1', username: 'u1', role: 'god' };
  res.locals.site = db.prepare("SELECT * FROM sites WHERE id = 's1'").get();
  res.locals.siteUrlBase = '';
  res.locals.user = req.session.user;
  next();
});
app.use(routes);
const server = app.listen(0);
await new Promise((r) => server.once('listening', r));
const base = `http://127.0.0.1:${server.address().port}`;

const zwaai = (velden, headers = {}, query = '') => fetch(base + '/messages/quick-reply' + query, {
  method: 'POST', redirect: 'manual',
  headers: { 'Content-Type': 'application/x-www-form-urlencoded', ...headers },
  body: new URLSearchParams(velden),
});

test('met de fetch-header: JSON terug, geen omleiding', async () => {
  bezorgd = []; bezorgingLukt = true;
  const r = await zwaai({ to: 'https://elders.example/users/kim', text: '👋' }, { 'X-Requested-With': 'fetch' });
  assert.equal(r.status, 200);
  assert.equal((r.headers.get('content-type') || '').split(';')[0], 'application/json');
  assert.deepEqual(await r.json(), { ok: true, location: '/messages?openThread=actor%3Akim%40elders.example' });
  assert.equal(bezorgd.length, 1);
  assert.equal(bezorgd[0].text, '👋');
  assert.equal(bezorgd[0].wave, true, 'het blijft een zwaai, geen gewoon bericht');
});

test('zonder JavaScript opent de omleiding het gesprek met het verzonden bericht', async () => {
  bezorgd = []; bezorgingLukt = true;
  const r = await zwaai({ to: 'https://elders.example/users/kim', text: 'Wat leuk!' });
  assert.equal(r.status, 302);
  const location = r.headers.get('location');
  assert.equal(location, '/messages?openThread=actor%3Akim%40elders.example');
  assert.equal(bezorgd[0].text, 'Wat leuk!', 'de gekozen tekst, niet een vaste');
  const html = await (await fetch(base + location)).text();
  assert.match(html, /class="msg-item msg-thread" data-kind="conv" data-thread="actor:kim@elders.example"/);
  assert.match(html, /class="msg-thread-who" aria-expanded="true"/);
  assert.match(html, /class="msg-content msg-note"[\s\S]*?Wat leuk!/);
  assert.doesNotMatch(html, /Zwaai verstuurd|Wave sent/);
});

test('het dashboard krijgt de revisie van Berichten en de sleutel van het verzonden gesprek', async () => {
  const r = await zwaai({ to: 'https://elders.example/users/kim', text: '👋' },
    { 'X-Requested-With': 'fetch' }, '?dashboard=1');
  const { ok, thread, revision } = await r.json();
  assert.equal(ok, true);
  assert.equal(thread, 'actor:kim@elders.example');
  assert.ok(Number.isSafeInteger(revision) && revision > 0);
});

test('een zwaai zonder tekst wordt geweigerd -- de val bij meerdere verzendknoppen', async () => {
  // FormData neemt de aangeklikte knop niet mee; vergeet de module de submitter,
  // dan komt het verzoek hier ZONDER text aan. Dan hoort het te falen, niet een
  // leeg bericht te versturen.
  bezorgd = [];
  const r = await zwaai({ to: 'https://elders.example/users/kim' }, { 'X-Requested-With': 'fetch' });
  assert.equal(r.status, 400);
  assert.equal((await r.json()).ok, false);
  assert.equal(bezorgd.length, 0, 'er mag niets vertrokken zijn');
});

test('een onbruikbare ontvanger geeft 400 in JSON, en 302 zonder de header', async () => {
  bezorgd = [];
  const a = await zwaai({ to: 'geen-uri', text: '👋' }, { 'X-Requested-With': 'fetch' });
  assert.equal(a.status, 400);
  const b = await zwaai({ to: 'geen-uri', text: '👋' });
  assert.equal(b.status, 302);
  assert.match(b.headers.get('location'), /error=quickreply/);
  assert.equal(bezorgd.length, 0);
});

test('mislukte aflevering: geen valse bevestiging', async () => {
  bezorgd = []; bezorgingLukt = false;
  const r = await zwaai({ to: 'https://elders.example/users/kim', text: '👋' }, { 'X-Requested-With': 'fetch' });
  assert.equal(r.status, 400);
  assert.equal((await r.json()).ok, false);
});

test.after(() => server.close());
