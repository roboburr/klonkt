import { safeFetch } from './ap-transport.js';
import { hubUrl } from './hub-invite.js';
import HtmlSanitizerService from './HtmlSanitizerService.js';

const cache = new Map();
const trackLookup = new Map();

function webUrl(value) {
  try {
    const url = new URL(value);
    if (url.protocol === 'https:' && !url.username && !url.password) return url.href;
  } catch { /* Geen webadres. */ }
  return null;
}

const text = (value, limit = 300) => typeof value === 'string' ? value.slice(0, limit) : '';

function rememberTracks(id, tracks) {
  if (!id || !tracks.length) return;
  if (trackLookup.size >= 500) trackLookup.delete(trackLookup.keys().next().value);
  trackLookup.set(id, tracks);
}

function mediaItem(item) {
  const id = webUrl(item.id);
  const title = text(item.title);
  const tracks = Array.isArray(item.tracks) ? item.tracks.slice(0, 100).flatMap((track, index) => {
    const url = webUrl(track?.url);
    return url ? [{ title: text(track.title) || title, artist: text(track.artist), type: text(track.type, 80), url, index }] : [];
  }) : [];
  rememberTracks(id, tracks);
  return {
    id, title, tracks, embed: !!item.embed?.ref, image: webUrl(item.image),
    url: webUrl(item.url) || id, date: text(item.date, 80),
    warning: text(item.warning), sensitive: item.sensitive === true, mixtape: item.mixtape === true,
    author: { name: text(item.author?.name), url: webUrl(item.author?.url), icon: webUrl(item.author?.icon) },
    content: HtmlSanitizerService.sanitize(text(item.content, 15000), { media: false }),
  };
}

export async function resolveHubTrack(postId, index, before = '') {
  const id = webUrl(postId);
  if (!id || !Number.isSafeInteger(index) || index < 0 || index >= 100) return null;
  let tracks = trackLookup.get(id);
  if (!tracks) {
    const news = await hubNews(before);
    tracks = trackLookup.get(id) || news?.items?.find(item => item.id === id)?.tracks;
  }
  return tracks?.find(track => track.index === index) || null;
}

async function fetchHubNews(base, before) {
  const url = new URL(base + '/api/outbox');
  if (before) url.searchParams.set('before', before);
  const response = await safeFetch(url.href, { headers: { Accept: 'application/json' } }, 0);
  if (!response.ok || !response.headers.get('Content-Type')?.includes('application/json')) return null;
  const data = await response.json();
  if (!Array.isArray(data?.items)) return null;
  return {
    before: text(data.before, 18),
    items: data.items.slice(0, 20).filter(item => item && typeof item === 'object').map(mediaItem),
  };
}

export function hubNews(before) {
  const base = hubUrl();
  const key = JSON.stringify([base, before]);
  const existing = cache.get(key);
  if (existing && existing.until > Date.now()) return existing.result;
  if (cache.size >= 300) cache.delete(cache.keys().next().value);
  const entry = { until: Date.now() + 15000 };
  entry.result = fetchHubNews(base, before).catch(() => null).then(result => {
    if (result) entry.until = Date.now() + 45000;
    return result;
  });
  cache.set(key, entry);
  return entry.result;
}
