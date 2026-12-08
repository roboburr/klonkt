import db from '../config/database.js';
import AP from './ActivityPubService.js';
import { canonicalLocalNoteId } from './ap-core.js';
import { deletePost } from './PostDeletion.js';
import HtmlSanitizer from './HtmlSanitizerService.js';
import { recordPapAudit } from './PapAudit.js';

function reportedNotes(report, base) {
  let objects;
  try { objects = JSON.parse(report.objects); } catch { return []; }
  if (!Array.isArray(objects)) return [];
  const targets = new Map();
  for (const uri of objects) {
    const id = canonicalLocalNoteId(base, uri);
    if (id) targets.set(id, uri);
  }
  return [...targets].map(([id, uri]) => ({ id, uri }));
}

export function reportTargets(report, base) {
  const site = db.prepare('SELECT * FROM sites WHERE slug = ?').get(report.slug);
  const byPost = db.prepare('SELECT * FROM posts WHERE id = ? AND site_id = ?');
  const history = db.prepare(`SELECT a.action, a.created_at, u.username
    FROM pap_moderation_actions a LEFT JOIN users u ON a.moderator_id = u.id
    WHERE a.slug = ? AND a.post_id = ? ORDER BY a.id DESC`);
  return reportedNotes(report, base).flatMap(({ id, uri }) => {
    const post = site && byPost.get(id, site.id);
    const actions = history.all(report.slug, id);
    if (!post) return actions.length ? [{ id, uri, post: null, actions }] : [];
    const hidden = post.status === 'moderated' && actions.some(({ action }) => action === 'hide');
    const readable = post.status === 'published' && AP.noteAudience(post) !== 'direct'
      && AP.mayReadNote(site, post, report.actor_uri);
    return hidden || readable ? [{ id, uri, post, site, actions }] : [];
  });
}

export function moderationPreview(post, base) {
  const content = HtmlSanitizer.sanitize(post.content || '');
  const localMedia = (url) => {
    if (!url) return null;
    try {
      const resolved = new URL(url, base);
      if (resolved.origin === new URL(base).origin && resolved.pathname.startsWith('/media/')) return resolved.pathname;
    } catch { /* Geen lokaal mediabestand. */ }
    return null;
  };
  // C2S voegt bijlagen al toe aan de posttekst. Losse omslagen komen uit oudere posts.
  const image = localMedia(post.cover_image_url);
  const video = localMedia(post.cover_video_url);
  return {
    content,
    media_json: JSON.stringify(video ? [{ url: video, type: 'video/mp4' }] : image ? [{ url: image, type: 'image/jpeg' }] : []),
    quote_json: post.quote_json,
    embed_json: post.embed_json,
  };
}

export const setPapReportReviewed = db.transaction((reportId, reviewed, actorId) => {
  const report = db.prepare('UPDATE ap_reports SET seen = ? WHERE id = ? AND COALESCE(seen, 0) <> ? RETURNING slug')
    .get(Number(reviewed), reportId, Number(reviewed));
  if (report) {
    recordPapAudit(actorId, reviewed ? 'moderation.report.reviewed' : 'moderation.report.reopened',
      String(reportId), report.slug, { reportId });
  }
});

const applyAction = db.transaction((target, report, moderator, action, warning) => {
  const { post, uri } = target;
  if (action === 'warning') {
    db.prepare('UPDATE posts SET nsfw = 1, content_warning = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?').run(warning, post.id);
    db.prepare('UPDATE ap_timeline SET nsfw = 1, cw = ? WHERE id = ?').run(warning, uri);
  } else {
    if (action === 'hide') {
      db.prepare("UPDATE posts SET status = 'moderated', pinned = 0, updated_at = CURRENT_TIMESTAMP WHERE id = ?").run(post.id);
    } else {
      deletePost(post.id);
    }
    db.prepare('DELETE FROM ap_timeline WHERE id = ?').run(uri);
    db.prepare('DELETE FROM ap_mentions WHERE object_uri = ?').run(uri);
    db.prepare('DELETE FROM ap_interactions WHERE object_uri = ?').run(uri);
  }
  const logged = db.prepare('INSERT INTO pap_moderation_actions (report_id, post_id, slug, moderator_id, action) VALUES (?, ?, ?, ?, ?)')
    .run(report.id, post.id, report.slug, moderator, action);
  recordPapAudit(moderator, `moderation.post.${action}`, post.id, report.slug, {
    reportId: report.id, moderationActionId: logged.lastInsertRowid,
  });
});

export function moderateReportedPost(target, report, moderator, action, warning) {
  const { post, site } = target;
  applyAction(target, report, moderator, action, warning);
  if (post.status !== 'published') return;
  const send = action === 'warning'
    ? AP.deliverUpdate(site, { ...post, nsfw: 1, content_warning: warning })
    : AP.deliverDelete(site, post);
  send.catch((error) => console.warn('[PAP] Moderatiebezorging:', error.message));
}
