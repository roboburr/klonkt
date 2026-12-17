import { createHash } from 'node:crypto';
import { setTimeout as sleep } from 'node:timers/promises';
import db, { isoSql } from '../config/database.js';
import AP from './ActivityPubService.js';

const PREFIX = 'pap-starter:';
const published = isoSql('COALESCE(p.published_at, p.created_at)');

export function starterCursor(value) {
  return typeof value === 'string' && value.startsWith(PREFIX);
}

function decodePageCursor(value) {
  if (!starterCursor(value) || value.length > 512) return null;
  try {
    const pair = JSON.parse(Buffer.from(value.slice(PREFIX.length), 'base64url').toString('utf8'));
    if (Array.isArray(pair) && pair.length === 2 && pair.every((part) => typeof part === 'string')) return pair;
  } catch { /* een ongeldige cursor heeft geen pagina */ }
  return null;
}

function snapshot(inbox, base, query, gates) {
  const before = decodePageCursor(query.before);
  const limit = Math.min(Math.max(parseInt(query.limit, 10) || 60, 1), 60);
  if (query.before && !before) return null;
  // Ook Public in cc telt mee: Shaer noemt die open zichtbaarheid stil openbaar.
  const rows = db.prepare(`
    SELECT p.*, ${published} AS published_key
      FROM posts p
      JOIN sites s ON s.id = p.site_id
      JOIN users u ON u.id = s.owner_id
     WHERE p.status = 'published'
       AND COALESCE(s.is_public, 1) = 1 AND u.pap_status = 'approved' AND u.pap_suspended_at IS NULL AND u.pap_closing_at IS NULL
       AND COALESCE(p.fan_only, 0) = 0 AND COALESCE(p.paid, 0) = 0
       AND COALESCE(p.ap_visibility, 'public') IN ('public', 'quiet')
       ${before ? `AND (${published}, p.id) < (?, ?)` : ''}
     ORDER BY published_key DESC, p.id DESC LIMIT ?
  `).all(...(before || []), limit + 1);
  const page = rows.slice(0, limit);
  const siteIds = [...new Set(page.map((post) => post.site_id))];
  const sites = siteIds.length ? db.prepare(`SELECT * FROM sites WHERE id IN (${siteIds.map(() => '?').join(',')})`).all(...siteIds) : [];
  const byId = new Map(sites.map((site) => [site.id, site]));
  const orderedItems = page.map((post) => {
    const site = byId.get(post.site_id);
    const item = AP.buildCreate(base, site, post);
    item.object.attributedTo = AP.actorObject(item.actor, AP.selfAuthor(base, site));
    item.object.attachment = AP.gateAttachments(item.object.attachment, {
      images: gates.imagesAllowed, audio: gates.musicAllowed, video: gates.videoAllowed,
    });
    if (!gates.quotesAllowed) {
      delete item.object.quote;
      delete item.object.quoteUri;
      delete item.object._misskey_quote;
    }
    return item;
  });
  const last = page.at(-1);
  const next = rows.length > limit && last
    ? `${inbox}?before=${encodeURIComponent(PREFIX + Buffer.from(JSON.stringify([last.published_key, last.id])).toString('base64url'))}&limit=${limit}`
    : undefined;
  return { orderedItems, next };
}

export async function starterFeed(req, res, base, auth, gates, capabilities, waitSeconds) {
  const id = `${base}/ap/users/${encodeURIComponent(auth.site.slug)}/inbox`;
  const caps = { ...capabilities, 'shaer:compose': false, 'shaer:replies': false, 'shaer:messages': false, 'shaer:accountMove': false };
  let page = snapshot(id, base, req.query, gates);
  if (!page) return res.sendStatus(400);
  const cursorOf = (value) => PREFIX + createHash('sha256').update(JSON.stringify([value, caps])).digest('base64url');
  let cursor = cursorOf(page);
  if (!req.query.before && req.query.since === cursor) {
    const controller = new AbortController();
    const abort = () => controller.abort();
    res.once('close', abort);
    const state = db.prepare('SELECT pap_status, pap_suspended_at, pap_closing_at FROM users WHERE id = ?');
    const deadline = Date.now() + waitSeconds * 1000;
    try {
      do {
        const user = state.get(auth.user.id);
        if (user?.pap_suspended_at) return res.status(403).json({ error: 'account_suspended' });
        if (user?.pap_closing_at) return res.status(401).json({ error: 'invalid_token' });
        if (user?.pap_status === 'approved') return 'approved';
        if (user?.pap_status !== 'pending') return res.sendStatus(403);
        const remaining = deadline - Date.now();
        if (remaining <= 0) break;
        await sleep(Math.min(remaining, 2000), undefined, { signal: controller.signal });
      } while (!controller.signal.aborted);
    } catch (error) {
      if (error.name === 'AbortError') return undefined;
      throw error;
    } finally { res.off('close', abort); }
    if (controller.signal.aborted) return undefined;
    page = snapshot(id, base, req.query, gates);
    cursor = cursorOf(page);
    if (req.query.since === cursor) return res.set('Vary', 'Authorization').set('Cache-Control', 'private, no-store').status(304).end();
  }
  const paged = !!req.query.before;
  return AP.sendAP(res, {
    '@context': AP.AP_CONTEXT, id: paged ? `${id}?before=${encodeURIComponent(req.query.before)}` : id,
    type: paged ? 'OrderedCollectionPage' : 'OrderedCollection',
    partOf: paged ? id : undefined,
    ...page,
    'shaer:capabilities': caps,
    'shaer:feedMode': 'starter',
    'shaer:cursor': cursor,
  }, 'private, no-store');
}
