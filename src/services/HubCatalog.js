import crypto from 'crypto';
import { safeFetch } from './ap-transport.js';
import { hubUrl } from './hub-invite.js';
import HtmlSanitizerService from './HtmlSanitizerService.js';

const cache = new Map();
const imageCache = new Map();
const actorMovedCache = new Map();
const audioNoteCache = new Map();
const itemLookup = new Map();
const recentItemLookup = new Map();
const recentTrackLookup = new Map();
const IMAGE_CACHE_TTL_MS = 30 * 60 * 1000;
const AUDIO_CACHE_HIT_TTL_MS = 60 * 60 * 1000;
const AUDIO_CACHE_MISS_TTL_MS = 10 * 60 * 1000;
const ENRICH_TIMEOUT_MS = 1500;
const ENRICH_CONCURRENCY = 6;

function webUrl(value) {
  try {
    const url = new URL(value);
    if (url.protocol === 'https:' && !url.username && !url.password) return url.href;
  } catch { /* Geen webadres. */ }
  return null;
}

function resolveWebUrl(value, base) {
  if (typeof value !== 'string') return null;
  const trimmed = value.trim();
  if (!trimmed) return null;
  const direct = webUrl(trimmed);
  if (direct) return direct;
  if (!base) return null;
  try {
    return webUrl(new URL(trimmed, base).href);
  } catch {
    return null;
  }
}

function imageCompareKey(url) {
  try {
    const u = new URL(url);
    const p = u.pathname.replace(/^\/media\/thumb\/\d+\//, '/media/');
    return u.origin + p + u.search;
  } catch {
    return url;
  }
}

const unescapeAttr = (s) => String(s || '')
  .replace(/&quot;/g, '"')
  .replace(/&#39;|&apos;/g, "'")
  .replace(/&lt;/g, '<')
  .replace(/&gt;/g, '>')
  .replace(/&amp;/g, '&');

const escAttr = (s) => String(s || '')
  .replace(/&/g, '&amp;')
  .replace(/"/g, '&quot;')
  .replace(/</g, '&lt;')
  .replace(/>/g, '&gt;');

function attrOf(tag, name) {
  const m = tag.match(new RegExp(`\\b${name}\\s*=\\s*(?:"([^"]*)"|'([^']*)'|([^\\s>]+))`, 'i'));
  return m ? unescapeAttr(m[1] ?? m[2] ?? m[3] ?? '') : '';
}

function appendUniqueImage(list, seenKeys, rawUrl, name = '', baseUrl = null) {
  const url = resolveWebUrl(rawUrl, baseUrl);
  if (!url) return;
  const key = imageCompareKey(url);
  if (seenKeys.has(key)) return;
  seenKeys.add(key);
  list.push({ url, ...(name ? { name: text(name, 300) } : {}) });
}

function collectImages(item, baseUrl) {
  const images = [];
  const seenKeys = new Set();
  appendUniqueImage(images, seenKeys, item.image, text(item.image_alt || item.imageAlt), baseUrl);
  for (const source of [item.images, item.attachments, item.attachment, item.media]) {
    if (!Array.isArray(source)) continue;
    for (const entry of source.slice(0, 24)) {
      if (typeof entry === 'string') {
        appendUniqueImage(images, seenKeys, entry, '', baseUrl);
      } else if (entry && typeof entry === 'object') {
        const type = String(entry.type || '');
        const mt = String(entry.mediaType || entry.mimeType || '');
        if ((type && type !== 'Image') && (!mt || !/^image\//i.test(mt))) continue;
        if (!type && mt && !/^image\//i.test(mt)) continue;
        appendUniqueImage(images, seenKeys, entry.url || entry.href, entry.name || entry.alt || '', baseUrl);
      }
    }
  }
  return images;
}

function normalizeContentImages(html, baseUrl, coverKeys) {
  if (!html || !/<img\b/i.test(html)) return html;
  return html.replace(/<img\b[^>]*>/gi, (tag) => {
    const src = attrOf(tag, 'src');
    const resolved = resolveWebUrl(src, baseUrl);
    if (!resolved) return '';
    if (coverKeys.has(imageCompareKey(resolved))) return '';
    return tag.replace(/\bsrc\s*=\s*(?:"[^"]*"|'[^']*'|[^\s>]+)/i, `src="${escAttr(resolved)}"`);
  });
}

function linkMatchesEmbed(href, embed) {
  if (!href || !embed) return false;
  let u;
  try { u = new URL(href); } catch { return false; }
  const host = u.hostname.toLowerCase().replace(/^www\./, '');
  if (embed.url) {
    try {
      const eu = new URL(embed.url);
      if (eu.hostname.toLowerCase().replace(/^www\./, '') === host && eu.pathname === u.pathname && eu.search === u.search) return true;
    } catch {}
  }
  const ref = String(embed.ref || '');
  if (embed.provider === 'youtube' && (host === 'youtube.com' || host === 'youtu.be' || host === 'm.youtube.com' || host === 'music.youtube.com')) {
    const videoId = ref.startsWith('list:') ? '' : ref.split('?list=')[0];
    const listId = ref.startsWith('list:') ? ref.slice(5) : (ref.split('?list=')[1] || '');
    const hrefV = host === 'youtu.be' ? u.pathname.slice(1).split('/')[0] : (u.searchParams.get('v') || u.pathname.match(/^\/(?:embed|shorts|live)\/([^/?#]+)/)?.[1] || '');
    const hrefList = u.searchParams.get('list') || '';
    if (videoId && hrefV === videoId) return true;
    if (listId && hrefList === listId) return true;
  }
  if (embed.provider === 'vimeo' && host.endsWith('vimeo.com')) {
    const id = ref.replace(/[^0-9]/g, '');
    if (id && u.pathname.includes('/' + id)) return true;
  }
  if (embed.provider === 'spotify' && host === 'open.spotify.com') {
    const parts = ref.replace(/^spotify:/, '').split(/[:/]/);
    if (parts.length >= 2 && u.pathname.includes(`/${parts[0]}/${parts[1]}`)) return true;
  }
  if (embed.provider === 'soundcloud' && host.endsWith('soundcloud.com') && embed.url) {
    try { return new URL(embed.url).pathname === u.pathname; } catch {}
  }
  if ((embed.provider === 'applemusic' && host.endsWith('music.apple.com'))
    || (embed.provider === 'tidal' && host.endsWith('tidal.com'))
    || (embed.provider === 'deezer' && host.endsWith('deezer.com'))) {
    try { return embed.url && new URL(embed.url).pathname === u.pathname; } catch {}
  }
  return false;
}

function stripEmbeddedLinks(html, embed) {
  if (!html || !embed || !html.includes('<a')) return html;
  let out = html.replace(/<a\b([^>]*)>([\s\S]*?)<\/a>/gi, (match, attrs, inner) => {
    const href = attrOf('<a' + attrs + '>', 'href');
    if (!linkMatchesEmbed(href, embed)) return match;
    const plain = inner.replace(/<[^>]+>/g, '').trim();
    if (!plain || /^https?:\/\/\S+$/i.test(plain) || plain.replace(/^https?:\/\/(?:www\.)?/i, '') === href.replace(/^https?:\/\/(?:www\.)?/i, '')) {
      return '';
    }
    return match;
  });
  out = out.replace(/<p>\s*(?:&nbsp;|\u00a0|<br\s*\/?>)*\s*<\/p>/gi, '');
  return out;
}

function findDivEnd(html, openTagEnd) {
  const tagRe = /<\/?div\b[^>]*>/gi;
  tagRe.lastIndex = openTagEnd;
  let depth = 1;
  let match;
  while ((match = tagRe.exec(html)) !== null) {
    if (match[0].startsWith('</')) depth -= 1;
    else depth += 1;
    if (depth === 0) return match.index;
  }
  return -1;
}

function extractDivBlock(html, className) {
  const openRe = new RegExp(`<div\\b[^>]*\\bclass\\s*=\\s*(?:"[^"]*\\b${className}\\b[^"]*"|'[^']*\\b${className}\\b[^']*')[^>]*>`, 'i');
  const m = openRe.exec(html);
  if (!m) return '';
  const start = m.index + m[0].length;
  const end = findDivEnd(html, start);
  return end === -1 ? '' : html.slice(start, end);
}

function stripNonContentContainers(html) {
  const skipRe = /<div\b[^>]*\bclass\s*=\s*(?:"[^"]*\b(?:post-album|post-audio-track|tl-quote|folio-embed|pcms-embed)\b[^"]*"|'[^']*\b(?:post-album|post-audio-track|tl-quote|folio-embed|pcms-embed)\b[^']*')[^>]*>/i;
  let out = html;
  while (true) {
    const m = skipRe.exec(out);
    if (!m) break;
    const end = findDivEnd(out, m.index + m[0].length);
    if (end === -1) break;
    const closeLen = out.slice(end).match(/^<\/div\s*>/i)?.[0].length || 6;
    out = out.slice(0, m.index) + out.slice(end + closeLen);
  }
  return out;
}

function extractPostContentImages(html, baseUrl) {
  const body = extractDivBlock(html, 'post-content');
  if (!body) return [];
  const cleanBody = stripNonContentContainers(body);
  const out = [];
  const seen = new Set();
  for (const m of cleanBody.matchAll(/<img\b[^>]*>/gi)) {
    const tag = m[0];
    const cls = attrOf(tag, 'class');
    if (/\b(?:emoji|pat-sitelogo|post-album-cover-img|tl-quote-avatar|avatar)\b/i.test(cls)) continue;
    if (/\bdata-ios-mp4\b/i.test(tag)) continue;
    const src = attrOf(tag, 'src');
    const alt = attrOf(tag, 'alt');
    appendUniqueImage(out, seen, src, alt, baseUrl);
  }
  return out;
}

function extractApImages(obj, baseUrl) {
  const atts = Array.isArray(obj?.attachment) ? obj.attachment : (obj?.attachment ? [obj.attachment] : []);
  const out = [];
  const seen = new Set();
  for (const a of atts) {
    if (!a || typeof a !== 'object') continue;
    const mt = String(a.mediaType || '');
    if (a.type !== 'Image' && !/^image\//i.test(mt)) continue;
    appendUniqueImage(out, seen, a.url || a.href, a.name || '', baseUrl);
  }
  return out;
}

export async function fetchPostImages(targetUrl) {
  const existing = imageCache.get(targetUrl);
  if (existing && existing.until > Date.now()) return existing.promise;
  if (imageCache.size >= 500) imageCache.delete(imageCache.keys().next().value);
  const entry = { until: Date.now() + 60000 };
  entry.promise = (async () => {
    try {
      const response = await safeFetch(targetUrl, {
        headers: { Accept: 'text/html,application/xhtml+xml' },
        signal: AbortSignal.timeout(ENRICH_TIMEOUT_MS),
      }, 1);
      if (!response?.ok) return [];
      const ct = (response.headers.get('Content-Type') || '').toLowerCase();
      if (ct.includes('json')) {
        const data = await response.json();
        entry.until = Date.now() + IMAGE_CACHE_TTL_MS;
        return extractApImages(data, targetUrl);
      }
      if (!ct || ct.includes('html')) {
        const html = (await response.text()).slice(0, 250000);
        entry.until = Date.now() + IMAGE_CACHE_TTL_MS;
        return extractPostContentImages(html, targetUrl);
      }
    } catch { /* Geen extra beelden beschikbaar. */ }
    return [];
  })();
  imageCache.set(targetUrl, entry);
  return entry.promise;
}

export async function enrichTimelineImages(rows) {
  if (!Array.isArray(rows) || !rows.length) return rows;
  const targets = [];
  for (const row of rows) {
    if (!row || !row.url) continue;
    const url = webUrl(row.url);
    if (!url || /<img\b/i.test(row.content || '')) continue;
    let media = [];
    try { media = JSON.parse(row.media_json || '[]'); } catch { media = []; }
    if (!Array.isArray(media)) media = [];
    if (media.some((m) => m?.film)) continue;   // een PeerTube-video brengt zijn eigen plaatje mee
    const imgCount = media.filter((m) => m && m.url && (!m.type || /^image\//i.test(m.type))).length;
    if (imgCount <= 1) targets.push({ row, url, media });
  }
  if (!targets.length) return rows;
  let cursor = 0;
  const worker = async () => {
    while (cursor < targets.length) {
      const { row, url, media } = targets[cursor++];
      const extra = await fetchPostImages(url);
      if (!extra.length) continue;
      const seen = new Set(media.filter((m) => m && m.url).map((m) => imageCompareKey(m.url)));
      let added = false;
      for (const img of extra) {
        const key = imageCompareKey(img.url);
        if (seen.has(key)) continue;
        seen.add(key);
        media.push({ url: img.url, ...(img.name ? { name: img.name } : {}) });
        added = true;
      }
      if (added) row.media_json = JSON.stringify(media);
    }
  };
  await Promise.all(Array.from({ length: Math.min(ENRICH_CONCURRENCY, targets.length) }, worker));
  return rows;
}

function pickApAudioLink(rawUrl, fallbackType = '') {
  const links = Array.isArray(rawUrl) ? rawUrl : (rawUrl ? [rawUrl] : []);
  for (const l of links) {
    const href = webUrl(typeof l === 'string' ? l : l?.href);
    const mt = String((l && typeof l === 'object' ? l.mediaType : '') || fallbackType || '').trim();
    if (href && (!mt || /^audio\//i.test(mt))) return { url: href, type: /^audio\//i.test(mt) ? mt : 'audio/mpeg' };
  }
  return null;
}

function extractApMixtape(obj) {
  if (obj?.type !== 'Mixtape' || typeof obj.id !== 'string' || !webUrl(obj.id) || !Array.isArray(obj.orderedItems)) return null;
  const orderedItems = [];
  for (const track of obj.orderedItems.slice(0, 100)) {
    if (!track || (track.type !== 'Audio' && !/^audio\//i.test(String(track.mediaType || '')))) continue;
    const picked = pickApAudioLink(track.url, track.mediaType);
    if (!picked) continue;
    orderedItems.push({
      type: 'Audio',
      name: typeof track.name === 'string' ? track.name.trim().slice(0, 1500) || undefined : undefined,
      duration: typeof track.duration === 'string' ? track.duration.trim().slice(0, 64) || undefined : undefined,
      mediaType: picked.type,
      url: picked.url,
    });
  }
  if (!orderedItems.length) return null;
  const credit = obj.artist_credit?.[0];
  const artist = (typeof credit?.credit === 'string' ? credit.credit.trim() : '')
    || (typeof credit?.artist?.name === 'string' ? credit.artist.name.trim() : '');
  const imgUrl = webUrl(typeof obj.image === 'string' ? obj.image : (obj.image?.url || obj.image?.href));
  return {
    type: 'Mixtape',
    id: webUrl(obj.id),
    name: typeof obj.name === 'string' ? obj.name.trim().slice(0, 300) || undefined : undefined,
    duration: typeof obj.duration === 'string' ? obj.duration.trim().slice(0, 64) || undefined : undefined,
    artist_credit: artist ? [{ credit: artist.slice(0, 200) }] : undefined,
    image: imgUrl ? { type: 'Image', url: imgUrl } : undefined,
    orderedItems,
    totalItems: orderedItems.length,
  };
}

function extractApAudio(note) {
  const atts = Array.isArray(note?.attachment) ? note.attachment : (note?.attachment ? [note.attachment] : []);
  const tracks = [];
  const mixtapes = [];
  const seenUrls = new Set();
  for (const a of atts) {
    if (!a || typeof a !== 'object') continue;
    if (a.type === 'Mixtape') {
      const mx = extractApMixtape(a);
      if (mx) mixtapes.push({ mixtape: mx });
      continue;
    }
    const mt = String(a.mediaType || '');
    if (a.type !== 'Audio' && !/^audio\//i.test(mt)) continue;
    const picked = pickApAudioLink(a.url || a.href, mt);
    if (!picked || seenUrls.has(picked.url)) continue;
    seenUrls.add(picked.url);
    const entry = { url: picked.url, type: picked.type };
    if (typeof a.name === 'string' && a.name.trim()) entry.name = a.name.trim().slice(0, 1500);
    if (typeof a.duration === 'string' && a.duration.trim()) entry.duration = a.duration.trim().slice(0, 64);
    const iconUrl = webUrl(typeof a.icon === 'string' ? a.icon : (a.icon?.url || a.icon?.href));
    if (iconUrl) entry.poster = iconUrl;
    tracks.push(entry);
  }
  return { tracks, mixtapes };
}

async function fetchMovedOrigin(authorUri) {
  const actorUrl = webUrl(authorUri);
  if (!actorUrl) return '';
  const existing = actorMovedCache.get(actorUrl);
  if (existing && existing.until > Date.now()) return existing.promise;
  if (actorMovedCache.size >= 300) actorMovedCache.delete(actorMovedCache.keys().next().value);
  const entry = { until: Date.now() + IMAGE_CACHE_TTL_MS };
  entry.promise = (async () => {
    try {
      const res = await safeFetch(actorUrl, {
        headers: { Accept: 'application/activity+json, application/ld+json' },
        signal: AbortSignal.timeout(ENRICH_TIMEOUT_MS),
      }, 1);
      if (!res?.ok) return '';
      const ct = (res.headers.get('Content-Type') || '').toLowerCase();
      if (!ct.includes('json')) return '';
      const data = await res.json();
      const moved = webUrl(data?.movedTo);
      if (!moved) return '';
      const movedOrigin = new URL(moved).origin;
      return movedOrigin !== new URL(actorUrl).origin ? movedOrigin : '';
    } catch { return ''; }
  })();
  actorMovedCache.set(actorUrl, entry);
  return entry.promise;
}

async function fetchApNoteAudio(url) {
  try {
    const res = await safeFetch(url, {
      headers: { Accept: 'application/activity+json, application/ld+json' },
      signal: AbortSignal.timeout(ENRICH_TIMEOUT_MS),
    }, 1);
    if (!res?.ok) return null;
    const ct = (res.headers.get('Content-Type') || '').toLowerCase();
    if (!ct.includes('json')) return null;
    const note = await res.json();
    const extracted = extractApAudio(note);
    return (extracted.tracks.length || extracted.mixtapes.length) ? extracted : null;
  } catch {
    return null;
  }
}

async function resolveOpenTimelineAudio(row) {
  const idUrl = webUrl(row?.id);
  const pageUrl = webUrl(row?.url);
  const cacheKey = idUrl || pageUrl;
  if (!cacheKey) return null;
  const existing = audioNoteCache.get(cacheKey);
  if (existing && existing.until > Date.now()) return existing.promise;
  if (audioNoteCache.size >= 500) audioNoteCache.delete(audioNoteCache.keys().next().value);
  const entry = { until: Date.now() + AUDIO_CACHE_MISS_TTL_MS };
  entry.promise = (async () => {
    const tried = new Set();
    const attempt = async (u) => {
      if (!u || tried.has(u)) return null;
      tried.add(u);
      return fetchApNoteAudio(u);
    };
    let found = await attempt(idUrl);
    if (!found && pageUrl) found = await attempt(pageUrl);
    if (!found && row?.author_uri) {
      const movedOrigin = await fetchMovedOrigin(row.author_uri);
      if (movedOrigin) {
        if (idUrl) {
          try {
            const p = new URL(idUrl);
            if (p.origin !== movedOrigin) found = await attempt(movedOrigin + p.pathname);
          } catch {}
        }
        if (!found && pageUrl) {
          try {
            const p = new URL(pageUrl);
            if (p.origin !== movedOrigin) found = await attempt(movedOrigin + p.pathname);
          } catch {}
        }
      }
    }
    if (found) entry.until = Date.now() + AUDIO_CACHE_HIT_TTL_MS;
    return found;
  })();
  audioNoteCache.set(cacheKey, entry);
  return entry.promise;
}

/**
 * Verrijk Klonkt-audioposts (🎵) in ap_timeline die eerder zonder open audio
 * binnenkwamen (bijv. voordat de maker `fedi_open` aanzette of verhuisde via
 * ActivityPub `movedTo`). Haalt uitsluitend publieke AP Audio/Mixtape-bijlagen
 * op zodat deze posts in News precies als in de Hub een tracklijst krijgen en
 * direct via de centrale mediaplayer afspelen.
 */
export async function enrichTimelineAudio(rows, { persist } = {}) {
  if (!Array.isArray(rows) || !rows.length) return rows;
  const targets = [];
  for (const row of rows) {
    if (!row || typeof row.content !== 'string' || !row.content.includes('🎵')) continue;
    let media = [];
    try { media = JSON.parse(row.media_json || '[]'); } catch { media = []; }
    if (!Array.isArray(media)) media = [];
    const hasAudio = media.some((m) => m && (m.mixtape || (typeof m.type === 'string' && /^audio\//i.test(m.type))));
    if (!hasAudio) targets.push({ row, media });
  }
  if (!targets.length) return rows;
  let cursor = 0;
  const worker = async () => {
    while (cursor < targets.length) {
      const { row, media } = targets[cursor++];
      const found = await resolveOpenTimelineAudio(row);
      if (!found || (!found.tracks.length && !found.mixtapes.length)) continue;
      const seen = new Set(media.filter((m) => m && m.url).map((m) => m.url));
      const merged = [
        ...found.tracks.filter((tr) => !seen.has(tr.url)),
        ...media,
        ...found.mixtapes,
      ];
      row.media_json = JSON.stringify(merged);
      if (typeof persist === 'function' && row.id) {
        try { persist(row.id, row.media_json); } catch {}
      }
    }
  };
  await Promise.all(Array.from({ length: Math.min(ENRICH_CONCURRENCY, targets.length) }, worker));
  return rows;
}

async function enrichPostImages(items) {
  const targets = items.filter((item) => item && item.images.length <= 1 && !/<img\b/i.test(item.content || '') && (item.url || item.id));
  if (!targets.length) return items;
  let cursor = 0;
  const worker = async () => {
    while (cursor < targets.length) {
      const item = targets[cursor++];
      const extra = await fetchPostImages(item.url || item.id);
      if (!extra.length) continue;
      const seen = new Set(item.images.map((img) => imageCompareKey(img.url)));
      let added = false;
      for (const img of extra) {
        const key = imageCompareKey(img.url);
        if (seen.has(key)) continue;
        seen.add(key);
        item.images.push(img);
        added = true;
      }
      if (added && !item.image && item.images[0]) item.image = item.images[0].url;
      if (added && item.id) {
        const stored = itemLookup.get(lookupKey(item.id, item.mixtape));
        if (stored) stored.images = item.images;
      }
    }
  };
  await Promise.all(Array.from({ length: Math.min(ENRICH_CONCURRENCY, targets.length) }, worker));
  return items;
}

const text = (value, limit = 300) => typeof value === 'string' ? value.slice(0, limit) : '';

const lookupKey = (id, tape = false) => (tape ? 'tape:' : 'post:') + id;
const trackRefHash = (url) => crypto.createHash('sha256').update(String(url || '')).digest('base64url').slice(0, 12);

function rememberItem(id, entry) {
  if (!id || (!entry.tracks.length && !entry.rawEmbed && !entry.mixtape)) return;
  if (itemLookup.size >= 500) itemLookup.delete(itemLookup.keys().next().value);
  itemLookup.set(lookupKey(id, entry.mixtape), entry);
}

// Recent-plays items mogen nooit een volledig multi-track album uit de feed
// overschrijven in itemLookup: een recent afgespeeld los nummer draagt hetzelfde
// post-ID maar bevat maar 1 track (op index 0). Ze krijgen daarom hun eigen map.
function rememberRecentItem(id, entry) {
  if (!id || (!entry.tracks.length && !entry.rawEmbed && !entry.mixtape)) return;
  if (recentItemLookup.size >= 200) recentItemLookup.delete(recentItemLookup.keys().next().value);
  recentItemLookup.set(lookupKey(id, entry.mixtape), entry);
  for (const track of entry.tracks) {
    if (!track.recentRef) continue;
    if (recentTrackLookup.size >= 300) recentTrackLookup.delete(recentTrackLookup.keys().next().value);
    recentTrackLookup.set(`${id}|${track.recentRef}`, { entry, track });
  }
}

const PROVIDER_MAP = {
  yt: 'youtube',
  sc: 'soundcloud',
  sp: 'spotify',
  am: 'applemusic',
  tidal: 'tidal',
  dz: 'deezer',
  vimeo: 'vimeo',
  peertube: 'peertube',
};

function normalizeEmbed(raw) {
  const kind = text(raw?.kind, 32).toLowerCase();
  const ref = text(raw?.ref || raw?.url, 300);
  if (!kind || !ref) return null;
  const provider = PROVIDER_MAP[kind] || kind;
  let url = null;
  if (provider === 'youtube') {
    url = ref.startsWith('list:')
      ? 'https://www.youtube.com/playlist?list=' + encodeURIComponent(ref.slice(5))
      : 'https://www.youtube.com/watch?v=' + encodeURIComponent(ref.split('?list=')[0]);
  } else if (provider === 'soundcloud') {
    url = webUrl(ref);
  } else if (provider === 'spotify') {
    const parts = ref.split('/');
    url = parts.length === 2 ? `https://open.spotify.com/${encodeURIComponent(parts[0])}/${encodeURIComponent(parts[1])}` : null;
  } else if (provider === 'applemusic') {
    url = webUrl(ref) || (/^[a-z]{2,3}\//i.test(ref) ? 'https://music.apple.com/' + ref.replace(/^\/+/, '') : null);
  } else if (provider === 'tidal') {
    url = webUrl(ref) || (/^[a-z]+\/[A-Za-z0-9-]+$/i.test(ref) ? 'https://tidal.com/' + ref.replace(/^(track|album|playlist|video)s\//i, '$1/') : null);
  } else if (provider === 'deezer') {
    url = webUrl(ref) || (/^[a-z]+\/\d+$/i.test(ref) ? 'https://www.deezer.com/' + ref.replace(/^\/+/, '') : null);
  } else if (provider === 'vimeo') {
    url = 'https://vimeo.com/' + encodeURIComponent(ref.replace(/[^0-9]/g, ''));
  } else if (webUrl(ref)) {
    url = ref;
  }
  const normalizedRef = provider === 'spotify' && ref.includes('/') ? 'spotify:' + ref.replace('/', ':') : ref;
  return { provider, kind, ref: normalizedRef, url };
}

// De lengte van een nummer in seconden (shaer-dype). De Hub mag hem als getal
// sturen of als ISO-8601-duur (PT4M46S), de vorm waarin een Mixtape-object hem
// draagt. Zonder lengte kent de speler het bandje niet: het totaal groeit dan
// mee met wat er gebufferd is (6:10 voor een tape van 41 minuten, 8-12).
export function trackSeconds(raw) {
  if (typeof raw === 'number') return Number.isFinite(raw) && raw > 0 ? raw : null;
  const s = String(raw ?? '').trim();
  if (/^\d+(\.\d+)?$/.test(s)) return Number(s) > 0 ? Number(s) : null;
  const m = s.match(/^PT(?:(\d+(?:\.\d+)?)H)?(?:(\d+(?:\.\d+)?)M)?(?:(\d+(?:\.\d+)?)S)?$/i);
  if (!m || !(m[1] || m[2] || m[3])) return null;
  const t = (Number(m[1]) || 0) * 3600 + (Number(m[2]) || 0) * 60 + (Number(m[3]) || 0);
  return t > 0 ? t : null;
}

function mediaItem(item, { fromRecent = false } = {}) {
  const id = webUrl(item.id);
  const title = text(item.title);
  const mixtape = item.mixtape === true;
  const tracks = Array.isArray(item.tracks) ? item.tracks.slice(0, 100).flatMap((track, index) => {
    const url = webUrl(track?.url);
    const type = text(track?.type, 80);
    const duration = trackSeconds(track?.duration);
    const recentRef = (fromRecent && !mixtape && url) ? trackRefHash(url) : '';
    return url ? [{ title: text(track.title) || title, artist: text(track.artist), type, isVideo: /^video\//i.test(type), url, index, ...(duration ? { duration } : {}), ...(recentRef ? { recentRef } : {}) }] : [];
  }) : [];
  const embed = normalizeEmbed(item.embed);
  const pageUrl = webUrl(item.url) || id;
  const images = collectImages(item, pageUrl);
  const coverKeys = new Set(images.map((img) => imageCompareKey(img.url)));
  const sanitized = HtmlSanitizerService.sanitize(text(item.content, 15000), { media: false, images: true });
  const content = stripEmbeddedLinks(normalizeContentImages(sanitized, pageUrl, coverKeys), embed);
  const mapped = {
    id, title, tracks, embed, image: images[0]?.url || null, images,
    url: pageUrl, date: text(item.date, 80), album: text(item.album),
    playCount: Number(item.play_count) || 0,
    warning: text(item.warning), sensitive: item.sensitive === true, mixtape,
    author: { name: text(item.author?.name), url: webUrl(item.author?.url), icon: webUrl(item.author?.icon) },
    content,
  };
  const stored = {
    ...mapped,
    rawEmbed: embed ? { kind: text(item.embed?.kind, 32), ref: text(item.embed?.ref, 300) } : null,
  };
  if (fromRecent) rememberRecentItem(id, stored);
  else rememberItem(id, stored);
  return mapped;
}

async function fetchJson(url) {
  const response = await safeFetch(url, { headers: { Accept: 'application/json' } }, 0);
  if (!response.ok || !response.headers.get('Content-Type')?.includes('application/json')) return null;
  return response.json();
}

function cached(key, loader) {
  const existing = cache.get(key);
  if (existing && existing.until > Date.now()) return existing.result;
  if (cache.size >= 300) cache.delete(cache.keys().next().value);
  const entry = { until: Date.now() + 15000 };
  entry.result = loader().catch(() => null).then(result => {
    if (result) entry.until = Date.now() + 45000;
    return result;
  });
  cache.set(key, entry);
  return entry.result;
}

export function hubNews(before = '') {
  const base = hubUrl();
  const url = new URL(base + '/api/outbox');
  if (before) url.searchParams.set('before', before);
  return cached(JSON.stringify(['outbox', base, before]), async () => {
    const data = await fetchJson(url.href);
    if (!Array.isArray(data?.items)) return null;
    const items = await enrichPostImages(
      data.items.slice(0, 20).filter(item => item && typeof item === 'object').map(mediaItem),
    );
    return {
      before: text(data.before, 160),
      items,
    };
  });
}

export function hubChannels({ offset = 0, seed = '', q = '', fresh = false } = {}) {
  const base = hubUrl();
  const url = new URL(base + '/api/channels');
  if (offset > 0) url.searchParams.set('offset', String(offset));
  if (seed) url.searchParams.set('seed', seed);
  if (q) url.searchParams.set('q', q);
  const key = JSON.stringify(['channels', base, offset, seed, q]);
  if (fresh) cache.delete(key);
  return cached(key, async () => {
    const data = await fetchJson(url.href);
    if (!Array.isArray(data?.channels)) return null;
    return {
      total: Number(data.total) || 0,
      offset: Number(data.offset) || 0,
      seed: text(data.seed, 16),
      channels: data.channels.slice(0, 50).filter(c => c && typeof c === 'object').map(c => ({
        actor: webUrl(c.actor),
        name: text(c.name) || text(c.domain),
        handle: text(c.handle),
        domain: text(c.domain),
        icon: webUrl(c.icon),
        track_count: Number(c.track_count) || 0,
        verified: !!c.verified,
        detached: !!c.detached,
      })).filter(c => c.actor),
    };
  });
}

export function hubChannel(actor, before = '') {
  const actorUrl = webUrl(actor);
  if (!actorUrl) return Promise.resolve(null);
  const base = hubUrl();
  const url = new URL(base + '/api/channel');
  url.searchParams.set('actor', actorUrl);
  if (before) url.searchParams.set('before', before);
  return cached(JSON.stringify(['channel', base, actorUrl, before]), async () => {
    const data = await fetchJson(url.href);
    if (!Array.isArray(data?.items)) return null;
    const channelPath = typeof data.url === 'string' && data.url.startsWith('/') ? base + data.url : null;
    const channel = {
      actor: webUrl(data.actor) || actorUrl,
      name: text(data.name),
      handle: text(data.handle),
      icon: webUrl(data.icon),
      verified: !!data.verified,
      url: webUrl(channelPath),
    };
    const rawItems = data.items.slice(0, 20).filter(item => item && typeof item === 'object').map(item => {
      const mapped = mediaItem(item);
      if (!mapped.author.name) {
        mapped.author = { name: channel.name, url: channel.actor, icon: channel.icon };
        if (mapped.id) {
          const stored = itemLookup.get(lookupKey(mapped.id, mapped.mixtape));
          if (stored && !stored.author?.name) stored.author = mapped.author;
        }
      }
      return mapped;
    });
    return {
      channel,
      before: text(data.before, 160),
      items: await enrichPostImages(rawItems),
    };
  });
}

export async function lookupHubChannel(actorUrl, query = '', { fresh = false } = {}) {
  const target = webUrl(actorUrl);
  if (!target) return null;
  let host = query;
  if (!host) {
    try { host = new URL(target).hostname; } catch { host = ''; }
  }
  const data = await hubChannels({ q: host, fresh });
  return data?.channels?.find((c) => c.actor === target) || null;
}

export function invalidateHubRecentPlays() {
  cache.delete(JSON.stringify(['recent', hubUrl()]));
}

export function hubRecentPlays({ fresh = false } = {}) {
  const base = hubUrl();
  const key = JSON.stringify(['recent', base]);
  if (fresh) cache.delete(key);
  return cached(key, async () => {
    const data = await fetchJson(base + '/api/recent-plays');
    if (!Array.isArray(data?.items)) return null;
    return {
      items: data.items.slice(0, 12).filter(item => item && typeof item === 'object').map(item => mediaItem(item, { fromRecent: true })),
    };
  });
}

function findEntry(id, preferredTape = null, { includeRecent = true } = {}) {
  const keys = preferredTape === true
    ? [lookupKey(id, true), lookupKey(id, false)]
    : [lookupKey(id, false), lookupKey(id, true)];
  const out = [];
  for (const k of keys) {
    const e = itemLookup.get(k);
    if (e) out.push(e);
  }
  if (includeRecent) {
    for (const k of keys) {
      const e = recentItemLookup.get(k);
      if (e) out.push(e);
    }
  }
  return out;
}

function hasPreferredEntry(id, preferredTape) {
  if (preferredTape === null) return itemLookup.has(lookupKey(id, false)) || itemLookup.has(lookupKey(id, true));
  const k = lookupKey(id, preferredTape);
  return itemLookup.has(k) || recentItemLookup.has(k);
}

async function lookupEntries(postId, before = '', actor = '', preferredTape = null) {
  const id = webUrl(postId);
  if (!id) return [];
  let entries = findEntry(id, preferredTape);
  if (!entries.length || (preferredTape !== null && !hasPreferredEntry(id, preferredTape))) {
    if (actor) await hubChannel(actor, before); else await hubNews(before);
    entries = findEntry(id, preferredTape);
  }
  if (!entries.length || (preferredTape !== null && !hasPreferredEntry(id, preferredTape))) {
    await hubRecentPlays();
    entries = findEntry(id, preferredTape);
  }
  return entries;
}

export function lookupHubItem(postId) {
  const id = webUrl(postId);
  if (!id) return null;
  return findEntry(id)[0] || null;
}

export async function hubPostItem(postId, actor = '', before = '') {
  const id = webUrl(postId);
  if (!id) return null;
  const entries = await lookupEntries(id, before, actor);
  let item = entries[0] || null;
  if (!item && actor) {
    await hubNews(before);
    item = findEntry(id)[0] || null;
  }
  if (!item) return null;
  let channelActor = webUrl(actor) || webUrl(item.author?.url);
  if (!channelActor) {
    try {
      const host = new URL(id).hostname.toLowerCase();
      const chList = await hubChannels({ q: host });
      const match = chList?.channels?.find((c) => (c.domain || '').toLowerCase() === host)
        || chList?.channels?.find((c) => { try { return new URL(c.actor).hostname.toLowerCase() === host; } catch { return false; } });
      if (match?.actor) channelActor = match.actor;
    } catch { /* ignore */ }
  }
  let channel = null;
  if (channelActor) {
    const chData = await hubChannel(channelActor, '');
    channel = chData?.channel || null;
    const full = chData?.items?.find((i) => i.id === id);
    if (full) item = full;
    else if (channel && !item.author?.url) {
      item = { ...item, author: { name: item.author?.name || channel.name, url: channel.actor, icon: item.author?.icon || channel.icon } };
    }
  }
  await enrichPostImages([item]);
  return { item, channel };
}

export async function resolveHubTrack(postId, index, before = '', actor = '', recentRef = '') {
  if (!Number.isSafeInteger(index) || index < 0 || index >= 100) return null;
  const id = webUrl(postId);
  if (!id) return null;
  if (recentRef) {
    const key = `${id}|${recentRef}`;
    let hit = recentTrackLookup.get(key);
    if (!hit) {
      await hubRecentPlays();
      hit = recentTrackLookup.get(key);
    }
    if (hit?.track) return hit.track;
  }
  const pick = (entries) => {
    for (const entry of entries) {
      const found = entry.tracks?.find(track => track.index === index);
      if (found) return found;
    }
    return null;
  };
  let found = pick(findEntry(id, null, { includeRecent: false }));
  if (found) return found;
  if (actor) await hubChannel(actor, before); else await hubNews(before);
  found = pick(findEntry(id, null, { includeRecent: false }));
  if (found) return found;
  found = pick(findEntry(id, null, { includeRecent: true }));
  if (found) return found;
  await hubRecentPlays();
  return pick(findEntry(id, null, { includeRecent: true }));
}

export async function resolveHubPlayRef(postId, trackIndex = 0, before = '', actor = '', { tape = null, recentRef = '' } = {}) {
  if (!Number.isSafeInteger(trackIndex) || trackIndex < 0 || trackIndex >= 100) return null;
  const id = webUrl(postId);
  if (!id) return null;
  if (recentRef && tape !== true) {
    const key = `${id}|${recentRef}`;
    let hit = recentTrackLookup.get(key);
    if (!hit) {
      await hubRecentPlays();
      hit = recentTrackLookup.get(key);
    }
    if (hit?.track?.url) return 'audio:' + hit.track.url;
  }
  const entries = await lookupEntries(postId, before, actor, tape);
  const matching = tape === null
    ? entries[0]
    : (entries.find((e) => e.mixtape === tape) || entries[0]);
  if (!matching) return null;
  if (matching.mixtape) return 'tape:' + matching.id;
  const track = matching.tracks?.find(t => t.index === trackIndex);
  if (track?.url) return 'audio:' + track.url;
  if (matching.rawEmbed?.kind && matching.rawEmbed?.ref) {
    return 'embed:' + matching.rawEmbed.kind + ':' + matching.rawEmbed.ref;
  }
  return null;
}
