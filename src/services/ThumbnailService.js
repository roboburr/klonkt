/**
 * On-demand cover thumbnails.
 *
 * High-res covers (especially line-art) look jagged because the BROWSER downscales
 * them to the small grid/list size. We instead downscale the stored original
 * server-side with ffmpeg's lanczos filter to a small WebP and cache it on disk, so
 * the browser receives a near-1:1 image → crisp lines.
 *
 * No re-upload / backfill: the original file is only READ, never modified, and
 * thumbnails are generated lazily on first request. Cover filenames are content-
 * hashed/UUID, so a cached thumbnail can never go stale (a new cover = a new name).
 *
 * Uses the bundled `ffmpeg-static` (always present); cwebp is not required here.
 */
import { execFile } from 'child_process';
import ffmpegPath from 'ffmpeg-static';
import path from 'path';
import fs from 'fs';
import crypto from 'crypto';
import { promisify } from 'util';
import { safeFetch } from './ActivityPubService.js';
import { LOSSLESS_WORTH } from './ImageWebpService.js';

const execFileP = promisify(execFile);

// Allowed widths (whitelist → no arbitrary-size abuse). 96 = small feed/comment avatars
// (~44px); 128 = nav/profile avatars; 256 ≈ 2× a list cover; 480 ≈ 2× a grid tile; 1280 =
// full-width timeline media (crisp on mobile retina, ~430px × 3 DPR). Keep these ~2× the
// display size so the browser barely scales (avoids both jaggies and upscaling blur).
export const THUMB_SIZES = new Set([96, 128, 256, 320, 480, 640, 1280]);

let _seq = 0;

// Limit concurrent ffmpeg spawns. A cold-cache, image-heavy page fires many thumbnail
// requests at once; without a cap each spawns its own ffmpeg → CPU saturation makes the
// WHOLE instance slow (the thundering herd). With the cap, excess requests wait briefly
// for a slot → bounded CPU, the page still loads (images just appear progressively).
const MAX_CONCURRENT = 3;
let _active = 0;
const _waiters = [];
function acquireSlot() {
  if (_active < MAX_CONCURRENT) { _active++; return Promise.resolve(); }
  return new Promise((resolve) => _waiters.push(resolve));
}
function releaseSlot() {
  const next = _waiters.shift();
  if (next) next();      // transfer the slot directly to the next waiter (_active unchanged)
  else _active--;
}
async function runFfmpeg(args) {
  await acquireSlot();
  try { await execFileP(ffmpegPath, args, { timeout: 20000 }); }
  finally { releaseSlot(); }
}

function mediaRoot() {
  return path.resolve(process.env.MEDIA_PATH || './storage/media');
}

// Resolve a safe absolute path for a relative media path; null on traversal attempts.
function safeOriginal(rel) {
  const root = mediaRoot();
  const orig = path.resolve(root, rel);
  if (orig !== root && !orig.startsWith(root + path.sep)) return null;
  return orig;
}

function isFile(p) {
  try { return fs.statSync(p).isFile(); } catch { return false; }
}

// SVG (or any other markup) can't be downscaled: ffmpeg-static has no SVG
// decoder. Checked on the bytes as well as the content-type, because servers
// do label an SVG as image/png. An SVG is vector art anyway, so the browser
// renders the original crisply at any size.
function isMarkupBuf(buf) {
  let i = 0;
  if (buf[0] === 0xef && buf[1] === 0xbb && buf[2] === 0xbf) i = 3; // UTF-8 BOM
  while (i < buf.length && i < 512 && /\s/.test(String.fromCharCode(buf[i]))) i++;
  return buf[i] === 0x3c; // '<'
}

// Is the source an animated image (animated WebP or GIF)? If so the thumbnail must keep ALL
// frames (a downscaled animated WebP) instead of grabbing a single frame — otherwise an
// animated cover shows up frozen on the site.
function isAnimatedSrc(filePath) {
  try {
    const ext = path.extname(filePath).toLowerCase();
    if (ext === '.gif') return true; // a flattened GIF would lose its animation too
    if (ext !== '.webp') return false;
    const fd = fs.openSync(filePath, 'r');
    try {
      const buf = Buffer.alloc(40);
      const n = fs.readSync(fd, buf, 0, 40, 0);
      // RIFF…WEBP, then a VP8X chunk (bytes 12-15) whose flags byte (20) has the animation bit.
      return n >= 21 && buf.toString('ascii', 12, 16) === 'VP8X' && (buf[20] & 0x02) !== 0;
    } finally { fs.closeSync(fd); }
  } catch { return false; }
}

function headOf(filePath) {
  let fd;
  try {
    fd = fs.openSync(filePath, 'r');
    const buf = Buffer.alloc(8192);
    return buf.subarray(0, fs.readSync(fd, buf, 0, buf.length, 0));
  } catch { return Buffer.alloc(0); }
  finally { if (fd !== undefined) fs.closeSync(fd); }
}

/**
 * What the first bytes say: how wide a WebP is, and whether the image was stored
 * without loss (PNG, or WebP with a VP8L chunk).
 */
export function readHead(buf) {
  if (buf.length > 8 && buf.readUInt32BE(0) === 0x89504e47) return { lossless: true, width: null };
  if (buf.length < 30 || buf.toString('latin1', 0, 4) !== 'RIFF' || buf.toString('latin1', 8, 12) !== 'WEBP') return { lossless: false, width: null };
  let width = null;
  for (let at = 12; at + 18 <= buf.length;) {
    const chunk = buf.toString('latin1', at, at + 4);
    if (chunk === 'VP8X') width = buf.readUIntLE(at + 12, 3) + 1;
    if (chunk === 'VP8L') return { lossless: true, width: width ?? (buf.readUInt16LE(at + 9) & 0x3fff) + 1 };
    if (chunk === 'VP8 ') return { lossless: false, width: width ?? (buf.readUInt16LE(at + 14) & 0x3fff) };
    const length = buf.readUInt32LE(at + 4);
    at += 8 + length + (length % 2);
  }
  return { lossless: false, width };
}

/**
 * Downscale to `width` (never upscale past the original) with lanczos; even height.
 * A lossless source is also scaled without loss, and that one is kept unless it is
 * much larger: a line drawing stays a line drawing, a PNG photo becomes lossy.
 */
async function scale(input, width, output, lossless) {
  const sharp = `${output}.lossless`;
  const to = (file, codec) => ['-vf', `scale='min(${width},iw)':-2:flags=lanczos`, '-frames:v', '1', '-c:v', 'libwebp', ...codec,
    // Force the WebP muxer: the tmp filename has no .webp extension, so ffmpeg
    // can't infer the output format from it.
    '-f', 'webp', file];
  try {
    await runFfmpeg(['-hide_banner', '-loglevel', 'error', '-y', '-i', input,
      ...to(output, ['-q:v', '82']), ...(lossless ? to(sharp, ['-lossless', '1', '-pix_fmt', 'bgra']) : [])]);
    if (lossless && fs.statSync(sharp).size <= LOSSLESS_WORTH * fs.statSync(output).size) await fs.promises.rename(sharp, output);
  } finally {
    if (lossless) await fs.promises.rm(sharp, { force: true });
  }
}

/**
 * Return the on-disk path of the cached thumbnail, generating it if needed.
 * @returns {Promise<string|null>} absolute path, or null if it can't be produced.
 */
export async function getThumbnail(rel, width) {
  if (!THUMB_SIZES.has(width) || !ffmpegPath || !rel) return null;
  const orig = safeOriginal(rel);
  // Only a regular file can be downscaled. A request for a directory
  // (/media/thumb/256/avatars/) used to reach ffmpeg, fail, and log an error
  // every time it was asked.
  if (!orig || !isFile(orig)) return null;

  // Already small enough: encoding it once more only makes it worse.
  const { lossless, width: own } = readHead(headOf(orig));
  if (own && own <= width) return orig;

  const root = mediaRoot();
  // Cache under <media>/.thumbs/<w>/<rel>.webp (dotted dir → never collides with media).
  const cached = path.join(root, '.thumbs', String(width), rel) + '.webp';
  if (fs.existsSync(cached)) return cached;

  // ffmpeg-static can't decode an animated WebP ("image data not found"), so we can't make a
  // scaled animated thumbnail. Return null → the route serves the ORIGINAL instead, which keeps
  // animating. (Animated covers are usually already small, so skipping the downscale is fine.)
  if (isAnimatedSrc(orig)) return null;

  await fs.promises.mkdir(path.dirname(cached), { recursive: true });
  const tmp = `${cached}.tmp-${process.pid}-${_seq++}`;
  try {
    await scale(orig, width, tmp, lossless);
    await fs.promises.rename(tmp, cached);
    return cached;
  } catch (e) {
    try { await fs.promises.unlink(tmp); } catch {}
    console.warn('[thumb] generation failed for', rel, '-', e.message);
    return null;
  }
}

// ── Signed remote-image proxy ─────────────────────────────────────
// Remote avatars/images (fediverse) live on OTHER servers, so we fetch them once
// (SSRF-safe via safeFetch), downscale them identically, and cache. The proxy URL is
// HMAC-signed so it can't be abused as an open image-resizer: only URLs that Klonkt
// itself rendered are accepted.

let _key;
function imgKey() {
  if (_key) return _key;
  _key = process.env.SESSION_SECRET || '';
  if (!_key) {
    try {
      const dataDir = path.dirname(path.resolve(process.env.DATABASE_PATH || './storage/database.sqlite'));
      _key = fs.readFileSync(path.join(dataDir, '.session-secret'), 'utf8').trim();
    } catch { _key = 'klonkt-img-proxy'; }
  }
  return _key;
}

function sign(url, w) {
  return crypto.createHmac('sha256', imgKey()).update(`${w}:${url}`).digest('hex').slice(0, 24);
}

// Signed proxy URL for a remote image (used by the avatar() view helper).
export function imgProxyUrl(url, width) {
  return `/img/a/${width}?u=${encodeURIComponent(url)}&s=${sign(url, width)}`;
}

export function verifyImg(url, width, sig) {
  if (!sig || !url) return false;
  let want;
  try { want = sign(url, width); } catch { return false; }
  try { return crypto.timingSafeEqual(Buffer.from(sig), Buffer.from(want)); } catch { return false; }
}

/**
 * Fetch a remote image (SSRF-safe), downscale to `width` (lanczos → WebP), cache it.
 * @returns {Promise<string|null>} cached path, or null.
 */
// Same animation check as isAnimatedSrc but on an in-memory buffer (remote fetch): ffmpeg-static
// can't decode an animated WebP, and flattening a GIF/animated WebP to one frame loses its motion.
function isAnimatedBuf(buf) {
  try {
    if (!buf || buf.length < 21) return false;
    if (buf.toString('ascii', 0, 3) === 'GIF') return true; // any GIF (a flattened one loses its animation)
    // Animated WebP: RIFF…WEBP with a VP8X chunk whose flags byte (20) has the animation bit (0x02).
    if (buf.toString('ascii', 0, 4) === 'RIFF' && buf.toString('ascii', 8, 12) === 'WEBP'
        && buf.toString('ascii', 12, 16) === 'VP8X' && (buf[20] & 0x02) !== 0) return true;
    return false;
  } catch { return false; }
}
export async function getRemoteThumbnail(url, width) {
  if (!THUMB_SIZES.has(width) || !ffmpegPath || !url) return null;
  const root = mediaRoot();
  const hash = crypto.createHash('sha256').update(url).digest('hex');
  // Remote filenames are content-hashed (Mastodon/Klonkt) → URL-keyed cache never stales.
  const cached = path.join(root, '.thumbs', 'remote', String(width), `${hash}.webp`);
  if (fs.existsSync(cached)) return cached;

  let buf, isVideo = false;
  try {
    const r = await safeFetch(url);
    if (!r.ok) return null;
    const ct = r.headers.get('content-type') || '';
    isVideo = ct.startsWith('video/');
    if (!ct.startsWith('image/') && !isVideo) return null;
    if (ct.startsWith('image/svg')) {
      try { if (r.body && r.body.cancel) r.body.cancel(); } catch { /* ignore */ }
      return null;
    }
    if (isVideo) {
      // Remote video → poster frame (feed/tile posters). A bounded head (first 4MB) only decodes
      // a faststart mp4 (moov atom up front). Many platforms (Loops.video, phone exports) put the
      // moov atom at the END, so a head-only fetch fails → no thumbnail. So: if the file is small
      // enough (content-length within VIDEO_CAP) grab it WHOLE — that works regardless of moov
      // position. Only when the size is unknown or very large do we fall back to a bounded head
      // (best-effort; a large moov-at-end file still yields null → the route's 302 fallback).
      const VIDEO_CAP = 64 * 1024 * 1024; // 64MB — covers short-form clips incl. moov-at-end
      const clen = parseInt(r.headers.get('content-length') || '0', 10);
      try { if (r.body && r.body.cancel) r.body.cancel(); } catch { /* ignore */ }
      let rv;
      if (clen && clen <= VIDEO_CAP) {
        rv = await safeFetch(url);
        if (!rv.ok) return null;
      } else {
        rv = await safeFetch(url, { headers: { Range: 'bytes=0-8388607' } }); // 8MB head fallback
        if (!rv.ok && rv.status !== 206) return null;
      }
      buf = Buffer.from(await rv.arrayBuffer());
      if (!buf.length || buf.length > VIDEO_CAP) return null;
    } else {
      if (parseInt(r.headers.get('content-length') || '0', 10) > 12 * 1024 * 1024) return null;
      buf = Buffer.from(await r.arrayBuffer());
    }
  } catch (e) {
    console.warn('[thumb-remote] fetch failed for', url, '-', e.message);
    return null;
  }
  if (!isVideo && buf.length > 12 * 1024 * 1024) return null; // video already capped at VIDEO_CAP
  // ffmpeg-static can't decode an animated WebP (the doomed downscale just logs an error), and a
  // flattened GIF/animated WebP loses its motion → skip it and let the route serve the ORIGINAL
  // (keeps the animation; mirrors the local path's isAnimatedSrc guard). Video heads skip this
  // (they're not webp/gif) and go straight to the single-frame extract.
  if (!isVideo && isAnimatedBuf(buf)) return null;
  if (!isVideo && isMarkupBuf(buf)) return null;

  await fs.promises.mkdir(path.dirname(cached), { recursive: true });
  const tmpIn = `${cached}.in-${process.pid}-${_seq++}`;
  const tmpOut = `${cached}.out-${process.pid}-${_seq++}`;
  try {
    await fs.promises.writeFile(tmpIn, buf);
    await scale(tmpIn, width, tmpOut, readHead(buf).lossless);
    await fs.promises.rename(tmpOut, cached);
    return cached;
  } catch (e) {
    console.warn('[thumb-remote] downscale failed for', url, '-', e.message);
    return null;
  } finally {
    fs.promises.unlink(tmpIn).catch(() => {});
    fs.promises.unlink(tmpOut).catch(() => {});
  }
}
