import { safeFetch } from './ap-transport.js';
import { hubUrl } from './hub-invite.js';
import HtmlSanitizerService from './HtmlSanitizerService.js';

const cache = new Map();
const itemLookup = new Map();

function webUrl(value) {
  try {
    const url = new URL(value);
    if (url.protocol === 'https:' && !url.username && !url.password) return url.href;
  } catch { /* Geen webadres. */ }
  return null;
}

const text = (value, limit = 300) => typeof value === 'string' ? value.slice(0, limit) : '';

function rememberItem(id, entry) {
  if (!id || (!entry.tracks.length && !entry.rawEmbed && !entry.mixtape)) return;
  if (itemLookup.size >= 500) itemLookup.delete(itemLookup.keys().next().value);
  itemLookup.set(id, entry);
}

const PROVIDER_MAP = { yt: 'youtube', sc: 'soundcloud', sp: 'spotify', vimeo: 'vimeo', peertube: 'peertube' };

function normalizeEmbed(raw) {
  const kind = text(raw?.kind, 32).toLowerCase();
  const ref = text(raw?.ref, 300);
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
  } else if (provider === 'vimeo') {
    url = 'https://vimeo.com/' + encodeURIComponent(ref.replace(/[^0-9]/g, ''));
  } else if (webUrl(ref)) {
    url = ref;
  }
  const normalizedRef = provider === 'spotify' && ref.includes('/') ? 'spotify:' + ref.replace('/', ':') : ref;
  return { provider, kind, ref: normalizedRef, url };
}

function mediaItem(item) {
  const id = webUrl(item.id);
  const title = text(item.title);
  const tracks = Array.isArray(item.tracks) ? item.tracks.slice(0, 100).flatMap((track, index) => {
    const url = webUrl(track?.url);
    return url ? [{ title: text(track.title) || title, artist: text(track.artist), type: text(track.type, 80), url, index }] : [];
  }) : [];
  const embed = normalizeEmbed(item.embed);
  const mixtape = item.mixtape === true;
  rememberItem(id, {
    id,
    mixtape,
    tracks,
    rawEmbed: embed ? { kind: text(item.embed?.kind, 32), ref: text(item.embed?.ref, 300) } : null,
  });
  return {
    id, title, tracks, embed, image: webUrl(item.image),
    url: webUrl(item.url) || id, date: text(item.date, 80), album: text(item.album),
    playCount: Number(item.play_count) || 0,
    warning: text(item.warning), sensitive: item.sensitive === true, mixtape,
    author: { name: text(item.author?.name), url: webUrl(item.author?.url), icon: webUrl(item.author?.icon) },
    content: HtmlSanitizerService.sanitize(text(item.content, 15000), { media: false }),
  };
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
    return {
      before: text(data.before, 160),
      items: data.items.slice(0, 20).filter(item => item && typeof item === 'object').map(mediaItem),
    };
  });
}

export function hubChannels({ offset = 0, seed = '', q = '' } = {}) {
  const base = hubUrl();
  const url = new URL(base + '/api/channels');
  if (offset > 0) url.searchParams.set('offset', String(offset));
  if (seed) url.searchParams.set('seed', seed);
  if (q) url.searchParams.set('q', q);
  return cached(JSON.stringify(['channels', base, offset, seed, q]), async () => {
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
      url: webUrl(channelPath),
    };
    return {
      channel,
      before: text(data.before, 160),
      items: data.items.slice(0, 20).filter(item => item && typeof item === 'object').map(item => {
        const mapped = mediaItem(item);
        if (!mapped.author.name) mapped.author = { name: channel.name, url: channel.actor, icon: channel.icon };
        return mapped;
      }),
    };
  });
}

export function hubRecentPlays() {
  const base = hubUrl();
  return cached(JSON.stringify(['recent', base]), async () => {
    const data = await fetchJson(base + '/api/recent-plays');
    if (!Array.isArray(data?.items)) return null;
    return {
      items: data.items.slice(0, 12).filter(item => item && typeof item === 'object').map(mediaItem),
    };
  });
}

async function lookupItem(postId, before = '', actor = '') {
  const id = webUrl(postId);
  if (!id) return null;
  let entry = itemLookup.get(id);
  if (!entry) {
    if (actor) await hubChannel(actor, before); else await hubNews(before);
    entry = itemLookup.get(id);
  }
  if (!entry) {
    await hubRecentPlays();
    entry = itemLookup.get(id);
  }
  return entry || null;
}

export async function resolveHubTrack(postId, index, before = '', actor = '') {
  if (!Number.isSafeInteger(index) || index < 0 || index >= 100) return null;
  const entry = await lookupItem(postId, before, actor);
  return entry?.tracks?.find(track => track.index === index) || null;
}

export async function resolveHubPlayRef(postId, trackIndex = 0, before = '', actor = '') {
  if (!Number.isSafeInteger(trackIndex) || trackIndex < 0 || trackIndex >= 100) return null;
  const entry = await lookupItem(postId, before, actor);
  if (!entry) return null;
  if (entry.mixtape) return 'tape:' + entry.id;
  const track = entry.tracks?.find(t => t.index === trackIndex);
  if (track?.url) return 'audio:' + track.url;
  if (entry.rawEmbed?.kind && entry.rawEmbed?.ref) {
    return 'embed:' + entry.rawEmbed.kind + ':' + entry.rawEmbed.ref;
  }
  return null;
}
