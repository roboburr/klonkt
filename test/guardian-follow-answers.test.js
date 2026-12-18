// Een guardian antwoordt op een volgverzoek, en dat antwoord DOET iets (shaer-hyak).
//
// De knoppen Approve en Reject in de app gaven 404 "no_such_offer": de outbox
// kende alleen adopties. Een ja van een guardian elders op wat een kind wil
// volgen kwam aan en werd niet gelezen. En de web-PWA kende op de uitgaande
// route geen verzoeken van een kind op een andere server. Vier ingangen, elk met
// een eigen telling; nu een (AP.answerFollowRequest).
//
// De toetsen hierboven in de rij (follow-gating, guardian-follow-queues) waren al
// die tijd groen: ze riepen de telling rechtstreeks aan, en niet de weg ernaartoe.
import { test, after, beforeEach } from 'node:test';
import assert from 'node:assert/strict';

process.env.DATABASE_PATH = ':memory:';
process.env.PUBLIC_BASE_URL = 'https://klonkt.test';

const dbMod = await import('../src/config/database.js');
const db = dbMod.default;
dbMod.initializeDatabase();
const AP = (await import('../src/services/ActivityPubService.js')).default;
const G = await import('../src/services/guardianship/index.js');
const R = await import('../src/services/guardianship/relations.js');

const hier = (slug) => `https://klonkt.test/ap/users/${slug}`;
// IP-literal: safeFetch slaat de DNS-lookup over en de stub vangt de rest.
const elders = (naam) => `https://203.0.113.80/u/${naam}`;

const bezorgd = [];
const echteFetch = globalThis.fetch;
globalThis.fetch = async (url, opts = {}) => {
  const u = String(url);
  if (opts.method === 'POST') {
    bezorgd.push({ naar: u, activiteit: JSON.parse(opts.body) });
    return new Response('', { status: 202 });
  }
  return new Response(JSON.stringify({
    id: u, type: 'Person', preferredUsername: u.split('/').pop(), inbox: `${u}/inbox`,
  }), { status: 200, headers: { 'content-type': 'application/activity+json' } });
};
after(() => { globalThis.fetch = echteFetch; });
beforeEach(() => { bezorgd.length = 0; });

db.prepare("INSERT INTO users (id, username, email, password_hash, role) VALUES ('u1','u1','u1@t','x','god')").run();
const user = db.prepare('SELECT * FROM users').get();
let n = 0;
const site = (slug) => {
  db.prepare('INSERT INTO sites (id, slug, title, owner_id, is_public) VALUES (?,?,?,?,1)').run(`s${++n}`, slug, slug, 'u1');
  return db.prepare('SELECT * FROM sites WHERE slug = ?').get(slug);
};
const mum = site('mum');
const dad = site('dad');
const vreemde = site('vreemde');
const bewaakt = (ward, ...guardians) => {
  for (const g of guardians) {
    R.commitGuardianForWard(ward, g);
    if (g.startsWith('https://klonkt.test/')) R.commitWardForGuardian(g.split('/').pop(), hier(ward), { handle: `@${ward}@klonkt.test` });
  }
};
const kid = site('kid');
bewaakt('kid', hier('mum'), hier('dad'));

const antwoord = (wie, type, id) => AP.ingestOutboxActivity(wie, user, { type, object: id });
const inkomend = (id, ward = 'kid', wie = elders('anna')) => G.follows.recordPending(ward, {
  id, follower: wie, inbox: `${wie}/inbox`, activity: { id, type: 'Follow', actor: wie, object: hier(ward) },
});
const uitgaand = (id, ward = 'kid', doel = elders('band')) => G.outgoing.recordPending(ward, { id, target: doel, inbox: `${doel}/inbox`, handle: '@band@elders.test' });
const volgt = (slug, wie) => !!db.prepare('SELECT 1 FROM ap_followers WHERE slug = ? AND actor_uri = ?').get(slug, wie);
const verstuurd = (type) => bezorgd.filter((b) => b.activiteit.type === type);

// ── De wachtrij ─────────────────────────────────────────────────────────

test('wat een kind op dezelfde server wil volgen staat bij zijn guardian', () => {
  uitgaand('q-1');
  const lees = (wie) => G.outgoingFollowsCollection(`${hier(wie)}/q`, wie, hier(wie)).orderedItems;
  const it = lees('mum').find((x) => x.id === 'q-1');
  assert.ok(it, 'hier stond niets: het kind wachtte op iemand die het nooit zag');
  assert.equal(it.actor, hier('kid'), 'het KIND is de volger, niet de guardian die leest');
  assert.equal(it['shaer:target'], elders('band'));
  assert.equal(it['shaer:guardianCount'], 2);
  assert.equal(it['shaer:threshold'], 1);
  assert.equal(it['shaer:myVote'], false);
  assert.equal(lees('kid').find((x) => x.id === 'q-1').actor, hier('kid'), 'en het kind zelf leest hetzelfde');
  assert.ok(!lees('vreemde').some((x) => x.id === 'q-1'), 'verder niemand');
  G.outgoing.remove('q-1');
});

// ── De app (C2S) ────────────────────────────────────────────────────────

test('app: Approve laat een volger binnen', async () => {
  inkomend('in-ja');
  const r = await antwoord(mum, 'Accept', 'in-ja');
  assert.equal(r.status, 202, JSON.stringify(r));
  assert.equal(r['shaer:outcome'], 'approved');
  assert.ok(volgt('kid', elders('anna')));
  assert.equal(verstuurd('Accept').length, 1, 'en de volger hoort het');
  assert.equal(verstuurd('Accept')[0].activiteit.actor, hier('kid'), 'van het kind, niet van de guardian');
  assert.equal(G.follows.getPending('in-ja'), undefined);
});

test('app: Reject houdt hem buiten', async () => {
  inkomend('in-nee', 'kid', elders('boris'));
  const r = await antwoord(dad, 'Reject', 'in-nee');
  assert.equal(r.status, 202);
  assert.equal(r['shaer:outcome'], 'rejected');
  assert.ok(!volgt('kid', elders('boris')));
  assert.equal(verstuurd('Reject').length, 1);
});

test('app: Approve op wat het kind vroeg stuurt de Follow van het KIND de deur uit', async () => {
  uitgaand('uit-ja');
  const r = await antwoord(mum, 'Accept', 'uit-ja');
  assert.equal(r.status, 202, JSON.stringify(r));
  assert.equal(r['shaer:outcome'], 'approved');
  assert.equal(verstuurd('Follow').length, 1);
  assert.equal(verstuurd('Follow')[0].activiteit.actor, hier('kid'));
  assert.equal(verstuurd('Follow')[0].activiteit.object, elders('band'));
});

test('app: Reject daarop verstuurt niets', async () => {
  uitgaand('uit-nee', 'kid', elders('gokken'));
  const r = await antwoord(mum, 'Reject', 'uit-nee');
  assert.equal(r['shaer:outcome'], 'rejected');
  assert.equal(bezorgd.length, 0, 'niemand hoeft te horen dat een kind naar hem vroeg');
});

test('app: te laat is geen succes', async () => {
  // Mum zei nee; zegt dad nu ja, dan mag hij niet denken dat het ja werd.
  const r = await antwoord(dad, 'Accept', 'uit-nee');
  assert.deepEqual([r.status, r.error], [409, 'already_decided']);
  assert.equal(bezorgd.length, 0);
});

test('app: wie geen guardian is beslist niet, ook het kind zelf niet', async () => {
  inkomend('in-niet', 'kid', elders('carla'));
  uitgaand('uit-niet', 'kid', elders('dirk'));
  for (const wie of [vreemde, kid]) {
    for (const id of ['in-niet', 'uit-niet']) {
      const r = await antwoord(wie, 'Accept', id);
      assert.deepEqual([r.status, r.error], [403, 'not_a_guardian'], `${wie.slug} ${id}`);
    }
  }
  assert.ok(!volgt('kid', elders('carla')));
  assert.equal(bezorgd.length, 0);
});

test('app: bij drie guardians wacht een ja op de volgende', async () => {
  site('kid3');
  bewaakt('kid3', hier('mum'), hier('dad'), elders('oma'));
  uitgaand('uit-3', 'kid3', elders('koor'));
  assert.equal((await antwoord(mum, 'Accept', 'uit-3'))['shaer:outcome'], 'waiting');
  assert.equal(bezorgd.length, 0);
  assert.equal((await antwoord(mum, 'Accept', 'uit-3'))['shaer:outcome'], 'waiting', 'twee keer tikken is een stem');
  assert.equal((await antwoord(dad, 'Accept', 'uit-3'))['shaer:outcome'], 'approved');
  assert.equal(verstuurd('Follow').length, 1);
});

test('app: een onbekend id valt door naar wat er altijd al stond', async () => {
  const r = await antwoord(mum, 'Accept', 'https://elders.test/iets');
  assert.deepEqual([r.status, r.error], [404, 'no_such_offer']);
});

test('app: een gewone eigenaarspoort wordt hier niet geclaimd', async () => {
  // approve_followers op een account zonder guardians heeft zijn eigen weg.
  G.follows.recordPending('vreemde', { id: 'eig', follower: elders('eva'), inbox: `${elders('eva')}/inbox`, quorum: 'owner' });
  const r = await antwoord(vreemde, 'Accept', 'eig');
  assert.deepEqual([r.status, r.error], [404, 'no_such_offer']);
  assert.ok(G.follows.getPending('eig'));
});

// ── Een kind op een andere server ───────────────────────────────────────

for (const richting of ['incoming', 'outgoing']) {
  test(`een kind elders (${richting}): het antwoord gaat naar zijn server`, async () => {
    const ward = elders('neefje');
    G.follows.recordReview('mum', {
      id: `rev-${richting}`, wardUri: ward, wardInbox: `${ward}/inbox`, direction: richting,
      follower: richting === 'outgoing' ? ward : elders('anna'), target: elders('band'),
    });
    const r = await antwoord(mum, 'Accept', `rev-${richting}`);
    assert.equal(r.status, 202);
    assert.equal(bezorgd.length, 1);
    assert.equal(bezorgd[0].naar, `${ward}/inbox`);
    assert.equal(bezorgd[0].activiteit['shaer:followApproval'], true);
    assert.equal(G.follows.getReview('mum', `rev-${richting}`), undefined, 'en de kaart is weg');
  });
}

// ── Een guardian op een andere server ───────────────────────────────────

test('een ja van een guardian elders telt, in beide richtingen', async () => {
  const oma = elders('oma');
  site('kid2');
  bewaakt('kid2', oma);
  inkomend('s2s-in', 'kid2', elders('fien'));
  uitgaand('s2s-uit', 'kid2', elders('band'));
  const stuur = (id, type, van = oma) => AP.handleInbox({
    body: { id: `${van}#${id}-${type}`, type, actor: van, to: [hier('kid2')], object: { id, type: 'Follow' }, 'shaer:followApproval': true },
    headers: {}, get: () => null, ip: 'toets', protocol: 'https',
  }, 'kid2', { id: van });

  assert.equal(await stuur('s2s-in', 'Accept'), 202);
  assert.ok(volgt('kid2', elders('fien')));
  bezorgd.length = 0;
  // Dit kwam aan en werd door niemand gelezen: het kind wachtte op een ja dat er al was.
  assert.equal(await stuur('s2s-uit', 'Accept'), 202);
  assert.equal(verstuurd('Follow').length, 1);
  assert.equal(verstuurd('Follow')[0].activiteit.actor, hier('kid2'));
});

test('en van een vreemde elders niet', async () => {
  uitgaand('s2s-vals', 'kid2', elders('casino'));
  await AP.handleInbox({
    body: { id: 'x', type: 'Accept', actor: elders('mallory'), to: [hier('kid2')], object: { id: 's2s-vals', type: 'Follow' }, 'shaer:followApproval': true },
    headers: {}, get: () => null, ip: 'toets', protocol: 'https',
  }, 'kid2', { id: elders('mallory') });
  assert.equal(verstuurd('Follow').length, 0);
  assert.equal(G.outgoing.getPending('s2s-vals').status, 'pending');
});
