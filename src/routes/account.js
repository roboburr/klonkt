/**
 * Account routes — profile, password, avatar.
 *
 * Sections:
 *   GET  /                  -> render full account page (profile + password + avatar + danger)
 *   POST /profile           -> update bio
 *   POST /password          -> change password (verify current, hash new)
 *   POST /avatar            -> upload avatar image (multer)
 *   POST /avatar/remove     -> clear avatar_url
 *
 * Each form has its own POST handler. After success, redirects back to
 * /account?success=... so the page picks it up via query string.
 */

import express from 'express';
import { listPlatforms, buildProfileLinks, parseProfileLinks } from '../services/PlatformIcons.js';
import path from 'path';
import fs from 'fs';
import bcrypt from 'bcryptjs';
import multer from 'multer';
import { v4 as uuid } from 'uuid';
import db from '../config/database.js';
import { getPrimarySite } from '../middleware/site.js';
import { renderPage } from '../middleware/render.js';
import OAuth from '../services/OAuthService.js';
import { endSessionsOf } from '../services/AccountSessions.js';
import { t } from '../services/i18n.js';
import { requireAuth } from '../middleware/auth.js';
import { toWebp } from '../services/ImageWebpService.js';
import { SUPPORTED } from '../services/i18n.js';
import { mediaDir } from '../config/paths.js';
import { papEnabled } from '../config/features.js';
import { decideOwnerFollowRequest, deliverActorUpdate, listOwnerFollowRequests, listSentFollowRequests, resendFollowRequest, retractFollowRequest } from '../services/ActivityPubService.js';
import { canFederate, papAccountSuspended } from '../services/PapAccounts.js';
import { recordPapMediaOwner } from '../services/PapStorage.js';
import papActorRoutes, { actorSettings } from './pap-actor.js';
import papDepartureRoutes from './pap-departure.js';
import { stripUpload, STRIP_FAILED } from '../services/MediaPrivacy.js';

const AVATAR_DIR = mediaDir('AVATAR_PATH', 'avatars');
fs.mkdirSync(AVATAR_DIR, { recursive: true });

const ALLOWED_AVATAR_EXT = new Set(['.jpg', '.jpeg', '.png', '.webp', '.gif']);
const MAX_AVATAR_BYTES = 5 * 1024 * 1024;

const avatarStorage = multer.diskStorage({
  destination: (req, file, cb) => cb(null, AVATAR_DIR),
  filename: (req, file, cb) => {
    const ext = path.extname(file.originalname).toLowerCase();
    cb(null, `${uuid()}${ext}`);
  },
});
const avatarUpload = multer({
  storage: avatarStorage,
  limits: { fileSize: MAX_AVATAR_BYTES },
  fileFilter: (req, file, cb) => {
    const ext = path.extname(file.originalname).toLowerCase();
    if (!ALLOWED_AVATAR_EXT.has(ext)) {
      return cb(new Error('Avatar must be jpg/png/webp/gif'));
    }
    cb(null, true);
  },
});

const router = express.Router();
if (papEnabled()) router.use('/actor', papActorRoutes);
if (papEnabled()) router.use(papDepartureRoutes);

function announceActor(site) {
  const user = db.prepare('SELECT pap_status, pap_suspended_at, pap_closing_at FROM users WHERE id = ?').get(site.owner_id);
  if (canFederate(user)) deliverActorUpdate(db.prepare('SELECT * FROM sites WHERE id = ?').get(site.id)).catch(() => {});
}

// ==================== GET account page ====================
router.get('/', requireAuth, (req, res) => {
  const account = db.prepare(`
    SELECT id, username, email, role, bio, avatar_url, created_at, password_hash, google_sub, lang, pap_status
    FROM users WHERE id = ?
  `).get(req.session.user.id);
  if (!account) return res.sendStatus(404);
  const hasPassword = !!(account && account.password_hash && account.password_hash !== '!google-oauth');
  if (account) { delete account.password_hash; delete account.google_sub; } // don't leak to the view

  const editableSite = ownedSite(req.session.user);
  const ownsPapActor = papEnabled() && editableSite?.owner_id === req.session.user.id;
  renderPage(req, res, 'pages/account', {
    liveTopic: 'account',
    pageTitle: 'Account',
    bodyClass: 'on-special',
    // De profiellinks staan sinds 30-9 hier, bij je profiel, en niet meer op de
    // Appearance-pagina (Robins verzoek).
    pageJs: 'profile-links',
    platforms: listPlatforms(),
    profileLinks: editableSite ? parseProfileLinks(editableSite.profile_links) : [],
    account,
    hasPassword,
    editableSite,
    papActor: papEnabled() ? actorSettings(account.id) : null,
    followRequests: ownsPapActor ? listOwnerFollowRequests(editableSite.slug) : [],
    sentFollowRequests: ownsPapActor ? listSentFollowRequests(editableSite.slug) : [],
    // Display fallback: when you have no own account avatar, show your site's photo.
    siteAvatar: editableSite ? editableSite.profile_photo : null,
    // OAuth apps (C2S) this user has authorized, so they can revoke them here.
    authorizations: OAuth.listAuthorizations(req.session.user.id),
    success: req.query.success || null,
    error: req.query.error || null,
  });
});

if (papEnabled()) router.post('/follow-requests', requireAuth, async (req, res, next) => {
  const site = ownedSite(req.session.user);
  if (!canFederate(db.prepare('SELECT pap_status, pap_suspended_at, pap_closing_at FROM users WHERE id = ?').get(req.session.user.id))) return res.sendStatus(403);
  if (site?.owner_id !== req.session.user.id) return res.sendStatus(403);
  try {
    const result = await decideOwnerFollowRequest(site, req.body.id, req.body.decision);
    if (result.error) return res.sendStatus(result.status);
    res.redirect(303, '/account#follow-requests');
  } catch (error) {
    next(error);
  }
});

if (papEnabled()) router.post('/sent-follow-requests/retract', requireAuth, async (req, res, next) => {
  const site = ownedSite(req.session.user);
  if (site?.owner_id !== req.session.user.id) return res.sendStatus(403);
  try {
    const result = await retractFollowRequest(site, req.body.actor_uri, req.body.id);
    if (result.error) return res.sendStatus(result.status);
    res.redirect(303, '/account#sent-follow-requests');
  } catch (error) {
    next(error);
  }
});

if (papEnabled()) router.post('/sent-follow-requests/resend', requireAuth, async (req, res, next) => {
  const site = ownedSite(req.session.user);
  if (site?.owner_id !== req.session.user.id) return res.sendStatus(403);
  try {
    const result = await resendFollowRequest(site, req.body.actor_uri);
    if (result.error) return res.sendStatus(result.status);
    res.redirect(303, '/account#sent-follow-requests');
  } catch (error) {
    next(error);
  }
});

// ==================== REVOKE AN OAUTH APP AUTHORIZATION ====================
router.post('/oauth/revoke', requireAuth, (req, res) => {
  const lang = req.session.lang || (req.session.user && req.session.user.lang) || 'nl';
  const ok = OAuth.revokeAuthorization(req.session.user.id, req.body.token_hash);
  const msg = ok ? t(lang, 'acct.oauth_revoked') : t(lang, 'acct.oauth_revoke_none');
  res.redirect('/account?' + (ok ? 'success' : 'error') + '=' + encodeURIComponent(msg));
});

// ==================== PERSONAL INTERFACE LANGUAGE ====================
// Saves the language choice on the account (persists across devices/sessions) and
// also sets it in the session immediately so it takes effect right away.
router.post('/lang', requireAuth, (req, res) => {
  const code = SUPPORTED.includes(req.body.lang) ? req.body.lang : null;
  if (code) {
    db.prepare('UPDATE users SET lang = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?').run(code, req.session.user.id);
    req.session.user.lang = code;
    req.session.lang = code;
  }
  res.redirect('/account?success=' + encodeURIComponent('Taal opgeslagen'));
});

// The site this user may edit from their account: their own site
// (owner_id), or for a god the primary site. Null if nothing found.
function ownedSite(user) {
  if (!user) return null;
  // profile_links hoort erbij sinds de links hier staan (30-9). Zonder die kolom
  // toonde de pagina nul links, en wiste opslaan ze dus.
  let site = db.prepare('SELECT id, title, tagline, slug, owner_id, profile_photo, profile_links FROM sites WHERE owner_id = ? ORDER BY created_at LIMIT 1').get(user.id);
  if (!site && user.role === 'god') {
    site = getPrimarySite(); // primary/main site as fallback
  }
  return site || null;
}

// ==================== UPDATE SITE-NAAM (eigenaar) ====================
router.post('/site', requireAuth, (req, res) => {
  const site = ownedSite(req.session.user);
  if (!site) return res.redirect('/account?error=' + encodeURIComponent('Geen site om te bewerken.'));
  if (site.owner_id !== req.session.user.id && req.session.user.role !== 'god') {
    return res.redirect('/account?error=' + encodeURIComponent('Geen rechten om deze site te bewerken.'));
  }
  const title = (req.body.site_title || '').toString().slice(0, 200).trim();
  if (!title) return res.redirect('/account?error=' + encodeURIComponent('Site-naam mag niet leeg zijn.'));
  const tagline = (req.body.site_tagline || '').toString().slice(0, 200).trim();
  db.prepare('UPDATE sites SET title = ?, tagline = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?')
    .run(title, tagline || null, site.id);
  if (papEnabled()) announceActor(site);
  res.redirect('/account?success=' + encodeURIComponent('Site-naam bijgewerkt'));
});

// ==================== PROFIELLINKS ====================
// Sinds 30-9 hier en niet meer op Appearance: ze horen bij je profiel, naast je
// naam, bio en foto. Dezelfde rechten als de site-naam hierboven: de eigenaar
// van de site, of god.
router.post('/links', requireAuth, (req, res) => {
  const site = ownedSite(req.session.user);
  if (!site) return res.redirect('/account?error=' + encodeURIComponent('Geen site om te bewerken.'));
  if (site.owner_id !== req.session.user.id && req.session.user.role !== 'god') {
    return res.redirect('/account?error=' + encodeURIComponent('Geen rechten om deze site te bewerken.'));
  }
  db.prepare('UPDATE sites SET profile_links = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?')
    .run(buildProfileLinks(req.body), site.id);
  if (papEnabled()) announceActor(site);
  res.redirect('/account?success=' + encodeURIComponent('Links bijgewerkt') + '#links');
});

// ==================== UPDATE BIO ====================
const RESERVED_USERNAMES = new Set(['admin', 'account', 'auth', 'login', 'register', 'logout', 'user', 'users', 'api', 'fediverse', 'posts', 'media', 'audio', 'assets', 'cirkel', 'authorize_interaction']);

router.post('/profile', requireAuth, (req, res) => {
  const bio = (req.body.bio || '').toString().slice(0, 500).trim();

  // Username (login + display name; does NOT affect the fediverse handle, which
  // is the site slug). Validate: format + reserved + unique (case-insensitive).
  const username = (req.body.username || '').toString().trim();
  if (username && username !== req.session.user.username) {
    if (!/^[A-Za-z0-9_-]{2,30}$/.test(username)) {
      return res.redirect('/account?error=' + encodeURIComponent('Gebruikersnaam: 2-30 tekens; letters, cijfers, _ en - .'));
    }
    if (RESERVED_USERNAMES.has(username.toLowerCase())) {
      return res.redirect('/account?error=' + encodeURIComponent('Die gebruikersnaam is gereserveerd.'));
    }
    const uTaken = db.prepare('SELECT 1 FROM users WHERE LOWER(username) = LOWER(?) AND id != ?').get(username, req.session.user.id);
    if (uTaken) {
      return res.redirect('/account?error=' + encodeURIComponent('Die gebruikersnaam is al in gebruik.'));
    }
    db.prepare('UPDATE users SET username = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?').run(username, req.session.user.id);
    req.session.user.username = username;
  }

  // Email (optionally also changed). Validation: valid format + not already in use
  // by another account. Email is the login/reset anchor, so it must be unique.
  const email = (req.body.email || '').toString().trim();
  if (email) {
    if (!/^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(email) || email.length > 254) {
      return res.redirect('/account?error=' + encodeURIComponent('Voer een geldig e-mailadres in.'));
    }
    const taken = db.prepare('SELECT 1 FROM users WHERE LOWER(email) = LOWER(?) AND id != ?')
      .get(email, req.session.user.id);
    if (taken) {
      return res.redirect('/account?error=' + encodeURIComponent('Dit e-mailadres is al in gebruik.'));
    }
    db.prepare('UPDATE users SET email = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?')
      .run(email, req.session.user.id);
    req.session.user.email = email; // update session so the UI reflects the change
  }

  db.prepare('UPDATE users SET bio = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?')
    .run(bio || null, req.session.user.id);
  res.redirect('/account?success=' + encodeURIComponent('Profiel bijgewerkt'));
});

// P57 — /preferences route removed. Per-user theme/palette was a multi-tenant
// holdover that conflicts with the site-default model: visitors should see
// the site's appearance, not whatever a user once picked. The users.theme and
// users.palette columns stay in the schema (no migration needed) but are no
// longer read or written.

// ==================== CHANGE PASSWORD ====================
router.post('/password', requireAuth, (req, res) => {
  const { current, new_password, confirm } = req.body;
  if (!current || !new_password || !confirm) {
    return res.redirect('/account?error=' + encodeURIComponent('Alle wachtwoordvelden zijn verplicht'));
  }
  if (new_password.length < 8) {
    return res.redirect('/account?error=' + encodeURIComponent('Nieuw wachtwoord moet minstens 8 tekens zijn'));
  }
  if (new_password !== confirm) {
    return res.redirect('/account?error=' + encodeURIComponent('Nieuwe wachtwoorden komen niet overeen'));
  }

  const row = db.prepare('SELECT password_hash FROM users WHERE id = ?').get(req.session.user.id);
  // Google-only accounts (listeners) have no real password.
  if (!row || !row.password_hash || row.password_hash === '!google-oauth') {
    return res.redirect('/account?error=' + encodeURIComponent('Dit account heeft geen wachtwoord (Google-login)'));
  }
  if (!bcrypt.compareSync(current, row.password_hash)) {
    return res.redirect('/account?error=' + encodeURIComponent('Huidig wachtwoord is onjuist'));
  }

  const newHash = bcrypt.hashSync(new_password, 10);
  db.prepare('UPDATE users SET password_hash = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?')
    .run(newHash, req.session.user.id);
  // Alle ANDERE sessies en de gekoppelde apps eruit; deze blijft (shaer-az0y).
  endSessionsOf(req.session.user.id, { keepSid: req.sessionID });

  res.redirect('/account?success=' + encodeURIComponent('Wachtwoord gewijzigd. Je andere sessies en gekoppelde apps zijn uitgelogd.'));
});

// ==================== UPLOAD AVATAR ====================
router.post('/avatar', requireAuth, (req, res, next) => {
  const site = papEnabled() ? ownedSite(req.session.user) : null;
  if (papEnabled() && site?.owner_id !== req.session.user.id) return res.sendStatus(403);
  avatarUpload.single('avatar')(req, res, async (err) => {
    if (err) {
      return res.redirect('/account?error=' + encodeURIComponent(err.message));
    }
    if (!req.file) {
      return res.redirect('/account?error=' + encodeURIComponent('No file uploaded'));
    }

    if (site && papAccountSuspended(req.session.user.id)) {
      try { fs.unlinkSync(req.file.path); } catch { /* best effort */ }
      return res.sendStatus(403);
    }
    // Wat er naast het beeld of geluid in zit -- de plek waar het gemaakt is --
    // gaat eruit voordat het onder /media komt (shaer-5la3). Lukt dat niet, dan
    // bewaren we het niet.
    if (!(await stripUpload(req.file))) return res.redirect('/account?error=' + encodeURIComponent(STRIP_FAILED));
    const relativePath = `avatars/${toWebp(req.file)}`;
    const url = `/media/${relativePath}`;
    if (site) {
      try { recordPapMediaOwner(relativePath, req.session.user.id); }
      catch (error) {
        try { fs.unlinkSync(path.join(AVATAR_DIR, path.basename(relativePath))); } catch { /* best effort */ }
        return next(error);
      }
      db.prepare('UPDATE sites SET profile_photo = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?').run(url, site.id);
      announceActor(site);
      return res.redirect('/account#actor');
    }

    // Remove the old avatar file (if it lives in our avatar dir)
    const old = db.prepare('SELECT avatar_url FROM users WHERE id = ?').get(req.session.user.id)?.avatar_url;
    if (old && old.startsWith('/media/avatars/')) {
      const oldPath = path.join(AVATAR_DIR, path.basename(old));
      try { fs.unlinkSync(oldPath); } catch {}
    }

    db.prepare('UPDATE users SET avatar_url = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?')
      .run(url, req.session.user.id);
    req.session.user.avatar_url = url;

    res.redirect('/account?success=' + encodeURIComponent('Avatar updated'));
  });
});

// ==================== REMOVE AVATAR ====================
router.post('/avatar/remove', requireAuth, (req, res) => {
  if (papEnabled()) {
    const site = ownedSite(req.session.user);
    if (site?.owner_id !== req.session.user.id) return res.sendStatus(403);
    db.prepare('UPDATE sites SET profile_photo = NULL, updated_at = CURRENT_TIMESTAMP WHERE id = ?').run(site.id);
    announceActor(site);
    return res.redirect('/account#actor');
  }
  const old = db.prepare('SELECT avatar_url FROM users WHERE id = ?').get(req.session.user.id)?.avatar_url;
  if (old && old.startsWith('/media/avatars/')) {
    const oldPath = path.join(AVATAR_DIR, path.basename(old));
    try { fs.unlinkSync(oldPath); } catch {}
  }
  db.prepare('UPDATE users SET avatar_url = NULL, updated_at = CURRENT_TIMESTAMP WHERE id = ?')
    .run(req.session.user.id);
  req.session.user.avatar_url = null;
  res.redirect('/account?success=' + encodeURIComponent('Avatar removed'));
});

export default router;
