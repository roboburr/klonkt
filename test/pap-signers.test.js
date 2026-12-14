// Namens wie we tekenen als niet een gebruiker zelf iets doet (shaer-94pb).
//
// Op PAP: alleen namens de gebruiker om wie het gaat, en anders niet. Nooit
// "de eerste site". Wie dat is komt uit onze eigen tabellen: een volger van de
// afzender, de eigenaar van wat er gevraagd wordt, de gebruiker die de
// activiteit noemt. Wat ondertekend binnenkomt telt alleen als het publiek is.
//
// Drie gebruikers: `eerste` is de eerste site (de oude terugval), `volger`
// volgt de afzender, `genoemd` wordt genoemd. Elke server hier eist een
// handtekening (401 zonder), en de stub onthoudt WIE er tekende.

import { test, afterEach } from 'node:test';
import assert from 'node:assert/strict';
import crypto from 'crypto';

// In de strenge stand van de bewaking (deel B): elk pad hier moet zijn
// ondertekenaar dus ook als handelende gebruiker zetten, anders gaat het
// verzoek onbetekend en faalt de toets.
process.env.KLONKT_SIGNER_GUARD = 'enforce';
process.env.DATABASE_PATH = ':memory:';
process.env.PUBLIC_BASE_URL = 'https://klonkt.test';

const dbMod = await import('../src/config/database.js');
const db = dbMod.default;
{ const stil = console.log; console.log = () => {}; try { dbMod.initializeDatabase(); } finally { console.log = stil; } }
const AP = await import('../src/services/ActivityPubService.js');
// Deze toetsen kijken WIE de sleutel ophaalt; met de sleutelcache gebeurt dat
// na de eerste keer niet meer. Elke toets begint daarom met een lege cache.
const KC = await import('../src/services/ap-key-cache.js');

for (const [i, slug] of [[1, 'eerste'], [2, 'volger'], [3, 'genoemd']]) {
  db.prepare('INSERT INTO users (id, username, email, password_hash, role) VALUES (?,?,?,?,?)').run(`u${i}`, slug, `${slug}@test`, 'x', i === 1 ? 'god' : 'user');
  db.prepare('INSERT INTO sites (id, slug, title, owner_id) VALUES (?,?,?,?)').run(`s${i}`, slug, slug, `u${i}`);
}
const ONS = (slug) => `https://klonkt.test/ap/users/${slug}`;

const { publicKey, privateKey } = crypto.generateKeyPairSync('rsa', {
  modulusLength: 2048, publicKeyEncoding: { type: 'spki', format: 'pem' }, privateKeyEncoding: { type: 'pkcs8', format: 'pem' },
});
const HOST = 'https://203.0.113.80';
const ZENDER = `${HOST}/users/zender`;
const actorDoc = { id: ZENDER, type: 'Person', inbox: `${ZENDER}/inbox`, publicKey: { id: `${ZENDER}#main-key`, owner: ZENDER, publicKeyPem: publicKey } };
db.prepare("INSERT INTO ap_following (slug, actor_uri, status) VALUES ('volger', ?, 'accepted')").run(ZENDER);

// Wie tekende, per opgevraagde URL. `weigert` laat de server één ondertekenaar afwijzen.
let tekenaars = [];
let weigert = null;
let bronnen = {};
const echteFetch = globalThis.fetch;
globalThis.fetch = async (url, opts = {}) => {
  const u = String(url);
  const sig = opts.headers && (opts.headers.Signature || opts.headers.signature);
  const wie = sig ? (sig.match(/keyId="https:\/\/klonkt\.test\/ap\/users\/([^#"]+)/) || [])[1] : null;
  tekenaars.push({ url: u, wie });
  const json = (o) => new Response(JSON.stringify(o), { status: 200, headers: { 'content-type': 'application/activity+json' } });
  if (!wie) return new Response('unauthorized', { status: 401 });
  if (wie === weigert) return new Response('forbidden', { status: 403 });
  if (u === ZENDER) return json(actorDoc);
  if (bronnen[u]) return json(bronnen[u]);
  return new Response('not found', { status: 404 });
};
afterEach(() => { tekenaars = []; weigert = null; bronnen = {}; delete process.env.KLONKT_MODE; KC.clearActorKeyCache(); });
test.after(() => { globalThis.fetch = echteFetch; });

const getekend = (url) => tekenaars.filter((t) => t.url === url && t.wie).map((t) => t.wie);

function verzoek({ pad = '/ap/inbox', methode = 'POST', body = null } = {}) {
  const host = 'klonkt.test';
  const date = new Date().toUTCString();
  const regels = [`(request-target): ${methode.toLowerCase()} ${pad}`, `host: ${host}`, `date: ${date}`];
  const headers = { host, date };
  let raw;
  if (body) {
    raw = Buffer.from(JSON.stringify(body));
    headers.digest = 'SHA-256=' + crypto.createHash('sha256').update(raw).digest('base64');
    regels.push(`digest: ${headers.digest}`);
  }
  const sig = crypto.sign('sha256', Buffer.from(regels.join('\n')), privateKey).toString('base64');
  headers.signature = `keyId="${ZENDER}#main-key",headers="(request-target) host date${body ? ' digest' : ''}",signature="${sig}"`;
  return { method: methode, originalUrl: pad, rawBody: raw, body: body || {}, ip: '203.0.113.9', headers };
}
const publiek = ['https://www.w3.org/ns/activitystreams#Public'];

test('PAP, gedeelde inbox: de lokale volger van de afzender tekent, niet de eerste site', async () => {
  process.env.KLONKT_MODE = 'pap';
  const v = await AP.verifyRequest(verzoek({ body: { type: 'Create', actor: ZENDER, object: { type: 'Note', to: publiek } } }));
  assert.equal(v?.id, ZENDER);
  assert.deepEqual(getekend(ZENDER), ['volger']);
});

test('PAP, gedeelde inbox, geen volger: de gebruiker om wie het gaat tekent', async () => {
  process.env.KLONKT_MODE = 'pap';
  db.prepare("UPDATE ap_following SET status = 'pending' WHERE slug = 'volger'").run();
  try {
    const v = await AP.verifyRequest(verzoek({ body: { type: 'Follow', actor: ZENDER, object: ONS('genoemd') } }));
    assert.equal(v?.id, ZENDER);
    assert.deepEqual(getekend(ZENDER), ['genoemd']);
  } finally { db.prepare("UPDATE ap_following SET status = 'accepted' WHERE slug = 'volger'").run(); }
});

test('PAP, gedeelde inbox, niemand: er wordt NIET getekend', async () => {
  process.env.KLONKT_MODE = 'pap';
  db.prepare("UPDATE ap_following SET status = 'pending' WHERE slug = 'volger'").run();
  try {
    const v = await AP.verifyRequest(verzoek({ body: { type: 'Delete', actor: ZENDER, object: ZENDER, to: publiek } }));
    assert.equal(v, null, 'zonder handtekening krijgen we de sleutel niet, en dat is goed zo');
    assert.deepEqual(getekend(ZENDER), [], 'en niemand zette er zijn naam onder');
  } finally { db.prepare("UPDATE ap_following SET status = 'accepted' WHERE slug = 'volger'").run(); }
});

test('een gewone Klonkt valt bij niemand nog terug op de eerste site (Barts besluit)', async () => {
  db.prepare("UPDATE ap_following SET status = 'pending' WHERE slug = 'volger'").run();
  try {
    const v = await AP.verifyRequest(verzoek({ body: { type: 'Delete', actor: ZENDER, object: ZENDER, to: publiek } }));
    assert.equal(v?.id, ZENDER);
    assert.deepEqual(getekend(ZENDER), ['eerste']);
  } finally { db.prepare("UPDATE ap_following SET status = 'accepted' WHERE slug = 'volger'").run(); }
});

test('PAP, eigen inbox: de eigenaar van die inbox tekent', async () => {
  process.env.KLONKT_MODE = 'pap';
  const v = await AP.verifyRequest(verzoek({ pad: '/ap/users/genoemd/inbox', body: { type: 'Create', actor: ZENDER, object: { type: 'Note', to: [ONS('genoemd')] } } }));
  assert.equal(v?.id, ZENDER);
  assert.equal(getekend(ZENDER)[0], 'genoemd');
});

test('weigert de server de eerste ondertekenaar, dan nog één -- en niet meer', async () => {
  process.env.KLONKT_MODE = 'pap';
  weigert = 'volger';
  const v = await AP.verifyRequest(verzoek({ body: { type: 'Create', actor: ZENDER, object: { type: 'Note', to: [ONS('genoemd')] } } }));
  assert.equal(v?.id, ZENDER);
  assert.deepEqual(getekend(ZENDER), ['volger', 'genoemd']);
  tekenaars = [];
  weigert = 'volger';
  KC.clearActorKeyCache();
  db.prepare("INSERT INTO ap_following (slug, actor_uri, status) VALUES ('eerste', ?, 'accepted')").run(ZENDER);
  try {
    // Drie kandidaten (volger, eerste, genoemd); de eerste twee geweigerd.
    globalThis.__weigerOok = 'eerste';
    const stub = globalThis.fetch;
    globalThis.fetch = async (url, opts = {}) => {
      const sig = opts.headers && (opts.headers.Signature || opts.headers.signature);
      if (sig && sig.includes('/ap/users/eerste#')) { tekenaars.push({ url: String(url), wie: 'eerste' }); return new Response('forbidden', { status: 403 }); }
      return stub(url, opts);
    };
    const v2 = await AP.verifyRequest(verzoek({ body: { type: 'Create', actor: ZENDER, object: { type: 'Note', to: [ONS('genoemd')] } } }));
    globalThis.fetch = stub;
    assert.equal(v2, null);
    assert.deepEqual(getekend(ZENDER), ['volger', 'eerste'], 'twee pogingen, de derde niet');
  } finally { db.prepare("DELETE FROM ap_following WHERE slug = 'eerste'").run(); delete globalThis.__weigerOok; }
});

test('een GET op een note van ons: de eigenaar van die note tekent', async () => {
  process.env.KLONKT_MODE = 'pap';
  db.prepare("UPDATE ap_following SET status = 'pending' WHERE slug = 'volger'").run();
  db.prepare("INSERT INTO ap_outbox (id, site_slug, post_id, content) VALUES ('n-genoemd', 'genoemd', 'p1', '<p>x</p>')").run();
  try {
    const v = await AP.verifyRequest(verzoek({ methode: 'GET', pad: '/ap/notes/n-genoemd' }));
    assert.equal(v?.id, ZENDER);
    assert.deepEqual(getekend(ZENDER), ['genoemd']);
  } finally { db.prepare("UPDATE ap_following SET status = 'accepted' WHERE slug = 'volger'").run(); }
});

// ── Boosts en doorgestuurde antwoorden ────────────────────────────────

const BOOSTER = `${HOST}/users/booster`;
db.prepare("INSERT INTO ap_following (slug, actor_uri, status) VALUES ('volger', ?, 'accepted')").run(BOOSTER);
const boost = (object) => AP.handleInbox(
  { body: { id: `${BOOSTER}#b-${Math.random()}`, type: 'Announce', actor: BOOSTER, object, to: publiek }, headers: {}, ip: '203.0.113.9' },
  null, { id: BOOSTER },
);
const inFeed = (id, slug) => db.prepare('SELECT COUNT(*) AS n FROM ap_timeline WHERE id = ? AND slug = ?').get(id, slug).n;

test('PAP: een boost achter authorized fetch haalt de volger van de booster op', async () => {
  process.env.KLONKT_MODE = 'pap';
  const URL1 = `${HOST}/notes/geboost`;
  bronnen[URL1] = { id: URL1, type: 'Note', attributedTo: ZENDER, content: '<p>publiek</p>', to: publiek };
  await boost(URL1);
  assert.deepEqual(getekend(URL1), ['volger']);
  assert.equal(inFeed(URL1, 'volger'), 1);
});

test('PAP: ondertekend en niet publiek, en de volger hoort er niet bij: niet bewaard', async () => {
  process.env.KLONKT_MODE = 'pap';
  const VREEMDE = `${HOST}/users/vreemde`;   // volger volgt deze auteur niet
  const URL2 = `${HOST}/notes/alleen-volgers`;
  bronnen[URL2] = { id: URL2, type: 'Note', attributedTo: VREEMDE, content: '<p>niet voor jou</p>', to: [`${VREEMDE}/followers`] };
  await boost(URL2);
  assert.deepEqual(getekend(URL2), ['volger'], 'opgehaald als de volger');
  assert.equal(db.prepare('SELECT COUNT(*) AS n FROM ap_timeline WHERE id = ?').get(URL2).n, 0, 'maar nergens bewaard');
});

test('PAP: ondertekend voor volgers van een auteur die de volger volgt: telt, als een aflevering', async () => {
  process.env.KLONKT_MODE = 'pap';
  const URL3 = `${HOST}/notes/voor-volgers`;
  bronnen[URL3] = { id: URL3, type: 'Note', attributedTo: ZENDER, content: '<p>voor volgers</p>', to: [`${ZENDER}/followers`] };
  await boost(URL3);
  assert.deepEqual(getekend(URL3), ['volger']);
  assert.equal(db.prepare("SELECT COUNT(*) AS n FROM ap_timeline WHERE id = ? AND slug <> 'volger'").get(URL3).n, 0, 'bij niemand anders');
});

test('PAP: een doorgestuurd antwoord wordt opgehaald als wie de ouder in zijn feed heeft', async () => {
  process.env.KLONKT_MODE = 'pap';
  const OUDER = `${HOST}/notes/ouder`;
  db.prepare(`INSERT INTO ap_timeline (id, slug, author_uri, author_name, content, created_at) VALUES (?, 'volger', ?, 'Z', '<p>o</p>', '2026-12-14 09:00:00')`).run(OUDER, ZENDER);
  const AUTEUR = `${HOST}/users/schrijver`;
  const ANTWOORD = `${HOST}/notes/antwoord`;
  bronnen[ANTWOORD] = { id: ANTWOORD, type: 'Note', attributedTo: AUTEUR, inReplyTo: OUDER, content: '<p>a</p>', to: publiek };
  const act = { type: 'Create', actor: AUTEUR, object: { id: ANTWOORD, type: 'Note', attributedTo: AUTEUR, inReplyTo: OUDER, content: '<p>a</p>', to: publiek } };
  const status = await AP.handleInbox({ body: act, headers: { signature: 'x' }, ip: '203.0.113.9' }, null, { id: `${HOST}/users/doorstuurder` });
  assert.notEqual(status, 401);
  assert.deepEqual(getekend(ANTWOORD), ['volger']);
});

test('PAP: een doorgestuurd antwoord zonder eigenaar van de ouder wordt niet ondertekend', async () => {
  process.env.KLONKT_MODE = 'pap';
  // Een ouder die alleen in ap_seen_notes staat: bekend, maar van niemand.
  const OUDER = `${HOST}/notes/van-niemand`;
  db.prepare('INSERT INTO ap_seen_notes (uri) VALUES (?)').run(OUDER);
  const AUTEUR = `${HOST}/users/iemand`;
  const ANTWOORD = `${HOST}/notes/antwoord-2`;
  bronnen[ANTWOORD] = { id: ANTWOORD, type: 'Note', attributedTo: AUTEUR, inReplyTo: OUDER, content: '<p>a</p>', to: publiek };
  const act = { type: 'Create', actor: AUTEUR, object: { id: ANTWOORD, type: 'Note', attributedTo: AUTEUR, inReplyTo: OUDER, content: '<p>a</p>', to: publiek } };
  const status = await AP.handleInbox({ body: act, headers: { signature: 'x' }, ip: '203.0.113.9' }, null, { id: `${HOST}/users/doorstuurder` });
  assert.equal(status, 401);
  assert.deepEqual(getekend(ANTWOORD), []);
});

test('PAP: een gemist direct antwoord komt via doorsturen alsnog binnen (Barts vraag)', async () => {
  // genoemd plaatste n-genoemd; iemand antwoordt direct aan genoemd, de
  // aflevering is gemist, en een doorgestuurde kopie is de tweede kans.
  process.env.KLONKT_MODE = 'pap';
  const OUDER = 'https://klonkt.test/ap/notes/n-genoemd';
  const AUTEUR = `${HOST}/users/schrijver`;
  const ANTWOORD = `${HOST}/notes/direct-antwoord`;
  const note = { id: ANTWOORD, type: 'Note', attributedTo: AUTEUR, inReplyTo: OUDER, content: '<p>alleen voor jou</p>', to: [ONS('genoemd')], tag: [{ type: 'Mention', href: ONS('genoemd') }] };
  bronnen[ANTWOORD] = note;
  const status = await AP.handleInbox({ body: { type: 'Create', actor: AUTEUR, object: { ...note } }, headers: { signature: 'x' }, ip: '203.0.113.9' }, null, { id: `${HOST}/users/doorstuurder` });
  assert.deepEqual(getekend(ANTWOORD), ['genoemd'], 'opgehaald als de geadresseerde');
  assert.notEqual(status, 401, 'en niet weggegooid');
});

test('PAP: een direct antwoord aan een ander wordt niet verwerkt, ook al gaf de server het', async () => {
  process.env.KLONKT_MODE = 'pap';
  const OUDER = 'https://klonkt.test/ap/notes/n-genoemd';
  const AUTEUR = `${HOST}/users/schrijver2`;
  const ANTWOORD = `${HOST}/notes/direct-aan-ander`;
  const note = { id: ANTWOORD, type: 'Note', attributedTo: AUTEUR, inReplyTo: OUDER, content: '<p>niet voor genoemd</p>', to: [`${HOST}/users/iemand-anders`] };
  bronnen[ANTWOORD] = note;   // een lekkende server geeft het toch
  const status = await AP.handleInbox({ body: { type: 'Create', actor: AUTEUR, object: { ...note } }, headers: { signature: 'x' }, ip: '203.0.113.9' }, null, { id: `${HOST}/users/doorstuurder` });
  assert.deepEqual(getekend(ANTWOORD), ['genoemd']);
  assert.equal(status, 401, 'genoemd hoort niet bij het publiek, dus niets verwerkt');
});
