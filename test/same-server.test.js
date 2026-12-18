// Meer mensen op één server (shaer-wy1c, shaer-3pa).
//
// Een gewoon antwoord kwam bij een mede-gebruiker nooit aan: deliverReply haalde
// de gedeelde inbox van de eigen server uit de lijst om geen dubbele van
// zichzelf te krijgen, en dat is ook de inbox van alle anderen daar. En onder de
// post stond het antwoord op naam van de schrijver van die POST.
//
// Barts besluit (16-12): de interne lus blijft, en ONDERTEKENT. Alleen het
// netwerk valt weg; de ontvanger controleert zoals altijd.
import { test } from 'node:test';
import assert from 'node:assert/strict';

process.env.DATABASE_PATH = ':memory:';
process.env.PUBLIC_BASE_URL = 'https://test.example';

const dbMod = await import('../src/config/database.js');
const db = dbMod.default;
console.log = () => {}; console.warn = () => {};
dbMod.initializeDatabase();
const M = await import('../src/services/ActivityPubService.js');
const AP = M.default;

const BASE = 'https://test.example';
const PUBLIC = 'https://www.w3.org/ns/activitystreams#Public';
const uri = (slug) => `${BASE}/ap/users/${slug}`;
const opHetNet = [];
globalThis.fetch = async (u) => { opHetNet.push(String(u)); return new Response('', { status: 404 }); };

const MODES = ['', 'pap'];
for (const modus of MODES) {
  const p = modus || 'gewoon';
  const N = (n) => `${p}${n}`;
  for (const n of ['kid', 'oma', 'opa']) {
    db.prepare('INSERT INTO users (id, username, email, password_hash, role) VALUES (?,?,?,?,?)').run(`u-${N(n)}`, N(n), `${N(n)}@t`, 'x', 'user');
    db.prepare('INSERT INTO sites (id, slug, title, owner_id, is_primary) VALUES (?,?,?,?,0)').run(`s-${N(n)}`, N(n), `Titel ${n}`, `u-${N(n)}`);
  }
  const site = (n) => db.prepare('SELECT * FROM sites WHERE slug = ?').get(N(n));
  const post = (id, n) => db.prepare(`INSERT INTO posts (id, site_id, slug, author_id, title, content, excerpt, status, type, language, created_at, updated_at, published_at)
    VALUES (?,?,?,?,'','<p>post</p>','','published','post','nl','2026-12-01T09:00:00Z','2026-12-01T09:00:00Z','2026-12-01T09:00:00Z')`).run(id, `s-${N(n)}`, id, `u-${N(n)}`);
  post(`${p}-oma`, 'oma'); post(`${p}-kid`, 'kid');
  const user = db.prepare('SELECT * FROM users WHERE id = ?').get(`u-${N('kid')}`);
  const doe = async (a) => {
    process.env.KLONKT_MODE = modus;
    const r = await AP.ingestOutboxActivity(site('kid'), user, a);
    assert.ok(r.status < 300, `${r.status} ${r.error || ''}`);
    return r;
  };
  const antwoord = (op, tekst, o = {}) => doe({ type: 'Create', object: { type: 'Note', inReplyTo: `${BASE}/ap/notes/${op}`, content: `<p>${tekst}</p>`, to: [`${uri(N('kid'))}/followers`], cc: [PUBLIC], ...o } });
  const bijPost = (id) => db.prepare("SELECT actor_uri, content, visibility FROM ap_interactions WHERE kind = 'reply' AND post_id = ?").all(id);
  const genoemd = (n) => db.prepare('SELECT content FROM ap_mentions WHERE slug = ?').all(N(n));
  const tag = (...n) => ({ tag: n.map((x) => ({ type: 'Mention', href: uri(N(x)) })) });

  test(`${p}: een antwoord komt aan, volgt een bewerking en verdwijnt bij verwijderen`, async () => {
    const { url } = await antwoord(`${p}-oma`, 'mooi');
    assert.deepEqual(bijPost(`${p}-oma`).map((r) => r.actor_uri), [uri(N('kid'))]);
    await doe({ type: 'Update', object: { id: url, type: 'Note', content: '<p>prachtig</p>' } });
    assert.match(bijPost(`${p}-oma`)[0].content, /prachtig/);
    await doe({ type: 'Delete', object: url });
    assert.equal(bijPost(`${p}-oma`).length, 0);
  });

  test(`${p}: friends komt ook aan, als besloten`, async () => {
    const { url } = await antwoord(`${p}-oma`, 'onder ons', { cc: [] });
    assert.equal(bijPost(`${p}-oma`)[0].visibility, 'followers');
    await doe({ type: 'Delete', object: url });
  });

  test(`${p}: wie genoemd wordt hoort het ook, naast de schrijver van de post`, async () => {
    const { url } = await antwoord(`${p}-oma`, 'zie opa', tag('oma', 'opa'));
    assert.equal(bijPost(`${p}-oma`).length, 1);
    assert.equal(genoemd('opa').length, 1);
    assert.equal(genoemd('oma').length, 0, 'oma heeft het al als antwoord op haar post');
    await doe({ type: 'Delete', object: url });
    assert.equal(genoemd('opa').length, 0);
  });

  test(`${p}: een antwoord op je eigen post staat er één keer, en wie je noemt hoort het`, async () => {
    const { url } = await antwoord(`${p}-kid`, 'nog iets', tag('opa'));
    assert.equal(bijPost(`${p}-kid`).length, 0, 'van jezelf: het staat al in je verzonden antwoorden');
    assert.equal(genoemd('opa').length, 1);
    const { total } = M.getInteractions(`${p}-kid`, BASE, site('kid'));
    assert.equal(total, 1);
    await doe({ type: 'Delete', object: url });
  });

  test(`${p}: onder de post staat wie het schreef, één keer`, async () => {
    const { url, id } = await antwoord(`${p}-oma`, 'van mij');
    const kijk = () => { const g = M.getInteractions(`${p}-oma`, BASE, site('oma')); return (g.thread || g.nodes || g.replies || []).map((n) => [n.noteId, n.mine, n.actor_handle, n.actor_name]); };
    assert.deepEqual(kijk().map((n) => n.slice(0, 3)), [[url, false, `@${N('kid')}@test.example`]]);
    assert.deepEqual(M.getReplyUris(BASE, `${p}-oma`), [url], 'ook in de lijst voor andere servers maar één keer');
    // Een antwoord van vóór deze fix: nooit bezorgd, wel verzonden.
    db.prepare("DELETE FROM ap_interactions WHERE object_uri = ?").run(url);
    assert.deepEqual(kijk(), [[url, false, `@${N('kid')}@test.example`, 'Titel kid']]);
    await doe({ type: 'Delete', object: url });
    assert.equal(id.length, 36);
  });

  test(`${p}: de lus ondertekent, en de ontvanger controleert`, async () => {
    process.env.KLONKT_MODE = modus;
    const a = { type: 'Create', id: `${BASE}/x#create`, actor: uri(N('kid')), object: { id: `${BASE}/ap/notes/nep`, type: 'Note', attributedTo: uri(N('kid')), content: '<p>nep</p>', to: [uri(N('oma'))], tag: [{ type: 'Mention', href: uri(N('oma')) }] } };
    const kaal = await AP.handleInbox({ method: 'POST', originalUrl: `/ap/users/${N('oma')}/inbox`, body: a, rawBody: Buffer.from(JSON.stringify(a)), ip: 'loopback', protocol: 'https', get: () => 'test.example', headers: {} }, N('oma'));
    assert.equal(kaal, 401, 'zonder handtekening komt er niets binnen, ook niet van dichtbij');
    // De sleutel waarmee opa tekent hoort niet bij kid: opa kan niet voor kid spreken.
    const opa = M.getOrCreateKeys(N('opa'));
    assert.equal(await M.deliver(`${uri(N('oma'))}/inbox`, a, `${uri(N('kid'))}#main-key`, opa.private_pem), 401);
    assert.equal(await M.deliver(`${uri(N('oma'))}/inbox`, a, `${uri(N('opa'))}#main-key`, opa.private_pem), 401, 'opa als opa, over een bericht van kid');
    assert.equal(genoemd('oma').length, 0);
    const kid = M.getOrCreateKeys(N('kid'));
    assert.ok(await M.deliver(`${uri(N('oma'))}/inbox`, a, `${uri(N('kid'))}#main-key`, kid.private_pem) < 300);
    assert.equal(genoemd('oma').length, 1);
  });
}

test('er ging niets het net op', () => {
  assert.deepEqual(opHetNet.filter((u) => u.startsWith(BASE)), []);
});

test('een Klonkt met één gebruiker bezorgt zijn antwoord niet bij zichzelf', async () => {
  process.env.KLONKT_MODE = '';
  db.pragma('foreign_keys = OFF');
  db.prepare("DELETE FROM sites WHERE slug <> 'gewoonkid'").run();
  const user = db.prepare("SELECT * FROM users WHERE id = 'u-gewoonkid'").get();
  const r = await AP.ingestOutboxActivity(db.prepare("SELECT * FROM sites").get(), user, { type: 'Create', object: { type: 'Note', inReplyTo: `${BASE}/ap/notes/gewoon-kid`, content: '<p>solo</p>', to: [`${uri('gewoonkid')}/followers`], cc: [PUBLIC] } });
  assert.equal(r.status, 201);
  assert.equal(JSON.parse(db.prepare('SELECT reached FROM ap_outbox WHERE id = ?').get(r.id).reached || '[]').length, 0);
});
