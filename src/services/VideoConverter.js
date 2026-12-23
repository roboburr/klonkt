/**
 * Video's omzetten naar iets dat elke browser speelt: H.264 en AAC in een MP4
 * die meteen begint (shaer-3y5a.1). Een telefoon levert vaak HEVC met HDR, en
 * dat speelt in Firefox en op een oudere Android niet.
 *
 * EEN TEGELIJK, met lage voorrang: op een kleine server moet de site gewoon
 * blijven werken. De rij in `videos` is de wachtrij, dus na een herstart gaat
 * het vanzelf verder. Wat al goed is wordt overgezet zonder opnieuw te coderen.
 *
 * Niets van het origineel blijft bewaard behalve beeld en geluid: ook de plek
 * waar de film gemaakt is niet.
 */
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawn } from 'node:child_process';
import db from '../config/database.js';
import { VIDEO_ROOT } from '../config/paths.js';
import { getVideo, posterPath, postsWith, removeVideo, uploadPath, videoPath } from './VideoStore.js';
import { flipScheduledPosts } from './Scheduler.js';
import { isShareable, makeInfo } from './VideoSwarm.js';
import ActivityPubService from './ActivityPubService.js';

const BOX = 1920;                      // langste kant
const MAX_KBPS = 8000;                 // daarboven is overzetten zonder coderen te zwaar voor de kijker
const STALLED = 5 * 60 * 1000;         // zo lang geen vooruitgang: hij hangt
const MAX_ATTEMPTS = 5;                // een video die de server laat omvallen komt niet eeuwig terug
const ABANDONED = 24 * 60 * 60 * 1000; // een upload waar niemand meer aan werkt

let ffmpegPath;
async function ffmpegBin() {
  if (ffmpegPath === undefined) {
    let bin = process.env.FFMPEG_PATH || null;
    if (!bin) { try { bin = (await import('ffmpeg-static')).default; } catch { /* niet meegeleverd op dit platform */ } }
    ffmpegPath = bin && fs.existsSync(bin) ? bin : null;
  }
  return ffmpegPath;
}
export const canConvert = async () => !!(await ffmpegBin());

/** Draait ffmpeg; geeft stderr terug. `onTime` krijgt de seconde waar hij is. */
function run(bin, args, { onTime, okCodes = [0] } = {}) {
  return new Promise((resolve, reject) => {
    const child = spawn(bin, ['-hide_banner', '-nostdin', ...args], { stdio: ['ignore', 'pipe', 'pipe'] });
    try { os.setPriority(child.pid, 10); } catch { /* dan gewoon */ }
    let log = '';
    let timer;
    const alive = () => { clearTimeout(timer); timer = setTimeout(() => child.kill('SIGKILL'), STALLED); timer.unref(); };
    alive();
    // Stopt de server, dan stopt ffmpeg mee. Daarna sterven we alsnog zoals gevraagd.
    const stop = (signal) => { child.kill('SIGKILL'); process.off(signal, stop); process.kill(process.pid, signal); };
    const signals = ['SIGTERM', 'SIGINT'];
    for (const s of signals) process.on(s, stop);
    const done = (fn, value) => { clearTimeout(timer); for (const s of signals) process.off(s, stop); fn(value); };
    let last = 0;
    child.stdout.on('data', (d) => {
      const us = Number([...String(d).matchAll(/out_time_us=(\d+)/g)].pop()?.[1]);
      if (us > last) { last = us; alive(); onTime?.(us / 1e6); }
    });
    child.stderr.on('data', (d) => { log = (log + d).slice(-64 * 1024); });
    child.on('error', (e) => done(reject, e));
    child.on('close', (code) => (okCodes.includes(code) ? done(resolve, log) : done(reject, new Error(`ffmpeg ${code}: ${log.trim().split('\n').pop()}`))));
  });
}

/** Wat zit erin? ffprobe wordt niet meegeleverd; `ffmpeg -i` vertelt genoeg (en eindigt met 1). */
export async function probe(bin, file) {
  const log = await run(bin, ['-i', file], { okCodes: [0, 1] });
  const video = log.split('\n').find((l) => /Stream #0:\d+.*: Video: /.test(l) && !/attached pic/.test(l));
  const size = /, (\d{2,5})x(\d{2,5})\b/.exec(video || '');
  if (!size) return null;
  const time = /Duration: (\d+):(\d\d):(\d\d(?:\.\d+)?)/.exec(log);
  const sar = /\[SAR (\d+):(\d+) /.exec(video);
  let [w, h] = [Number(size[1]), Number(size[2])];
  if (sar && sar[1] !== sar[2]) w = Math.round((w * sar[1]) / sar[2]);
  if (/rotation of -?(?:90|270)\./.test(log)) [w, h] = [h, w];
  const audio = /Stream #0:\d+.*: Audio: (\w+)/.exec(log);
  return {
    width: w, height: h, square: !sar || sar[1] === sar[2],
    duration: time ? Number(time[1]) * 3600 + Number(time[2]) * 60 + Number(time[3]) : null,
    codec: /Video: (\w+)/.exec(video)[1], pixels: /, (yuv\w+|\w+p\d*le)\b/.exec(video)?.[1] || '',
    hdr: /arib-std-b67|smpte2084/.test(video), fps: Number(/([\d.]+) fps/.exec(video)?.[1]) || null,
    kbps: Number(/bitrate: (\d+) kb\/s/.exec(log)?.[1]) || null, audio: audio ? audio[1] : null,
  };
}

const plays = (i) => i.codec === 'h264' && /^yuvj?420p$/.test(i.pixels) && !i.hdr && i.square
  && Math.max(i.width, i.height) <= BOX && Math.min(i.width, i.height) <= 1080
  && (i.fps || 0) <= 61 && i.kbps && i.kbps <= MAX_KBPS;

function outputArgs(info) {
  const audio = info.audio === 'aac' ? ['-c:a', 'copy'] : ['-c:a', 'aac', '-b:a', '160k', '-ac', '2'];
  if (plays(info)) return ['-c:v', 'copy', ...audio];
  // HDR zonder deze stap wordt grauw: de helderheid moet terug naar wat een gewoon scherm kan.
  const tone = info.hdr ? 'zscale=t=linear:npl=203,format=gbrpf32le,zscale=p=bt709,tonemap=mobius:desat=0,zscale=t=bt709:m=bt709:r=tv,' : '';
  const square = info.square ? '' : "scale=w='trunc(iw*sar/2)*2':h=ih,setsar=1,";
  return [
    '-vf', `${square}${tone}scale=w='min(${BOX},iw)':h='min(${BOX},ih)':force_original_aspect_ratio=decrease:force_divisible_by=2,setsar=1,format=yuv420p`,
    '-c:v', 'libx264', '-preset', 'veryfast', '-crf', '23', '-maxrate', '6M', '-bufsize', '12M', '-profile:v', 'high', '-g', '120', '-fpsmax', '60',
    '-threads', String(Math.max(1, os.cpus().length - 1)), ...audio,
  ];
}

const progress = new Map(); // id -> 0..1, alleen voor wie nu meekijkt
export const conversionProgress = (id) => progress.get(id) ?? null;

async function convert(id) {
  const bin = await ffmpegBin();
  if (!bin) throw new Error('ffmpeg ontbreekt');
  const input = uploadPath(id);
  const tmp = path.join(VIDEO_ROOT, `${id}.${process.pid}.tmp.mp4`);
  try {
    const info = await probe(bin, input);
    if (!info) throw new Error('geen beeld in dit bestand');
    await run(bin, ['-loglevel', 'error', '-y', '-progress', 'pipe:1', '-i', input,
      '-map', '0:v:0', '-map', '0:a:0?', '-dn', '-sn', ...outputArgs(info),
      '-map_metadata', '-1', '-map_chapters', '-1', '-fflags', '+bitexact', '-movflags', '+faststart', tmp],
    { onTime: (s) => { if (info.duration) progress.set(id, Math.min(0.99, s / info.duration)); } });
    const out = await probe(bin, tmp);
    if (!out) throw new Error('er kwam geen beeld uit');
    const poster = path.join(VIDEO_ROOT, `${id}.${process.pid}.tmp.jpg`);
    await run(bin, ['-loglevel', 'error', '-y', '-ss', String(Math.min(1, (out.duration || 0) / 2)), '-i', tmp,
      '-frames:v', '1', '-vf', "scale='min(1280,iw)':-2", '-q:v', '4', poster])
      .then(() => fs.renameSync(poster, posterPath(id)))
      .catch((e) => { console.warn('[video] geen poster voor', `${id}:`, e.message); fs.rmSync(poster, { force: true }); });
    fs.renameSync(tmp, videoPath(id));
    return { size: fs.statSync(videoPath(id)).size, duration: out.duration, width: out.width, height: out.height };
  } finally {
    fs.rmSync(tmp, { force: true });
    progress.delete(id);
  }
}

/** Wat op de video wachtte gaat nu live; een post die al live was krijgt een Update. */
function release(id) {
  const live = postsWith(id).filter((p) => p.status === 'published');
  flipScheduledPosts();
  for (const { id: postId, site_id: siteId } of live) {
    db.prepare('UPDATE posts SET updated_at = ? WHERE id = ?').run(new Date().toISOString(), postId);
    const site = db.prepare('SELECT * FROM sites WHERE id = ?').get(siteId);
    ActivityPubService.deliverUpdate(site, db.prepare('SELECT * FROM posts WHERE id = ?').get(postId)).catch(() => { /* best-effort */ });
  }
}

function fail(id, error) {
  console.warn('[video] omzetten mislukt', `${id}:`, error.message);
  db.prepare("UPDATE videos SET status = 'failed', updated_at = ? WHERE id = ?").run(new Date().toISOString(), id);
  fs.rmSync(uploadPath(id), { force: true });
  // Zonder zijn video gaat de post niet vanzelf live: de maker beslist.
  for (const p of postsWith(id)) if (p.status === 'scheduled') db.prepare("UPDATE posts SET status = 'draft', publish_at = NULL WHERE id = ?").run(p.id);
}

let working = false;
/** Werkt de wachtrij af. Nog een keer aanroepen mag altijd. */
export async function workQueue() {
  if (working) return;
  working = true;
  try {
    for (;;) {
      const next = db.prepare("SELECT id, attempts FROM videos WHERE status = 'queued' ORDER BY created_at, rowid LIMIT 1").get();
      if (!next) return;
      const { id, attempts } = next;
      if (attempts >= MAX_ATTEMPTS) { fail(id, new Error(`na ${attempts} pogingen nog niet gelukt`)); continue; }
      db.prepare("UPDATE videos SET status = 'converting', attempts = attempts + 1, updated_at = ? WHERE id = ?").run(new Date().toISOString(), id);
      try {
        const out = await convert(id);
        if (!getVideo(id)) { removeVideo(id); continue; }   // intussen weggegooid
        db.prepare("UPDATE videos SET status = 'ready', size = @size, duration = @duration, width = @width, height = @height, updated_at = @now WHERE id = @id")
          .run({ ...out, id, now: new Date().toISOString() });
        fs.rmSync(uploadPath(id), { force: true });
        try { release(id); } catch (e) { console.error('[video] klaar, maar de post ging niet live:', e.message); }
        // Gaat hij straks van kijker naar kijker, dan liggen de stukken vast klaar.
        if (isShareable(id)) await makeInfo(id).catch((e) => console.warn('[video] geen torrent voor', `${id}:`, e.message));
      } catch (e) {
        if (getVideo(id)) fail(id, e);
      }
    }
  } finally { working = false; }
}

/** Een upload waar een dag niets meer bij kwam. */
export function dropAbandoned(now = Date.now()) {
  for (const id of db.prepare("SELECT id FROM videos WHERE status = 'uploading' AND updated_at < ?").pluck().all(new Date(now - ABANDONED).toISOString())) removeVideo(id);
}

export function startVideoQueue() {
  db.prepare("UPDATE videos SET status = 'queued' WHERE status = 'converting'").run();
  try { for (const f of fs.readdirSync(VIDEO_ROOT)) if (/\.tmp\.(mp4|jpg)$/.test(f)) fs.rmSync(path.join(VIDEO_ROOT, f), { force: true }); } catch { /* nog nooit een video */ }
  dropAbandoned();
  setInterval(dropAbandoned, 60 * 60 * 1000).unref();
  workQueue();
}
