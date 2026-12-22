import db, { isoSql } from '../config/database.js';

// Een auditregel hoort bij de uitvoerder én bij het doel. Eén account kan beide zijn.
const links = `account_events(account, kind, id, stamp) AS (
  SELECT actor_id, 1, id, created_at FROM pap_audit_events
  UNION ALL SELECT target_id, 1, id, created_at FROM pap_audit_events WHERE action GLOB 'account.*'
  UNION ALL SELECT s.owner_id, 1, a.id, a.created_at FROM pap_audit_events a
    JOIN sites s ON s.slug = a.target_name WHERE a.action GLOB 'moderation.*'
  UNION ALL SELECT s.owner_id, 0, r.id, r.created_at FROM ap_reports r JOIN sites s ON s.slug = r.slug
)`;

export function papDirectory() {
  // Laatste activiteit: beheer rond het account, en wanneer de app het voor het
  // laatst gebruikte (account_app_use, en de tokens van voor die tabel).
  return db.prepare(`WITH ${links}, recent AS (
    SELECT account, MAX(${isoSql('stamp')}) AS latest FROM account_events GROUP BY account
  ), used AS (
    SELECT account, MAX(stamp) AS latest FROM (
      SELECT user_id AS account, ${isoSql('used_at')} AS stamp FROM account_app_use
      UNION ALL SELECT user_id, ${isoSql('last_used_at')} FROM oauth_tokens WHERE last_used_at IS NOT NULL
    ) GROUP BY account
  )
  SELECT u.id, u.username, u.email, u.role, u.readonly, u.pap_moderator, u.pap_status, u.pap_suspended_at, u.pap_closing_at, u.pap_delete_at,
    ${isoSql('u.created_at')} AS created_at,
    max(coalesce(${isoSql('u.created_at')}, ''), coalesce(recent.latest, ''), coalesce(used.latest, '')) AS last_action,
    (SELECT slug FROM sites WHERE owner_id = u.id ORDER BY is_primary DESC, created_at, id LIMIT 1) AS slug
    FROM users u LEFT JOIN recent ON recent.account = u.id LEFT JOIN used ON used.account = u.id
    ORDER BY last_action DESC, u.username COLLATE NOCASE, u.id`).all();
}

export function readPapActivity(account, before = '') {
  const match = typeof before === 'string' && /^(\d+):([01]):([1-9]\d*)$/.exec(before);
  if (before !== '' && (!match || !match.slice(1).every(part => Number.isSafeInteger(Number(part))))) return null;
  const keys = account
    ? 'SELECT DISTINCT kind, id, stamp FROM account_events WHERE account = @account'
    : 'SELECT 0 AS kind, id, created_at AS stamp FROM ap_reports UNION ALL SELECT 1, id, created_at FROM pap_audit_events';
  const page = db.prepare(`WITH ${links}, events AS (${keys}), page AS (
    SELECT kind, id, coalesce(unixepoch(stamp), 0) AS epoch FROM events
    WHERE @before IS NULL OR (coalesce(unixepoch(stamp), 0), kind, id) < (@before, @kind, @id)
    ORDER BY epoch DESC, kind DESC, id DESC LIMIT 51
  )
  SELECT p.kind, p.id, p.epoch, coalesce(a.created_at, r.created_at) AS created_at,
    a.actor_id, coalesce(a.actor_name, r.actor_name) AS actor_name, a.action, a.target_name, a.target_id, a.report_id,
    r.slug, r.content, r.seen, r.actor_handle, r.actor_uri, r.actor_icon, r.objects
    FROM page p LEFT JOIN pap_audit_events a ON p.kind = 1 AND a.id = p.id
    LEFT JOIN ap_reports r ON p.kind = 0 AND r.id = p.id
    ORDER BY p.epoch DESC, p.kind DESC, p.id DESC`).all({
      account, before: match ? Number(match[1]) : null, kind: match ? Number(match[2]) : 0, id: match ? Number(match[3]) : 0,
    });
  const entries = page.slice(0, 50);
  const last = entries.at(-1);
  return { entries, next: page.length > 50 ? [last.epoch, last.kind, last.id].join(':') : null };
}
