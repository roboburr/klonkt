/**
 * Een PeerTube-video als gewoon bestand (shaer-t5o8).
 *
 * PeerTube bewaart een video als HLS: een speellijst, en daarachter een MP4 per
 * kwaliteit die uit losse stukken bestaat. Safari speelt dat; Firefox en Chrome
 * niet zonder een paar honderd kB speler, want zo'n bestand zegt zelf niet hoe
 * lang het duurt en waar elk stuk begint. De speellijst weet dat wel.
 *
 * Dus zetten we die kennis VOORAAN in het bestand: de duur (mehd) en een
 * inhoudsopgave (sidx), zoals DASH dat doet. De rest zijn de bytes van PeerTube,
 * een stukje opgeschoven. Zo speelt en spoelt een kale <video>, en loopt alles
 * langs onze eigen server, net als de andere media in het Nieuws: PeerTube ziet
 * niet wie er kijkt.
 *
 * Kan het niet zo (live, of beeld en geluid in twee bestanden), dan geeft
 * openRemoteVideo null en blijft de weg via de speler van PeerTube over.
 */
import { Readable } from 'node:stream';
import { safeUrl } from './ap-core.js';
import { safeFetch } from './ap-transport.js';

// ── De speellijsten ───────────────────────────────────────────────

const attrs = (line) => Object.fromEntries([...line.matchAll(/([A-Z0-9-]+)=("[^"]*"|[^,]*)/g)].map((m) => [m[1], m[2].replace(/^"|"$/g, '')]));
const lines = (text) => String(text).split(/\r?\n/).map((l) => l.trim()).filter(Boolean);

/** De kwaliteiten in een hoofdlijst: [{ url, height }]. `split`: het geluid staat apart. */
export function parseMaster(text, base) {
  const out = [];
  let info = null;
  for (const line of lines(text)) {
    if (line.startsWith('#EXT-X-STREAM-INF:')) info = attrs(line.slice(18));
    else if (info && !line.startsWith('#')) {
      const [w, h] = String(info.RESOLUTION || '').split('x').map(Number);
      out.push({ url: new URL(line, base).href, height: Math.min(w, h) || 0, split: !!info.AUDIO });
      info = null;
    }
  }
  return out;
}

/** Een speellijst van een kwaliteit: { url, init, segments: [{ size, duration }] }, of null als het geen los bestand is. */
export function parsePlaylist(text, base) {
  const all = lines(text);
  if (!all.includes('#EXT-X-ENDLIST') || all.some((l) => l.startsWith('#EXT-X-KEY') || l === '#EXT-X-DISCONTINUITY')) return null;
  const map = all.find((l) => l.startsWith('#EXT-X-MAP:'));
  const { URI, BYTERANGE } = map ? attrs(map.slice(11)) : {};
  const start = /^(\d+)@0$/.exec(BYTERANGE || '');
  if (!URI || !start) return null;
  const url = new URL(URI, base).href;
  const init = Number(start[1]);
  const segments = [];
  let at = init, duration = null, range = null;
  for (const line of all) {
    if (line.startsWith('#EXTINF:')) duration = parseFloat(line.slice(8));
    else if (line.startsWith('#EXT-X-BYTERANGE:')) range = /^(\d+)(?:@(\d+))?$/.exec(line.slice(17));
    else if (!line.startsWith('#')) {
      // De stukken moeten naadloos achter elkaar in hetzelfde bestand liggen.
      if (!range || !(duration > 0) || new URL(line, base).href !== url || (range[2] !== undefined && Number(range[2]) !== at)) return null;
      const size = Number(range[1]);
      segments.push({ size, duration });
      at += size; duration = null; range = null;
    }
  }
  return segments.length ? { url, init, segments, size: at } : null;
}

// ── De kop van het bestand ────────────────────────────────────────

const box = (type, ...parts) => { const body = Buffer.concat(parts); const head = Buffer.alloc(8); head.writeUInt32BE(body.length + 8, 0); head.write(type, 4, 'latin1'); return Buffer.concat([head, body]); };
const u32 = (...n) => { const b = Buffer.alloc(n.length * 4); n.forEach((v, i) => b.writeUInt32BE(v >>> 0, i * 4)); return b; };
function* boxes(buf) {
  for (let at = 0; at + 8 <= buf.length;) {
    const size = buf.readUInt32BE(at);
    if (size < 8 || at + size > buf.length) throw new Error('geen heel MP4-begin');
    yield { type: buf.toString('latin1', at + 4, at + 8), all: buf.subarray(at, at + size), body: buf.subarray(at + 8, at + size) };
    at += size;
  }
}
const child = (buf, type) => [...boxes(buf)].find((b) => b.type === type);

/** Hoeveel een stuk aan eigen kopjes heeft voor zijn eerste `moof`. Null: die komt er niet in dit begin. */
function leadBytes(buf) {
  for (let at = 0; at + 8 <= buf.length; at += buf.readUInt32BE(at)) {
    const type = buf.toString('latin1', at + 4, at + 8);
    if (type === 'moof') return at;
    if (!['styp', 'sidx', 'prft', 'emsg', 'free'].includes(type) || buf.readUInt32BE(at) < 8) return null;
  }
  return null;
}

/**
 * Het nieuwe begin van het bestand, en vanaf welke byte het origineel verder gaat.
 *
 * `start` is het begin van het echte bestand: `init` bytes, en iets van het eerste
 * stuk. Elk stuk draagt een eigen inhoudsopgave van alleen zichzelf, en ffmpeg (en
 * dus Chrome) gelooft de laatste die het leest: dan duurt de film vier seconden.
 * Daarom wijst de onze steeds naar de `moof` erachter. ffmpeg schrijft die kopjes
 * voor elk stuk even lang.
 */
export function headerWithIndex(start, init, segments) {
  const lead = leadBytes(start.subarray(init));
  if (lead === null) throw new Error('eerste stuk zonder moof');
  const top = [...boxes(start.subarray(0, init))];
  const moov = top.find((b) => b.type === 'moov');
  const parts = [...boxes(moov.body)];
  const mvhd = parts.find((b) => b.type === 'mvhd').body;
  const movieScale = mvhd.readUInt32BE(mvhd[0] === 1 ? 20 : 12);
  const total = segments.reduce((n, s) => n + s.duration, 0);

  // De inhoudsopgave telt in de maat van het beeldspoor.
  const video = parts.filter((b) => b.type === 'trak').find((t) => child(child(t.body, 'mdia').body, 'hdlr').body.toString('latin1', 8, 12) === 'vide');
  const mdhd = child(child(video.body, 'mdia').body, 'mdhd').body;
  const tkhd = child(video.body, 'tkhd').body;
  const scale = mdhd.readUInt32BE(mdhd[0] === 1 ? 20 : 12);
  const track = tkhd.readUInt32BE(tkhd[0] === 1 ? 20 : 12);

  const mehd = box('mehd', u32(0, Math.round(total * movieScale)));
  const newMoov = box('moov', ...parts.map((b) => (b.type !== 'mvex' ? b.all
    : box('mvex', mehd, ...[...boxes(b.body)].filter((x) => x.type !== 'mehd').map((x) => x.all)))));
  let done = 0, before = 0;
  const refs = segments.flatMap((s, i) => {
    done += s.duration;
    const end = Math.round(done * scale), length = end - before;
    before = end;
    return [i === segments.length - 1 ? s.size - lead : s.size, length, 0x90000000];
  });
  const sidx = box('sidx', u32(0, track, scale, 0, 0, segments.length), u32(...refs));
  const map = Buffer.concat(top.map((b) => (b === moov ? newMoov : b.all)));
  return { head: Buffer.concat([map, sidx]), map: map.length, from: init + lead };
}

// ── Van Video-object naar bijlage ─────────────────────────────────

export const HLS_TYPE = 'application/vnd.apple.mpegurl';
const isHls = (mt) => /mpegurl$/i.test(mt || '');
const MAX_HEIGHT = 720; // elke byte gaat langs onze server, en in het Nieuws zie je het verschil niet

const streamsOf = (l) => (Array.isArray(l.attachment) ? l.attachment : []).filter((a) => a?.name === 'ffprobe_codec_type').map((a) => a.value);
const shortSide = (l) => Math.min(...[l.height, l.width].map(Number).filter((n) => n > 0));
/** Een bestand met beeld en geluid erin; PeerTube zet er ook een los geluidsbestand bij, ook als video/mp4 (hoogte 0). */
function isFilm(l) {
  if (!/^video\//i.test(l?.mediaType || '') || !safeUrl(l.href)) return false;
  const streams = streamsOf(l);
  return streams.length ? streams.includes('video') && streams.includes('audio') : Number.isFinite(shortSide(l));
}
/** De beste die niet te groot is, anders de kleinste. */
const choose = (list, height) => {
  const up = [...list].sort((a, b) => height(a) - height(b));
  return up.filter((x) => height(x) <= MAX_HEIGHT).at(-1) || up[0];
};

/**
 * Een AS2 `Video` als bijlage voor media_json. `film` zegt dat de post zelf een
 * video IS; `hls` dat het bestand uit losse stukken bestaat, en dat een speler het
 * dus langs openRemoteVideo haalt (of, zoals de app, meteen van de lijst).
 */
export function videoMedia(o) {
  const links = (Array.isArray(o?.url) ? o.url : [o?.url]).filter((l) => l && typeof l === 'object');
  const list = links.find((l) => isHls(l.mediaType) && safeUrl(l.href));
  const pieces = (Array.isArray(list?.tag) ? list.tag : []).filter(isFilm);
  const file = choose(links.filter(isFilm), shortSide);
  const piece = file ? null : choose(pieces, shortSide);
  const source = file ? { url: safeUrl(file.href), type: file.mediaType }
    : piece ? { url: safeUrl(piece.href), type: 'video/mp4', hls: safeUrl(list.href) }
      // Live, of beeld en geluid apart: alleen een speler die HLS kent kan dit.
      : list ? { url: safeUrl(list.href), type: HLS_TYPE, hls: safeUrl(list.href) } : null;
  if (!source) return [];
  const icons = (Array.isArray(o.icon) ? o.icon : [o.icon]).filter((i) => i && safeUrl(i.url));
  const poster = [...icons].sort((a, b) => (Number(b.width) || 0) - (Number(a.width) || 0))[0];
  return [{
    ...source, film: true,
    ...(typeof o.name === 'string' && o.name.trim() ? { name: o.name.trim().slice(0, 300) } : {}),
    ...(poster ? { poster: safeUrl(poster.url) } : {}),
    ...(typeof o.duration === 'string' && /^PT[\dHMS.]+$/.test(o.duration) ? { duration: o.duration } : {}),
  }];
}

// ── Openen en doorgeven ───────────────────────────────────────────

const MAX_LIST = 2 * 1024 * 1024;
const KEEP = 10 * 60_000;
const opened = new Map(); // hoofdlijst -> { until, video: Promise }

async function text(url) {
  const r = await safeFetch(url);
  if (!r.ok || Number(r.headers.get('content-length') || 0) > MAX_LIST) throw new Error(`speellijst ${r.status}`);
  const body = await r.text();
  if (body.length > MAX_LIST || !body.startsWith('#EXTM3U')) throw new Error('geen speellijst');
  return body;
}

async function read(master) {
  const kinds = parseMaster(await text(master), master).filter((v) => !v.split);
  const pick = choose(kinds, (v) => v.height);
  const list = pick && parsePlaylist(await text(pick.url), pick.url);
  if (!list) return null;
  const r = await safeFetch(list.url, { headers: { Range: `bytes=0-${list.init + 4095}` } });
  if (r.status !== 206) { r.body?.cancel().catch(() => {}); return null; }
  const { head, map, from } = headerWithIndex(Buffer.from(await r.arrayBuffer()), list.init, list.segments);
  return { ...list, head, map, from, total: head.length + list.size - from };
}

/** De video achter deze hoofdlijst, klaar om door te geven. Null als het zo niet kan. */
export function openRemoteVideo(master, now = Date.now()) {
  const known = opened.get(master);
  if (known && known.until > now) return known.video;
  if (opened.size > 100) opened.clear();
  const video = read(master).catch((e) => { console.warn('[video] niet te openen:', master, '-', e.message); opened.delete(master); return null; });
  opened.set(master, { until: now + KEEP, video });
  return video;
}

/** Dezelfde bytes als speellijst, voor Safari en iPhone: die lezen anders eerst het hele bestand. */
export function playlistFor(video, url) {
  const lead = video.from - video.init;
  let at = video.head.length;
  const out = ['#EXTM3U', '#EXT-X-VERSION:7', `#EXT-X-TARGETDURATION:${Math.ceil(Math.max(...video.segments.map((s) => s.duration)))}`,
    '#EXT-X-PLAYLIST-TYPE:VOD', `#EXT-X-MAP:URI="${url}",BYTERANGE="${video.map}@0"`];
  for (const s of video.segments) {
    out.push(`#EXTINF:${s.duration.toFixed(6)},`, `#EXT-X-BYTERANGE:${s.size - lead}@${at}`, url);
    at += s.size;
  }
  return `${out.join('\n')}\n#EXT-X-ENDLIST\n`;
}

/** Welk deel vraagt de speler? Null: niet te leveren. */
export function askedRange(header, total) {
  if (!header) return { from: 0, to: total - 1, whole: true };
  const m = /^bytes=(\d*)-(\d*)$/.exec(header.trim());
  if (!m || (!m[1] && !m[2])) return null;
  const from = m[1] ? Number(m[1]) : Math.max(0, total - Number(m[2]));
  const to = m[1] && m[2] ? Math.min(Number(m[2]), total - 1) : total - 1;
  return from <= to ? { from, to } : null;
}

/** GET op een video met `hls`: het bestand, of met `asList` de speellijst. */
export async function sendRemoteVideo(req, res, master, { asList = false, self = '' } = {}) {
  const video = await openRemoteVideo(master);
  if (!video) return res.sendStatus(502);
  res.set({ 'Cache-Control': 'private, max-age=300', 'X-Content-Type-Options': 'nosniff' });
  if (asList) return res.type(HLS_TYPE).send(playlistFor(video, self));
  const range = askedRange(req.headers.range, video.total);
  if (!range) return res.set('Content-Range', `bytes */${video.total}`).sendStatus(416);

  const { head } = video;
  const { from, to } = range;
  let rest = null;
  const stop = new AbortController();
  res.on('close', () => stop.abort());
  if (to >= head.length) {
    // De tijdslimiet geldt tot het antwoord begint; daarna mag kijken zo lang duren als de film.
    const slow = setTimeout(() => stop.abort(), 15_000);
    const shift = video.from - head.length;
    try { rest = await safeFetch(video.url, { headers: { Range: `bytes=${Math.max(from, head.length) + shift}-${to + shift}` }, signal: stop.signal }); }
    catch { return res.headersSent || res.destroyed ? undefined : res.sendStatus(502); }
    finally { clearTimeout(slow); }
    if (rest.status !== 206) { rest.body?.cancel().catch(() => {}); return res.sendStatus(502); }
  }
  res.status(range.whole ? 200 : 206).set({ 'Content-Type': 'video/mp4', 'Accept-Ranges': 'bytes', 'Content-Length': String(to - from + 1),
    ...(range.whole ? {} : { 'Content-Range': `bytes ${from}-${to}/${video.total}` }) });
  if (from < head.length) res.write(head.subarray(from, Math.min(to + 1, head.length)));
  if (!rest) return res.end();
  Readable.fromWeb(rest.body).on('error', () => res.destroy()).pipe(res);
}
