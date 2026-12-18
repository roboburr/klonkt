/**
 * OAuth 2.0 routes for ActivityPub Client-to-Server (native/web clients).
 *
 *   POST /oauth/register            dynamic client registration (RFC 7591 subset)
 *   GET  /.well-known/oauth-authorization-server   server metadata (RFC 8414)
 *   GET  /oauth/authorize           consent screen (session-authenticated)
 *   POST /oauth/authorize           user grants → redirect back with ?code
 *   POST /oauth/token               code + PKCE verifier → bearer token
 *
 * Auth model: PUBLIC clients + PKCE only (see OAuthService). The consent screen
 * reuses Klonkt's normal login session; the token it mints is scoped to one
 * user + one of their sites.
 */
import express from 'express';
import db from '../config/database.js';
import OAuth from '../services/OAuthService.js';
import { requireAuth, safeNext } from '../middleware/auth.js';
import { renderPage } from '../middleware/render.js';
import PermissionsService from '../services/PermissionsService.js';
import { apEnabled } from '../services/SettingsService.js';
import { papEnabled } from '../config/features.js';
import { enrollmentEnabled, papSiteMuted } from '../services/PapAccounts.js';
import { actorId } from '../services/ap-core.js';

const router = express.Router();
router.use((req, res, next) => { if (!apEnabled()) return next('router'); next(); });

const baseUrl = (req) => (process.env.PUBLIC_BASE_URL || `${req.protocol}://${req.get('host')}`).replace(/\/+$/, '');

// Sites this user may post as (owner or co-admin). The consent screen lists these.
function canAuthorizeSite(user, site) {
  return papEnabled() ? site.owner_id === user.id : PermissionsService.canAdminSite(user, site);
}

function manageableSites(user) {
  return db.prepare('SELECT id, slug, title, owner_id FROM sites ORDER BY created_at')
    .all()
    .filter((s) => canAuthorizeSite(user, s));
}

// Append query params to a redirect URI WITHOUT re-serializing it: native custom
// schemes (com.shaer.app:/cb) get mangled by new URL().toString() (→ //cb/), and
// RFC 6749 §4.1.2 says to append to the registered URI as-is. The URI is already
// validated against the registered set before we ever call this.
function redirectWith(redirectUri, params) {
  const q = Object.entries(params)
    .filter(([, v]) => v !== undefined && v !== null && v !== '')
    .map(([k, v]) => `${encodeURIComponent(k)}=${encodeURIComponent(v)}`)
    .join('&');
  const sep = redirectUri.includes('?') ? '&' : '?';
  return q ? `${redirectUri}${sep}${q}` : redirectUri;
}

// Hand control back to the client at redirect_uri + params. For a web client
// (http/https) a plain 302 is right. For a NATIVE custom scheme
// (com.klonkt.shaer:/oauth) a 302 is unreliable: mobile browsers routinely drop
// a server redirect to a custom scheme (no user gesture). So we serve a tiny
// interstitial that both auto-forwards AND offers a tap link — a tap is a user
// gesture that launches the app on Android, and iOS's ASWebAuthenticationSession
// intercepts either navigation. Same page for allow and deny (neutral copy).
function finishRedirect(res, redirectUri, params) {
  const target = redirectWith(redirectUri, params);
  if (/^https?:\/\//i.test(redirectUri)) return res.redirect(target);
  const attr = target.replace(/&/g, '&amp;').replace(/"/g, '&quot;').replace(/</g, '&lt;');
  return res.type('html').send(`<!doctype html>
<html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<meta http-equiv="refresh" content="0;url=${attr}">
<title>Return to the app</title>
<style>body{font-family:system-ui,-apple-system,sans-serif;background:#111;color:#eee;margin:0;min-height:100vh;display:flex;align-items:center;justify-content:center;text-align:center}
.box{padding:1.5rem}p{color:#aaa;line-height:1.5}a.btn{display:inline-block;margin-top:1.2rem;padding:.85rem 1.7rem;border-radius:12px;background:#5A32E6;color:#fff;text-decoration:none;font-weight:700}</style>
</head><body><div class="box">
<p>Almost done. If the app doesn't open by itself:</p>
<a class="btn" href="${attr}">Open the app</a>
</div>
<script>location.replace(${JSON.stringify(target)});</script>
</body></html>`);
}

// Bounce back to the client with an OAuth error (RFC 6749 §4.1.2.1) when we have
// a validated redirect_uri; otherwise render a plain error (open-redirect guard).
function authError(res, redirectUri, state, error, desc) {
  if (redirectUri) return finishRedirect(res, redirectUri, { error, error_description: desc, state });
  return res.status(400).json({ error, error_description: desc });
}

// Wat het toestemmingsscherm belooft: alleen wat de scope geeft. Een app die
// alleen de deur vraagt, krijgt geen regel over posten en volgen te zien.
export function scopeLines(parts) {
  const g = new Set();
  for (const p of parts) for (const x of OAuth.grantsOf(p)) g.add(x);
  const regels = [];
  if (g.has('read')) regels.push('oauth.scope_read');
  if (g.has('write')) regels.push('oauth.scope_write');
  else if (g.has('write:door')) regels.push('oauth.scope_door');
  return regels;
}

// ── RFC 8414: server metadata ────────────────────────────────────────────
router.get('/.well-known/oauth-authorization-server', (req, res) => {
  const base = baseUrl(req);
  res.type('application/json').json({
    issuer: base,
    authorization_endpoint: `${base}/oauth/authorize`,
    token_endpoint: `${base}/oauth/token`,
    registration_endpoint: `${base}/oauth/register`,
    response_types_supported: ['code'],
    grant_types_supported: ['authorization_code'],
    code_challenge_methods_supported: ['S256'],
    token_endpoint_auth_methods_supported: ['none'],
    scopes_supported: OAuth.SCOPES_SUPPORTED,
    ...(enrollmentEnabled() ? { account_enrollment_endpoint: `${base}/auth/enroll` } : {}),
    // Waar een lid zijn account opheft (shaer-5k8g). Een app wijst erheen; het
    // opheffen doet de server.
    ...(papEnabled() ? { account_deletion_endpoint: `${base}/account/delete` } : {}),
  });
});

// ── RFC 7591: dynamic client registration ────────────────────────────────
router.post('/oauth/register', (req, res) => {
  const out = OAuth.registerClient({ client_name: req.body.client_name, redirect_uris: req.body.redirect_uris });
  if (out.error) return res.status(400).json(out);
  return res.status(201).json(out);
});

// ── Authorization: consent screen ────────────────────────────────────────
router.get('/oauth/authorize', requireAuth, (req, res) => {
  const { client_id, redirect_uri, response_type, code_challenge, code_challenge_method, scope, state } = req.query;
  const client = OAuth.getClient(client_id);
  // Pre-redirect validation errors must NOT bounce to an unvalidated URI.
  if (!client) return res.status(400).json({ error: 'invalid_client' });
  if (!client.redirect_uris.includes(String(redirect_uri || ''))) return res.status(400).json({ error: 'invalid_request', error_description: 'redirect_uri not registered' });
  if (response_type !== 'code') return authError(res, redirect_uri, state, 'unsupported_response_type');
  if (code_challenge_method !== 'S256' || !code_challenge) return authError(res, redirect_uri, state, 'invalid_request', 'PKCE S256 required');

  // RFC 6749 §4.1.2.1: een scope die we niet kennen gaat terug als
  // invalid_scope, vóór het toestemmingsscherm -- niet stil als c2s.
  const gevraagd = OAuth.parseScope(scope);
  if (gevraagd.error) return authError(res, redirect_uri, state, gevraagd.error, gevraagd.error_description);

  const returnTo = papEnabled() ? safeNext(req.originalUrl) : null;
  const expectedActor = papEnabled() ? req.query.expected_actor : undefined;
  let sites = manageableSites(req.session.user);
  if (expectedActor !== undefined) {
    const base = baseUrl(req);
    const prefix = actorId(base, '');
    let slug = '';
    if (typeof expectedActor === 'string' && expectedActor.startsWith(prefix)) {
      try { slug = decodeURIComponent(expectedActor.slice(prefix.length)); } catch { /* Ongeldige actor-URL. */ }
    }
    const known = slug && db.prepare('SELECT 1 FROM sites WHERE slug = ? AND (COALESCE(is_public, 1) = 1 OR owner_id = ?)').get(slug, req.session.user.id);
    if (!known || !returnTo || expectedActor !== actorId(base, slug) || papSiteMuted(slug)) {
      return authError(res, redirect_uri, state, 'invalid_request', 'unknown account');
    }
    sites = sites.filter((site) => site.slug === slug);
    if (!sites.length) return res.redirect('/auth/login?switch=1&next=' + encodeURIComponent(returnTo));
  }
  if (papEnabled() && db.prepare('SELECT pap_status FROM users WHERE id = ?').get(req.session.user.id)?.pap_status === 'rejected') {
    return authError(res, redirect_uri, state, 'access_denied', 'account rejected');
  }
  if (!sites.length) return authError(res, redirect_uri, state, 'access_denied', 'no manageable sites for this account');

  return renderPage(req, res, 'pages/oauth-consent', {
    pageTitleKey: 'oauth.title', bodyClass: 'on-special',
    client, sites, scopeLines: scopeLines(gevraagd.parts), returnTo,
    mayEnroll: !!returnTo && expectedActor === undefined && enrollmentEnabled(),
    params: { client_id, redirect_uri, code_challenge, scope: gevraagd.scope, state: state || '', expectedActor },
  });
});

router.post('/oauth/authorize', requireAuth, (req, res) => {
  const { client_id, redirect_uri, code_challenge, scope, state, site_slug, decision, expected_actor } = req.body;
  const client = OAuth.getClient(client_id);
  if (!client || !client.redirect_uris.includes(String(redirect_uri || ''))) {
    return res.status(400).json({ error: 'invalid_request', error_description: 'client/redirect mismatch' });
  }
  if (decision !== 'allow') return authError(res, redirect_uri, state, 'access_denied');

  const site = db.prepare('SELECT id, slug, owner_id FROM sites WHERE slug = ?').get(String(site_slug || ''));
  if (!site || !canAuthorizeSite(req.session.user, site)
    || (papEnabled() && expected_actor !== undefined && expected_actor !== actorId(baseUrl(req), site.slug))
    || (papEnabled() && db.prepare('SELECT pap_status FROM users WHERE id = ?').get(req.session.user.id)?.pap_status === 'rejected')) {
    return authError(res, redirect_uri, state, 'access_denied', 'not allowed to post as this site');
  }
  const out = OAuth.createCode({
    clientId: client_id, userId: req.session.user.id, siteSlug: site.slug,
    redirectUri: redirect_uri, codeChallenge: code_challenge, scope,
  });
  if (out.error) return authError(res, redirect_uri, state, out.error, out.error_description);
  return finishRedirect(res, redirect_uri, { code: out.code, state });
});

// ── Token exchange ───────────────────────────────────────────────────────
router.post('/oauth/token', (req, res) => {
  res.set('Cache-Control', 'no-store');
  if (req.body.grant_type !== 'authorization_code') {
    return res.status(400).json({ error: 'unsupported_grant_type' });
  }
  const out = OAuth.exchangeCode({
    code: req.body.code, client_id: req.body.client_id,
    redirect_uri: req.body.redirect_uri, code_verifier: req.body.code_verifier,
  });
  if (out.error) return res.status(400).json(out);
  if (papEnabled()) {
    const auth = OAuth.verifyBearer('Bearer ' + out.access_token, []);
    if (!auth) {
      OAuth.revokeToken(out.access_token);
      return res.status(400).json({ error: 'invalid_grant' });
    }
    out.actor = actorId(baseUrl(req), auth.site.slug);
    out.account_status = auth.user.pap_status;
  }
  return res.json(out);
});

export default router;
