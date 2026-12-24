// Een volgverzoek dat blijft hangen (shaer-jyon). Op boiert.eu stonden tien van
// de 56 gevolgde accounts op 'pending': drie hadden ons allang aangenomen, en
// van een paar was het verzoek nooit aangekomen. Wat hier vastligt: een
// bezorgde post geldt als aangenomen (en alleen als het niet anders kan),
// opnieuw versturen houdt Uitgelicht heel, en opgeven laat een spoor na.
import { test, after, beforeEach } from 'node:test';
import assert from 'node:assert/strict';

process.env.DATABASE_PATH = ':memory:';
const BASE = 'https://klonkt.test';
process.env.PUBLIC_BASE_URL = BASE;

const { default: db, initializeDatabase } = await import('../src/config/database.js');
initializeDatabase();
const { default: AP, followDelivery, listSentFollowRequests, resendFollowRequest, retractFollowRequest } = await import('../src/services/ActivityPubService.js');

// IP-literals: safeFetch slaat dan de DNS-lookup over en de stub vangt de rest.
const ZIJ = 'https://203.0.113.10/users/zij';
db.prepare("INSERT INTO users (id, username, email, password_hash, role) VALUES ('u1','u1','u1@t','x','god')").run();
let teller = 0;
const site = () => {
  const slug = `s${++teller}`;
  db.prepare('INSERT INTO sites (id, slug, title, owner_id, is_public) VALUES (?,?,?,?,1)').run(slug, slug, slug, 'u1');
  return db.prepare('SELECT * FROM sites WHERE id = ?').get(slug);
};

let bezorgd = [], status = 202;
const echteFetch = globalThis.fetch;
globalThis.fetch = async (url, opts) => {
  if (String(url).startsWith('http://127.0.0.1:')) return echteFetch(url, opts);
  if (opts?.method === 'POST') { bezorgd.push(JSON.parse(opts.body)); return new Response(null, { status }); }
  const id = String(url).split('#')[0];
  return new Response(JSON.stringify({ id, type: 'Person', preferredUsername: 'zij', inbox: `${id}/inbox` }),
    { status: 200, headers: { 'content-type': 'application/activity+json' } });
};
after(() => { globalThis.fetch = echteFetch; });
beforeEach(() => { bezorgd = []; status = 202; db.exec('DELETE FROM ap_following; DELETE FROM ap_delivery'); });

const rij = (s) => db.prepare('SELECT * FROM ap_following WHERE slug = ? AND actor_uri = ?').get(s.slug, ZIJ);
// Alsof het verzoek al een tijdje loopt; anders geldt opnieuw versturen als dubbele klik.
const volg = async (s) => {
  await AP.followActor(s, ZIJ);
  const oud = `${BASE}/ap/users/${s.slug}#follow-1785509145863-${s.slug}`;
  db.prepare('UPDATE ap_following SET follow_id = ? WHERE slug = ?').run(oud, s.slug);
  bezorgd = [];
  return oud;
};
const inbox = (body, slug, wie = ZIJ) => AP.handleInbox({ body, headers: {}, get: () => undefined, socket: {} }, slug, { id: wie });
let n = 0;
const post = (extra = {}, envelop = {}) => {
  const id = `${ZIJ}/post/${++n}`;
  return { id: `${id}#create`, type: 'Create', actor: ZIJ, ...envelop,
    object: { id, type: 'Note', attributedTo: ZIJ, content: '<p>hoi</p>', to: ['https://www.w3.org/ns/activitystreams#Public'], cc: [`${ZIJ}/followers`], ...extra } };
};

test('een bezorgde post zet een openstaand verzoek op aangenomen', async () => {
  const s = site(); await volg(s);
  await inbox(post(), null);
  assert.equal(rij(s).status, 'accepted');
  assert.deepEqual(listSentFollowRequests(s.slug), []);
});

test('een post die om een andere reden kwam bewijst niets', async () => {
  const s = site(); await volg(s);
  const wij = `${BASE}/ap/users/${s.slug}`;
  const redenen = {
    vermelding: post({ tag: [{ type: 'Mention', href: wij, name: '@wij' }] }),
    geadresseerd: post({ cc: [wij] }),
    envelop: post({}, { cc: [wij] }),
    citaat: post({ quoteUrl: `${BASE}/ap/notes/van-ons` }),
    antwoord: post({ inReplyTo: 'https://203.0.113.20/post/1' }),
    prive: post({ to: ['https://203.0.113.20/users/x'], cc: [] }),
  };
  for (const [reden, act] of Object.entries(redenen)) {
    await inbox(act, null);
    assert.equal(rij(s).status, 'pending', reden);
  }
  await inbox(post(), null, 'https://203.0.113.20/users/doorstuurder');
  assert.equal(rij(s).status, 'pending', 'doorgestuurd door een ander');
});

test('op de gedeelde inbox telt het alleen als er maar één kandidaat is', async () => {
  const a = site(), b = site();
  await volg(a); await volg(b);
  db.prepare("UPDATE ap_following SET status = 'accepted' WHERE slug = ?").run(b.slug);
  await inbox(post(), null);
  assert.equal(rij(a).status, 'pending', 'de buurman volgt hem al, dus het kan voor hem zijn');
  await inbox(post(), a.slug);
  assert.equal(rij(a).status, 'accepted', 'in de eigen inbox is er geen twijfel');
});

test('opnieuw versturen: nieuw id, zelfde rij, Uitgelicht blijft', async () => {
  const s = site(); const oud = await volg(s);
  db.prepare('UPDATE ap_following SET auto_boost = 1 WHERE slug = ?').run(s.slug);
  const uitkomst = await resendFollowRequest(s, ZIJ);
  const r = rij(s);
  assert.deepEqual(uitkomst, { status: 202, id: r.follow_id, delivery: 'sent' });
  assert.notEqual(r.follow_id, oud);
  assert.deepEqual([r.status, r.auto_boost], ['pending', 1]);
  assert.deepEqual(bezorgd.map((a) => [a.type, a.id, a.object]), [['Follow', r.follow_id, ZIJ]]);
  // Een dubbele klik stuurt niets extra.
  assert.equal((await resendFollowRequest(s, ZIJ)).status, 202);
  assert.equal(bezorgd.length, 1);
  assert.equal(rij(s).follow_id, r.follow_id);
});

test('een antwoord op het eerste id telt ook na opnieuw versturen', async () => {
  const s = site(); const oud = await volg(s);
  await resendFollowRequest(s, ZIJ);
  const antwoord = (type, id, wie = ZIJ) => inbox({ id: `${wie}/antwoord/${++n}`, type, actor: wie,
    object: { id, type: 'Follow', actor: `${BASE}/ap/users/${s.slug}`, object: ZIJ } }, null, wie);
  await antwoord('Accept', oud, 'https://203.0.113.20/users/vreemde');
  assert.equal(rij(s).status, 'pending', 'alleen wie gevolgd wordt mag aannemen');
  await antwoord('Accept', oud);
  assert.deepEqual([rij(s).status, rij(s).follow_id], ['accepted', oud], 'dit id kent de ander, dus een Undo gebruikt het ook');

  const t = site(); const eerste = await volg(t);
  await resendFollowRequest(t, ZIJ);
  await inbox({ id: `${ZIJ}/nee`, type: 'Reject', actor: ZIJ, object: { id: eerste, type: 'Follow', actor: `${BASE}/ap/users/${t.slug}`, object: ZIJ } }, null);
  assert.equal(rij(t), undefined);
});

test('een ingetrokken verzoek komt niet terug door een laat antwoord', async () => {
  const s = site(); const oud = await volg(s);
  await retractFollowRequest(s, ZIJ, oud);
  await AP.followActor(s, ZIJ);
  await inbox({ id: `${ZIJ}/laat`, type: 'Accept', actor: ZIJ, object: { id: oud, type: 'Follow', actor: `${BASE}/ap/users/${s.slug}`, object: ZIJ } }, null);
  assert.equal(rij(s).status, 'pending');
});

test('een Klonkt die volgers zelf goedkeurt ziet een herhaald verzoek één keer', async () => {
  const G = await import('../src/services/guardianship/index.js');
  const vraag = (s, id) => inbox({ id, type: 'Follow', actor: ZIJ, object: `${BASE}/ap/users/${s.slug}` }, s.slug);
  const trekIn = (s, id) => inbox({ id: `${id}/undo`, type: 'Undo', actor: ZIJ, object: { id, type: 'Follow', actor: ZIJ, object: `${BASE}/ap/users/${s.slug}` } }, s.slug);
  const eigenaar = site(), kind = site();
  db.prepare('UPDATE sites SET approve_followers = 1 WHERE id = ?').run(eigenaar.id);
  db.prepare(`INSERT INTO ap_guardianships (slug, role, other_uri, status, created_at)
              VALUES (?, 'ward', 'https://203.0.113.30/users/voogd', 'accepted', CURRENT_TIMESTAMP)`).run(kind.slug);
  for (const s of [eigenaar, kind]) {
    const [een, twee] = [`${ZIJ}#een-${s.slug}`, `${ZIJ}#twee-${s.slug}`];
    await vraag(s, een); await vraag(s, twee);
    const lijst = G.follows.listForWard(s.slug);
    assert.deepEqual(lijst.map((f) => f.id), [een]);
    bezorgd = [];
    await AP.acceptGatedFollow(lijst[0]);
    assert.equal(bezorgd.find((a) => a.type === 'Accept').object.id, twee, 'het antwoord gaat naar het laatste verzoek');
    await trekIn(s, twee);
    assert.deepEqual(G.follows.listForWard(s.slug), [], 'en het laatste id trekt het in');
  }
});

test('na vijf dagen opgeven staat dat erbij, en opnieuw versturen wist het', async () => {
  const s = site(); const oud = await volg(s);
  status = 500;
  db.prepare("INSERT INTO ap_delivery (slug, inbox, host, body, attempts, created_at) VALUES (?,?,?,?,8,datetime('now','-6 days'))")
    .run(s.slug, `${ZIJ}/inbox`, '203.0.113.10', JSON.stringify({ id: oud, type: 'Follow', object: ZIJ }));
  await AP.processDeliveryQueue();
  assert.ok(rij(s).follow_failed_at);
  assert.equal(db.prepare('SELECT COUNT(*) c FROM ap_delivery').get().c, 0);

  assert.equal((await resendFollowRequest(s, ZIJ)).delivery, 'queued');
  assert.equal(rij(s).follow_failed_at, null);
  const eerste = rij(s).follow_id;
  const wachtrij = () => db.prepare('SELECT body FROM ap_delivery').all().map((r) => JSON.parse(r.body).id);
  assert.deepEqual(wachtrij(), [eerste]);
  // Nog eens, terwijl het vorige wacht: één verzoek in de rij, het nieuwste.
  const later = eerste.replace(/#follow-\d+/, '#follow-1785509145863');
  db.prepare('UPDATE ap_following SET follow_id = ?').run(later);
  db.prepare("UPDATE ap_delivery SET body = json_set(body, '$.id', ?)").run(later);
  await resendFollowRequest(s, ZIJ);
  assert.deepEqual(wachtrij(), [rij(s).follow_id]);
});

test('is het intussen een ward, dan gaat het langs de guardians', async () => {
  const s = site(); const oud = await volg(s);
  db.prepare(`INSERT INTO ap_guardianships (slug, role, other_uri, status, created_at)
              VALUES (?, 'ward', 'https://203.0.113.30/users/voogd', 'accepted', CURRENT_TIMESTAMP)`).run(s.slug);
  const r = await resendFollowRequest(s, ZIJ);
  assert.equal(r.held, true);
  assert.equal(rij(s).follow_id, oud);
  assert.equal(bezorgd.filter((a) => a.type === 'Follow').length, 0);
});

test('wat niet openstaat, is niet opnieuw te versturen', async () => {
  const s = site();
  assert.equal((await resendFollowRequest(s, ZIJ)).status, 404);
  assert.equal((await resendFollowRequest(s, undefined)).status, 400);
  await volg(s);
  db.prepare("UPDATE ap_following SET status = 'accepted'").run();
  assert.equal((await resendFollowRequest(s, ZIJ)).status, 404);
  assert.equal(bezorgd.length, 0);
});

test('de app kan het ook: opnieuw versturen, en zien hoe het ermee staat', async () => {
  const s = site(); const oud = await volg(s);
  const eigenaar = db.prepare("SELECT * FROM users WHERE id = 'u1'").get();
  const stuur = (user = eigenaar) => AP.ingestOutboxActivity(s, user, { type: 'Follow', 'shaer:resendFollowRequest': true, object: ZIJ });
  assert.equal((await stuur({ ...eigenaar, id: 'u2' })).error, 'follow_request_owner_required');
  assert.equal(rij(s).follow_id, oud);
  const r = await stuur();
  assert.deepEqual([r.status, r.state, r.id], [202, 'awaiting_recipient', rij(s).follow_id]);
  assert.notEqual(r.id, oud);
  assert.deepEqual(bezorgd.map((a) => a.type), ['Follow']);
  // Zonder de vlag blijft een Follow op een openstaand verzoek stil, zoals altijd.
  bezorgd = [];
  assert.equal((await AP.ingestOutboxActivity(s, eigenaar, { type: 'Follow', object: ZIJ })).state, 'awaiting_recipient');
  assert.deepEqual(bezorgd, []);

  const stand = () => followDelivery(listSentFollowRequests(s.slug)[0]);
  assert.equal(stand(), 'sent');
  db.prepare('INSERT INTO ap_delivery (slug, inbox, body) VALUES (?,?,?)').run(s.slug, `${ZIJ}/inbox`, JSON.stringify({ id: rij(s).follow_id, type: 'Follow' }));
  assert.equal(stand(), 'waiting');
  db.prepare('UPDATE ap_following SET follow_failed_at = CURRENT_TIMESTAMP').run();
  assert.equal(stand(), 'failed');
  db.prepare("UPDATE ap_following SET status = 'accepted'").run();
  assert.deepEqual([(await stuur()).status, (await stuur()).error], [404, 'sent_follow_request_not_found']);
});

test('Connect toont de stand en de knop, en meldt het in de taal van de lezer', async () => {
  const s = site(); await volg(s);
  const express = (await import('express')).default;
  const router = (await import('../src/routes/posts.js')).default;
  const app = express();
  app.use(express.urlencoded({ extended: true }));
  app.use((req, res, next) => {
    req.session = { user: { id: 'u1', role: 'god', username: 'u1' }, lang: 'en' };
    res.locals.site = s; res.locals.siteUrlBase = '';
    next();
  });
  app.use('/', router);
  const server = app.listen(0); server.unref();
  const url = `http://127.0.0.1:${server.address().port}`;
  const pagina = async () => (await (await fetch(`${url}/connect`)).text());
  const verstuur = async () => {
    const r = await fetch(`${url}/sent-follow-requests/resend`, { method: 'POST', redirect: 'manual', body: new URLSearchParams({ actor_uri: ZIJ }) });
    assert.equal(r.status, 303);
    return new URL(r.headers.get('location'), url).searchParams;
  };
  assert.match(await pagina(), /Sent on 31 juli 2026[\s\S]*Send again[\s\S]*Retract/);
  db.prepare('UPDATE ap_following SET follow_failed_at = CURRENT_TIMESTAMP').run();
  assert.match(await pagina(), /Not delivered: their server/);
  assert.equal((await verstuur()).get('success'), 'Follow request sent again');
  assert.doesNotMatch(await pagina(), /Not delivered/);
  db.prepare("INSERT INTO ap_delivery (slug, inbox, body) VALUES (?,?,?)").run(s.slug, `${ZIJ}/inbox`, JSON.stringify({ id: rij(s).follow_id, type: 'Follow' }));
  assert.match(await pagina(), /Not delivered yet: we keep trying/);

  db.prepare("UPDATE ap_following SET status = 'accepted'").run();
  assert.equal((await verstuur()).get('error'), 'The request could not be sent again');
});
