// Doorgestuurde activiteiten (shaer-s8k): een geldige handtekening van iemand
// anders dan de auteur is doorsturen, geen vervalsing. We geloven de bezorgde
// inhoud niet en halen het object bij de bron op.
//
// Deze tests dekken dereferenceForwarded via de echte handleInbox, met een
// gestubde fetch: het gaat om de BESLISSING (accepteren of weigeren) en om wat
// er wordt opgeslagen, niet om HTTP.
//
// Run: npm test

import { test } from 'node:test';
import assert from 'node:assert/strict';

process.env.DATABASE_PATH = ':memory:';
process.env.PUBLIC_BASE_URL = 'https://klonkt.test';

const dbMod = await import('../src/config/database.js');
const db = dbMod.default;
dbMod.initializeDatabase();
const AP = await import('../src/services/ActivityPubService.js');

db.prepare('INSERT INTO users (id, username, email, password_hash, role) VALUES (?,?,?,?,?)')
  .run('u1', 'u1', 'u1@test', 'x', 'god');
db.prepare('INSERT INTO sites (id, slug, title, owner_id) VALUES (?,?,?,?)').run('s1', 'me', 'Me', 'u1');

// IP-literals uit de documentatierange (TEST-NET-3): safeFetch doet dan GEEN
// DNS-lookup (zie assertPublicHost) en ze staan niet in de geblokkeerde ranges,
// dus de SSRF-preflight laat ze door en de gestubde fetch vangt het verzoek op.
// Met verzonnen hostnamen faalde de preflight en kwam het nooit tot ophalen.
const AUTEUR = 'https://203.0.113.10/users/anna';
const DOORSTUURDER = 'https://203.0.113.20/users/relay';
const NOTE_ID = 'https://203.0.113.10/notes/1';

// Wat de bron teruggeeft als we het object ophalen. Per test aan te passen.
let bron = null;
let opgehaald = [];
const echteFetch = globalThis.fetch;
globalThis.fetch = async (url, opts = {}) => {
  const u = String(url);
  opgehaald.push({ url: u, ondertekend: !!(opts.headers && (opts.headers.Signature || opts.headers.signature)) });
  if (u === NOTE_ID && bron) {
    return new Response(JSON.stringify(bron), { status: 200, headers: { 'content-type': 'application/activity+json' } });
  }
  return new Response('not found', { status: 404 });
};

// Een note die WIJ kennen: doorsturen gebeurt omdat wij in de thread zitten, en
// sinds shaer-drf dereferencen we alleen als inReplyTo daarheen wijst.
const ONZE_NOTE = 'https://203.0.113.10/notes/van-ons';
db.prepare(`INSERT OR IGNORE INTO ap_timeline (id, slug, author_uri, author_name, content, created_at)
            VALUES (?,?,?,?,?,?)`).run(ONZE_NOTE, 'me', AUTEUR, 'Anna', '<p>x</p>', '2026-08-06 09:00:00');

/** Een doorgestuurde Create: ondertekend door de doorstuurder, geschreven door de auteur. */
function doorgestuurd(objectOverride) {
  return {
    type: 'Create',
    actor: AUTEUR,
    object: objectOverride !== undefined ? objectOverride : {
      id: NOTE_ID, type: 'Note', attributedTo: AUTEUR, inReplyTo: ONZE_NOTE,
      content: '<p>BEZORGDE versie</p>', to: ['https://www.w3.org/ns/activitystreams#Public'],
    },
  };
}
const req = (body) => ({ body, headers: { signature: 'keyId="x",signature="y"' }, ip: '203.0.113.9' });
const alsDoorstuurder = { id: DOORSTUURDER };

test('doorgestuurde Create wordt geaccepteerd na ophalen bij de bron', async () => {
  bron = { id: NOTE_ID, type: 'Note', attributedTo: AUTEUR, inReplyTo: ONZE_NOTE, content: '<p>ECHTE versie</p>' };
  opgehaald = [];
  const act = doorgestuurd();
  const status = await AP.handleInbox(req(act), 'me', alsDoorstuurder);
  assert.notEqual(status, 401, 'een doorgestuurde reactie hoort niet meer geweigerd te worden');
  assert.ok(opgehaald.some((v) => v.url === NOTE_ID), 'het object hoort bij de bron opgehaald te zijn');
  // Wat telt: de OPGEHAALDE inhoud wordt gebruikt, niet wat de doorstuurder gaf.
  assert.match(act.object.content, /ECHTE versie/);
  assert.doesNotMatch(act.object.content, /BEZORGDE/);
});

test('een doorstuurder die de inhoud verdraait wint daar niets mee', async () => {
  // Hetzelfde echte id, maar de bezorgde payload liegt over de inhoud. De bron
  // is de waarheid; de payload wordt weggegooid.
  bron = { id: NOTE_ID, type: 'Note', attributedTo: AUTEUR, inReplyTo: ONZE_NOTE, content: '<p>ECHTE versie</p>' };
  const act = doorgestuurd({ id: NOTE_ID, type: 'Note', attributedTo: AUTEUR, inReplyTo: ONZE_NOTE, content: '<p>KOOP MIJN MUNTEN</p>' });
  await AP.handleInbox(req(act), 'me', alsDoorstuurder);
  assert.doesNotMatch(act.object.content, /MUNTEN/);
});

test('object op een ANDERE host dan de geclaimde actor wordt geweigerd', async () => {
  // Zonder deze ankereis wijst een doorsturer je naar een host die hij zelf
  // beheert, waar attributedTo alles kan beweren.
  bron = { id: 'https://203.0.113.66/notes/1', type: 'Note', attributedTo: AUTEUR, inReplyTo: ONZE_NOTE, content: '<p>x</p>' };
  const act = doorgestuurd({ id: 'https://203.0.113.66/notes/1', type: 'Note', attributedTo: AUTEUR, inReplyTo: ONZE_NOTE, content: '<p>x</p>' });
  const status = await AP.handleInbox(req(act), 'me', alsDoorstuurder);
  assert.equal(status, 401);
});

test('de bron die het object NIET aan de geclaimde actor toeschrijft → geweigerd', async () => {
  bron = { id: NOTE_ID, type: 'Note', attributedTo: 'https://203.0.113.10/users/iemandanders', content: '<p>x</p>' };
  const status = await AP.handleInbox(req(doorgestuurd()), 'me', alsDoorstuurder);
  assert.equal(status, 401);
});

test('bron onbereikbaar → geweigerd, geen twijfelgeval opgeslagen', async () => {
  bron = null;   // de stub geeft 404
  const status = await AP.handleInbox(req(doorgestuurd()), 'me', alsDoorstuurder);
  assert.equal(status, 401);
});

test('een doorgestuurde Delete blijft geweigerd', async () => {
  // Niet te dereferencen: het object is per definitie weg.
  bron = { id: NOTE_ID, type: 'Note', attributedTo: AUTEUR };
  const act = { type: 'Delete', actor: AUTEUR, object: NOTE_ID };
  const status = await AP.handleInbox(req(act), 'me', alsDoorstuurder);
  assert.equal(status, 401);
});

test('een ONGETEKENDE activiteit blijft geweigerd, ook met een geldig object', async () => {
  // Zonder bewijs van wie het bezorgde is er niets om op te bouwen; dan mag er
  // ook niet gedereferenced worden.
  bron = { id: NOTE_ID, type: 'Note', attributedTo: AUTEUR, content: '<p>x</p>' };
  opgehaald = [];
  const status = await AP.handleInbox({ body: doorgestuurd(), headers: {}, ip: '203.0.113.9' }, 'me', null);
  assert.equal(status, 401);
  assert.equal(opgehaald.some((v) => v.url === NOTE_ID), false, 'er hoort niet eens opgehaald te worden');
});

test('een object-id dat naar iets anders omleidt wordt geweigerd', async () => {
  // De bron geeft een ander id terug dan we opvroegen: dan weten we niet wat we
  // in handen hebben.
  bron = { id: 'https://203.0.113.10/notes/999', type: 'Note', attributedTo: AUTEUR, content: '<p>x</p>' };
  const status = await AP.handleInbox(req(doorgestuurd()), 'me', alsDoorstuurder);
  assert.equal(status, 401);
});

test('een antwoord op iets dat we NIET kennen wordt niet opgehaald', async () => {
  // De vernauwing uit shaer-drf. Zonder deze eis zijn claimedActor en object.id
  // allebei door de aanvaller gekozen en eist het host-anker alleen dat ze aan
  // elkaar gelijk zijn -- dan kan iedereen met een werkende actor ons naar elke
  // URL sturen.
  bron = { id: NOTE_ID, type: 'Note', attributedTo: AUTEUR, content: '<p>x</p>' };
  opgehaald = [];
  const act = doorgestuurd({
    id: NOTE_ID, type: 'Note', attributedTo: AUTEUR,
    inReplyTo: 'https://203.0.113.10/notes/kennen-we-niet', content: '<p>x</p>',
  });
  const status = await AP.handleInbox(req(act), 'me', alsDoorstuurder);
  assert.equal(status, 401);
  assert.equal(opgehaald.some((v) => v.url === NOTE_ID), false, 'er hoort niet eens opgehaald te worden');
});

test('zonder inReplyTo wordt er niets opgehaald', async () => {
  bron = { id: NOTE_ID, type: 'Note', attributedTo: AUTEUR, content: '<p>x</p>' };
  opgehaald = [];
  const act = doorgestuurd({ id: NOTE_ID, type: 'Note', attributedTo: AUTEUR, content: '<p>x</p>' });
  assert.equal(await AP.handleInbox(req(act), 'me', alsDoorstuurder), 401);
  assert.equal(opgehaald.some((v) => v.url === NOTE_ID), false);
});

test('de dereference haalt ONBETEKEND op als dat volstaat', async () => {
  // Anders kan een ander ons een ondertekend verzoek naar een adres van zijn
  // keuze laten sturen, met onze identiteit eronder.
  //
  // Eigen id: NOTE_ID is in een eerdere test mislukt en zit dus in de negatieve
  // cache -- die zou deze poging overslaan. Dat de test daarop stukliep, is het
  // bewijs dat de cache doet wat hij moet.
  const VERS = 'https://203.0.113.10/notes/vers';
  const stubOrig = globalThis.fetch;
  globalThis.fetch = async (url, opts = {}) => {
    if (String(url) === VERS) {
      opgehaald.push({ url: VERS, ondertekend: !!(opts.headers && (opts.headers.Signature || opts.headers.signature)) });
      return new Response(JSON.stringify({ id: VERS, type: 'Note', attributedTo: AUTEUR, inReplyTo: ONZE_NOTE, content: '<p>x</p>' }),
        { status: 200, headers: { 'content-type': 'application/activity+json' } });
    }
    return stubOrig(url, opts);
  };
  opgehaald = [];
  const act = doorgestuurd({ id: VERS, type: 'Note', attributedTo: AUTEUR, inReplyTo: ONZE_NOTE, content: '<p>y</p>' });
  const status = await AP.handleInbox(req(act), 'me', alsDoorstuurder);
  globalThis.fetch = stubOrig;
  assert.notEqual(status, 401);
  const pogingen = opgehaald.filter((v) => v.url === VERS);
  assert.equal(pogingen.length, 1, 'één poging');
  assert.equal(pogingen[0].ondertekend, false, 'en die was onbetekend');
});

test('een mislukte poging wordt onthouden, zodat een retry hem niet herhaalt', async () => {
  // Mastodon herhaalt dagenlang; zonder cache doet elke herhaling de fetch
  // opnieuw. De tweede bezorging hoort geen tweede fetch op te leveren.
  const MIS = 'https://203.0.113.10/notes/mislukt';
  bron = null;   // de stub geeft 404
  const act = () => doorgestuurd({ id: MIS, type: 'Note', attributedTo: AUTEUR, inReplyTo: ONZE_NOTE, content: '<p>x</p>' });
  opgehaald = [];
  assert.equal(await AP.handleInbox(req(act()), 'me', alsDoorstuurder), 401);
  const na1 = opgehaald.filter((v) => v.url === MIS).length;
  assert.ok(na1 >= 1, 'de eerste poging haalt wel op');
  opgehaald = [];
  assert.equal(await AP.handleInbox(req(act()), 'me', alsDoorstuurder), 401);
  assert.equal(opgehaald.filter((v) => v.url === MIS).length, 0, 'de tweede niet meer');
});

test('op de GEDEELDE inbox wordt de bron ook ondertekend opgehaald', async () => {
  // Doorstuurverkeer landt op /ap/inbox, want we adverteren een sharedInbox --
  // en daar is slugParam null. signedGetJson valt bij een lege slug terug op een
  // ONBETEKENDE GET, dus een bron in secure mode was langs deze weg helemaal niet
  // te dereferencen. Elke lokale actor is een geldige ondertekenaar, net als in
  // verifyRequest sinds shaer-afq.
  const GESLOTEN = 'https://203.0.113.10/notes/secure-mode';   // eigen id: buiten de negatieve cache
  const note = {
    id: GESLOTEN, type: 'Note', attributedTo: AUTEUR, inReplyTo: ONZE_NOTE,
    content: '<p>uit secure mode</p>', to: ['https://www.w3.org/ns/activitystreams#Public'],
  };
  const stub = globalThis.fetch;
  const pogingen = [];
  globalThis.fetch = async (url, opts = {}) => {
    if (String(url) !== GESLOTEN) return stub(url, opts);
    const ondertekend = !!(opts.headers && (opts.headers.Signature || opts.headers.signature));
    pogingen.push(ondertekend);
    return ondertekend
      ? new Response(JSON.stringify(note), { status: 200, headers: { 'content-type': 'application/activity+json' } })
      : new Response('unauthorized', { status: 401 });
  };
  const status = await AP.handleInbox(req(doorgestuurd(note)), null, alsDoorstuurder);
  globalThis.fetch = stub;
  assert.equal(status, 202, 'de doorgestuurde Create hoort geaccepteerd te worden');
  assert.deepEqual(pogingen, [false, true], 'eerst onbetekend, daarna pas ondertekend');
});

// ── shaer-hdyx: tekenen alleen op verzoek, en wat terugkomt telt ──────────

/** Een eigen bron per test: buiten de negatieve cache van eerdere tests. */
function bronMet(id, antwoord) {
  const stub = globalThis.fetch;
  const pogingen = [];
  globalThis.fetch = async (url, opts = {}) => {
    if (String(url) !== id) return stub(url, opts);
    const ondertekend = !!(opts.headers && (opts.headers.Signature || opts.headers.signature));
    pogingen.push(ondertekend);
    return antwoord(ondertekend);
  };
  return { pogingen, herstel: () => { globalThis.fetch = stub; } };
}
const json = (o) => new Response(JSON.stringify(o), { status: 200, headers: { 'content-type': 'application/activity+json' } });

test('een 404 wordt NIET ondertekend herhaald (shaer-hdyx)', async () => {
  // Tekenen helpt alleen als de bron erom vraagt. Wie een niet-bestaande URL
  // noemt, mag ons geen ondertekend verzoek laten sturen.
  const ID = 'https://203.0.113.10/notes/bestaat-niet';
  const b = bronMet(ID, () => new Response('not found', { status: 404 }));
  const act = doorgestuurd({ id: ID, type: 'Note', attributedTo: AUTEUR, inReplyTo: ONZE_NOTE, content: '<p>x</p>' });
  const status = await AP.handleInbox(req(act), null, alsDoorstuurder);
  b.herstel();
  assert.equal(status, 401);
  assert.deepEqual(b.pogingen, [false], 'één onbetekende poging, geen ondertekende');
});

test('een document met een ander id wordt NIET ondertekend herhaald', async () => {
  const ID = 'https://203.0.113.10/notes/ander-id';
  const b = bronMet(ID, () => json({ id: 'https://203.0.113.10/notes/iets-anders', type: 'Note', attributedTo: AUTEUR, inReplyTo: ONZE_NOTE }));
  const act = doorgestuurd({ id: ID, type: 'Note', attributedTo: AUTEUR, inReplyTo: ONZE_NOTE, content: '<p>x</p>' });
  assert.equal(await AP.handleInbox(req(act), null, alsDoorstuurder), 401);
  b.herstel();
  assert.deepEqual(b.pogingen, [false]);
});

test('een 403 vraagt wel om een handtekening', async () => {
  const ID = 'https://203.0.113.10/notes/verboden';
  const note = { id: ID, type: 'Note', attributedTo: AUTEUR, inReplyTo: ONZE_NOTE, content: '<p>x</p>', to: ['https://www.w3.org/ns/activitystreams#Public'] };
  const b = bronMet(ID, (ondertekend) => (ondertekend ? json(note) : new Response('forbidden', { status: 403 })));
  const status = await AP.handleInbox(req(doorgestuurd(note)), null, alsDoorstuurder);
  b.herstel();
  assert.equal(status, 202);
  assert.deepEqual(b.pogingen, [false, true]);
});

test('de bron die zegt dat het GEEN antwoord op ons is → geweigerd', async () => {
  // De afzender beweert inReplyTo = een note van ons, en dat liet de poort door.
  // De bron is de waarheid, ook daarover.
  const ID = 'https://203.0.113.10/notes/elders-antwoord';
  const b = bronMet(ID, () => json({ id: ID, type: 'Note', attributedTo: AUTEUR, inReplyTo: 'https://203.0.113.10/notes/iets-van-een-ander', content: '<p>x</p>' }));
  const act = doorgestuurd({ id: ID, type: 'Note', attributedTo: AUTEUR, inReplyTo: ONZE_NOTE, content: '<p>x</p>' });
  assert.equal(await AP.handleInbox(req(act), 'me', alsDoorstuurder), 401);
  b.herstel();
  // En zonder inReplyTo in de bron evenmin.
  const ID2 = 'https://203.0.113.10/notes/geen-antwoord';
  const b2 = bronMet(ID2, () => json({ id: ID2, type: 'Note', attributedTo: AUTEUR, content: '<p>x</p>' }));
  const act2 = doorgestuurd({ id: ID2, type: 'Note', attributedTo: AUTEUR, inReplyTo: ONZE_NOTE, content: '<p>x</p>' });
  assert.equal(await AP.handleInbox(req(act2), 'me', alsDoorstuurder), 401);
  b2.herstel();
});

test('het budget geldt per rijstrook: een vloed maakt alleen zijn eigen strook op', async () => {
  const { _derefBudgetForTests: budget } = await import('../src/services/ap-inbox.js');
  budget.reset();
  const BRON = 'https://203.0.113.40';
  const auteur = `${BRON}/users/bea`;
  const opgevraagd = [];
  const stub = globalThis.fetch;
  globalThis.fetch = async (url, opts = {}) => {
    const u = String(url);
    if (!u.startsWith(BRON + '/notes/')) return stub(url, opts);
    opgevraagd.push(u);
    return json({ id: u, type: 'Note', attributedTo: auteur, inReplyTo: ONZE_NOTE, content: '<p>x</p>', to: ['https://www.w3.org/ns/activitystreams#Public'] });
  };
  const act = (n) => ({ type: 'Create', actor: auteur, object: { id: `${BRON}/notes/${n}`, type: 'Note', attributedTo: auteur, inReplyTo: ONZE_NOTE, content: '<p>x</p>' } });
  const vloed = { id: 'https://203.0.113.50/users/vloed' };
  for (let n = 0; n < budget.max; n++) assert.equal(await AP.handleInbox(req(act(`v${n}`)), null, vloed), 202);
  const voor = opgevraagd.length;
  assert.equal(await AP.handleInbox(req(act('te-veel')), null, vloed), 429, 'over budget: probeer het later');
  assert.equal(opgevraagd.length, voor, 'en er is niets opgehaald');
  // Een andere doorstuurder naar dezelfde bron-host merkt er niets van.
  assert.equal(await AP.handleInbox(req(act('ander')), null, { id: 'https://203.0.113.60/users/echt' }), 202);
  globalThis.fetch = stub;
  budget.reset();
});

test.after(() => { globalThis.fetch = echteFetch; });
