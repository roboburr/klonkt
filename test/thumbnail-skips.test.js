// Twee soorten thumbnailverzoeken die ffmpeg nooit kan afmaken, en die op
// soundfabrics.nl toch telkens een ffmpeg-proces startten en een fout logden
// (Robin, 9-12-2026):
// - een map in plaats van een bestand (/media/thumb/256/avatars/);
// - een SVG via de afbeeldingsproxy: ffmpeg-static heeft geen SVG-decoder.
// Beide moeten null geven vóór ffmpeg, zodat de route gewoon het origineel
// laat zien, zonder fout in het log.
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import ffmpegPath from 'ffmpeg-static';

process.env.DATABASE_PATH = ':memory:';
const media = fs.mkdtempSync(path.join(os.tmpdir(), 'klonkt-thumb-'));
process.env.MEDIA_PATH = media;
fs.mkdirSync(path.join(media, 'avatars'));
// Een echt plaatje, om te bewijzen dat de nieuwe weigeringen niet te ruim zijn.
const png = path.join(media, 'avatars', 'rood.png');
execFileSync(ffmpegPath, ['-hide_banner', '-loglevel', 'error', '-f', 'lavfi', '-i', 'color=red:s=300x300', '-frames:v', '1', png]);

const SVG = '<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"/>';
let fetches = 0;
const server = http.createServer((req, res) => {
  fetches++;
  if (req.url === '/rood.png') {
    res.setHeader('Content-Type', 'image/png');
    return res.end(fs.readFileSync(png));
  }
  // /lying.png geeft een SVG uit voor een PNG: alleen naar de inhoud kijken vangt die.
  res.setHeader('Content-Type', req.url === '/lying.png' ? 'image/png' : 'image/svg+xml');
  res.end(SVG);
});
await new Promise((r) => server.listen(0, '127.0.0.1', r));
const base = `http://127.0.0.1:${server.address().port}`;
process.env.AP_ALLOW_HOSTS = `127.0.0.1:${server.address().port}`;

const { getThumbnail, getRemoteThumbnail } = await import('../src/services/ThumbnailService.js');

after(() => {
  server.close();
  fs.rmSync(media, { recursive: true, force: true });
});

function watchWarnings() {
  const seen = [];
  const orig = console.warn;
  console.warn = (...args) => { seen.push(args.join(' ')); };
  return { seen, restore() { console.warn = orig; } };
}

test('een map krijgt geen thumbnail en start geen ffmpeg', async () => {
  const w = watchWarnings();
  try {
    assert.equal(await getThumbnail('avatars/', 128), null);
    assert.equal(await getThumbnail('avatars', 256), null);
  } finally { w.restore(); }
  assert.deepEqual(w.seen, [], 'er werd toch iets geprobeerd en gelogd');
  assert.equal(fs.existsSync(path.join(media, '.thumbs')), false, 'er werd toch een thumbnailmap aangelegd');
});

test('een SVG via de proxy krijgt geen thumbnail en start geen ffmpeg', async () => {
  const w = watchWarnings();
  try {
    assert.equal(await getRemoteThumbnail(`${base}/logo.svg`, 640), null);
    assert.equal(await getRemoteThumbnail(`${base}/lying.png`, 640), null);
  } finally { w.restore(); }
  assert.ok(fetches >= 2, 'de testserver werd niet bereikt, dus deze test bewijst niets');
  assert.deepEqual(w.seen, [], 'er werd toch ffmpeg gestart en een fout gelogd');
});

test('een gewoon plaatje krijgt nog wel een thumbnail, lokaal en via de proxy', async () => {
  const local = await getThumbnail('avatars/rood.png', 96);
  assert.ok(local && fs.statSync(local).size > 0, 'geen lokale thumbnail voor een gewone PNG');
  const remote = await getRemoteThumbnail(`${base}/rood.png`, 96);
  assert.ok(remote && fs.statSync(remote).size > 0, 'geen proxy-thumbnail voor een gewone PNG');
});
