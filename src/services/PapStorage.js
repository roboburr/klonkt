import fs from 'node:fs/promises';
import path from 'node:path';
import db from '../config/database.js';
import { AUDIO_ROOT, MEDIA_ROOT } from '../config/paths.js';

const thumbnails = path.join(MEDIA_ROOT, '.thumbs');

export function recordPapMediaOwner(relativePath, userId) {
  db.prepare('INSERT INTO pap_media_owners (path, user_id) VALUES (?, ?)').run(relativePath, userId);
}

export function papMediaSuspended(requestPath) {
  let relative;
  try { relative = path.posix.normalize(decodeURIComponent(requestPath)).replace(/^\/+/, ''); }
  catch { return false; }
  const file = relative.replace(/^thumb\/\d+\//, '').replace(/\.poster\.(jpg|png)$/, '');
  if (db.prepare(`SELECT 1 FROM pap_media_owners m JOIN users u ON u.id = m.user_id
    WHERE m.path = ? AND u.pap_suspended_at IS NOT NULL`).get(file)) return true;
  // De bestaande profieluploads hadden al een eigenaar via de opgeslagen profiel-URL.
  if (!file.startsWith('avatars/')) return false;
  const url = `/media/${file}`;
  return !!db.prepare(`SELECT 1 FROM users u WHERE u.pap_suspended_at IS NOT NULL AND
    (u.avatar_url = ? OR EXISTS (SELECT 1 FROM sites s WHERE s.owner_id = u.id AND s.profile_photo = ?))`).get(url, url);
}

async function stat(file) {
  try { return await fs.lstat(file); } catch (error) {
    if (error.code !== 'ENOENT') throw error;
    return null;
  }
}

async function* filesUnder(root, skip = null) {
  const first = await stat(root);
  if (!first?.isDirectory()) return;
  const directories = [root];
  while (directories.length) {
    const directory = directories.pop();
    let entries;
    try { entries = await fs.readdir(directory, { withFileTypes: true }); } catch (error) {
      if (error.code === 'ENOENT') continue;
      throw error;
    }
    for (const entry of entries) {
      const file = path.join(directory, entry.name);
      if (file === skip) continue;
      if (entry.isDirectory()) directories.push(file);
      else if (entry.isFile()) yield file;
    }
  }
}

async function measure(label, files) {
  let count = 0;
  let bytes = 0;
  for await (const file of files) {
    const info = await stat(file);
    if (info?.isFile()) {
      count++;
      bytes += info.size;
    }
  }
  return { label, count, bytes };
}

export function papStorageUsage() {
  return Promise.all([
    measure('Database and journal', [db.name, `${db.name}-wal`, `${db.name}-shm`]),
    measure('Uploaded media', filesUnder(MEDIA_ROOT, thumbnails)),
    measure('Audio library', filesUnder(AUDIO_ROOT)),
    measure('Generated thumbnails', filesUnder(thumbnails)),
  ]);
}

export async function clearPapThumbnails() {
  for await (const file of filesUnder(thumbnails)) {
    if (!file.endsWith('.webp')) continue;
    try { await fs.unlink(file); } catch (error) { if (error.code !== 'ENOENT') throw error; }
  }
}
