import db, { isoSql } from '../config/database.js';

export const auditActionLabels = {
  'account.created': 'Account created',
  'account.enrolled': 'Account enrolled',
  'account.approved': 'Account approved',
  'account.rejected': 'Account rejected',
  'account.suspended': 'Account suspended',
  'account.restored': 'Account restored',
  'account.closing': 'Account deletion requested',
  'account.closing.cancelled': 'Account deletion cancelled',
  'account.deleted': 'Account deleted',
  'account.moderator.granted': 'Post moderator access granted',
  'account.moderator.revoked': 'Post moderator access revoked',
  'moderation.report.reviewed': 'Report marked reviewed',
  'moderation.report.reopened': 'Report reopened',
  'moderation.post.warning': 'Content warning applied',
  'moderation.post.hide': 'Post hidden',
  'moderation.post.delete': 'Post deleted',
};

// Schrijf binnen dezelfde transactie als de handeling die wordt vastgelegd.
export function recordPapAudit(actorId, action, targetId, targetName, { reportId = null, moderationActionId = null } = {}) {
  db.prepare(`INSERT INTO pap_audit_events (actor_id, actor_name, action, target_id, target_name, report_id, moderation_action_id)
    VALUES (?, (SELECT username FROM users WHERE id = ?), ?, ?, ?, ?, ?)`)
    .run(actorId, actorId, action, targetId, targetName, reportId, moderationActionId);
}

const pageSize = 50;

export function readPapAudit({ category = '', before = '' } = {}, account = null) {
  if (typeof category !== 'string' || !['', 'account', 'moderation'].includes(category)) return null;
  if (typeof before !== 'string' || (before && !/^[1-9][0-9]*$/.test(before))) return null;
  const cursor = before === '' ? null : Number(before);
  if (cursor !== null && !Number.isSafeInteger(cursor)) return null;
  const rows = db.prepare(`SELECT id, actor_id, actor_name, action, target_id, target_name, report_id,
    ${isoSql('created_at')} AS created_at
    FROM pap_audit_events WHERE (@before IS NULL OR id < @before) AND action GLOB @actions
      AND (@account IS NULL OR actor_id = @account OR (action GLOB 'account.*' AND target_id = @account)
           OR (action GLOB 'moderation.*' AND target_name IN (SELECT slug FROM sites WHERE owner_id = @account)))
    ORDER BY id DESC LIMIT @limit`).all({ before: cursor, account, actions: category ? `${category}.*` : '*', limit: pageSize + 1 });
  const auditEntries = rows.slice(0, pageSize);
  const auditBefore = rows.length > pageSize ? auditEntries.at(-1).id : null;
  return { auditEntries, auditBefore, auditCategory: category, auditPaginated: cursor !== null };
}
