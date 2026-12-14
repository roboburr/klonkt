// Waar onze handtekening heen mag (shaer-hdyx). Ondertekenen is niet het
// probleem -- authorized fetch heeft het nodig, en een handtekening is gebonden
// aan host, pad en datum. Het probleem was dat we tekenden waar het niet hielp,
// naar een adres dat een ander koos, en dat de handtekening meeging met een
// redirect naar een host die niemand koos.

import { test } from 'node:test';
import assert from 'node:assert/strict';

process.env.DATABASE_PATH = ':memory:';
process.env.PUBLIC_BASE_URL = 'https://klonkt.test';

const dbMod = await import('../src/config/database.js');
const db = dbMod.default;
{ const stil = console.log; console.log = () => {}; try { dbMod.initializeDatabase(); } finally { console.log = stil; } }
const { fetchActor, safeFetch, asksForSignature } = await import('../src/services/ap-transport.js');

db.prepare('INSERT INTO users (id, username, email, password_hash, role) VALUES (?,?,?,?,?)').run('u1', 'u1', 'u1@test', 'x', 'god');
db.prepare('INSERT INTO sites (id, slug, title, owner_id) VALUES (?,?,?,?)').run('s1', 'me', 'Me', 'u1');

// IP-literals uit TEST-NET-3: geen DNS, en niet in de geblokkeerde ranges.
const echteFetch = globalThis.fetch;
let route = () => new Response('not found', { status: 404 });
let verzoeken = [];
globalThis.fetch = async (url, opts = {}) => {
  const headers = opts.headers || {};
  verzoeken.push({ url: String(url), headers, ondertekend: !!(headers.Signature || headers.signature) });
  return route(String(url), headers);
};
test.after(() => { globalThis.fetch = echteFetch; });

const json = (o) => new Response(JSON.stringify(o), { status: 200, headers: { 'content-type': 'application/activity+json' } });
const actor = (id) => ({ id, type: 'Person', publicKey: { id: id + '#main-key', owner: id, publicKeyPem: 'PEM' } });

test('asksForSignature: alleen 401 en 403', () => {
  assert.equal(asksForSignature(401), true);
  assert.equal(asksForSignature(403), true);
  for (const st of [0, 200, 404, 410, 429, 500]) assert.equal(asksForSignature(st), false, String(st));
});

test('fetchActor: een 404 wordt niet ondertekend herhaald', async () => {
  // De keyId-URL komt uit een header die iedereen mag sturen.
  verzoeken = [];
  route = () => new Response('not found', { status: 404 });
  assert.equal(await fetchActor('https://203.0.113.80/users/bestaat-niet', { asSlug: 'me' }), null);
  assert.deepEqual(verzoeken.map((v) => v.ondertekend), [false]);
});

test('fetchActor: een storing wordt niet ondertekend herhaald', async () => {
  verzoeken = [];
  route = () => { throw new Error('ECONNRESET'); };
  assert.equal(await fetchActor('https://203.0.113.81/users/weg', { asSlug: 'me' }), null);
  assert.deepEqual(verzoeken.map((v) => v.ondertekend), [false]);
});

test('fetchActor: een 401 wel (authorized fetch, shaer-afq)', async () => {
  const ID = 'https://203.0.113.82/users/secure';
  verzoeken = [];
  route = (u, h) => (h.Signature ? json(actor(ID)) : new Response('unauthorized', { status: 401 }));
  const doc = await fetchActor(ID, { asSlug: 'me' });
  assert.equal(doc?.id, ID);
  assert.deepEqual(verzoeken.map((v) => v.ondertekend), [false, true]);
});

test('fetchActor: een document zonder sleutel telt als vraag om een handtekening', async () => {
  const ID = 'https://203.0.113.83/users/half';
  verzoeken = [];
  route = (u, h) => (h.Signature ? json(actor(ID)) : json({ id: ID, type: 'Person' }));
  assert.equal((await fetchActor(ID, { asSlug: 'me' }))?.publicKey?.publicKeyPem, 'PEM');
  assert.deepEqual(verzoeken.map((v) => v.ondertekend), [false, true]);
});

test('safeFetch: naar een andere host gaat de handtekening niet mee', async () => {
  verzoeken = [];
  route = (u) => (u === 'https://203.0.113.90/a'
    ? new Response(null, { status: 302, headers: { location: 'https://203.0.113.91/b' } })
    : new Response('ok', { status: 200 }));
  const r = await safeFetch('https://203.0.113.90/a', {
    headers: { Accept: 'application/activity+json', Date: 'nu', Signature: 'keyId="x"', Digest: 'SHA-256=y', authorization: 'Bearer z' },
  });
  assert.equal(r.status, 200);
  assert.equal(verzoeken.length, 2);
  assert.equal(verzoeken[0].ondertekend, true, 'de eerste host krijgt hem wel');
  const naar = verzoeken[1].headers;
  for (const k of ['Signature', 'Date', 'Digest', 'authorization']) assert.equal(naar[k], undefined, k);
  assert.equal(naar.Accept, 'application/activity+json', 'de rest blijft');
});

test('safeFetch: binnen dezelfde host blijft hij staan', async () => {
  verzoeken = [];
  route = (u) => (u === 'https://203.0.113.92/a'
    ? new Response(null, { status: 301, headers: { location: '/b' } })
    : new Response('ok', { status: 200 }));
  await safeFetch('https://203.0.113.92/a', { headers: { Date: 'nu', Signature: 'keyId="x"' } });
  assert.deepEqual(verzoeken.map((v) => v.ondertekend), [true, true]);
});
