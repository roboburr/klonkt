/**
 * cirkel-card.js — een rij uit de Cirkel als kaart.
 *
 * Stond in routes/circle.js; sinds shaer-69g2 staan Cirkel-posts ook bij de
 * gerelateerde posts onder een bericht, en een vreemde note hoort op beide
 * plekken op dezelfde manier ontleed te worden.
 */
export function safeUrl(u) {
  return typeof u === 'string' && /^https?:\/\//i.test(u) ? u : null;
}
/**
 * media_json als ARRAY, of leeg.
 *
 * De catch vangt KAPOTTE json; hij ving niet geldige json van het verkeerde
 * TYPE. Een remote server stuurde media_json = "[]" -- een string MET daarin
 * `[]` -- en JSON.parse geeft dan netjes een string terug. Een string heeft
 * geen .map, en daarmee lag /cirkel op boiert.eu plat: een 500 op de hele
 * pagina door een enkele post (rij 19 van 72).
 *
 * Precies dezelfde fout stond al beschreven en gerepareerd in
 * views/partials/note-body.ejs, waar drie vreemde notes de Krant meenamen.
 * Die reparatie is hier nooit gekomen -- zelfde data, andere route. Wat er
 * binnenkomt is niet van ons, dus de vorm hoort afgedwongen en niet aangenomen.
 */
function safeJson(s) {
  try {
    const v = s ? JSON.parse(s) : [];
    // Ook de items zelf: een null in de lijst brak op m.url de hele Cirkel
    // (shaer-oeru, uit de Rust-port: shaer-bxby).
    return Array.isArray(v) ? v.filter((m) => m && typeof m === 'object' && !Array.isArray(m)) : [];
  } catch { return []; }
}
// The cover image + (separately) a cover video from a remote note's media. NEVER use a video/audio
// item as the cover image — that produced a broken <img> for an animated cover that federated as an
// MP4 (the video becomes a <video> instead).
function coverMedia(media_json) {
  const media = safeJson(media_json).map((m) => ({ ...m, url: safeUrl(m.url) })).filter((m) => m.url);
  // Een PeerTube-film speelt niet als tegel; daar is zijn eigen plaatje voor.
  const film = media.find((m) => m.hls);
  if (film) return { image: safeUrl(film.poster) ? { url: safeUrl(film.poster) } : null, video: null };
  const video = media.find((m) => /video/i.test(m.type || '')) || null;
  const image = media.find((m) => /image/i.test(m.type || ''))
    || (media[0] && !/(video|audio)/i.test(media[0].type || '') ? media[0] : null);
  return { image, video };
}
// Een blok is een spatie, een inline-tag niets: Mastodon schrijft
// `#<span>horror</span>`, en een spatie daartussen maakte de titel
// "# horror" (shaer-m9ba).
export function htmlToText(html) {
  return String(html || '')
    .replace(/<\/?(?:br|p|div|li|ul|ol|blockquote|h[1-6])\b[^>]*>/gi, ' ')
    .replace(/<[^>]+>/g, '')
    .replace(/&[a-z#0-9]+;/gi, ' ').replace(/\s+/g, ' ').trim();
}
// Tidy a plain-text snippet for use as a card title: drop a leading "RE: <url>" (the
// quote/reply prefix Misskey/Akkoma and some reply federation prepend) and any other
// leading bare URL, so the title shows the actual prose, not link noise.
// Hashtags zijn etiketten, geen zin: een titel als "Winter food. #horror
// #birds" heet "Winter food.", en een note die alleen uit tags bestaat valt
// terug op de naam van de maker.
export function tidySnippet(text) {
  return String(text || '')
    .replace(/^RE:\s*https?:\/\/\S+\s*/i, '')
    .replace(/^https?:\/\/\S+\s*/i, '')
    .replace(/(^|\s)#[\p{L}\p{M}\p{N}_]+/gu, '$1')
    .replace(/\s+/g, ' ')
    .trim();
}

/**
 * Is dit de id van een account of post op een Klonkt? Dan kan je speler mee op
 * bezoek (player-visit.js). Aan de vorm van het adres, want navragen zou elke
 * pagina laten wachten; wie het mis heeft negeert alleen een # in de link.
 */
export function isKlonkt(id) {
  return /^https?:\/\/[^/]+\/ap\/(?:users\/(?!\d+$)[^/]+|notes\/[^/]+)$/.test(String(id || ''));
}

/** Een rij van getCirkelPosts in de vorm die post-card en post-tile lezen. */
export function cirkelCard(r) {
  const text = tidySnippet(htmlToText(r.content));
  // Show ONLY the title (the bold first line a Klonkt note carries), not the whole
  // body. Title-less notes (e.g. plain Mastodon) fall back to a short text snippet.
  const titleM = (r.content || '').match(/^\s*<p>\s*<strong>([\s\S]*?)<\/strong>/i);
  const realTitle = titleM ? htmlToText(titleM[1]).trim() : '';
  const cover = coverMedia(r.media_json);
  const name = r.author_name || r.author_handle || 'Onbekend';
  return {
    id: 'ap-' + r.id,
    slug: '',
    title: realTitle
      ? (realTitle.length > 90 ? realTitle.slice(0, 90) + '…' : realTitle)
      : (text ? (text.length > 90 ? text.slice(0, 90) + '…' : text) : name),
    excerpt: '',
    cover_image_url: cover.image ? cover.image.url : null,
    cover_video_url: cover.video ? cover.video.url : null,
    published_at: r.published,
    created_at: r.published,
    type: 'post',
    tags: '',
    pinned: 0,
    isBoost: !!r.boosted, // a post YOU boosted → render in the pinned style with a Boost badge
    nsfw: r.nsfw ? 1 : 0, // remote sensitive post → blur in the Cirkel (post-card/tile)
    content_warning: r.cw || '',
    status: 'published',
    source_name: name,
    external_url: safeUrl(r.url),
    klonkt: isKlonkt(r.id),
  };
}
