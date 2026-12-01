// Paid posts slice 3 (klonkt-demo-aki): patron verification + pseudonymous
// passkey entitlements. The WebAuthn ceremony itself needs a browser, so here
// we cover the pure parsing, the Patreon exchange (mock fetch), the entitlement
// store, and that registration options carry a challenge.
import { test } from 'node:test';
import assert from 'node:assert/strict';

process.env.DATABASE_PATH = ':memory:';
process.env.PUBLIC_BASE_URL = 'https://test.example';
process.env.PAID_SECRET = 'a-test-paid-secret-of-sufficient-length';

const dbMod = await import('../src/config/database.js');
const db = dbMod.default;
dbMod.initializeDatabase();
const PP = (await import('../src/services/PaidPatreonService.js')).default;
const Passkey = (await import('../src/services/PasskeyService.js')).default;

PP.saveOwnerConfig('s1', { clientId: 'cid', clientSecret: 'sec', campaignId: '42', defaultMinCents: 300 });

const identityWith = (campaignId, status, cents) => ({
  data: { type: 'user', id: 'u', relationships: { memberships: { data: [{ type: 'member', id: 'm1' }] } } },
  included: [
    { type: 'member', id: 'm1', attributes: { patron_status: status, currently_entitled_amount_cents: cents },
      relationships: { campaign: { data: { type: 'campaign', id: campaignId } } } },
    { type: 'campaign', id: campaignId },
  ],
});

test('pickCampaignMembership: exact campaign match wins', async () => {
  const { pickCampaignMembership } = await import('../src/services/PaidPatreonService.js');
  const id = identityWith('42', 'active_patron', 500);
  const m = pickCampaignMembership(id, '42');
  assert.equal(m.status, 'active_patron');
  assert.equal(m.cents, 500);
});

test('pickCampaignMembership: STRICT — a non-matching campaign_id is refused', async () => {
  const { pickCampaignMembership } = await import('../src/services/PaidPatreonService.js');
  // /identity returns ALL the visitor's memberships across every creator, so a
  // membership to a DIFFERENT campaign must never grant access here.
  const id = identityWith('42', 'active_patron', 500);
  assert.equal(pickCampaignMembership(id, '999'), null);      // different campaign → no
  assert.equal(pickCampaignMembership(id, ''), null);         // no campaign → null
  assert.equal(pickCampaignMembership(id, '42').cents, 500);  // exact → yes
});

test('fetchOwnerCampaignId reads the creator campaign from the creator token', async () => {
  PP.saveOwnerConfig('s3', { clientId: 'c', clientSecret: 's', campaignId: 'WRONG', accessToken: 'creator-tok', refreshToken: 'r', tokenExp: Math.floor(Date.now() / 1000) + 99999 });
  const fetchMock = async (url) => {
    if (url.includes('/campaigns')) return { ok: true, json: async () => ({ data: [{ type: 'campaign', id: '16300989' }] }) };
    return { ok: false, status: 404, json: async () => ({}) };
  };
  const id = await PP.fetchOwnerCampaignId('s3', fetchMock);
  assert.equal(id, '16300989');
});

test('pickCampaignMembership: many memberships, only the exact campaign matches', async () => {
  const { pickCampaignMembership } = await import('../src/services/PaidPatreonService.js');
  const id = {
    data: { type: 'user', id: 'u', relationships: { memberships: { data: [{ type: 'member', id: 'm1' }, { type: 'member', id: 'm2' }] } } },
    included: [
      { type: 'member', id: 'm1', attributes: { patron_status: 'active_patron', currently_entitled_amount_cents: 300 }, relationships: { campaign: { data: { type: 'campaign', id: '42' } } } },
      { type: 'member', id: 'm2', attributes: { patron_status: 'active_patron', currently_entitled_amount_cents: 800 }, relationships: { campaign: { data: { type: 'campaign', id: '77' } } } },
    ],
  };
  assert.equal(pickCampaignMembership(id, '999'), null);      // none of them
  assert.equal(pickCampaignMembership(id, '42').cents, 300);
  assert.equal(pickCampaignMembership(id, '77').cents, 800);
});

test('pickCampaignMembership: no memberships → null', async () => {
  const { pickCampaignMembership } = await import('../src/services/PaidPatreonService.js');
  assert.equal(pickCampaignMembership({ data: {}, included: [] }, '42'), null);
});

test('verifyPatron exchanges the code and reads the membership (mock fetch)', async () => {
  const calls = [];
  const fetchMock = async (url, opts) => {
    calls.push(url);
    if (url.includes('/token')) return { ok: true, json: async () => ({ access_token: 'patron-tok' }) };
    return { ok: true, json: async () => identityWith('42', 'active_patron', 800) };
  };
  const m = await PP.verifyPatron('s1', 'the-code', 'https://test.example/paid/callback', fetchMock);
  assert.equal(m.status, 'active_patron');
  assert.equal(m.cents, 800);
  assert.ok(calls[0].includes('patreon.com'));
  assert.ok(calls[1].includes('identity'));
});

test('registration options carry a challenge and the site host as rpID', async () => {
  const opts = await Passkey.registrationOptions('https://test.example', 's1');
  assert.ok(opts.challenge && typeof opts.challenge === 'string');
  assert.equal(opts.rp.id, 'test.example');
  assert.equal(opts.authenticatorSelection.residentKey, 'required');
});

test('entitlement stores, reads, expires, prunes; no patron identity present', () => {
  Passkey.storeEntitlement({ credentialId: 'cred1', siteId: 's1', publicKey: 'PUBKEY', counter: 0, minCents: 500, ttlDays: 30 });
  const e = Passkey.getEntitlement('cred1', 's1');
  assert.ok(e);
  assert.equal(e.min_cents, 500);
  // the row has no name/email/patreon id
  const cols = Object.keys(e);
  assert.ok(!cols.some((c) => /name|email|patron|user/i.test(c)), 'no identity columns');
  // expired entitlement is not returned and gets pruned
  Passkey.storeEntitlement({ credentialId: 'cred2', siteId: 's1', publicKey: 'PK', minCents: 100, ttlDays: 30 });
  db.prepare('UPDATE paid_entitlements SET expires_at = 1 WHERE credential_id = ?').run('cred2');
  assert.equal(Passkey.getEntitlement('cred2', 's1'), null);
  assert.equal(Passkey.pruneExpired() >= 1, true);
  assert.ok(Passkey.getEntitlement('cred1', 's1'));   // the fresh one survives
});

test('patreonUrl: set, kept on unrelated save, cleared on empty', () => {
  PP.saveOwnerConfig('s2', { clientId: 'c', clientSecret: 's', campaignId: '7', patreonUrl: 'https://patreon.com/x' });
  assert.equal(PP.patreonUrl('s2'), 'https://patreon.com/x');
  // a save that does NOT mention patreonUrl (e.g. token refresh) keeps it
  PP.saveOwnerConfig('s2', { defaultMinCents: 200 });
  assert.equal(PP.patreonUrl('s2'), 'https://patreon.com/x');
  // an explicit empty value clears it
  PP.saveOwnerConfig('s2', { patreonUrl: '' });
  assert.equal(PP.patreonUrl('s2'), null);
});

test('deleteEntitlement removes the row (forget-passkey path)', () => {
  Passkey.storeEntitlement({ credentialId: 'cred3', siteId: 's1', publicKey: 'PK', minCents: 100 });
  assert.equal(Passkey.deleteEntitlement('cred3'), true);
  assert.equal(Passkey.getEntitlement('cred3', 's1'), null);
});

// ── Een lid dat (nog) niets betaalt, heeft 0 betaald (shaer-e56n) ──────────

test('pickCampaignMembership: a member without an amount has paid 0, not undefined', async () => {
  const { pickCampaignMembership } = await import('../src/services/PaidPatreonService.js');
  const m = pickCampaignMembership(identityWith('42', null, undefined), '42');
  assert.equal(m.status, null);
  assert.equal(m.cents, 0);
});

test('pickCampaignMembership: a declined or former patron counts 0, whatever amount lingers', async () => {
  const { pickCampaignMembership } = await import('../src/services/PaidPatreonService.js');
  assert.equal(pickCampaignMembership(identityWith('42', 'declined_patron', 500), '42').cents, 0);
  assert.equal(pickCampaignMembership(identityWith('42', 'former_patron', 300), '42').cents, 0);
});

test('verifyPatron: a free member is a member with 0', async () => {
  const fetchMock = async (url) => {
    if (url.includes('/token')) return { ok: true, json: async () => ({ access_token: 'patron-tok' }) };
    return { ok: true, json: async () => identityWith('42', null, undefined) };
  };
  const m = await PP.verifyPatron('s1', 'code', 'https://test.example/paid/callback', fetchMock);
  assert.equal(m.member, true);
  assert.equal(m.failed, false);
  assert.equal(m.cents, 0);
});

test('verifyPatron: permission granted but no membership here is not 0', async () => {
  const fetchMock = async (url) => {
    if (url.includes('/token')) return { ok: true, json: async () => ({ access_token: 'patron-tok' }) };
    return { ok: true, json: async () => identityWith('77', 'active_patron', 900) };
  };
  const m = await PP.verifyPatron('s1', 'code', 'https://test.example/paid/callback', fetchMock);
  assert.equal(m.member, false);
  assert.equal(m.failed, false);
  assert.equal(m.cents, null);
});

test('verifyPatron: a failure is a failure, never 0', async () => {
  const tokenDown = async () => ({ ok: false, status: 500, json: async () => ({}) });
  const a = await PP.verifyPatron('s1', 'code', 'https://test.example/paid/callback', tokenDown);
  assert.equal(a.failed, true);
  assert.equal(a.cents, null);
  const identityDown = async (url) => {
    if (url.includes('/token')) return { ok: true, json: async () => ({ access_token: 'patron-tok' }) };
    throw new Error('network');
  };
  const b = await PP.verifyPatron('s1', 'code', 'https://test.example/paid/callback', identityDown);
  assert.equal(b.failed, true);
  assert.equal(b.cents, null);
});

test('requiredCents: null is the owner default, 0 is a price', () => {
  assert.equal(PP.requiredCents('s1', { paid_min_cents: null }), 300);
  assert.equal(PP.requiredCents('s1', { paid_min_cents: undefined }), 300);
  assert.equal(PP.requiredCents('s1', { paid_min_cents: 0 }), 0);
  assert.equal(PP.requiredCents('s1', { paid_min_cents: 500 }), 500);
});
