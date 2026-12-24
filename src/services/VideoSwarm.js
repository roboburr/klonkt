/**
 * Openbare video's die kijkers aan elkaar doorgeven (shaer-3y5a.3).
 *
 * Het bestand op deze server speelt altijd; dit komt erbovenop. De torrent zegt
 * hoe de stukken heten, de tracker (VideoTracker.js) stelt kijkers aan elkaar
 * voor, en het bestand zelf is de web-seed.
 *
 * WAT GEDEELD WORDT is wat iedereen mag lezen, en dat is dezelfde regel als
 * overal (openbaarSql). Nooit iets achter een betaling, nooit voor alleen fans of
 * vrienden, en nooit op de site van een ward: wie samen kijkt ziet elkaars
 * IP-adres. Daarom staat het ook uit tot de eigenaar het aanzet, en kan een
 * kijker zelf nee zeggen (video-share.js).
 */
import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import db from '../config/database.js';
import { papEnabled } from '../config/features.js';
import { VIDEO_ROOT } from '../config/paths.js';
import { isWardSite } from '../middleware/ward-profile.js';
import { openbaarSql } from './PostAccessService.js';
import { getSetting, setSetting } from './SettingsService.js';
import { hostOf } from './SiteHost.js';
import { startStun, stopStun, stunPort } from './Stun.js';
import { getVideo, videoPath, videoUrl } from './VideoStore.js';
import { t } from './i18n.js';

const ID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;

// ── Mag het ───────────────────────────────────────────────────────

// Klonkt-PAP deelt NOOIT (Barts besluit, 24-12): geen tracker, geen STUN-poort,
// geen torrent, ook niet als de instelling in een overgezette database aan staat.
export const canShare = () => !papEnabled();
export const sharingOn = () => canShare() && getSetting('video_sharing', '0') === '1';
export function setSharing(on) {
  if (!canShare()) return;
  setSetting('video_sharing', on ? '1' : '0');
  verdicts.clear();
  if (on) startSharing(); else stopStun();
}

const verdicts = new Map(); // id -> { ok, until }: elke kijker vraagt dit om de paar seconden
/** Mag deze video van kijker naar kijker? Gewijzigd in een post werkt binnen tien seconden door. */
export function isShareable(id) {
  if (!ID.test(id) || !sharingOn()) return false;
  const known = verdicts.get(id);
  if (known && known.until > Date.now()) return known.ok;
  const sites = db.prepare(`SELECT DISTINCT s.* FROM posts p JOIN sites s ON s.id = p.site_id
    WHERE p.status = 'published' AND COALESCE(p.paid, 0) = 0 AND ${openbaarSql('p.')} AND instr(p.content, ?) > 0`).all(videoUrl(id));
  const row = getVideo(id);
  const ok = sites.some((s) => !isWardSite(s)) && (!row || row.status === 'ready') && fs.existsSync(videoPath(id));
  if (verdicts.size > 1000) verdicts.clear();
  verdicts.set(id, { ok, until: Date.now() + 10_000 });
  return ok;
}

// ── De torrent ────────────────────────────────────────────────────

/** Bencode, voor zover een torrent het nodig heeft: getallen, tekst, bytes, sleutels op volgorde. */
function bencode(v) {
  if (typeof v === 'number') return Buffer.from(`i${v}e`);
  if (typeof v === 'string') v = Buffer.from(v);
  if (Buffer.isBuffer(v)) return Buffer.concat([Buffer.from(`${v.length}:`), v]);
  if (Array.isArray(v)) return Buffer.concat([Buffer.from('l'), ...v.map(bencode), Buffer.from('e')]);
  return Buffer.concat([Buffer.from('d'), ...Object.keys(v).sort().flatMap((k) => [bencode(k), bencode(v[k])]), Buffer.from('e')]);
}

const infoPath = (id) => `${videoPath(id)}.info`;
const KB = 1024;
/** Stukken van 256 kB: bij kleinere duurt het begin seconden. Een lange video krijgt grotere, zodat de lijst klein blijft. */
export function pieceLength(size) {
  let n = 256 * KB;
  while (size / n > 2048 && n < 4096 * KB) n *= 2;
  return n;
}

const making = new Map();
/** Rekent de stukken uit en legt ze naast de video. Een video verandert nooit, dus een keer is genoeg. */
export function makeInfo(id) {
  if (!making.has(id)) making.set(id, hashFile(id).finally(() => making.delete(id)));
  return making.get(id);
}
async function hashFile(id) {
  const { size } = await fs.promises.stat(videoPath(id));
  const length = pieceLength(size);
  const pieces = [];
  let hash = crypto.createHash('sha1');
  let filled = 0;
  for await (const chunk of fs.createReadStream(videoPath(id), { highWaterMark: 1024 * KB })) {
    for (let at = 0; at < chunk.length;) {
      const part = chunk.subarray(at, at + length - filled);
      hash.update(part); at += part.length; filled += part.length;
      if (filled === length) { pieces.push(hash.digest()); hash = crypto.createHash('sha1'); filled = 0; }
    }
  }
  if (filled) pieces.push(hash.digest());
  const info = bencode({ length: size, name: `${id}.mp4`, 'piece length': length, pieces: Buffer.concat(pieces), private: 1 });
  const tmp = `${infoPath(id)}.${process.pid}.tmp`;
  await fs.promises.writeFile(tmp, info);
  await fs.promises.rename(tmp, infoPath(id));
  byHash.set(sha1(info), id);
  return info;
}
const sha1 = (b) => crypto.createHash('sha1').update(b).digest('hex');

// De tracker krijgt een hash en moet weten welke video dat is. Dat staat in de
// bestanden zelf, zodat kijkers na een herstart gewoon terug kunnen komen.
const byHash = new Map();
let scanned = 0;
export function videoOfHash(hash) {
  if (!byHash.has(hash) && Date.now() - scanned > 10_000) {
    scanned = Date.now();
    let files = [];
    try { files = fs.readdirSync(VIDEO_ROOT).filter((f) => f.endsWith('.mp4.info')); } catch { /* nog nooit een video */ }
    const known = new Set(byHash.values());
    for (const f of files) {
      const id = f.slice(0, -'.mp4.info'.length);
      if (ID.test(id) && !known.has(id)) byHash.set(sha1(fs.readFileSync(path.join(VIDEO_ROOT, f))), id);
    }
  }
  return byHash.get(hash) || null;
}

const origin = (req) => (process.env.PUBLIC_BASE_URL || `${req.protocol}://${req.get('host')}`).replace(/\/+$/, '');

/** GET /media/video/:id.mp4.torrent */
export function videoTorrent(req, res) {
  const { id } = req.params;
  res.set('Cache-Control', 'no-store');
  if (!isShareable(id)) return res.sendStatus(404);
  let info;
  try { info = fs.readFileSync(infoPath(id)); } catch {
    // Nog niet uitgerekend: deze kijker krijgt gewoon het bestand, de volgende de torrent.
    makeInfo(id).catch((e) => console.warn('[video] geen torrent voor', `${id}:`, e.message));
    return res.set('Retry-After', '10').sendStatus(503);
  }
  const base = origin(req);
  // De info staat er al gecodeerd: zelf vlechten, op alfabet (announce, created by, info, url-list).
  res.type('application/x-bittorrent').send(Buffer.concat([
    Buffer.from('d'), bencode('announce'), bencode(`${base.replace(/^http/, 'ws')}/tracker`), bencode('created by'), bencode('Klonkt'),
    bencode('info'), info, bencode('url-list'), bencode([base + videoUrl(id)]), Buffer.from('e'),
  ]));
}

// ── Op de pagina ──────────────────────────────────────────────────

const TAG = /<video\b[^>]*\bsrc="\/media\/video\/([0-9a-f-]{36})\.mp4"[^>]*>(?:[\s\S]*?<\/video>)?/g;
/** Staan er video's in die gedeeld mogen worden, dan krijgen ze hun nummer en hun melding mee. */
export function offerSharing(html, lang) {
  if (!sharingOn() || !html) return html;
  return html.replace(TAG, (tag, id) => {
    if (!isShareable(id)) return tag;
    const seconds = Math.round(getVideo(id)?.duration || 0);
    const button = (choice, key) => `<button type="button" class="video-share-btn" data-share-choice="${choice}">${t(lang, key)}</button>`;
    return `${tag.replace('<video', `<video data-share="${id}" data-share-bytes="${fs.statSync(videoPath(id)).size}"${seconds ? ` data-share-seconds="${seconds}"` : ''}`)}`
      + `<span class="video-share" role="status" hidden>`
      + `<span data-share-on>${t(lang, 'video.share_on')} ${button('off', 'video.share_stop')}</span>`
      + `<span data-share-off>${t(lang, 'video.share_off')} ${button('on', 'video.share_start')}</span></span>`;
  });
}

// ── Kijkt er nog iemand? ──────────────────────────────────────────
//
// Zolang je alleen kijkt hoeft niemand je adres te kennen. Daarom vraagt de
// speler dit eerst aan de site, en verbindt hij pas als er een tweede is.

const watching = new Map(); // video -> Map(kijker -> laatst gezien)
const GONE = 15_000;
const MAX_VIEWERS = 500;

export function countOthers(id, me, leaving = false, now = Date.now()) {
  const viewers = watching.get(id) || new Map();
  for (const [k, t] of viewers) if (now - t > GONE) viewers.delete(k);
  if (leaving) viewers.delete(me);
  else if (viewers.has(me) || viewers.size < MAX_VIEWERS) viewers.set(me, now);
  if (viewers.size) watching.set(id, viewers); else watching.delete(id);
  return viewers.size - (viewers.has(me) ? 1 : 0);
}

/** GET /media/video/:id.mp4.viewers?me=…[&bye=1] */
export function videoViewers(req, res) {
  const { id } = req.params;
  const me = String(req.query.me || '');
  res.set('Cache-Control', 'no-store');
  if (!isShareable(id)) return res.sendStatus(404);
  if (!/^[\w-]{8,40}$/.test(me)) return res.sendStatus(400);
  res.json({ others: countOthers(id, me, !!req.query.bye), stun: stunUrl() });
}

// ── STUN ──────────────────────────────────────────────────────────

/** Waar een browser vraagt vanaf welk adres hij binnenkomt. Nooit bij Google: hier, of nergens. */
export function stunUrl() {
  const own = String(process.env.VIDEO_STUN || '').trim();
  if (own === 'off') return null;
  if (/^stun:[\w.:[\]-]+$/.test(own)) return own;
  const host = hostOf(process.env.PUBLIC_BASE_URL).replace(/:\d+$/, '');
  return host ? `stun:${host}:${stunPort()}` : null;
}

/** Bij het starten van de server, en zodra de eigenaar delen aanzet. */
export function startSharing() {
  if (sharingOn() && !String(process.env.VIDEO_STUN || '').trim()) startStun();
}
