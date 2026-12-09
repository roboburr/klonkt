/**
 * ActivityLogService — overzicht van alles wat de eigenaar van een site zelf
 * heeft gedaan: boosts, likes, reacties/berichten, gepubliceerde posts,
 * gevolgde accounts en blokkades.
 *
 * Puur lokaal uit SQLite (geen netwerkverzoeken), zodat /boosts altijd direct
 * laadt op desktop en mobiel.
 */
import db from '../config/database.js';

const VALID_TABS = new Set(['all', 'boosts', 'likes', 'replies', 'posts', 'follows', 'blocks']);

function safeHttpUrl(u) {
  return typeof u === 'string' && /^https?:\/\//i.test(u.trim()) ? u.trim() : null;
}

function safeMediaUrl(u) {
  if (typeof u !== 'string') return null;
  const s = u.trim();
  if (/^https?:\/\//i.test(s) || (s.startsWith('/') && !s.startsWith('//'))) return s;
  return null;
}

/** Normaliseer SQLite 'YYYY-MM-DD HH:MM:SS' (UTC) en ISO-strings naar één sorteerbare UTC-ISO. */
export function toIsoTimestamp(raw) {
  if (!raw) return '';
  const s = String(raw).trim();
  if (!s) return '';
  if (/^\d{4}-\d{2}-\d{2}[ T]\d{2}:\d{2}:\d{2}$/.test(s)) {
    return s.replace(' ', 'T') + 'Z';
  }
  const ms = Date.parse(s);
  return Number.isFinite(ms) ? new Date(ms).toISOString() : '';
}

function decodeBasicEntities(s) {
  return String(s || '')
    .replace(/&nbsp;/gi, ' ')
    .replace(/&amp;/gi, '&')
    .replace(/&lt;/gi, '<')
    .replace(/&gt;/gi, '>')
    .replace(/&quot;/gi, '"')
    .replace(/&#39;|&apos;/gi, "'")
    .replace(/&#(\d+);/g, (_, n) => {
      const code = parseInt(n, 10);
      return Number.isFinite(code) && code > 0 && code < 0x110000 ? String.fromCodePoint(code) : '';
    });
}

function htmlToText(html) {
  return decodeBasicEntities(
    String(html || '')
      .replace(/\[\[(track|album|playlist):[^\]]+\]\]/gi, ' ')
      .replace(/<br\s*\/?>/gi, ' ')
      .replace(/<\/p>/gi, ' ')
      .replace(/<[^>]+>/g, ' '),
  )
    .replace(/\s+/g, ' ')
    .trim();
}

function tidySnippet(text, maxLen = 220) {
  const cleaned = String(text || '')
    .replace(/^RE:\s*https?:\/\/\S+\s*/i, '')
    .trim();
  if (!cleaned) return '';
  return cleaned.length > maxLen ? cleaned.slice(0, maxLen - 1).trimEnd() + '…' : cleaned;
}

function extractLeadingTitle(html) {
  const m = String(html || '').match(/^\s*<p>\s*<strong>([\s\S]*?)<\/strong>\s*<\/p>/i);
  if (!m) return '';
  const t = htmlToText(m[1]);
  return t.length > 110 ? t.slice(0, 109).trimEnd() + '…' : t;
}

function stripLeadingTitle(html) {
  return String(html || '').replace(/^\s*<p>\s*<strong>[\s\S]*?<\/strong>\s*<\/p>/i, '');
}

function firstImageFromMediaJson(mediaJson) {
  if (!mediaJson) return null;
  try {
    const arr = JSON.parse(mediaJson);
    if (!Array.isArray(arr)) return null;
    for (const m of arr) {
      if (!m || typeof m !== 'object') continue;
      if (m.poster && safeMediaUrl(m.poster)) return safeMediaUrl(m.poster);
      if (m.url && (!m.type || /^image\//i.test(m.type))) {
        const u = safeMediaUrl(m.url);
        if (u) return u;
      }
    }
  } catch { /* ongeldige media_json */ }
  return null;
}

function deriveHandleFromUri(uri) {
  try {
    const u = new URL(String(uri || ''));
    const seg = u.pathname.replace(/\/+$/, '').split('/').filter(Boolean).pop() || '';
    return seg ? `@${seg.replace(/^@/, '')}@${u.host}` : u.host;
  } catch {
    return '';
  }
}

function hostLabel(uri) {
  try {
    const u = new URL(String(uri || ''));
    return u.host + (u.pathname && u.pathname !== '/' ? u.pathname : '');
  } catch {
    return String(uri || '');
  }
}

function safeQuery(sql, ...params) {
  try {
    return db.prepare(sql).all(...params);
  } catch {
    return [];
  }
}

/**
 * Bouwt de volledige activiteitenlog voor een site.
 *
 * @param {object} site - site-rij ({ id, slug })
 * @param {object} opts
 * @param {string} [opts.tab='all'] - all|boosts|likes|replies|posts|follows|blocks
 * @param {string} [opts.q='']      - vrije zoekterm
 * @param {number} [opts.limit=40]
 * @param {number} [opts.offset=0]
 * @param {string} [opts.siteUrlBase='']
 */
export function getSiteActivityLog(site, opts = {}) {
  const emptyCounts = { all: 0, boosts: 0, likes: 0, replies: 0, posts: 0, follows: 0, blocks: 0 };
  if (!site || !site.slug) {
    return { tab: 'all', q: '', items: [], counts: emptyCounts, total: 0, hasMore: false, nextOffset: 0 };
  }

  const slug = site.slug;
  const siteId = site.id;
  const base = opts.siteUrlBase || '';
  const tab = VALID_TABS.has(opts.tab) ? opts.tab : 'all';
  const q = String(opts.q || '').trim();
  const qLower = q.toLowerCase();
  const limit = Math.min(Math.max(parseInt(opts.limit, 10) || 40, 1), 100);
  const offset = Math.max(0, parseInt(opts.offset, 10) || 0);

  const all = [];

  // ── 1. Boosts & Likes (ap_my_reactions) ────────────────────────────────
  const reactions = safeQuery(
    `SELECT rowid, target_uri, kind, created_at
       FROM ap_my_reactions
      WHERE site_slug = ? AND kind IN ('boost', 'like')
      ORDER BY created_at DESC, rowid DESC`,
    slug,
  );

  if (reactions.length) {
    const targetUris = [...new Set(reactions.map((r) => r.target_uri).filter(Boolean))];
    const tlByKey = new Map();
    const tlRows = safeQuery(
      `SELECT id, url, author_uri, author_name, author_handle, author_icon, author_url,
              content, media_json, visibility, published
         FROM ap_timeline
        WHERE slug = ? AND (id IN (${targetUris.map(() => '?').join(',')}) OR url IN (${targetUris.map(() => '?').join(',')}))`,
      slug, ...targetUris, ...targetUris,
    );
    for (const t of tlRows) {
      if (t.id) tlByKey.set(t.id, t);
      if (t.url && !tlByKey.has(t.url)) tlByKey.set(t.url, t);
    }

    // Fallback voor reacties op opmerkingen onder eigen posts (ap_interactions).
    const missingUris = targetUris.filter((u) => !tlByKey.has(u));
    const interByUri = new Map();
    if (missingUris.length && siteId) {
      const iRows = safeQuery(
        `SELECT i.object_uri, i.actor_uri, i.actor_name, i.actor_handle, i.actor_icon, i.actor_url,
                i.content, i.media_json, i.visibility, p.slug AS post_slug, p.title AS post_title
           FROM ap_interactions i
           JOIN posts p ON p.id = i.post_id
          WHERE p.site_id = ? AND i.object_uri IN (${missingUris.map(() => '?').join(',')})`,
        siteId, ...missingUris,
      );
      for (const r of iRows) {
        if (r.object_uri) interByUri.set(r.object_uri, r);
      }
    }

    for (const r of reactions) {
      const tl = tlByKey.get(r.target_uri);
      const inter = !tl ? interByUri.get(r.target_uri) : null;
      const src = tl || inter;
      const isBoost = r.kind === 'boost';
      const title = src ? extractLeadingTitle(src.content) : '';
      const rawBody = src ? (title ? stripLeadingTitle(src.content) : src.content) : '';
      const snippet = tidySnippet(htmlToText(rawBody));
      const viewUrl = tl
        ? (safeHttpUrl(tl.url) || safeHttpUrl(tl.id) || safeHttpUrl(r.target_uri))
        : (inter && inter.post_slug ? `${base}/${inter.post_slug}` : safeHttpUrl(r.target_uri));
      const isExternal = !!(viewUrl && /^https?:\/\//i.test(viewUrl));
      const vis = src ? (src.visibility || null) : null;
      const inCirkel = isBoost && !!tl && (vis === 'public' || vis === 'unlisted');

      all.push({
        id: `${r.kind}:${r.rowid}`,
        kind: r.kind,
        tab: isBoost ? 'boosts' : 'likes',
        at: toIsoTimestamp(r.created_at),
        actorName: src?.author_name || src?.actor_name || src?.author_handle || src?.actor_handle || hostLabel(r.target_uri),
        actorHandle: src?.author_handle || src?.actor_handle || (src?.author_uri || src?.actor_uri ? deriveHandleFromUri(src.author_uri || src.actor_uri) : ''),
        actorIcon: safeMediaUrl(src?.author_icon || src?.actor_icon || null),
        actorUrl: safeHttpUrl(src?.author_url || src?.actor_url || null),
        title: title || (inter && inter.post_title ? inter.post_title : ''),
        snippet: snippet || (!title ? hostLabel(r.target_uri) : ''),
        thumb: firstImageFromMediaJson(src?.media_json),
        url: viewUrl,
        isExternal,
        targetUri: r.target_uri,
        targetAuthor: src?.author_uri || src?.actor_uri || '',
        visibility: vis,
        inCirkel,
        inTimeline: !!tl,
      });
    }
  }

  // ── 2. Replies & Direct Messages (ap_outbox) ───────────────────────────
  const outboxRows = safeQuery(
    `SELECT id, post_slug, in_reply_to, to_actor, to_handle, content, visibility, wave, help_request, created_at
       FROM ap_outbox
      WHERE site_slug = ?
      ORDER BY created_at DESC`,
    slug,
  );
  for (const o of outboxRows) {
    const isDirect = o.visibility === 'direct';
    const handle = o.to_handle || deriveHandleFromUri(o.to_actor) || '';
    const snippet = tidySnippet(htmlToText(o.content));
    const localUrl = o.post_slug ? `${base}/${o.post_slug}` : null;
    const remoteUrl = safeHttpUrl(o.in_reply_to);
    const viewUrl = localUrl || remoteUrl;
    all.push({
      id: `outbox:${o.id}`,
      kind: isDirect ? 'dm' : 'reply',
      tab: 'replies',
      at: toIsoTimestamp(o.created_at),
      actorName: handle || hostLabel(o.in_reply_to || ''),
      actorHandle: handle,
      actorIcon: null,
      actorUrl: safeHttpUrl(o.to_actor),
      title: '',
      snippet,
      thumb: null,
      url: viewUrl,
      isExternal: !localUrl && !!remoteUrl,
      targetUri: o.in_reply_to || '',
      visibility: o.visibility || 'public',
      wave: !!o.wave,
      helpRequest: !!o.help_request,
    });
  }

  // ── 3. Own Published Posts (posts) ─────────────────────────────────────
  if (siteId) {
    const postRows = safeQuery(
      `SELECT id, slug, title, content, cover_image_url, type, ap_visibility, published_at, created_at
         FROM posts
        WHERE site_id = ? AND status = 'published'
        ORDER BY COALESCE(published_at, created_at) DESC`,
      siteId,
    );
    for (const p of postRows) {
      const snippet = tidySnippet(htmlToText(p.content));
      all.push({
        id: `post:${p.id}`,
        kind: 'post',
        tab: 'posts',
        at: toIsoTimestamp(p.published_at || p.created_at),
        actorName: '',
        actorHandle: '',
        actorIcon: null,
        actorUrl: null,
        title: p.title || '',
        snippet,
        thumb: safeMediaUrl(p.cover_image_url),
        url: `${base}/${p.slug}`,
        editUrl: `${base}/posts/${p.id}/edit`,
        isExternal: false,
        visibility: p.ap_visibility || 'public',
        postType: p.type || 'post',
      });
    }
  }

  // ── 4. Followed Accounts (ap_following) ────────────────────────────────
  const followRows = safeQuery(
    `SELECT id, actor_uri, handle, name, icon, url, status, auto_boost, created_at
       FROM ap_following
      WHERE slug = ?
      ORDER BY created_at DESC`,
    slug,
  );
  for (const f of followRows) {
    const handle = f.handle || deriveHandleFromUri(f.actor_uri);
    all.push({
      id: `follow:${f.id}`,
      kind: 'follow',
      tab: 'follows',
      at: toIsoTimestamp(f.created_at),
      actorName: f.name || handle || f.actor_uri,
      actorHandle: handle,
      actorIcon: safeMediaUrl(f.icon),
      actorUrl: safeHttpUrl(f.url) || safeHttpUrl(f.actor_uri),
      title: '',
      snippet: '',
      thumb: null,
      url: safeHttpUrl(f.url) || safeHttpUrl(f.actor_uri),
      isExternal: true,
      featured: !!f.auto_boost,
      pending: f.status === 'pending',
    });
  }

  // ── 5. Blocks (ap_blocks) ──────────────────────────────────────────────
  const blockRows = safeQuery(
    `SELECT id, target, kind, label, created_at
       FROM ap_blocks
      WHERE slug = ?
      ORDER BY created_at DESC`,
    slug,
  );
  for (const b of blockRows) {
    all.push({
      id: `block:${b.id}`,
      kind: 'block',
      tab: 'blocks',
      at: toIsoTimestamp(b.created_at),
      actorName: b.label || b.target,
      actorHandle: b.kind === 'domain' ? b.target : '',
      actorIcon: null,
      actorUrl: null,
      title: '',
      snippet: '',
      thumb: null,
      url: `${base}/blocking`,
      isExternal: false,
      blockKind: b.kind || 'actor',
    });
  }

  // Nieuwste eerst over alle bronnen heen.
  all.sort((a, b) => (b.at || '').localeCompare(a.at || ''));

  // Eventueel zoeken op vrije tekst.
  const searched = qLower
    ? all.filter((it) => {
        const hay = [it.actorName, it.actorHandle, it.title, it.snippet, it.targetUri, it.url]
          .filter(Boolean)
          .join(' ')
          .toLowerCase();
        return hay.includes(qLower);
      })
    : all;

  // Tellingen per tab (weerspiegelen de huidige zoekopdracht als er gezocht wordt).
  const counts = { all: searched.length, boosts: 0, likes: 0, replies: 0, posts: 0, follows: 0, blocks: 0 };
  for (const it of searched) {
    if (counts[it.tab] != null) counts[it.tab]++;
  }

  const filtered = tab === 'all' ? searched : searched.filter((it) => it.tab === tab);
  const page = filtered.slice(offset, offset + limit);
  const hasMore = filtered.length > offset + limit;

  return {
    tab,
    q,
    items: page,
    counts,
    total: filtered.length,
    hasMore,
    nextOffset: offset + limit,
  };
}

export default { getSiteActivityLog, toIsoTimestamp };
