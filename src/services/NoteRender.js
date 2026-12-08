// Server-side rendering of the bits the Shaer clients render natively, so the
// Klonkt web timeline looks the same: FEP-9098 custom emojis (`:shortcode:` →
// image) in note content and display names, and the FEP-044f embedded quote
// card. Pure + deterministic (no DB, no I/O), so it is unit-testable and cheap.

const SHORTCODE = /:[A-Za-z0-9_+-]+:/g;

const HTML_ESCAPES = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' };
export function escapeHtml(s) {
  return String(s == null ? '' : s).replace(/[&<>"']/g, (c) => HTML_ESCAPES[c]);
}
function escapeAttr(s) {
  return String(s == null ? '' : s).replace(/[&<>"]/g, (c) => HTML_ESCAPES[c]);
}

// Normalise either representation into a { ":shortcode:": url } map:
//  - emoji_json: an array of Emoji tag objects [{ name, icon:{url} }]
//  - author_emoji_json / reblog_emoji_json / quote.emojis: already a map.
export function emojiMap(json) {
  try {
    const v = json == null ? null : (typeof json === 'string' ? JSON.parse(json) : json);
    if (!v) return {};
    if (Array.isArray(v)) {
      const m = {};
      for (const t of v) {
        const icon = t && t.icon;
        const url = icon && (icon.url || (Array.isArray(icon) && icon[0] && icon[0].url));
        if (t && typeof t.name === 'string' && url) m[t.name] = url;
      }
      return m;
    }
    if (typeof v === 'object') {
      const m = {};
      for (const k of Object.keys(v)) if (typeof v[k] === 'string') m[k] = v[k];
      return m;
    }
    return {};
  } catch { return {}; }
}

function emojiImg(url, alt) {
  return `<img class="emoji" src="${escapeAttr(url)}" alt="${escapeAttr(alt)}" title="${escapeAttr(alt)}" draggable="false" loading="lazy">`;
}

function substitute(text, map) {
  return text.replace(SHORTCODE, (m) => (map[m] ? emojiImg(map[m], m) : m));
}

// Inject <img> for each known custom emoji into an already-sanitised HTML
// fragment (note content). Substitutes only in text between tags (never inside
// a tag or its attributes) and skips <code>/<pre>, mirroring the Shaer render.
export function emojiHtml(html, json) {
  const map = emojiMap(json);
  if (!html || !Object.keys(map).length) return html || '';
  let out = '';
  let i = 0;
  let code = 0;
  while (i < html.length) {
    if (html[i] === '<') {
      const close = html.indexOf('>', i);
      if (close < 0) { out += html.slice(i); break; }
      const raw = html.slice(i + 1, close);
      const name = raw.replace(/^\//, '').split(/[\s/>]/)[0].toLowerCase();
      if (name === 'code' || name === 'pre') code = Math.max(0, code + (raw[0] === '/' ? -1 : 1));
      out += html.slice(i, close + 1);   // copy the tag verbatim
      i = close + 1;
    } else {
      const next = html.indexOf('<', i);
      const end = next < 0 ? html.length : next;
      const text = html.slice(i, end);
      out += code > 0 ? text : substitute(text, map);
      i = end;
    }
  }
  return out;
}

// A plain-text display name with custom emojis → safe HTML. The name is HTML-
// escaped first; shortcode characters ([A-Za-z0-9_+-]) survive escaping, so the
// image substitution stays correct.
export function emojiName(text, json) {
  const esc = escapeHtml(text);
  const map = emojiMap(json);
  if (!Object.keys(map).length) return esc;
  return substitute(esc, map);
}

// Format bare URL anchors (<a href="https://...">https://...</a>) so long URLs
// strip redundant scheme/www and stay on a single ellipsis-truncated line
// instead of breaking awkwardly across floated media.
export function formatBareLinks(html) {
  if (!html || typeof html !== 'string' || !html.includes('<a')) return html || '';
  return html.replace(/<a\b([^>]*)>([^<]+)<\/a>/gi, (match, attrs, inner) => {
    const trimmed = inner.trim();
    if (!/^https?:\/\/\S+$/i.test(trimmed)) return match;
    const display = trimmed.replace(/^https?:\/\/(?:www\.)?/i, '');
    let nextAttrs = attrs;
    if (/\bclass\s*=\s*"([^"]*)"/i.test(nextAttrs)) {
      nextAttrs = nextAttrs.replace(/\bclass\s*=\s*"([^"]*)"/i, (_, cls) => (
        /\btl-bare-url\b/.test(cls) ? `class="${cls}"` : `class="${cls ? cls + ' ' : ''}tl-bare-url"`
      ));
    } else if (/\bclass\s*=\s*'([^']*)'/i.test(nextAttrs)) {
      nextAttrs = nextAttrs.replace(/\bclass\s*=\s*'([^']*)'/i, (_, cls) => (
        /\btl-bare-url\b/.test(cls) ? `class='${cls}'` : `class='${cls ? cls + ' ' : ''}tl-bare-url'`
      ));
    } else {
      nextAttrs += ' class="tl-bare-url"';
    }
    if (!/\btitle\s*=/i.test(nextAttrs)) {
      nextAttrs += ` title="${trimmed.replace(/"/g, '&quot;')}"`;
    }
    return `<a${nextAttrs}>${display}</a>`;
  });
}

export function stripEmbedLink(html, embedUrl) {
  if (!html || !embedUrl || typeof html !== 'string' || !html.includes('<a')) return html || '';
  let eu;
  try { eu = new URL(embedUrl); } catch { return html; }
  const norm = (u) => {
    const h = u.hostname.toLowerCase().replace(/^www\./, '');
    if (h === 'youtu.be') return 'youtube:' + u.pathname.slice(1).split('/')[0];
    if ((h === 'youtube.com' || h === 'm.youtube.com' || h === 'music.youtube.com') && u.searchParams.get('v')) {
      return 'youtube:' + u.searchParams.get('v');
    }
    return h + u.pathname.replace(/\/+$/, '') + u.search;
  };
  const target = norm(eu);
  let out = html.replace(/<a\b([^>]*)>([\s\S]*?)<\/a>/gi, (match, attrs, inner) => {
    const hm = attrs.match(/\bhref\s*=\s*(?:"([^"]*)"|'([^']*)')/i);
    const href = hm ? (hm[1] || hm[2] || '').replace(/&amp;/g, '&') : '';
    if (!href) return match;
    try {
      if (norm(new URL(href)) !== target) return match;
    } catch { return match; }
    const plain = inner.replace(/<[^>]+>/g, '').trim();
    if (!plain || /^https?:\/\/\S+$/i.test(plain)) return '';
    return match;
  });
  return out.replace(/<p>\s*(?:&nbsp;|\u00a0|<br\s*\/?>)*\s*<\/p>/gi, '');
}

export function noteContentHtml(html, json, embedUrl = null) {
  const cleaned = embedUrl ? stripEmbedLink(html, embedUrl) : html;
  return formatBareLinks(emojiHtml(cleaned, json));
}

// The resolved quoted-post snapshot Klonkt stored (quote_json), or null.
export function parseQuote(json) {
  try {
    const q = json == null ? null : (typeof json === 'string' ? JSON.parse(json) : json);
    return (q && typeof q === 'object' && q.url) ? q : null;
  } catch { return null; }
}

export default { escapeHtml, emojiMap, emojiHtml, formatBareLinks, noteContentHtml, emojiName, parseQuote };
