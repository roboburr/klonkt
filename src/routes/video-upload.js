/**
 * Een video uploaden in de webeditor, in stukken (shaer-3y5a.1).
 *
 * POST   /posts/video-upload       { name, size }  -> 201 met id en offset
 * PATCH  /posts/video-upload/:id   Upload-Offset + de volgende bytes
 * GET    /posts/video-upload/:id   hoe ver is hij: uploaden, omzetten, klaar
 * DELETE /posts/video-upload/:id   toch maar niet
 *
 * In stukken, want een proxy laat vaak maar tientallen MB per verzoek door, en
 * na een haperende verbinding gaat hij verder waar hij was. De maat van het
 * bestand op schijf is de waarheid, niet wat iemand denkt verstuurd te hebben.
 */
import express from 'express';
import fs from 'node:fs';
import { Transform } from 'node:stream';
import { pipeline } from 'node:stream/promises';
import { v4 as uuid } from 'uuid';
import db from '../config/database.js';
import PermissionsService from '../services/PermissionsService.js';
import { getVideo, posterUrl, removeVideo, roomFor, uploadPath, videoUrl } from '../services/VideoStore.js';
import { canConvert, conversionProgress, workQueue } from '../services/VideoConverter.js';

const CHUNK = 8 * 1024 * 1024;
const MAX_CHUNK = 16 * 1024 * 1024;
const receiving = new Set();

const router = express.Router();
const sizeOnDisk = (id) => { try { return fs.statSync(uploadPath(id)).size; } catch { return 0; } };

function state(row) {
  return {
    id: row.id, status: row.status, size: row.upload_size, chunk: CHUNK,
    offset: row.status === 'uploading' ? sizeOnDisk(row.id) : row.upload_size,
    progress: row.status === 'converting' ? conversionProgress(row.id) : null,
    url: videoUrl(row.id), poster: posterUrl(row.id),
  };
}

router.use((req, res, next) => {
  res.set('Cache-Control', 'no-store');
  if (!req.session?.user) return res.status(401).json({ error: 'login' });
  if (!PermissionsService.canCreatePost(req.session.user, res.locals.site)) return res.status(403).json({ error: 'forbidden' });
  next();
});

router.post('/', async (req, res) => {
  const size = Number(req.body?.size);
  if (!Number.isSafeInteger(size) || size < 1) return res.status(400).json({ error: 'bad_size' });
  if (!(await canConvert())) return res.status(503).json({ error: 'no_converter' });
  const full = roomFor(res.locals.site.id, size);
  if (full) return res.status(full.error === 'disk_full' ? 507 : 413).json(full);
  const id = uuid();
  const now = new Date().toISOString();
  fs.writeFileSync(uploadPath(id), '', { flag: 'wx', mode: 0o600 });
  db.prepare("INSERT INTO videos (id, site_id, user_id, name, status, upload_size, created_at, updated_at) VALUES (?, ?, ?, ?, 'uploading', ?, ?, ?)")
    .run(id, res.locals.site.id, req.session.user.id, String(req.body?.name || '').slice(0, 200), size, now, now);
  res.status(201).json(state(getVideo(id)));
});

router.param('id', (req, res, next, id) => {
  const row = getVideo(id);
  if (!row || row.site_id !== res.locals.site.id) return res.status(404).json({ error: 'not_found' });
  req.video = row;
  next();
});

router.get('/:id', (req, res) => res.json(state(req.video)));

router.patch('/:id', async (req, res) => {
  const { id, status, upload_size: size } = req.video;
  if (status !== 'uploading') return res.status(409).json(state(req.video));
  if (receiving.has(id)) return res.status(423).json({ error: 'busy' });
  const offset = sizeOnDisk(id);
  if (Number(req.get('upload-offset')) !== offset) return res.status(409).json(state(req.video));
  receiving.add(id);
  try {
    let room = Math.min(MAX_CHUNK, size - offset);
    const guard = new Transform({ transform(d, _, cb) {
      room -= d.length;
      if (room < 0) cb(Object.assign(new Error('meer dan aangekondigd'), { status: 413 })); else cb(null, d);
    } });
    await pipeline(req, guard, fs.createWriteStream(uploadPath(id), { flags: 'a' }));
  } catch (e) {
    if (e.status) return res.status(e.status).json({ error: 'too_large' });
    if (e.code === 'ENOSPC') return res.status(507).json({ error: 'disk_full' });
    if (!res.destroyed) res.status(400).json({ error: 'interrupted' });
    return;   // wat binnen is blijft staan; de volgende poging gaat daar verder
  } finally {
    receiving.delete(id);
  }
  if (!getVideo(id)) { removeVideo(id); return res.status(404).json({ error: 'not_found' }); }
  const done = sizeOnDisk(id) >= size;
  db.prepare('UPDATE videos SET status = ?, updated_at = ? WHERE id = ?').run(done ? 'queued' : 'uploading', new Date().toISOString(), id);
  res.json(state(getVideo(id)));
  if (done) workQueue();
});

router.delete('/:id', (req, res) => {
  if (req.video.status !== 'uploading') return res.status(409).json(state(req.video));
  removeVideo(req.video.id);
  res.json({ ok: true });
});

export default router;
