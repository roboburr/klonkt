// Betaalde posts: de campagne koppelen met één knop (shaer-bfa8). De eigenaar
// typt alleen client id + secret; token, campagne en openbare pagina komen van
// één toestemming bij Patreon, terug via dezelfde /paid/callback als patrons.
// In-memory SQLite; Patreon is nagebootst, de routes draaien in een klein app.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import express from 'express';

process.env.DATABASE_PATH = ':memory:';
process.env.PUBLIC_BASE_URL = 'https://test.example';
process.env.PAID_SECRET = 'a-test-paid-secret-of-sufficient-length';
process.env.KLONKT_PREMIUM_ENABLED = 'off';   // alles ontgrendeld: dit gaat over de koppeling

const dbMod = await import('../src/config/database.js');
const db = dbMod.default;
dbMod.initializeDatabase();
const PP = (await import('../src/services/PaidPatreonService.js')).default;
const { verifyBlob, signBlob } = await import('../src/services/CryptoBox.js');
const adminPaid = (await import('../src/routes/admin-paid.js')).default;
const paid = (await import('../src/routes/paid.js')).default;

const now = () => Math.floor(Date.now() / 1000);

// Patreon zoals de koppeling hem ziet: een token-eindpunt en /campaigns.
function patreon({ token = { ok: true, body: { access_token: 'new-acc', refresh_token: 'new-ref', expires_in: 2678400 } },
  campaigns = { data: [{ type: 'campaign', id: '777', attributes: { url: 'https://www.patreon.com/maker' } }] } } = {}) {
  const calls = [];
  const impl = async (url, opts = {}) => {
    calls.push({ url: String(url), opts });
    if (String(url).startsWith('https://www.patreon.com/api/oauth2/token')) {
      return { ok: token.ok, status: token.ok ? 200 : 401, json: async () => token.body };
    }
    if (String(url).startsWith('https://www.patreon.com/api/oauth2/v2/campaigns')) {
      return { ok: true, status: 200, json: async () => campaigns };
    }
    return { ok: false, status: 404, json: async () => ({}) };
  };
  return { impl, calls };
}

test('zonder client id en secret valt er niets te koppelen', async () => {
  assert.deepEqual(await PP.connectOwner('leeg', 'code', 'https://test.example/paid/callback', patreon().impl), { error: 'unconfigured' });
});

test('koppelen bewaart token, campagne en pagina, het token versleuteld', async () => {
  PP.saveOwnerConfig('k1', { clientId: 'cid', clientSecret: 'geheim', defaultMinCents: 300 });
  const p = patreon();
  const r = await PP.connectOwner('k1', 'de-code', 'https://test.example/paid/callback', p.impl);
  assert.deepEqual(r, { ok: true, campaignId: '777' });

  const body = new URLSearchParams(p.calls[0].opts.body);
  assert.equal(body.get('grant_type'), 'authorization_code');
  assert.equal(body.get('code'), 'de-code');
  assert.equal(body.get('client_id'), 'cid');
  assert.equal(body.get('client_secret'), 'geheim');
  assert.equal(body.get('redirect_uri'), 'https://test.example/paid/callback');
  assert.equal(p.calls[1].opts.headers.Authorization, 'Bearer new-acc', '/campaigns met het NIEUWE token');

  const c = PP.getOwnerConfig('k1');
  assert.equal(c.accessToken, 'new-acc');
  assert.equal(c.refreshToken, 'new-ref');
  assert.equal(c.campaignId, '777');
  assert.equal(c.patreonUrl, 'https://www.patreon.com/maker');
  assert.ok(Math.abs(c.tokenExp - (now() + 2678400)) < 5);
  assert.equal(c.defaultMinCents, 300, 'de rest blijft staan');
  assert.equal(PP.ownerStatus('k1').connected, true);
  const raw = JSON.stringify(db.prepare('SELECT * FROM paid_patreon WHERE site_id = ?').get('k1'));
  assert.ok(!raw.includes('new-acc') && !raw.includes('new-ref'), 'token in leesbare vorm opgeslagen');
});

test('een pagina die de eigenaar zelf gaf, wint van die van de campagne', async () => {
  PP.saveOwnerConfig('k2', { clientId: 'cid', clientSecret: 's', patreonUrl: 'https://example.org/steun' });
  await PP.connectOwner('k2', 'c', 'https://test.example/paid/callback', patreon().impl);
  assert.equal(PP.getOwnerConfig('k2').patreonUrl, 'https://example.org/steun');
});

test('een geweigerde code laat een bestaande koppeling staan', async () => {
  PP.saveOwnerConfig('k3', { clientId: 'cid', clientSecret: 's', accessToken: 'oud', refreshToken: 'oud-ref', campaignId: '5', tokenExp: now() + 999 });
  const r = await PP.connectOwner('k3', 'c', 'https://test.example/paid/callback', patreon({ token: { ok: false, body: { error: 'invalid_grant' } } }).impl);
  assert.deepEqual(r, { error: 'token' });
  const c = PP.getOwnerConfig('k3');
  assert.equal(c.accessToken, 'oud');
  assert.equal(c.campaignId, '5');
});

test('een account zonder eigen campagne koppelt niet, en verandert niets', async () => {
  PP.saveOwnerConfig('k4', { clientId: 'cid', clientSecret: 's', accessToken: 'oud', campaignId: '5' });
  const r = await PP.connectOwner('k4', 'c', 'https://test.example/paid/callback', patreon({ campaigns: { data: [] } }).impl);
  assert.deepEqual(r, { error: 'no_campaign' });
  assert.equal(PP.getOwnerConfig('k4').accessToken, 'oud');
});

test('een nieuwe koppeling laat geen refresh-token van de vorige achter', async () => {
  PP.saveOwnerConfig('k5', { clientId: 'cid', clientSecret: 's', accessToken: 'oud', refreshToken: 'oud-ref', campaignId: '5' });
  await PP.connectOwner('k5', 'c', 'https://test.example/paid/callback', patreon({ token: { ok: true, body: { access_token: 'nieuw', expires_in: 60 } } }).impl);
  const c = PP.getOwnerConfig('k5');
  assert.equal(c.accessToken, 'nieuw');
  assert.equal(c.refreshToken, null);
});

test('forgetCreatorToken vergeet token en campagne, en houdt de rest', () => {
  PP.saveOwnerConfig('k6', { clientId: 'cid', clientSecret: 's', accessToken: 'a', refreshToken: 'r', campaignId: '9', tokenExp: now() + 9, defaultMinCents: 200, patreonUrl: 'https://www.patreon.com/x' });
  PP.forgetCreatorToken('k6');
  const c = PP.getOwnerConfig('k6');
  assert.equal(c.accessToken, null); assert.equal(c.refreshToken, null); assert.equal(c.campaignId, null); assert.equal(c.tokenExp, 0);
  assert.equal(c.clientId, 'cid'); assert.equal(c.clientSecret, 's'); assert.equal(c.defaultMinCents, 200);
  assert.equal(c.patreonUrl, 'https://www.patreon.com/x');
  assert.equal(PP.ownerStatus('k6').configured, true);
  assert.equal(PP.ownerStatus('k6').connected, false);
});

// ── De routes ────────────────────────────────────────────────────────────

const SITE = { id: 'site-c', slug: 'c' };
const GOD = { id: 1, role: 'god', username: 'bart' };

async function withApp(user, fn) {
  const app = express();
  app.use(express.urlencoded({ extended: true }));
  app.use((req, res, next) => { req.session = user ? { user } : {}; res.locals.site = SITE; next(); });
  app.use('/admin/paid', adminPaid);
  app.use('/paid', paid);
  const server = app.listen(0);
  await new Promise((r) => server.once('listening', r));
  const base = `http://127.0.0.1:${server.address().port}`;
  try { return await fn(base); } finally { server.close(); }
}

// De routes roepen Patreon via de globale fetch aan; de test zelf praat via
// dezelfde fetch met de lokale server.
async function withPatreon(p, fn) {
  const real = globalThis.fetch;
  globalThis.fetch = (url, opts) => (String(url).startsWith('https://www.patreon.com') ? p.impl(url, opts) : real(url, opts));
  try { return await fn(); } finally { globalThis.fetch = real; }
}

test('koppelen begint alleen bij een god, met client id en secret', async () => {
  db.prepare('DELETE FROM paid_patreon WHERE site_id = ?').run(SITE.id);
  await withApp({ id: 2, role: 'kijker' }, async (base) => {
    const r = await fetch(`${base}/admin/paid/connect`, { redirect: 'manual' });
    assert.equal(r.status, 403, 'een kijker mag kijken, niet koppelen');
  });
  await withApp(GOD, async (base) => {
    const r = await fetch(`${base}/admin/paid/connect`, { redirect: 'manual' });
    assert.equal(r.status, 302);
    assert.equal(r.headers.get('location'), '/admin/paid?fail=unconfigured');
  });
});

test('de knop stuurt naar Patreon met de eigen client en een getekende state', async () => {
  PP.saveOwnerConfig(SITE.id, { clientId: 'eigen-client', clientSecret: 's' });
  await withApp(GOD, async (base) => {
    const r = await fetch(`${base}/admin/paid/connect`, { redirect: 'manual' });
    assert.equal(r.status, 302);
    const to = new URL(r.headers.get('location'));
    assert.equal(to.origin + to.pathname, 'https://www.patreon.com/oauth2/authorize');
    assert.equal(to.searchParams.get('client_id'), 'eigen-client');
    assert.equal(to.searchParams.get('redirect_uri'), 'https://test.example/paid/callback', 'dezelfde regel als voor patrons');
    assert.equal(to.searchParams.get('scope'), 'identity campaigns');
    const state = verifyBlob(to.searchParams.get('state'));
    assert.equal(state.purpose, 'owner');
    assert.equal(state.siteId, SITE.id);
    assert.equal(state.user, '1');
  });
});

test('terug van Patreon: alleen dezelfde god koppelt', async () => {
  const state = encodeURIComponent(signBlob({ purpose: 'owner', siteId: SITE.id, user: '1' }, 600));
  await withApp({ id: 3, role: 'god' }, async (base) => {
    const r = await fetch(`${base}/paid/callback?code=x&state=${state}`, { redirect: 'manual' });
    assert.equal(r.status, 403, 'een andere god met een uitgelekte state');
  });
  await withApp(null, async (base) => {
    const r = await fetch(`${base}/paid/callback?code=x&state=${state}`, { redirect: 'manual' });
    assert.equal(r.status, 403, 'zonder sessie');
  });
});

test('terug van Patreon: weigeren, mislukken en slagen komen elk anders terug', async () => {
  PP.saveOwnerConfig(SITE.id, { clientId: 'eigen-client', clientSecret: 's' });
  const state = encodeURIComponent(signBlob({ purpose: 'owner', siteId: SITE.id, user: '1' }, 600));
  await withApp(GOD, async (base) => {
    const go = (q, p) => withPatreon(p, () => fetch(`${base}/paid/callback?${q}&state=${state}`, { redirect: 'manual' }));
    let r = await go('error=access_denied', patreon());
    assert.equal(r.headers.get('location'), '/admin/paid?fail=declined');
    r = await go('code=c', patreon({ campaigns: { data: [] } }));
    assert.equal(r.headers.get('location'), '/admin/paid?fail=no_campaign');
    assert.equal(PP.ownerStatus(SITE.id).connected, false);
    r = await go('code=c', patreon());
    assert.equal(r.headers.get('location'), '/admin/paid?connected=1');
    assert.equal(PP.getOwnerConfig(SITE.id).campaignId, '777');
    assert.equal(PP.ownerStatus(SITE.id).connected, true);
  });
});

test('een andere client id opslaan vergeet het token van de vorige', async () => {
  PP.saveOwnerConfig(SITE.id, { clientId: 'eigen-client', clientSecret: 's', accessToken: 'a', refreshToken: 'r', campaignId: '777' });
  await withApp(GOD, async (base) => {
    const post = (fields) => fetch(`${base}/admin/paid`, { method: 'POST', redirect: 'manual', body: new URLSearchParams(fields) });
    await post({ client_id: 'eigen-client', default_min_eur: '3' });
    assert.equal(PP.getOwnerConfig(SITE.id).accessToken, 'a', 'dezelfde client: alles blijft');
    await post({ client_id: 'andere-client' });
    const c = PP.getOwnerConfig(SITE.id);
    assert.equal(c.clientId, 'andere-client');
    assert.equal(c.accessToken, null);
    assert.equal(c.campaignId, null);
  });
});

test('de beheerpagina vraagt geen token of campagne-id meer, en heeft de knop', () => {
  const page = fs.readFileSync('src/views/pages/admin-paid.ejs', 'utf8');
  for (const veld of ['access_token', 'refresh_token', 'campaign_id']) assert.ok(!page.includes(`name="${veld}"`), veld);
  assert.match(page, /href="\/admin\/paid\/connect"/);
});
