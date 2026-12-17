import fs from 'node:fs/promises';
import path from 'node:path';
import db from '../config/database.js';
import { AUDIO_ROOT, MEDIA_ROOT } from '../config/paths.js';

const thumbnails = path.join(MEDIA_ROOT, '.thumbs');

export function recordPapMediaOwner(relativePath, userId) {
  db.prepare('INSERT INTO pap_media_owners (path, user_id) VALUES (?, ?)').run(relativePath, userId);
}

/**
 * Ligt dit bestand ook bij iemand anders, in een persoonlijk bericht aan hem?
 *
 * Een foto in een gesprek hoort bij dat gesprek (Barts besluit, 17-12), ook al
 * staat het bestand op naam van wie hem stuurde.
 * @returns {string|undefined} het account waar het ligt
 */
export function papMediaHeldBy(file, exceptUserId) {
  return db.prepare(`SELECT s.owner_id FROM ap_mentions m JOIN sites s ON s.slug = m.slug
      WHERE s.owner_id <> @exceptUserId AND COALESCE(m.visibility, 'direct') = 'direct' AND instr(m.media_json, @url) > 0
    UNION ALL SELECT s.owner_id FROM ap_interactions i JOIN posts p ON p.id = i.post_id JOIN sites s ON s.id = p.site_id
      WHERE s.owner_id <> @exceptUserId AND i.visibility = 'direct' AND instr(i.media_json, @url) > 0
    LIMIT 1`).pluck().get({ exceptUserId, url: `/media/${file}"` });
}

export function papMediaSuspended(requestPath) {
  let relative;
  try { relative = path.posix.normalize(decodeURIComponent(requestPath)).replace(/^\/+/, ''); }
  catch { return false; }
  const file = relative.replace(/^thumb\/\d+\//, '').replace(/\.poster\.(jpg|png)$/, '');
  const owner = db.prepare(`SELECT u.id, u.pap_suspended_at, u.pap_closing_at FROM pap_media_owners m JOIN users u ON u.id = m.user_id
    WHERE m.path = ?`).get(file);
  if (owner?.pap_suspended_at) return true;
  if (owner?.pap_closing_at) return !papMediaHeldBy(file, owner.id);
  // De bestaande profieluploads hadden al een eigenaar via de opgeslagen profiel-URL.
  if (!file.startsWith('avatars/')) return false;
  const url = `/media/${file}`;
  return !!db.prepare(`SELECT 1 FROM users u WHERE (u.pap_suspended_at IS NOT NULL OR u.pap_closing_at IS NOT NULL) AND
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
