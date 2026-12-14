// De sleutelcache (shaer-94pb, punt 6). Zonder cache haalde verifyRequest bij
// elk binnenkomend verzoek de sleutel van de afzender opnieuw op -- en achter
// authorized fetch is dat een ondertekend verzoek. Met cache: één keer, en
// opnieuw alleen als een handtekening niet meer klopt, begrensd per actor.
import { test, afterEach } from 'node:test';
import assert from 'node:assert/strict';
import crypto from 'crypto';

process.env.DATABASE_PATH = ':memory:';
process.env.PUBLIC_BASE_URL = 'https://klonkt.test';

const dbMod = await import('../src/config/database.js');
const db = dbMod.default;
{ const stil = console.log; console.log = () => {}; try { dbMod.initializeDatabase(); } finally { console.log = stil; } }
const AP = await import('../src/services/ActivityPubService.js');
const KC = await import('../src/services/ap-key-cache.js');

db.prepare("INSERT INTO users (id, username, email, password_hash, role) VALUES ('u1','eerste','eerste@test','x','god')").run();
db.prepare("INSERT INTO sites (id, slug, title, owner_id) VALUES ('s1','eerste','eerste','u1')").run();

const sleutel = () => crypto.generateKeyPairSync('rsa', {
  modulusLength: 2048, publicKeyEncoding: { type: 'spki', format: 'pem' }, privateKeyEncoding: { type: 'pkcs8', format: 'pem' },
});
const oud = sleutel();
const nieuw = sleutel();
const ZENDER = 'https://203.0.113.81/users/zender';
const doc = (pem) => ({ id: ZENDER, type: 'Person', inbox: `${ZENDER}/inbox`, publicKey: { id: `${ZENDER}#main-key`, owner: ZENDER, publicKeyPem: pem } });

let geserveerd = oud.publicKey;
let opgehaald = 0;
const echteFetch = globalThis.fetch;
globalThis.fetch = async (url) => {
  if (String(url) === ZENDER) {
    opgehaald++;
    return new Response(JSON.stringify(doc(geserveerd)), { status: 200, headers: { 'content-type': 'application/activity+json' } });
  }
  return new Response('not found', { status: 404 });
};
afterEach(() => { KC.clearActorKeyCache(); opgehaald = 0; geserveerd = oud.publicKey; });
test.after(() => { globalThis.fetch = echteFetch; });

function verzoek({ privaat = oud.privateKey, date = new Date().toUTCString(), kapot = false } = {}) {
  const host = 'klonkt.test';
  const pad = '/ap/inbox';
  const raw = Buffer.from(JSON.stringify({ type: 'Like', actor: ZENDER, object: 'https://klonkt.test/ap/notes/x' }));
  const digest = 'SHA-256=' + crypto.createHash('sha256').update(raw).digest('base64');
  const regels = [`(request-target): post ${pad}`, `host: ${host}`, `date: ${date}`, `digest: ${digest}`];
  let sig = crypto.sign('sha256', Buffer.from(regels.join('\n')), privaat).toString('base64');
  if (kapot) sig = Buffer.from('niet de handtekening').toString('base64');
  const headers = { host, date, digest, signature: `keyId="${ZENDER}#main-key",headers="(request-target) host date digest",signature="${sig}"` };
  return { method: 'POST', originalUrl: pad, rawBody: raw, body: {}, ip: '203.0.113.9', headers };
}

test('de tweede aflevering van dezelfde afzender haalt de sleutel niet opnieuw op', async () => {
  for (let i = 0; i < 5; i++) assert.equal((await AP.verifyRequest(verzoek()))?.id, ZENDER);
  assert.equal(opgehaald, 1);
});

test('een vervangen sleutel: één keer opnieuw ophalen, dan klopt hij weer', async () => {
  assert.equal((await AP.verifyRequest(verzoek()))?.id, ZENDER);
  geserveerd = nieuw.publicKey;
  assert.equal((await AP.verifyRequest(verzoek({ privaat: nieuw.privateKey })))?.id, ZENDER);
  assert.equal(opgehaald, 2);
  // En daarna uit de cache, met de nieuwe.
  assert.equal((await AP.verifyRequest(verzoek({ privaat: nieuw.privateKey })))?.id, ZENDER);
  assert.equal(opgehaald, 2);
});

test('kapotte handtekeningen dwingen hooguit één ophaalactie per minuut af', async () => {
  assert.equal((await AP.verifyRequest(verzoek()))?.id, ZENDER);
  for (let i = 0; i < 10; i++) assert.equal(await AP.verifyRequest(verzoek({ kapot: true })), null);
  assert.equal(opgehaald, 2, 'de eerste plus één keer opnieuw');
  // De echte afzender wordt daar niet door buitengesloten.
  assert.equal((await AP.verifyRequest(verzoek()))?.id, ZENDER);
});

test('uit de cache gelden de Date- en Digest-eisen nog steeds', async () => {
  assert.equal((await AP.verifyRequest(verzoek()))?.id, ZENDER);
  const oudVerzoek = verzoek({ date: new Date(Date.now() - 3 * 3600 * 1000).toUTCString() });
  assert.equal(await AP.verifyRequest(oudVerzoek), null, 'een opgenomen verzoek van uren terug');
  const geknoeid = verzoek();
  geknoeid.rawBody = Buffer.from('{"type":"Delete"}');
  assert.equal(await AP.verifyRequest(geknoeid), null, 'een verwisselde body');
});

test('een Update van de actor over zichzelf maakt de cache voor hem leeg', async () => {
  assert.equal((await AP.verifyRequest(verzoek()))?.id, ZENDER);
  assert.equal(KC.actorKeyCacheSize(), 1);
  const upd = verzoek();
  const body = { '@context': 'https://www.w3.org/ns/activitystreams', type: 'Update', actor: ZENDER, object: { ...doc(oud.publicKey), name: 'nieuw' } };
  const raw = Buffer.from(JSON.stringify(body));
  // De handtekening hoeft hier niet over deze body te gaan: we geven de
  // verificatie mee, zoals de route dat doet.
  await AP.handleInbox({ ...upd, body, rawBody: raw }, null, doc(oud.publicKey));
  assert.equal(KC.actorKeyCacheSize(), 0);
});

test('de cache is begrensd en vergeet de oudste eerst', () => {
  const pem = oud.publicKey;
  for (let i = 0; i < 2100; i++) KC.rememberActorKey(`https://x${i}.test/u`, { id: `https://x${i}.test/u`, publicKey: { publicKeyPem: pem } });
  assert.equal(KC.actorKeyCacheSize(), 2000);
  assert.equal(KC.getCachedActorKey('https://x0.test/u'), null);
  assert.ok(KC.getCachedActorKey('https://x2099.test/u'));
});

test('na twaalf uur wordt de sleutel opnieuw opgehaald', () => {
  const nu = Date.now();
  KC.rememberActorKey(ZENDER, doc(oud.publicKey), nu);
  assert.ok(KC.getCachedActorKey(ZENDER, nu + 11 * 3600 * 1000));
  assert.equal(KC.getCachedActorKey(ZENDER, nu + 13 * 3600 * 1000), null);
});
