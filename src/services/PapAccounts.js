import { randomUUID } from 'node:crypto';
import bcrypt from 'bcryptjs';
import db from '../config/database.js';
import { papEnabled } from '../config/features.js';
import { recordPapAudit } from './PapAudit.js';

export function enrollmentEnabled() {
  return papEnabled() && process.env.PAP_ENROLLMENT !== 'off'
    && !!db.prepare("SELECT 1 FROM users WHERE role = 'god' LIMIT 1").get();
}

export function canFederate(user) {
  return !papEnabled() || (user?.pap_status === 'approved' && !user.pap_suspended_at && !user.pap_closing_at);
}

export function papManagementRole(account) {
  if (account?.pap_suspended_at || account?.pap_closing_at) return null;
  if (account?.role === 'god') return 'administrator';
  if (account?.pap_moderator && account.pap_status === 'approved' && account.role === 'member' && !account.readonly) {
    return 'moderator';
  }
  return null;
}

export function papManagementRoleFor(userId) {
  return papManagementRole(db.prepare('SELECT role, readonly, pap_moderator, pap_status, pap_suspended_at, pap_closing_at FROM users WHERE id = ?').get(userId));
}

function localActorSlug(uri) {
  const base = (process.env.PUBLIC_BASE_URL || '').replace(/\/+$/, '');
  const prefix = `${base}/ap/users/`;
  if (!base || typeof uri !== 'string' || !uri.startsWith(prefix)) return null;
  try {
    const path = uri.slice(prefix.length);
    const slug = decodeURIComponent(path);
    return slug && encodeURIComponent(slug) === path ? slug : null;
  } catch { return null; }
}

db.function('pap_local_actor_slug', localActorSlug);

export function papAccountSuspended(userId) {
  return papEnabled() && !!db.prepare('SELECT 1 FROM users WHERE id = ? AND pap_suspended_at IS NOT NULL').get(userId);
}

export function papAccountClosing(userId) {
  return papEnabled() && !!db.prepare('SELECT 1 FROM users WHERE id = ? AND pap_closing_at IS NOT NULL').get(userId);
}

/**
 * Twee redenen om van het net af te zijn, en ze verschillen op één punt.
 *
 * Geschorst door een beheerder, of zelf aan het vertrekken (shaer-5k8g): in
 * beide gevallen ziet niemand het account nog, en dat is wat papSiteVisible en
 * alle papXSuspended hieronder vragen. Maar wie vertrekt moet zijn Move en zijn
 * Delete nog kunnen versturen, en de ander moet de handtekening daaronder kunnen
 * controleren. Alleen dáárvoor bestaan papSiteMuted en papActorMuted.
 */
const offNetwork = (user) => `(${user}.pap_suspended_at IS NOT NULL OR ${user}.pap_closing_at IS NOT NULL)`;

const noOwnerWith = (slugColumn, condition) => (papEnabled()
  ? `NOT EXISTS (SELECT 1 FROM sites pap_site JOIN users pap_user ON pap_user.id = pap_site.owner_id
    WHERE pap_site.slug = ${slugColumn} AND ${condition})` : '1');

export function papSiteVisible(slugColumn) {
  return noOwnerWith(slugColumn, offNetwork('pap_user'));
}

/** Mag deze site nog iets versturen? Alleen een schorsing legt hem het zwijgen op. */
export function papSiteMaySend(slugColumn) {
  return noOwnerWith(slugColumn, 'pap_user.pap_suspended_at IS NOT NULL');
}

export function papSiteMuted(slug) {
  return papEnabled() && !!slug && !db.prepare(`SELECT ${papSiteMaySend('?')} AS may`).get(slug).may;
}

export function papActorMuted(uri) {
  return papEnabled() && papSiteMuted(localActorSlug(uri));
}

/**
 * Mag deze lezer een bericht van iemand zien dat bij HEM ligt?
 *
 * Een gesprek is van iedereen die erin zit (Barts besluit, 17-12): ieder mag
 * ermee ophouden, niemand kan het in zijn eentje ongedaan maken. Wie zijn account
 * opheft neemt dus zijn berichten mee die voor iedereen waren, en niet wat hij
 * iemand persoonlijk schreef. Een schorsing is geen deelnemer maar een
 * beheerder, en die verbergt wel alles.
 *
 * `missing`: wat een rij zonder zichtbaarheid is. Bij ap_interactions openbaar,
 * bij een oude ap_mentions onbekend, en dan blijft hij staan.
 */
export function papMessageVisible(alias, missing = 'public') {
  if (!papEnabled()) return '1';
  return `(${papActorVisible(`${alias}.actor_uri`)} OR (COALESCE(${alias}.visibility, '${missing}') = 'direct'
    AND ${papSiteMaySend(`pap_local_actor_slug(${alias}.actor_uri)`)}))`;
}

export function papActorVisible(uriColumn) {
  return papSiteVisible(`pap_local_actor_slug(${uriColumn})`);
}

export function papSiteSuspended(slug) {
  return papEnabled() && !!slug && !db.prepare(`SELECT ${papSiteVisible('?')} AS visible`).get(slug).visible;
}

export function papActorSuspended(uri) {
  return papEnabled() && papSiteSuspended(localActorSlug(uri));
}

export function papNoteSuspended(id) {
  return papEnabled() && !!id && !!db.prepare(`SELECT 1 FROM sites s JOIN users u ON u.id = s.owner_id
    WHERE ${offNetwork('u')} AND (
      s.id = (SELECT site_id FROM posts WHERE id = ?) OR s.slug = (SELECT site_slug FROM ap_outbox WHERE id = ?)
    ) LIMIT 1`).get(id, id);
}

/** Woonde hier iemand onder deze naam, die zijn account heeft opgeheven? */
export function papDeparted(slug) {
  return papEnabled() && !!slug && !!db.prepare('SELECT 1 FROM pap_departed WHERE lower(slug) = lower(?)').get(String(slug));
}

/**
 * Wat zijn adres antwoordt. Gewoonlijk 410: weg, en niet terug. Maar Mastodon
 * wist op een 410 (van de actor én van WebFinger) het hele account, dus ook de
 * privéberichten bij de ander. Ligt er ergens nog zo'n gesprek, dan zeggen we
 * alleen dat we hem niet kennen.
 */
export function papDepartedStatus(slug) {
  return db.prepare('SELECT held FROM pap_departed WHERE lower(slug) = lower(?)').get(String(slug))?.held ? 404 : 410;
}

export function papActorDeparted(uri) {
  return papEnabled() && papDeparted(localActorSlug(uri));
}

const visibilityChange = 'pap:account-visibility';

export function papFeedVisibilityChanged(slug, cursor) {
  return papEnabled() && !!db.prepare('SELECT 1 FROM ap_feed_state WHERE slug = ? AND object_uri = ? AND rev > ?')
    .get(slug, visibilityChange, Number.parseInt(cursor, 10) || 0);
}

/** De volgende inboxlezing moet de lokale kopie op elk toestel kunnen vervangen. */
export function accountVisibilityChanged() {
  db.prepare('UPDATE ap_feed_rev SET n = n + 1').run();
  db.prepare(`INSERT INTO ap_feed_state (slug, object_uri, rev, kind)
    SELECT slug, ?, (SELECT n FROM ap_feed_rev), 'updated' FROM sites WHERE 1
    ON CONFLICT(slug, object_uri) DO UPDATE SET rev = excluded.rev, at = CURRENT_TIMESTAMP`).run(visibilityChange);
}

export const setPapAccountSuspended = db.transaction((id, suspend, actorId) => {
  const account = db.prepare('SELECT username, role, pap_suspended_at FROM users WHERE id = ?').get(id);
  if (!account) return 404;
  if (account.role === 'god') return 403;
  if (!!account.pap_suspended_at === suspend) return 303;
  db.prepare('UPDATE users SET pap_suspended_at = CASE WHEN ? THEN CURRENT_TIMESTAMP END, updated_at = CURRENT_TIMESTAMP WHERE id = ?')
    .run(Number(suspend), id);
  if (suspend) {
    db.prepare("DELETE FROM sessions WHERE json_valid(data) AND json_extract(data, '$.user.id') = ?").run(id);
    db.prepare('DELETE FROM oauth_codes WHERE user_id = ?').run(id);
  }
  accountVisibilityChanged();
  recordPapAudit(actorId, suspend ? 'account.suspended' : 'account.restored', id, account.username);
  return 303;
});

export const reviewPapAccount = db.transaction((id, status, actorId) => {
  const changed = db.prepare(`UPDATE users SET pap_status = ?, updated_at = CURRENT_TIMESTAMP
    WHERE id = ? AND pap_status = 'pending' AND pap_suspended_at IS NULL AND pap_closing_at IS NULL RETURNING username`).get(status, id);
  if (!changed) return false;
  recordPapAudit(actorId, `account.${status}`, id, changed.username);
  return true;
});

export const setPapModerator = db.transaction((id, moderator, actorId) => {
  const account = db.prepare(`SELECT username, pap_moderator FROM users
    WHERE id = ? AND role = 'member' AND pap_status = 'approved' AND pap_suspended_at IS NULL AND pap_closing_at IS NULL AND NOT COALESCE(readonly, 0)`).get(id);
  if (!account) return false;
  if (!!account.pap_moderator !== moderator) {
    db.prepare('UPDATE users SET pap_moderator = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?').run(Number(moderator), id);
    recordPapAudit(actorId, moderator ? 'account.moderator.granted' : 'account.moderator.revoked', id, account.username);
  }
  return true;
});

export function createPendingAccount(fields, createdBy = null) {
  const username = String(fields.username || '').trim().toLowerCase();
  const email = String(fields.email || '').trim().toLowerCase();
  const password = fields.password;
  if (!/^[a-z0-9_-]{3,30}$/.test(username) || email.length > 254 || !/^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(email)
    || typeof password !== 'string' || password.length < 8 || Buffer.byteLength(password) > 72) {
    return { error: 'Enter a valid username, email address, and password.', status: 400 };
  }
  try {
    return createAccount.immediate(username, email, bcrypt.hashSync(password, 10), createdBy);
  } catch (error) {
    if (error.code !== 'SQLITE_CONSTRAINT_UNIQUE') throw error;
    return { error: 'That username or email is already in use.', status: 409 };
  }
}

// Account en actor worden in dezelfde transactie aangemaakt.
const createAccount = db.transaction((username, email, passwordHash, createdBy) => {
  if (db.prepare('SELECT 1 FROM users WHERE lower(username) = ? OR lower(email) = ?').get(username, email)
    || db.prepare('SELECT 1 FROM pap_departed WHERE lower(slug) = ?').get(username)) {
    return { error: 'That username or email is already in use.', status: 409 };
  }
  const id = randomUUID();
  const siteId = randomUUID();
  db.prepare("INSERT INTO users (id, username, email, password_hash, pap_status) VALUES (?, ?, ?, ?, 'pending')")
    .run(id, username, email, passwordHash);
  db.prepare('INSERT INTO sites (id, slug, title, owner_id, enable_audio_player) VALUES (?, ?, ?, ?, 0)')
    .run(siteId, username, username, id);
  db.prepare("INSERT INTO site_members (site_id, user_id, role) VALUES (?, ?, 'admin')").run(siteId, id);
  recordPapAudit(createdBy || id, createdBy ? 'account.created' : 'account.enrolled', id, username);
  return { user: { id, username, email, role: 'member' } };
});
