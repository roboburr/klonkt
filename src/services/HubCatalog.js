import { safeFetch } from './ap-transport.js';
import { hubUrl } from './hub-invite.js';
import HtmlSanitizerService from './HtmlSanitizerService.js';

const cache = new Map();

function webUrl(value) {
  try {
    const url = new URL(value);
    if (url.protocol === 'https:' && !url.username && !url.password) return url.href;
  } catch { /* Geen webadres. */ }
  return null;
}

function embedUrl({ kind, ref } = {}) {
  if (typeof ref !== 'string' || ref.length > 300) return null;
  if (kind === 'yt' && /^(list:[\w-]+|[\w-]+(?:\?list=[\w-]+)?)$/.test(ref)) {
    const [video, list] = ref.split('?list=');
    const url = new URL('https://www.youtube-nocookie.com/embed/' + (video.startsWith('list:') ? 'videoseries' : video));
    if (list || video.startsWith('list:')) url.searchParams.set('list', list || video.slice(5));
    url.searchParams.set('autoplay', '1');
    return url.href;
  }
  if (kind === 'vimeo' && /^\d+$/.test(ref)) return 'https://player.vimeo.com/video/' + ref + '?autoplay=1&dnt=1';
  if (kind === 'sc' && webUrl(ref) && ['soundcloud.com', 'api.soundcloud.com'].includes(new URL(ref).hostname)) {
    return 'https://w.soundcloud.com/player/?auto_play=true&url=' + encodeURIComponent(ref);
  }
  if (kind === 'sp' && /^(track|album|playlist|episode|show)\/[a-zA-Z0-9]+$/.test(ref)) return 'https://open.spotify.com/embed/' + ref;
  if (kind === 'am' && /^[a-z]{2}\/(album|playlist|song)\/[\w%.-]+\/[\w.-]+(?:\?i=\d+)?$/.test(ref)) return 'https://embed.music.apple.com/' + ref;
  if (kind === 'tidal' && /^(tracks|albums|playlists)\/[\w-]+$/.test(ref)) return 'https://embed.tidal.com/' + ref + '?disableAnalytics=true';
  if (kind === 'dz' && /^(track|album|playlist)\/\d+$/.test(ref)) return 'https://widget.deezer.com/widget/auto/' + ref;
  return null;
}

const text = (value, limit = 300) => typeof value === 'string' ? value.slice(0, limit) : '';

function mediaItem(item) {
  const title = text(item.title);
  const tracks = Array.isArray(item.tracks) ? item.tracks.slice(0, 100).flatMap(track => {
    const url = webUrl(track?.url);
    return url ? [{ title: text(track.title) || title, artist: text(track.artist), url,
      kind: String(track.type).startsWith('video/') ? 'video' : 'audio' }] : [];
  }) : [];
  return {
    title, tracks, embed: embedUrl(item.embed || {}), image: webUrl(item.image),
    url: webUrl(item.url) || webUrl(item.id), date: text(item.date, 80),
    warning: text(item.warning), sensitive: item.sensitive === true, mixtape: item.mixtape === true,
    content: HtmlSanitizerService.sanitize(text(item.content, 15000), { media: false }),
  };
}

async function fetchChannel(base, actor, before) {
  const url = new URL(base + '/api/channel');
  url.searchParams.set('actor', actor);
  if (before) url.searchParams.set('before', before);
  const response = await safeFetch(url.href, { headers: { Accept: 'application/json' } }, 0);
  if (response.status === 404) return null;
  if (!response.ok || !response.headers.get('Content-Type')?.includes('application/json')) return null;
  const data = await response.json();
  if (data.actor !== actor || !Array.isArray(data.items)) return null;
  const profile = new URL(base);
  if (typeof data.url === 'string') {
    const channelUrl = new URL(data.url, profile);
    const channel = channelUrl.origin === profile.origin && channelUrl.searchParams.get('klonkt');
    if (channel) profile.searchParams.set('klonkt', channel);
  } else if (typeof data.handle === 'string' && data.handle) {
    profile.searchParams.set('klonkt', data.handle);
  }
  return {
    name: text(data.name), handle: text(data.handle), icon: webUrl(data.icon), url: webUrl(profile.href),
    before: text(data.before, 160), items: data.items.slice(0, 20).filter(item => item && typeof item === 'object').map(mediaItem),
  };
}

export function hubChannel(actor, before) {
  const base = hubUrl();
  const key = JSON.stringify([base, actor, before]);
  const existing = cache.get(key);
  if (existing && existing.until > Date.now()) return existing.result;
  if (cache.size >= 300) cache.delete(cache.keys().next().value);
  const entry = { until: Date.now() + 15000 };
  entry.result = fetchChannel(base, actor, before).catch(() => null).then(result => {
    if (result) entry.until = Date.now() + 45000;
    return result;
  });
  cache.set(key, entry);
  return entry.result;
}
