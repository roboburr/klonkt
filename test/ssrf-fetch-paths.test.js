// Twee ophaalpaden die buiten safeFetch om gingen (shaer-yawk).
//
// 1. Een boost: de URL komt van iemand die een lokale gebruiker volgt.
// 2. Volgen via een kaal domein: de naam typt een ingelogde gebruiker, en op
//    PAP is dat elke account.
//
// Beide mogen de server nooit naar binnen laten kijken: niet rechtstreeks, en
// niet via een publieke URL die naar binnen omleidt. De DNS wordt hier
// gestubd, zodat een naam naar een intern adres kan wijzen zonder dat de toets
// van de echte DNS afhangt.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import dns from 'node:dns';

process.env.DATABASE_PATH = ':memory:';
process.env.PUBLIC_BASE_URL = 'https://klonkt.test';

const dbMod = await import('../src/config/database.js');
const db = dbMod.default;
{ const stil = console.log; console.log = () => {}; try { dbMod.initializeDatabase(); } finally { console.log = stil; } }
const AP = await import('../src/services/ActivityPubService.js');

db.prepare('INSERT INTO users (id, username, email, password_hash, role) VALUES (?,?,?,?,?)').run('u1', 'u1', 'u1@test', 'x', 'god');
db.prepare('INSERT INTO sites (id, slug, title, owner_id) VALUES (?,?,?,?)').run('s1', 'me', 'Me', 'u1');

const BOOSTER = 'https://203.0.113.10/users/booster';
const AUTEUR = 'https://203.0.113.11/users/auteur';
db.prepare("INSERT INTO ap_following (slug, actor_uri, status) VALUES ('me', ?, 'accepted')").run(BOOSTER);

// Namen naar adressen, zonder echte DNS.
const NAMEN = { 'intern.example': '127.0.0.1', 'metadata.example': '169.254.169.254', 'openbaar.example': '203.0.113.12' };
const echteLookup = dns.promises.lookup;
dns.promises.lookup = async (host, opts) => (NAMEN[host]
  ? (opts && opts.all ? [{ address: NAMEN[host], family: 4 }] : { address: NAMEN[host], family: 4 })
  : echteLookup(host, opts));

const json = (o) => new Response(JSON.stringify(o), { status: 200, headers: { 'content-type': 'application/activity+json' } });
const note = (id) => ({ id, type: 'Note', attributedTo: AUTEUR, content: '<p>geboost</p>', to: ['https://www.w3.org/ns/activitystreams#Public'] });
let gevraagd = [];
const echteFetch = globalThis.fetch;
// Zoals de echte fetch: zonder redirect: 'manual' volgt hij een 3xx zelf. De
// oude code leunde daarop, dus de stub moet het ook doen om dat te laten zien.
async function stub(url, opts = {}) {
  const r = await antwoord(String(url));
  const loc = r.status >= 300 && r.status < 400 && r.headers.get('location');
  return loc && opts.redirect !== 'manual' ? stub(new URL(loc, String(url)).href, opts) : r;
}
globalThis.fetch = stub;
async function antwoord(u) {
  gevraagd.push(u);
  if (u === 'https://203.0.113.11/notes/goed') return json(note(u));
  if (u === AUTEUR) return json({ id: AUTEUR, type: 'Person', preferredUsername: 'auteur' });
  if (u === 'https://203.0.113.11/omweg') return new Response(null, { status: 302, headers: { location: 'http://127.0.0.1:3001/omweg-doel' } });
  if (u.startsWith('https://openbaar.example')) return new Response(null, { status: 302, headers: { location: '/ap/users/iemand' } });
  // Wat van binnen zou komen: als het ooit gevraagd wordt, ziet het er geldig uit.
  if (/127\.0\.0\.1|169\.254\.169\.254|intern\.example|metadata\.example/.test(u)) return json(note(u));
  return new Response('not found', { status: 404 });
}
test.after(() => { globalThis.fetch = echteFetch; dns.promises.lookup = echteLookup; });

const binnen = () => gevraagd.filter((u) => /127\.0\.0\.1|169\.254\.169\.254|intern\.example|metadata\.example/.test(u));
const boost = (object) => AP.handleInbox(
  { body: { id: `${BOOSTER}#boost-${Math.random()}`, type: 'Announce', actor: BOOSTER, object, to: ['https://www.w3.org/ns/activitystreams#Public'] }, headers: {}, ip: '203.0.113.9' },
  'me', { id: BOOSTER },
);
const opgeslagen = (id) => db.prepare('SELECT COUNT(*) AS n FROM ap_timeline WHERE id = ?').get(id).n;

test('een boost van een gewone post wordt nog steeds opgehaald (controle)', async () => {
  gevraagd = [];
  await boost('https://203.0.113.11/notes/goed');
  assert.ok(gevraagd.includes('https://203.0.113.11/notes/goed'));
  assert.equal(opgeslagen('https://203.0.113.11/notes/goed'), 1, 'en komt in de feed');
});

test('een boost van een intern adres wordt niet opgehaald', async () => {
  for (const url of ['http://127.0.0.1:3001/geheim', 'http://169.254.169.254/latest/meta-data', 'https://intern.example/x']) {
    gevraagd = [];
    await boost(url);
    assert.deepEqual(binnen(), [], url);
    assert.equal(opgeslagen(url), 0, url);
  }
});

test('een boost via een publieke URL die naar binnen omleidt ook niet', async () => {
  gevraagd = [];
  await boost('https://203.0.113.11/omweg');
  assert.ok(gevraagd.includes('https://203.0.113.11/omweg'), 'de publieke URL wel');
  assert.deepEqual(binnen(), [], 'maar de omleiding naar binnen niet');
  assert.equal(opgeslagen('http://127.0.0.1:3001/omweg-doel'), 0);
});

test('volgen via een kaal domein dat naar binnen wijst: geen verzoek', async () => {
  const site = db.prepare("SELECT * FROM sites WHERE slug = 'me'").get();
  for (const naam of ['intern.example', 'metadata.example']) {
    gevraagd = [];
    const uit = await AP.followActor(site, naam);
    assert.equal(uit?.error, 'not_found', naam);
    assert.deepEqual(binnen(), [], naam);
  }
});

test('volgen via een kaal publiek domein vraagt de eerste hop wel op (controle)', async () => {
  const site = db.prepare("SELECT * FROM sites WHERE slug = 'me'").get();
  gevraagd = [];
  await AP.followActor(site, 'openbaar.example');
  assert.equal(gevraagd[0], 'https://openbaar.example', 'de wortel van het domein');
  assert.ok(gevraagd.includes('https://openbaar.example/ap/users/iemand'), 'en daarna het actor-adres uit de Location');
});
