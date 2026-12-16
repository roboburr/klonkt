// Een bewerking of verwijdering hoort bij IEDEREEN te komen die het antwoord
// kreeg, en daar ook echt iets te doen (shaer-gr8l).
//
// Nagemeten op 476b2fe9: van een antwoord aan drie mensen ging de verwijdering
// naar een. En een Klonkt die een bericht ONTVING deed met een Delete of Update
// daarvan niets: die takken raakten ap_mentions niet aan.
import { test, beforeEach } from 'node:test';
import assert from 'node:assert/strict';

process.env.DATABASE_PATH = ':memory:';
process.env.PUBLIC_BASE_URL = 'https://test.example';
process.env.AP_ALLOW_HOSTS = [0, 1, 2, 3].map((n) => `203.0.113.${100 + n}`).join(',');   // nooit echt bezocht

const dbMod = await import('../src/config/database.js');
const db = dbMod.default;
console.log = () => {}; console.warn = () => {};
dbMod.initializeDatabase();
const M = await import('../src/services/ActivityPubService.js');
const AP = M.default;

const PUBLIC = 'https://www.w3.org/ns/activitystreams#Public';
for (const [i, slug] of [[1, 'kid'], [2, 'oma']]) {
  db.prepare('INSERT INTO users (id, username, email, password_hash, role) VALUES (?,?,?,?,?)').run(`u${i}`, slug, `${slug}@t`, 'x', i === 1 ? 'god' : 'user');
  db.prepare('INSERT INTO sites (id, slug, title, owner_id, is_primary) VALUES (?,?,?,?,?)').run(`s${i}`, slug, slug, `u${i}`, i === 1 ? 1 : 0);
}
const site = db.prepare("SELECT * FROM sites WHERE slug = 'kid'").get();
const user = db.prepare("SELECT * FROM users WHERE id = 'u1'").get();
const OMA = 'https://test.example/ap/users/oma';
const VOLGERS = 'https://test.example/ap/users/kid/followers';

const P = (n) => `https://203.0.113.${100 + n}/users/p${n}`;   // p0 schrijft de ouder, p3 is volger
const OUDER = 'https://203.0.113.100/n/1';
let post = [];
let weg = new Set();
globalThis.fetch = async (url, o = {}) => {
  const u = String(url);
  if ((o.method || 'GET') === 'POST') { post.push({ a: JSON.parse(o.body), wie: u.split('/').at(-2) }); return new Response('', { status: 202 }); }
  const doc = u === OUDER ? { id: u, type: 'Note', attributedTo: P(0), content: '<p>ouder</p>', to: [PUBLIC] }
    : [0, 1, 2, 3].map(P).includes(u) && !weg.has(u) ? { id: u, type: 'Person', preferredUsername: u.split('/').pop(), inbox: `${u}/inbox` } : null;
  return doc ? new Response(JSON.stringify(doc), { status: 200, headers: { 'content-type': 'application/activity+json' } }) : new Response('', { status: 404 });
};
db.prepare('INSERT INTO ap_followers (slug, actor_uri, inbox) VALUES (?,?,?)').run('kid', P(3), `${P(3)}/inbox`);
beforeEach(() => { post = []; weg = new Set(); });

const doe = async (activiteit) => { const r = await AP.ingestOutboxActivity(site, user, activiteit); assert.ok(r.status < 300, `${r.status} ${r.error || ''}`); return r; };
const stuur = (object) => doe({ type: 'Create', object: { type: 'Note', inReplyTo: OUDER, ...object } });
const naar = (type) => [...new Set(post.filter((p) => p.a.type === type).map((p) => p.wie))].sort();
const openbaar = (tekst) => stuur({ content: `<p>${tekst}</p>`, to: [VOLGERS], cc: [PUBLIC], tag: [0, 1, 2].map((n) => ({ type: 'Mention', href: P(n) })) });
const prive = (tekst, to = [0, 1, 2].map(P)) => stuur({ content: `<p>${tekst}</p>`, to });
const bewerk = (url, tekst) => doe({ type: 'Update', object: { id: url, type: 'Note', content: `<p>${tekst}</p>` } });
const wis = (url) => doe({ type: 'Delete', object: url });

test('openbaar antwoord aan drie: bewerken en verwijderen bereikt alle drie, en de volgers', async () => {
  const { url } = await openbaar('een');
  assert.deepEqual(naar('Create'), ['p0', 'p1', 'p2', 'p3']);
  await bewerk(url, 'anders');
  assert.deepEqual(naar('Update'), ['p0', 'p1', 'p2', 'p3']);
  await wis(url);
  assert.deepEqual(naar('Delete'), ['p0', 'p1', 'p2', 'p3']);
});

test('privé aan drie: verwijderen bereikt alle drie, en NIET de volgers', async () => {
  const { url } = await prive('twee');
  await bewerk(url, 'anders');
  assert.deepEqual(naar('Update'), ['p0', 'p1', 'p2']);
  await wis(url);
  assert.deepEqual(naar('Delete'), ['p0', 'p1', 'p2'], 'een volger hoeft niet te weten dat er een bericht was');
  const del = post.find((p) => p.a.type === 'Delete').a;
  assert.deepEqual([...del.to].sort(), [0, 1, 2].map(P).sort());
  assert.ok(!JSON.stringify(del).includes(PUBLIC));
});

test('is iemands profiel even onbereikbaar, dan gaat de verwijdering toch naar zijn inbox', async () => {
  for (const maak of [openbaar, prive]) {
    post = [];
    weg = new Set();
    const { url } = await maak(`drie ${maak.name}`);
    weg = new Set([P(1), P(2)]);
    await wis(url);
    assert.ok(['p0', 'p1', 'p2'].every((p) => naar('Delete').includes(p)), `${maak.name}: ${naar('Delete')}`);
  }
});

test('een rij van voor deze kolom: de genoemden komen uit de tekst', async () => {
  const { url } = await openbaar('oud');
  db.prepare('UPDATE ap_outbox SET reached = NULL WHERE id = ?').run(url.split('/').pop());
  await wis(url);
  assert.deepEqual(naar('Delete'), ['p0', 'p1', 'p2', 'p3']);
});

// ── Aan de ontvangende kant ──

const bijOma = () => db.prepare("SELECT content, help_request FROM ap_mentions WHERE slug = 'oma'").all();

test('een ontvangen bericht volgt een bewerking en een verwijdering', async () => {
  const { url } = await prive('kom je eten', [OMA]);
  assert.equal(bijOma().length, 1);
  await bewerk(url, 'kom je morgen eten');
  assert.match(bijOma()[0].content, /morgen/);
  await wis(url);
  assert.equal(bijOma().length, 0);
});

test('alleen de schrijver zelf: een ander kan het niet weghalen of veranderen', async () => {
  const { url } = await prive('van mij', [OMA]);
  for (const a of [{ type: 'Delete', object: url }, { type: 'Update', object: { id: url, type: 'Note', attributedTo: P(1), content: '<p>gekaapt</p>' } }]) {
    await AP.handleInbox({ body: { ...a, id: `${P(1)}#x`, actor: P(1) }, ip: 'x', protocol: 'https', get: () => 'test.example', headers: {} }, 'oma', { id: P(1) });
  }
  assert.equal(bijOma().length, 1);
  assert.match(bijOma()[0].content, /van mij/);
  await wis(url);
});

test('een hulpvraag blijft bij de guardian staan, ook als hij gewist wordt', async () => {
  const r = await doe({ type: 'Create', object: { type: 'Note', content: '<p>help</p>', to: [OMA], 'shaer:helpRequest': true } });
  await wis(r.url);
  assert.equal(bijOma().filter((m) => m.help_request).length, 1);
});
