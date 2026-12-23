/**
 * Admin: Paid posts (premium module, god-only). Slice 1 of klonkt-demo-aki.
 *
 * GET  /admin/paid          -> the owner's Patreon config form + status
 * POST /admin/paid          -> save client id/secret + defaults (secret encrypted)
 * GET  /admin/paid/connect  -> to Patreon; /paid/callback brings the creator
 *                              token, the campaign and its page back (shaer-bfa8)
 * POST /admin/paid/disconnect -> forget the config
 *
 * Premium-gated via premiumUnlocked(), like stats/downloads. This is the site
 * owner's OWN Patreon campaign, separate from Klonkt Premium's license flow.
 */
import express from 'express';
import { renderPage } from '../middleware/render.js';
import { requireGod } from '../middleware/auth.js';
import { premiumUnlocked } from '../services/PatreonService.js';
import { cryptoBoxReady, signBlob } from '../services/CryptoBox.js';
import PaidPatreon from '../services/PaidPatreonService.js';

const router = express.Router();

// The redirect URI the owner MUST whitelist in their Patreon client. Must match
// exactly what paid.js sends, or Patreon shows its own error page (which we
// cannot skin) instead of returning the visitor to us.
const redirectUri = (req) =>
  (process.env.PUBLIC_BASE_URL || `${req.protocol}://${req.get('host')}`).replace(/\/+$/, '') + '/paid/callback';

function gate(req, res) {
  if (!premiumUnlocked()) {
    res.status(403).send('Betaalde posts is een premium-functie: koppel Patreon in Beheer, Instellingen.');
    return false;
  }
  if (!res.locals.site) { res.status(400).send('Geen site.'); return false; }
  return true;
}

router.get('/', requireGod, (req, res) => {
  if (!gate(req, res)) return;
  renderPage(req, res, 'pages/admin-paid', {
    pageJs: 'admin-paid',
    pageTitleKey: 'apaid.t',
    bodyClass: 'on-admin',
    status: PaidPatreon.ownerStatus(res.locals.site.id),
    secretReady: cryptoBoxReady(),
    redirectUri: redirectUri(req),
    saved: req.query.saved === '1',
    connected: req.query.connected === '1',
    // Only codes we know become a sentence; anything else in the URL is ignored.
    fail: CONNECT_FAILS.includes(req.query.fail) ? req.query.fail : null,
    error: req.query.error || null,
  });
});

const CONNECT_FAILS = ['declined', 'token', 'no_campaign', 'unconfigured'];

// One button instead of three pasted values (shaer-bfa8). Strictly a god: a
// viewer may look at this page, but this changes the connection, and the
// read-only guard does not stop a GET.
router.get('/connect', requireGod, (req, res) => {
  if (!gate(req, res)) return;
  const u = req.session.user;
  if (u.role !== 'god') return res.status(403).send('God role required');
  const c = PaidPatreon.getOwnerConfig(res.locals.site.id);
  if (!c || !c.clientId || !c.clientSecret) return res.redirect('/admin/paid?fail=unconfigured');
  // An hour: the owner may first have to log in on Patreon as the creator.
  const state = signBlob({ purpose: 'owner', siteId: res.locals.site.id, user: String(u.id) }, 3600);
  res.redirect(PaidPatreon.authorizeUrl({
    clientId: c.clientId, redirectUri: redirectUri(req), scope: 'identity campaigns', state,
  }));
});

router.post('/', requireGod, (req, res) => {
  if (!gate(req, res)) return;
  if (!cryptoBoxReady()) return res.redirect('/admin/paid?error=' + encodeURIComponent('De encryptiesleutel kon niet worden aangemaakt of gelezen (schrijfrechten op de opslagmap?); secrets kunnen niet veilig worden opgeslagen.'));
  const b = req.body || {};
  const eur = String(b.default_min_eur || '').replace(',', '.').trim();
  const cents = eur ? Math.round(parseFloat(eur) * 100) : undefined;
  const siteId = res.locals.site.id;
  const before = PaidPatreon.getOwnerConfig(siteId);
  const clientId = (b.client_id || '').trim() || undefined;
  try {
    PaidPatreon.saveOwnerConfig(siteId, {
      clientId,
      // An empty secret field keeps the stored value (no re-paste needed).
      clientSecret: (b.client_secret || '').trim() || undefined,
      // Empty clears it (null), a value sets it. Unlike secrets, this is not
      // sensitive and there's a clear "remove the link" intent.
      patreonUrl: (b.patreon_url || '').trim() || null,
      defaultMinCents: Number.isFinite(cents) ? cents : undefined,
    });
    // Another client: its token is not ours to refresh. Connect again.
    if (before && before.clientId && clientId && clientId !== before.clientId) PaidPatreon.forgetCreatorToken(siteId);
    return res.redirect('/admin/paid?saved=1');
  } catch (e) {
    return res.redirect('/admin/paid?error=' + encodeURIComponent(e.message || 'Opslaan mislukt'));
  }
});

router.post('/disconnect', requireGod, (req, res) => {
  if (!gate(req, res)) return;
  PaidPatreon.disconnect(res.locals.site.id);
  res.redirect('/admin/paid?saved=1');
});

export default router;
