// De genoemden bewerken van een antwoord dat al verstuurd is (shaer-4mo).
//
// Een bewerking hergebruikte altijd de oude vermeldingen. Nu telt wat de client
// meestuurt, met dezelfde regel als bij een nieuw antwoord: geen tag-veld laat
// alles zoals het was, een lege lijst is niemand. Wie erbij komt krijgt het
// antwoord als nieuw; wie het al had, krijgt de bewerking.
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
const bewerk = (url, tekst, extra = {}) => doe({ type: 'Update', object: { id: url, type: 'Note', content: `<p>${tekst}</p>`, ...extra } });
const wis = (url) => doe({ type: 'Delete', object: url });


const note = (url) => AP.buildNote('https://test.example', site, db.prepare('SELECT * FROM ap_outbox WHERE id = ?').get(url.split('/').pop()), { isReply: true });
const genoemd = (url) => note(url).tag.filter((t) => t.type === 'Mention').map((t) => t.href.split('/').pop()).sort();
const M1 = (...n) => ({ tag: n.map((i) => ({ type: 'Mention', href: P(i) })) });

test('iemand erbij en iemand eruit', async () => {
  const { url } = await stuur({ content: '<p>een</p>', to: [VOLGERS], cc: [PUBLIC], ...M1(0, 1) });
  post = [];
  await bewerk(url, 'anders', M1(0, 2));
  assert.deepEqual(genoemd(url), ['p0', 'p2']);
  assert.deepEqual(naar('Create'), ['p2'], 'nieuw: als een nieuw antwoord');
  assert.deepEqual(naar('Update'), ['p0', 'p1', 'p3'], 'wie het had krijgt de bewerking, ook wie eruit ging');
  assert.equal(post.find((p) => p.a.type === 'Create').a.object.id, url);
  post = [];
  await wis(url);
  assert.deepEqual(naar('Delete'), ['p0', 'p1', 'p2', 'p3'], 'en wie het ooit kreeg krijgt de verwijdering');
});

test('geen tag-veld laat de genoemden staan, een lege lijst haalt ze weg', async () => {
  const { url } = await stuur({ content: '<p>twee</p>', to: [VOLGERS], cc: [PUBLIC], ...M1(0, 1) });
  await bewerk(url, 'nog eens');
  assert.deepEqual(genoemd(url), ['p0', 'p1']);
  await bewerk(url, 'niemand', { tag: [] });
  assert.deepEqual(genoemd(url), []);
  assert.deepEqual(note(url).to, [PUBLIC]);
});

test('besloten en niemand meer genoemd: naar de volgers, niet openbaar', async () => {
  const { url } = await stuur({ content: '<p>drie</p>', to: [VOLGERS], cc: [], ...M1(0) });
  await bewerk(url, 'stil', { tag: [] });
  assert.ok(!JSON.stringify(note(url)).includes(PUBLIC));
});

test('wie in de tekst staat wordt niet nog eens vooraan genoemd, en een link wordt niet dubbel', async () => {
  const { url } = await stuur({ content: '<p>vier</p>', to: [VOLGERS], cc: [PUBLIC], ...M1(0) });
  // Een client stuurt terug wat hij las: de vermelding als link, met een hashtag.
  db.prepare("UPDATE ap_outbox SET content = '<p>x</p>' WHERE id = ?").run(url.split('/').pop());
  const f = globalThis.fetch;
  globalThis.fetch = async (u, o) => (String(u).includes('/.well-known/webfinger')
    ? new Response(JSON.stringify({ links: [{ rel: 'self', type: 'application/activity+json', href: P(1) }] }), { status: 200, headers: { 'content-type': 'application/jrd+json' } }) : f(u, o));
  try {
    await bewerk(url, 'vraag <a href="https://203.0.113.101/@p1">@p1@203.0.113.101</a> eens <a href="https://test.example/tag/ja" class="mention hashtag">#ja</a>', M1(0, 1));
  } finally { globalThis.fetch = f; }
  const c = note(url).content;
  assert.deepEqual(genoemd(url), ['p0', 'p1']);
  assert.equal(c.match(/@p1@/g).length, 1, c);
  assert.ok(!/<a\b[^>]*>(?:(?!<\/a>).)*<a\b/.test(c), `geen link in een link: ${c}`);
  assert.equal(c.match(/#ja/g).length, 1, c);
});

test('een privé-antwoord houdt zijn ontvangers, en noemt ze niet dubbel', async () => {
  const { url } = await stuur({ content: '<p>hoi @p1@203.0.113.101</p>', source: { content: 'hoi @p1@203.0.113.101' }, to: [P(0), P(1)] });
  const voor = note(url).to;
  await bewerk(url, 'dag @p1@203.0.113.101', M1(2));
  assert.deepEqual(note(url).to, voor, 'wie het kreeg, kreeg het');
  assert.deepEqual(genoemd(url), ['p0', 'p1']);
  assert.equal(note(url).content.match(/@p1@/g).length, 1, note(url).content);
  assert.deepEqual(naar('Update'), ['p0', 'p1']);
});

test('het draadje toont een eigen bewerking meteen, met wie er genoemd wordt', async () => {
  const { url } = await stuur({ content: '<p>vijf</p>', to: [VOLGERS], cc: [PUBLIC], ...M1(0) });
  const f = globalThis.fetch;
  globalThis.fetch = async (u, o) => (String(u) === OUDER && (o?.method || 'GET') === 'GET'
    ? new Response(JSON.stringify({ id: OUDER, type: 'Note', attributedTo: P(0), content: '<p>ouder</p>', to: [PUBLIC], replies: { type: 'Collection', items: [url] } }), { status: 200, headers: { 'content-type': 'application/activity+json' } }) : f(u, o));
  try {
    assert.match((await M.getThread('kid', OUDER)).notes[0].content, /vijf/);
    await bewerk(url, 'zes', M1(0, 1));
    const n = (await M.getThread('kid', OUDER)).notes[0];
    assert.match(n.content, /zes/);
    assert.deepEqual(n.tag.filter((t) => t.type === 'Mention').map((t) => t.href).sort(), [P(0), P(1)].sort());
    await wis(url);
  } finally { globalThis.fetch = f; }
});

test('de webeditor krijgt de genoemden vooraan mee, en stuurt ze terug', async () => {
  const { url } = await stuur({ content: '<p>zeven</p>', to: [VOLGERS], cc: [PUBLIC], ...M1(0, 1) });
  const rij = M.listOutbox('kid').find((r) => r.id === url.split('/').pop());
  assert.deepEqual(rij.mentions.map((m) => m.uri), [P(0), P(1)]);
  assert.ok(rij.mentions.every((m) => /^@p\d@203/.test(m.handle)));
  await M.deliverOutboxUpdate(site, rij.id, 'acht', { mentions: rij.mentions.slice(1) });
  assert.deepEqual(genoemd(url), ['p1']);
  const dm = await stuur({ content: '<p>dm</p>', to: [P(0)] });
  assert.equal(M.listOutbox('kid').find((r) => r.id === dm.url.split('/').pop()).mentions, null, 'een bericht heeft vaste ontvangers');
});
