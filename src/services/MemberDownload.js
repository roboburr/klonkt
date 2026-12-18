/**
 * Wat een lid zelf kan downloaden (shaer-5k8g): zijn berichten en media, en zijn
 * overige gegevens. Twee bestanden, want het zijn twee dingen (zie
 * docs/EXPORT-FORMAT.md): het eerste is in te lezen in een andere Klonkt.
 */
import { Readable } from 'node:stream';
import { pipeline } from 'node:stream/promises';
import { Worker } from 'node:worker_threads';
import { readFileSync } from 'node:fs';
import { zipLengte, zipStream } from './ArchiveExportService.js';

const version = (() => {
  try { return JSON.parse(readFileSync(new URL('../../package.json', import.meta.url), 'utf8')).version; } catch { return undefined; }
})();

// Eén tegelijk per lid: op de knop blijven drukken mag de schijf niet bezig houden.
const running = new Set();

function listFiles(slug, what) {
  return new Promise((resolve, reject) => {
    const worker = new Worker(new URL('./member-download-worker.js', import.meta.url), { workerData: { slug, what, version } });
    worker.once('message', resolve);
    worker.once('error', reject);
    worker.once('exit', (code) => reject(new Error(`download-worker stopte met ${code}`)));
  }).then((entries) => new Map(entries.map(([name, data]) => [name, data instanceof Uint8Array
    ? Buffer.from(data.buffer, data.byteOffset, data.byteLength) : data])));
}

/** @returns {Promise<'busy'|undefined>} */
export async function sendMemberDownload(res, slug, what) {
  if (running.has(slug)) return 'busy';
  running.add(slug);
  try {
    const files = await listFiles(slug, what);
    if (res.destroyed) return undefined;
    const day = new Date().toISOString().slice(0, 10);
    res.attachment(`${slug}-${what === 'posts' ? 'posts-and-media' : 'account-data'}-${day}.zip`);
    res.type('application/zip').set({ 'Content-Length': String(zipLengte(files)), 'Cache-Control': 'private, no-store' });
    // Breekt het onderweg af, dan sluit pipeline de verbinding: de browser meldt
    // een mislukte download in plaats van een halve zip voor heel aan te zien.
    await pipeline(Readable.from(zipStream(files)), res);
    return undefined;
  } catch (error) {
    if (!res.headersSent) throw error;
    if (error.code !== 'ERR_STREAM_PREMATURE_CLOSE') console.error('[PAP] download afgebroken:', slug, error.message);
    return undefined;
  } finally { running.delete(slug); }
}
