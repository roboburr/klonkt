/**
 * Eigen video's: wat er is, wie erbij mag, en hoe hij in een post staat (shaer-3y5a.1).
 *
 * In de tekst staat een gewone <video src="/media/video/<id>.mp4">. Het bestand
 * ligt in VIDEO_ROOT, BUITEN MEDIA_ROOT, zoals de audio: de openbare /media-map
 * komt er niet bij en ook een miniatuur kan er niet uit gemaakt worden. Alles
 * gaat door videoFile() hieronder, die vraagt of dit iemand aangaat.
 *
 * De rij in `videos` gaat over het OMZETTEN. Een video uit een teruggezet
 * archief heeft er geen; die is er gewoon.
 */
import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import db from '../config/database.js';
import { VIDEO_ROOT } from '../config/paths.js';
import PermissionsService from './PermissionsService.js';
import { t } from './i18n.js';

const ID = '[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}';
const FILE = new RegExp(`^(${ID})\\.mp4(\\.poster\\.jpg)?$`);
const TAG = new RegExp(`<video\\b[^>]*\\bsrc="/media/video/(${ID})\\.mp4"[^>]*>(?:[\\s\\S]*?</video>)?`, 'g');
const BUSY = new Set(['uploading', 'queued', 'converting']);

export const videoUrl = (id) => `/media/video/${id}.mp4`;
export const posterUrl = (id) => `${videoUrl(id)}.poster.jpg`;
export const videoPath = (id) => path.join(VIDEO_ROOT, `${id}.mp4`);
export const posterPath = (id) => `${videoPath(id)}.poster.jpg`;
export const uploadPath = (id) => path.join(VIDEO_ROOT, `${id}.upload`);

export const getVideo = (id) => db.prepare('SELECT * FROM videos WHERE id = ?').get(String(id));
/** De video's in deze tekst, elk een keer. */
export const videoIdsIn = (html) => [...new Set([...String(html || '').matchAll(TAG)].map((m) => m[1]))];
/** Staat er een video in die nog omgezet wordt? Dan gaat de post pas daarna de deur uit. */
export const waitsForVideo = (html) => videoIdsIn(html).some((id) => BUSY.has(getVideo(id)?.status));
/** De posts waar deze video in staat. */
export const postsWith = (id) => db.prepare('SELECT * FROM posts WHERE instr(content, ?) > 0').all(videoUrl(id));

// ── Ruimte ────────────────────────────────────────────────────────

const mb = (name, fallback) => {
  const n = Number(process.env[name]);
  return (Number.isFinite(n) && n > 0 ? n : fallback) * 1024 * 1024;
};
export const maxVideoBytes = () => mb('VIDEO_MAX_MB', 2048);
export const siteVideoBytes = () => mb('VIDEO_SITE_MB', 5120);
/** Zoveel blijft er altijd vrij op de schijf: een volle schijf legt de hele site stil. */
const KEEP_FREE = 1024 * 1024 * 1024;

/** Wat deze site aan video heeft staan; een lopende upload telt voor wat hij gaat worden. */
export function usedVideoBytes(siteId) {
  return db.prepare("SELECT COALESCE(SUM(CASE WHEN status = 'ready' THEN size WHEN status = 'failed' THEN 0 ELSE upload_size END), 0) FROM videos WHERE site_id = ?")
    .pluck().get(siteId);
}

/** Past dit erbij? Het origineel en het omgezette bestand staan er even naast elkaar. */
export function roomFor(siteId, bytes) {
  if (bytes > maxVideoBytes()) return { error: 'too_large', limit: maxVideoBytes() };
  if (usedVideoBytes(siteId) + bytes > siteVideoBytes()) return { error: 'site_full', limit: siteVideoBytes() };
  fs.mkdirSync(VIDEO_ROOT, { recursive: true });
  const disk = fs.statfsSync(VIDEO_ROOT);
  const pending = db.prepare("SELECT COALESCE(SUM(upload_size), 0) FROM videos WHERE status IN ('uploading', 'queued', 'converting')").pluck().get();
  if (disk.bavail * disk.bsize < (pending + bytes) * 2 + KEEP_FREE) return { error: 'disk_full' };
  return null;
}

/** De rij en alles wat er van op schijf staat. */
export function removeVideo(id) {
  if (!FILE.test(`${id}.mp4`)) return;
  for (const file of [videoPath(id), posterPath(id), uploadPath(id), `${videoPath(id)}.info`]) fs.rmSync(file, { force: true });
  db.prepare('DELETE FROM videos WHERE id = ?').run(id);
}

// ── Wie mag erbij ─────────────────────────────────────────────────

/**
 * Staat hij in een post die iedereen kan openen? Dan is het een gewoon
 * mediabestand, net als een foto. Staat hij alleen in een betaalde post, een
 * concept of nergens, dan heb je een getekende link nodig.
 */
const isOpen = (id) => !!db.prepare("SELECT 1 FROM posts WHERE status = 'published' AND COALESCE(paid, 0) = 0 AND instr(content, ?) > 0 LIMIT 1").get(videoUrl(id));

const sign = (id, exp) => crypto.createHmac('sha256', String(process.env.SESSION_SECRET || '')).update(`klonkt-video:${id}:${exp}`).digest('base64url').slice(0, 32);
const HALF_DAY = 12 * 60 * 60;

/** Een achtervoegsel dat 12 tot 24 uur werkt. In blokken, zodat de browser zijn kopie herkent. */
export function videoTicket(id, now = Date.now()) {
  const exp = (Math.floor(now / 1000 / HALF_DAY) + 2) * HALF_DAY;
  return `?e=${exp}&s=${sign(id, exp)}`;
}

function ticketValid(id, { e, s }, now = Date.now()) {
  const exp = Number(e);
  if (!process.env.SESSION_SECRET || !Number.isSafeInteger(exp) || exp * 1000 < now || typeof s !== 'string') return false;
  const want = Buffer.from(sign(id, exp));
  const got = Buffer.from(s);
  return want.length === got.length && crypto.timingSafeEqual(want, got);
}

/** De maker en wie de site beheert, voor de editor en het beheer. */
function isMaker(id, user) {
  const row = user && getVideo(id);
  return !!row && PermissionsService.canCreatePost(user, db.prepare('SELECT * FROM sites WHERE id = ?').get(row.site_id));
}

/** GET /media/video/:file */
export function videoFile(req, res) {
  const m = FILE.exec(req.params.file);
  res.set('Cache-Control', 'no-store');
  if (!m) return res.sendStatus(404);
  const open = isOpen(m[1]);
  if (!open && !ticketValid(m[1], req.query) && !isMaker(m[1], req.session?.user)) return res.sendStatus(403);
  const file = path.join(VIDEO_ROOT, m[0]);
  if (!fs.existsSync(file)) return res.sendStatus(404);
  res.set('Cache-Control', open ? 'public, max-age=31536000, immutable' : 'private, max-age=3600');
  // Wat iedereen mag zien, mag ook een speler op een andere site in stukken ophalen.
  if (open) res.set({ 'Cross-Origin-Resource-Policy': 'cross-origin', 'Access-Control-Allow-Origin': '*' });
  res.sendFile(file, { cacheControl: false, dotfiles: 'allow' }, (err) => { if (err && !res.headersSent) res.sendStatus(404); });
}

// ── In een post ───────────────────────────────────────────────────

/**
 * De video's in een post voor op de pagina: met hun maat, zodat de tekst niet
 * verspringt, en een ticket als het bestand niet voor iedereen openstaat. Wie de
 * post te zien krijgt is hier al beslist (PostAccessService). `planned`: de post
 * wacht op zijn video, en dat mag de maker weten.
 */
export function renderVideos(html, lang, planned = false) {
  return String(html || '').replace(TAG, (tag, id) => {
    const row = getVideo(id);
    if (row && row.status !== 'ready') {
      return `<span class="video-wait" role="status">${t(lang, row.status === 'failed' ? 'video.failed' : planned ? 'video.busy_planned' : 'video.busy')}</span>`;
    }
    let out = tag;
    if (!isOpen(id)) {
      const ticket = videoTicket(id).replace('&', '&amp;');
      out = out.replace(/\/media\/video\/[0-9a-f-]+\.mp4(?:\.poster\.jpg)?(?=")/g, (url) => url + ticket);
    }
    return row?.width && !/\swidth=/.test(out) ? out.replace('<video', `<video width="${row.width}" height="${row.height}"`) : out;
  });
}

/** De video's in een post als AP-bijlagen, met wat een andere server er graag bij weet. */
export function videoAttachments(html) {
  return videoIdsIn(html).map((id) => ({ id, row: getVideo(id) }))
    .filter(({ row }) => !row || row.status === 'ready')
    .map(({ id, row }) => ({
      url: videoUrl(id), poster: fs.existsSync(posterPath(id)) ? posterUrl(id) : null,
      duration: row?.duration || null, width: row?.width || null, height: row?.height || null,
    }));
}
