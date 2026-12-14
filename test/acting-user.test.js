// De bewaking van de handelende gebruiker (shaer-94pb, deel B).
//
// signedGetHeaders tekent alleen als de gebruiker om wie het verzoek of de
// taak draait. In de stand 'log' meldt hij een afwijking en tekent hij nog;
// in 'enforce' weigert hij; in 'off' doet hij niets.

import { test, afterEach } from 'node:test';
import assert from 'node:assert/strict';

process.env.DATABASE_PATH = ':memory:';
process.env.PUBLIC_BASE_URL = 'https://klonkt.test';

const dbMod = await import('../src/config/database.js');
const db = dbMod.default;
{ const stil = console.log; console.log = () => {}; try { dbMod.initializeDatabase(); } finally { console.log = stil; } }
const { actingAs, actingContext, mayActAs, actingUserMiddleware, _forTests } = await import('../src/services/acting-user.js');
const { signedGetHeaders } = await import('../src/services/ap-transport.js');

db.prepare('INSERT INTO users (id, username, email, password_hash, role) VALUES (?,?,?,?,?)').run('u1', 'ann', 'ann@test', 'x', 'god');
db.prepare('INSERT INTO sites (id, slug, title, owner_id) VALUES (?,?,?,?)').run('s1', 'ann', 'Ann', 'u1');

let meldingen = [];
const echteWarn = console.warn;
console.warn = (...a) => { meldingen.push(a.join(' ')); };
afterEach(() => { meldingen = []; _forTests.reset(); delete process.env.KLONKT_SIGNER_GUARD; });
test.after(() => { console.warn = echteWarn; });

const URL1 = 'https://203.0.113.5/notes/1';

test('log: buiten elke context wordt gemeld, maar nog getekend', () => {
  assert.equal(mayActAs('ann', URL1), true);
  assert.equal(meldingen.length, 1);
  assert.match(meldingen[0], /bewaking: ondertekenen als ann zonder handelende gebruiker -> 203\.0\.113\.5/);
});

test('log: als de handelende gebruiker niets', () => {
  actingAs(['ann'], 'sessie', () => assert.equal(mayActAs('ann', URL1), true));
  assert.deepEqual(meldingen, []);
});

test('log: als een ander binnen iemands verzoek wordt gemeld, met de weg erheen', () => {
  actingAs(['ann'], 'sessie', () => assert.equal(mayActAs('bob', URL1), true));
  assert.match(meldingen[0], /ondertekenen als bob binnen ann \[sessie\]/);
});

test('een context is additief, en reist mee over await', async () => {
  await actingAs(['ann'], 'sessie', async () => {
    await new Promise((r) => setTimeout(r, 5));
    await actingAs(['ward'], 'goedgekeurde follow', async () => {
      await new Promise((r) => setTimeout(r, 5));
      assert.deepEqual([...actingContext().slugs], ['ann', 'ward']);
      assert.equal(mayActAs('ann', URL1), true);
      assert.equal(mayActAs('ward', URL1), true);
    });
    assert.deepEqual([...actingContext().slugs], ['ann'], 'de ward hoort alleen bij die ene taak');
  });
  assert.equal(actingContext(), null);
  assert.deepEqual(meldingen, []);
});

test('enforce: buiten de context geweigerd, en zo ook gemeld', () => {
  process.env.KLONKT_SIGNER_GUARD = 'enforce';
  assert.equal(mayActAs('ann', URL1), false);
  actingAs(['ann'], 'sessie', () => assert.equal(mayActAs('bob', URL1), false));
  assert.match(meldingen[0], /bewaking \(geweigerd\)/);
});

test('off: niets', () => {
  process.env.KLONKT_SIGNER_GUARD = 'off';
  assert.equal(mayActAs('ann', URL1), true);
  assert.deepEqual(meldingen, []);
});

test('een herhaalde afwijking wordt eens per uur gemeld, niet elke keer', () => {
  for (let i = 0; i < 5; i++) mayActAs('ann', URL1);
  assert.equal(meldingen.length, 1);
  mayActAs('ann', 'https://203.0.113.6/x');
  assert.equal(meldingen.length, 2, 'een andere host is een andere melding');
});

test('signedGetHeaders: in enforce zonder context geen handtekening, met context wel', () => {
  process.env.KLONKT_SIGNER_GUARD = 'enforce';
  assert.equal(signedGetHeaders('ann', URL1), null);
  const h = actingAs(['ann'], 'sessie', () => signedGetHeaders('ann', URL1));
  assert.match(h.Signature, /keyId="https:\/\/klonkt\.test\/ap\/users\/ann#main-key"/);
});

test('de rand: sessie, token, of een context zonder gebruiker', () => {
  const mw = actingUserMiddleware({
    sitesOfUser: (uid) => (uid === 'u1' ? ['ann', 'ann-tweede'] : []),
    siteOfBearer: (h) => (h === 'Bearer goed-token-van-twintig-tekens' ? 'app-site' : null),
  });
  const zie = (req) => { let ctx; mw(req, {}, () => { ctx = actingContext(); }); return ctx; };
  const sessie = zie({ session: { user: { id: 'u1' } }, headers: {} });
  assert.deepEqual([...sessie.slugs], ['ann', 'ann-tweede']);
  assert.deepEqual(sessie.redenen, ['sessie']);
  const token = zie({ headers: { authorization: 'Bearer goed-token-van-twintig-tekens' } });
  assert.deepEqual([...token.slugs], ['app-site']);
  assert.deepEqual(token.redenen, ['token']);
  const anoniem = zie({ headers: {} });
  assert.deepEqual([...anoniem.slugs], []);
  assert.deepEqual(anoniem.redenen, ['verzoek']);
});
