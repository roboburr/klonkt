// Strakke lijnen blijven strak (shaer-ni1z). Een PNG ging twee keer door een
// encoder die harde randen uitsmeert: bij het uploaden en bij het verkleinen. Nu
// blijft lijnwerk verliesvrij, en blijft een foto klein.
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFileSync, spawnSync } from 'node:child_process';
import ffmpeg from 'ffmpeg-static';

process.env.DATABASE_PATH = ':memory:';
const media = fs.mkdtempSync(path.join(os.tmpdir(), 'klonkt-lijn-'));
process.env.MEDIA_PATH = media;
after(() => fs.rmSync(media, { recursive: true, force: true }));
const { toWebp } = await import('../src/services/ImageWebpService.js');
const { getThumbnail, readHead } = await import('../src/services/ThumbnailService.js');

const at = (name) => path.join(media, name);
const ff = (...args) => execFileSync(ffmpeg, ['-hide_banner', '-loglevel', 'error', '-y', ...args]);
const pixels = (file, filter = 'null') => execFileSync(ffmpeg, ['-hide_banner', '-loglevel', 'error', '-i', file, '-vf', `${filter},format=rgb24`, '-frames:v', '1', '-f', 'rawvideo', '-'], { maxBuffer: 64 * 1024 * 1024 });
const head = (file) => readHead(fs.readFileSync(file).subarray(0, 8192));
const upload = (name) => toWebp({ path: at(name), filename: name, destination: media });

// Lijnwerk: dunne schuine zwarte lijnen op wit. Een "foto": veel kleuren en geen vlakken.
ff('-f', 'lavfi', '-i', "color=white:s=800x800,geq=lum='if(lt(mod(X+2*Y,97),4),16,235)':cb=128:cr=128", '-frames:v', '1', at('lijn.png'));
ff('-f', 'lavfi', '-i', 'mandelbrot=s=1200x900:maxiter=300', '-frames:v', '1', at('foto.png'));
const hasCwebp = spawnSync('cwebp', ['-version']).status === 0;

test('lijnwerk komt pixel voor pixel gelijk uit de upload en uit de verkleining', { skip: !hasCwebp }, async () => {
  const before = pixels(at('lijn.png'));
  const ideal = pixels(at('lijn.png'), 'scale=256:-2:flags=lanczos');
  const name = upload('lijn.png');
  assert.equal(name, 'lijn.webp');
  assert.deepEqual(head(at(name)), { lossless: true, width: 800 });
  assert.ok(pixels(at(name)).equals(before));
  const thumb = await getThumbnail(name, 256);
  assert.equal(head(thumb).lossless, true);
  assert.ok(pixels(thumb).equals(ideal));
  assert.deepEqual(fs.readdirSync(media).filter((f) => /lossless|\.png$/.test(f) && f !== 'foto.png'), [], 'niets blijft achter');
});

test('een foto blijft klein', { skip: !hasCwebp }, async () => {
  const png = fs.statSync(at('foto.png')).size;
  const name = upload('foto.png');
  assert.equal(head(at(name)).lossless, false);
  assert.ok(fs.statSync(at(name)).size < png / 5);
  assert.equal(head(await getThumbnail(name, 256)).lossless, false);
});

test('een PNG zonder cwebp wordt ook scherp verkleind, een foto-PNG klein', async () => {
  ff('-f', 'lavfi', '-i', "color=white:s=700x700,geq=lum='if(lt(mod(X+2*Y,97),4),16,235)':cb=128:cr=128", '-frames:v', '1', at('kaal.png'));
  assert.equal(head(await getThumbnail('kaal.png', 128)).lossless, true);
  ff('-f', 'lavfi', '-i', 'mandelbrot=s=900x900:maxiter=300', '-frames:v', '1', at('ruis.png'));
  assert.equal(head(await getThumbnail('ruis.png', 480)).lossless, false);
});

test('wat al klein genoeg is, gaat er niet nog eens doorheen', async () => {
  ff('-i', at('kaal.png'), '-vf', 'scale=200:-2', '-c:v', 'libwebp', '-q:v', '80', at('klein.webp'));
  assert.deepEqual(head(at('klein.webp')), { lossless: false, width: 200 });
  assert.equal(await getThumbnail('klein.webp', 256), at('klein.webp'));
  assert.notEqual(await getThumbnail('klein.webp', 128), at('klein.webp'));
});
