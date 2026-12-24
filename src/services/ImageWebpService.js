/**
 * Convert a freshly uploaded image to WebP (smaller, modern format).
 *
 * Uses the system `cwebp` (libwebp). Present → convert + delete the original,
 * return the new .webp filename. Not present or error → return the original
 * filename (graceful fallback, nothing breaks).
 *
 * Line art stays sharp (shaer-ni1z): lossy WebP smears hard edges, and for flat
 * drawings lossless is hardly bigger, or even smaller. So a source without loss
 * of its own (PNG) is tried both ways. A photo would be ten times larger that
 * way; its PNG already gives that away, so there the slow attempt is skipped.
 *
 * GIF stays GIF (cwebp cannot produce animated WebP from a GIF); already-WebP
 * files are skipped.
 */
import { execFileSync } from 'child_process';
import fs from 'fs';
import path from 'path';

const QUALITY = '82';
/** How much larger a lossless file may be before we take the lossy one after all. */
export const LOSSLESS_WORTH = 2;
const PHOTO_LIKE = 8;

const size = (p) => { try { return fs.statSync(p).size; } catch { return 0; } };

function keepSharp(source, lossyPath) {
  const losslessPath = `${lossyPath}.lossless`;
  try {
    if (size(source) > PHOTO_LIKE * size(lossyPath)) return;
    execFileSync('cwebp', ['-quiet', '-mt', '-lossless', source, '-o', losslessPath], { stdio: 'ignore', timeout: 20000 });
    if (size(losslessPath) && size(losslessPath) <= LOSSLESS_WORTH * size(lossyPath)) fs.renameSync(losslessPath, lossyPath);
  } catch { /* the lossy file is there, and it is fine */ }
  finally { fs.rmSync(losslessPath, { force: true }); }
}

/**
 * @param {{path:string, filename:string, destination?:string}} file  multer file
 * @returns {string} the final filename (basename) — .webp or the original
 */
export function toWebp(file) {
  if (!file || !file.path || !file.filename) return file && file.filename;
  const ext = path.extname(file.filename).toLowerCase();
  if (ext === '.webp' || ext === '.gif') return file.filename;
  const dir = file.destination || path.dirname(file.path);
  const outName = path.basename(file.filename, ext) + '.webp';
  const outPath = path.join(dir, outName);
  try {
    execFileSync('cwebp', ['-quiet', '-q', QUALITY, file.path, '-o', outPath], { stdio: 'ignore' });
    if (!size(outPath)) throw new Error('empty output');
    if (ext === '.png') keepSharp(file.path, outPath);
    try { fs.unlinkSync(file.path); } catch { /* original gone, not critical */ }
    return outName;
  } catch (e) {
    console.warn('[webp] conversion skipped (cwebp not available/error):', e.message);
    try { if (fs.existsSync(outPath)) fs.unlinkSync(outPath); } catch {} // clean up partial output
    return file.filename; // keep original
  }
}

export default { toWebp };
