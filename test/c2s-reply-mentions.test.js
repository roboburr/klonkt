// Een C2S-antwoord houdt ALLE mentions die de client stuurde (Robins melding,
// 26-8). Dat deed het niet: de inname gaf deliverReply geen `mentions` mee, en
// dat betekent daar "oud gedrag -- noem alleen de auteur van de ouder". Wie er
// drie stuurde zag er dus een gepubliceerd worden.
//
// Getoetst op wat er de deur uit gaat: de Mention-tags op de note, want dat is
// wat de ontvangende kant leest.
import { test } from 'node:test';
import assert from 'node:assert/strict';

process.env.DATABASE_PATH = ':memory:';
process.env.PUBLIC_BASE_URL = 'https://test.example';
process.env.AP_ALLOW_HOSTS = '203.0.113.90';   // een testadres, nooit echt bezocht

const dbMod = await import('../src/config/database.js');
const db = dbMod.default;
{ const stil = console.log; console.log = () => {}; try { dbMod.initializeDatabase(); } finally { console.log = stil; } }
const APmod = await import('../src/services/ActivityPubService.js');
const AP = APmod.default;

db.prepare('INSERT INTO users (id, username, email, password_hash, role) VALUES (?,?,?,?,?)')
  .run('u1', 'robin', 'u1@t', 'x', 'god');
db.prepare('INSERT INTO sites (id, slug, title, owner_id, is_primary) VALUES (?,?,?,?,1)').run('s1', 'kid', 'kid', 'u1');
const site = db.prepare('SELECT * FROM sites WHERE slug = ?').get('kid');
const user = db.prepare('SELECT * FROM users WHERE id = ?').get('u1');

// De ouder waarop geantwoord wordt: een eigen post, zodat er geen netwerk aan
// te pas komt. resolveRemoteNote leest die rechtstreeks uit de databank.
db.prepare(`INSERT INTO posts (id, site_id, slug, author_id, title, content, excerpt, status, type, language, created_at, updated_at, published_at)
            VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?)`)
  .run('p1', 's1', 'de-post', 'u1', '', '<p>de ouder</p>', '', 'published', 'post', 'nl',
    '2026-08-26T09:00:00Z', '2026-08-26T09:00:00Z', '2026-08-26T09:00:00Z');

const OUDER = 'https://test.example/ap/notes/p1';
const BART = 'https://pruts.nl/ap/users/bart';
const ESMEE = 'https://boiert.eu/users/esmee';

async function antwoord(tags, { cc = ['https://www.w3.org/ns/activitystreams#Public'] } = {}) {
  const r = await AP.ingestOutboxActivity(site, user, {
    type: 'Create',
    object: {
      type: 'Note',
      inReplyTo: OUDER,
      content: '<p>ja, mee eens</p>',
      source: { content: 'ja, mee eens', mediaType: 'text/plain' },
      to: [`https://test.example/ap/users/kid/followers`],
      cc,
      ...(tags ? { tag: tags } : {}),
    },
  });
  assert.equal(r.status, 201, `het antwoord hoort te landen, kreeg ${r.status} ${r.error || ''}`);
  const rij = db.prepare('SELECT * FROM ap_outbox WHERE id = ?').get(r.id);
  return AP.buildNote('https://test.example', site, rij, { isReply: true });
}

const mentionsVan = (note) => (note.tag || []).filter((t) => t.type === 'Mention').map((t) => t.href).sort();

test('drie meegestuurde mentions worden er drie, niet een', async () => {
  const note = await antwoord([
    { type: 'Mention', href: AP.actorId('https://test.example', 'kid'), name: '@kid@test.example' },
    { type: 'Mention', href: BART, name: '@bart@pruts.nl' },
    { type: 'Mention', href: ESMEE, name: '@esmee@boiert.eu' },
  ]);
  // De ouder is hier een EIGEN post, en jezelf noem je nooit (shaer-shjv):
  // kid valt af, de andere twee blijven.
  assert.deepEqual(mentionsVan(note), [ESMEE, BART].sort(),
    'de andere genoemden staan als Mention op de note, jijzelf niet');
});

test('een dubbele mention telt een keer, en een raar adres telt niet mee', async () => {
  const note = await antwoord([
    { type: 'Mention', href: BART, name: '@bart@pruts.nl' },
    { type: 'Mention', href: BART, name: '@bart@pruts.nl' },   // dezelfde
    { type: 'Mention', href: 'javascript:alert(1)', name: '@stout' },
    { type: 'Hashtag', href: 'https://pruts.nl/tags/muziek', name: '#muziek' },
  ]);
  assert.deepEqual(mentionsVan(note), [BART], 'ontdubbeld, en alleen echte Mentions met een http-adres');
});

test('zonder tags blijft het oude gedrag: de auteur van de ouder -- behalve als jij dat bent', async () => {
  // Een client die geen tags kent hoort niet stil zonder mentions te eindigen;
  // maar op je eigen post is de ouder-auteur jijzelf, en die noem je niet
  // (shaer-shjv: een video-antwoord was zo niets dan je eigen handle).
  const note = await antwoord(null);
  assert.deepEqual(mentionsVan(note), [], 'geen mention van jezelf');
  assert.ok(!String(note.content).includes('@kid@test.example'), 'ook niet in de tekst');
});

// ── De genoemden bewerken in Shaer ────────────────────────────────────
const PUBLIC = 'https://www.w3.org/ns/activitystreams#Public';

// Een ouder van een ANDER, zonder netwerk: een antwoord dat wij al kennen.
const ANDER = 'https://203.0.113.90/users/ander';
const VREEMD = 'https://203.0.113.90/notes/1';
const echteFetch = globalThis.fetch;
const DOCS = {
  [VREEMD]: { id: VREEMD, type: 'Note', attributedTo: ANDER, content: '<p>hoi</p>', to: [PUBLIC] },
  [ANDER]: { id: ANDER, type: 'Person', preferredUsername: 'ander', url: 'https://203.0.113.90/@ander', inbox: `${ANDER}/inbox` },
  'https://203.0.113.90/ap/users/1157': { id: 'https://203.0.113.90/ap/users/1157', type: 'Person', preferredUsername: 'cas', url: 'https://203.0.113.90/@cas', inbox: 'https://203.0.113.90/ap/users/1157/inbox' },
};
const metNet = async (fn) => {
  globalThis.fetch = async (u) => (DOCS[String(u)]
    ? new Response(JSON.stringify(DOCS[String(u)]), { status: 200, headers: { 'content-type': 'application/activity+json' } })
    : new Response('', { status: 404 }));
  try { return await fn(); } finally { globalThis.fetch = echteFetch; }
};
async function opVreemd(object) {
  const r = await AP.ingestOutboxActivity(site, user, { type: 'Create', object: { type: 'Note', inReplyTo: VREEMD, ...object } });
  assert.equal(r.status, 201, `kreeg ${r.status} ${r.error || ''}`);
  return AP.buildNote('https://test.example', site, db.prepare('SELECT * FROM ap_outbox WHERE id = ?').get(r.id), { isReply: true });
}
const VOLGERS = 'https://test.example/ap/users/kid/followers';

test('een uitdrukkelijk lege tag-lijst noemt niemand, ook de auteur niet', () => metNet(async () => {
  const note = await opVreemd({ content: '<p>leeg</p>', to: [VOLGERS], cc: [PUBLIC], tag: [] });
  assert.deepEqual(mentionsVan(note), []);
  const oud = await opVreemd({ content: '<p>zonder tag</p>', to: [VOLGERS], cc: [PUBLIC] });
  assert.deepEqual(mentionsVan(oud), [ANDER], 'geen tag-veld blijft: de auteur van de ouder');
}));

test('een friends-antwoord zonder geadresseerde gaat nooit naar Public', () => metNet(async () => {
  const note = await opVreemd({ content: '<p>besloten</p>', to: [VOLGERS], cc: [], tag: [] });
  assert.ok(![...note.to, ...note.cc].includes(PUBLIC), `to ${note.to} cc ${note.cc}`);
  assert.ok([...note.to, ...note.cc].includes(VOLGERS));
}));

test('een genoemde krijgt zijn profielpagina als link en zijn echte naam', () => metNet(async () => {
  const note = await opVreemd({ content: '<p>link</p>', to: [VOLGERS], cc: [PUBLIC], tag: [
    { type: 'Mention', href: ANDER, name: '@ander@203.0.113.90' },
    { type: 'Mention', href: 'https://203.0.113.90/ap/users/1157' },
  ] });
  assert.match(note.content, /href="https:\/\/203\.0\.113\.90\/@ander" class="u-url mention"/);
  assert.match(note.content, /href="https:\/\/203\.0\.113\.90\/@cas"[^>]*>@cas@203\.0\.113\.90</, 'niet @1157');
}));

test('alleen aan genoemden: wie in de tekst staat wordt daar genoemd, niet nog eens vooraan', () => metNet(async () => {
  const note = await opVreemd({
    content: '<p>vraag het @cas@203.0.113.90 eens</p>',
    source: { content: 'vraag het @cas@203.0.113.90 eens', mediaType: 'text/plain' },
    to: [ANDER, 'https://203.0.113.90/ap/users/1157'],
  });
  assert.deepEqual([...note.to].sort(), ['https://203.0.113.90/ap/users/1157', ANDER].sort());
  assert.deepEqual(note.cc, []);
  assert.equal(note.inReplyTo, VREEMD);
  assert.deepEqual(mentionsVan(note), ['https://203.0.113.90/ap/users/1157', ANDER].sort(), 'allebei genoemd');
  assert.equal(note.content.match(/@cas@/g).length, 1, note.content);
  assert.ok(!note.content.includes('@1157@'), 'niet ook nog als actor-nummer vooraan');
  assert.match(note.content, /vraag het <a [^>]*data-actor="[^"]*\/1157"[^>]*>@cas@203\.0\.113\.90<\/a> eens/, 'een link, midden in de zin');
  assert.match(note.content, /^<p><a [^>]*data-actor="[^"]*\/ander"/, 'de ander staat vooraan');
}));

test('ook via het web: alle chips weg op een friends-antwoord is niet openbaar', () => metNet(async () => {
  // De web-balk kon dit al sturen: mentions [] met visibility friends.
  const r = await APmod.deliverReply(site, {
    postId: 'p1', postSlug: 'de-post', parent: { actor_uri: ANDER, object_uri: VREEMD },
    text: 'alleen voor vrienden', mentions: [], visibility: 'friends',
  });
  const note = AP.buildNote('https://test.example', site, db.prepare('SELECT * FROM ap_outbox WHERE id = ?').get(r.id), { isReply: true });
  assert.ok(![...note.to, ...note.cc].includes(PUBLIC), `to ${note.to} cc ${note.cc}`);
}));

test('linkInlineRecipients: grenzen van een handle, en alleen ontvangers', async () => {
  const { linkInlineRecipients } = await import('../src/services/guardianship/delivery.js');
  const p = [{ uri: 'u:anna', handles: ['@anna@a.nl'] }, { uri: 'u:ben', handles: ['@ben@b.nl', '@12@b.nl'] }];
  const f = (t) => { const r = linkInlineRecipients(t, p, (x) => `[${x.uri}]`); return [r.html, [...r.genoemd]]; };
  assert.deepEqual(f('dag @Anna@a.nl.'), ['dag [u:anna].', ['u:anna']], 'hoofdletters, en de punt van de zin blijft');
  assert.deepEqual(f('@anna@a.nl.com en x@anna@a.nl'), ['@anna@a.nl.com en x@anna@a.nl', []], 'een andere host, of midden in een woord');
  assert.deepEqual(f('(@12@b.nl) en @cas@c.nl'), ['([u:ben]) en @cas@c.nl', ['u:ben']], 'cas krijgt het niet, dus geen link');
});
