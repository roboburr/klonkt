/**
 * Wat er in een bestand staat en niet in het beeld of het geluid: waar je was
 * (shaer-5la3, de serverkant van shaer-c27p).
 *
 * Een telefoon schrijft in een foto en een film de plek waar hij gemaakt is,
 * vaak op een paar meter. Wat iemand hier plaatst staat daarna onder /media,
 * en dat is openbaar. Shaer haalt het er sinds 17-12 zelf uit; deze module doet
 * hetzelfde voor alles wat Klonkt binnenkrijgt, via het web of via een andere
 * app. Altijd, en zonder het te vragen: een kind weet niet dat het erin staat.
 *
 * HET BEELD EN HET GELUID BLIJVEN GELIJK. Er wordt niets opnieuw gecodeerd;
 * alleen wat eromheen zit verdwijnt. Wat blijft:
 *   - de stand van een foto (anders ligt hij op zijn kant);
 *   - het kleurprofiel (ICC) en de Adobe-markering van een JPEG (anders kloppen
 *     de kleuren niet);
 *   - titel, artiest en album van een film of geluid, en de hoes: dat is van
 *     het werk en niet van de telefoon van de maker.
 *
 * Lukt het niet, dan zegt deze module dat, en mag de aanroeper het origineel
 * NIET bewaren: dan staat de plek er nog in.
 */
import fs from 'fs';
import path from 'path';
import { execFile } from 'child_process';

export const IMAGE_EXT = new Set(['.jpg', '.jpeg', '.png', '.webp', '.gif']);
export const AV_EXT = new Set(['.mp3', '.m4a', '.aac', '.oga', '.ogg', '.opus', '.flac', '.wav', '.mp4', '.webm', '.mov']);

const PNG_SIGNATURE = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);

/** Wat voor beeld dit is, aan de bytes en niet aan de naam. */
export function imageKind(buf) {
  if (!Buffer.isBuffer(buf)) return null;
  if (buf.length >= 3 && buf[0] === 0xff && buf[1] === 0xd8 && buf[2] === 0xff) return 'jpeg';
  if (buf.length >= 8 && buf.subarray(0, 8).equals(PNG_SIGNATURE)) return 'png';
  if (buf.length >= 12 && buf.toString('latin1', 0, 4) === 'RIFF' && buf.toString('latin1', 8, 12) === 'WEBP') return 'webp';
  if (buf.length >= 6 && /^GIF8[79]a$/.test(buf.toString('latin1', 0, 6))) return 'gif';
  return null;
}

/**
 * Hetzelfde beeld zonder alles eromheen. Null als het geen beeld is dat we
 * kennen, of als het niet te lezen is.
 */
export function stripImage(buf) {
  switch (imageKind(buf)) {
    case 'jpeg': return jpeg(buf);
    case 'png': return png(buf);
    case 'webp': return webp(buf);
    case 'gif': return buf;   // daar schrijft geen camera een plek in
    default: return null;
  }
}

// ── TIFF: alleen de stand ─────────────────────────────────────────

/** De stand (1-8) uit een TIFF-blok zoals EXIF dat is; 1 als hij er niet in staat. */
function tiffOrientation(tiff) {
  if (tiff.length < 8) return 1;
  const order = tiff.toString('latin1', 0, 2);
  if (order !== 'II' && order !== 'MM') return 1;
  const u16 = (at) => (order === 'II' ? tiff.readUInt16LE(at) : tiff.readUInt16BE(at));
  const u32 = (at) => (order === 'II' ? tiff.readUInt32LE(at) : tiff.readUInt32BE(at));
  const ifd = u32(4);
  if (ifd + 2 > tiff.length) return 1;
  const count = u16(ifd);
  for (let i = 0; i < count; i++) {
    const entry = ifd + 2 + i * 12;
    if (entry + 12 > tiff.length) break;
    if (u16(entry) === 0x0112 && u16(entry + 2) === 3) {
      const value = u16(entry + 8);
      return value >= 1 && value <= 8 ? value : 1;
    }
  }
  return 1;
}

/** Een TIFF-blok met maar een ding erin: de stand. */
function orientationTiff(orientation) {
  const tiff = Buffer.alloc(26);
  tiff.write('MM', 0, 'latin1');
  tiff.writeUInt16BE(42, 2);
  tiff.writeUInt32BE(8, 4);             // het eerste rijtje begint direct
  tiff.writeUInt16BE(1, 8);             // een veld
  tiff.writeUInt16BE(0x0112, 10);       // Orientation
  tiff.writeUInt16BE(3, 12);            // SHORT
  tiff.writeUInt32BE(1, 14);
  tiff.writeUInt16BE(orientation, 18);
  tiff.writeUInt32BE(0, 22);            // geen volgend rijtje
  return tiff;
}

// ── JPEG ──────────────────────────────────────────────────────────

const JPEG_EOI = Buffer.from([0xff, 0xd9]);

/**
 * Een JPEG is een rij blokken met een merkteken en een lengte, en na SOS de
 * gecodeerde beelddata zelf. Die laatste blijft byte voor byte gelijk; van de
 * blokken ervoor blijven alleen de blokken die het beeld beschrijven.
 */
function keepJpegSegment(marker, body) {
  if (marker === 0xe0) return body.toString('latin1', 0, 5) === 'JFIF\0';
  if (marker === 0xe2) return body.toString('latin1', 0, 12) === 'ICC_PROFILE\0';
  if (marker === 0xee) return body.toString('latin1', 0, 5) === 'Adobe';
  if (marker >= 0xe0 && marker <= 0xef) return false;   // EXIF, XMP, IPTC, MPF en de rest
  if (marker === 0xfe) return false;                    // commentaar
  return true;                                          // tabellen, frame, scan
}

function jpeg(buf) {
  const segments = [];
  let orientation = 1;
  let scanned = false;
  let ended = false;
  let at = 2;
  while (at + 2 <= buf.length) {
    if (buf[at] !== 0xff) return null;
    const marker = buf[at + 1];
    if (marker === 0xff) { at += 1; continue; }                  // opvulling
    if (marker === 0xd9) { ended = true; break; }                // EOI: wat erachter hangt hoort er niet bij
    if (marker === 0x01 || (marker >= 0xd0 && marker <= 0xd7)) { // los merkteken, zonder lengte
      segments.push(buf.subarray(at, at + 2));
      at += 2;
      continue;
    }
    if (at + 4 > buf.length) return null;
    const length = buf.readUInt16BE(at + 2);
    if (length < 2 || at + 2 + length > buf.length) return null;
    const segment = buf.subarray(at, at + 2 + length);
    const body = buf.subarray(at + 4, at + 2 + length);
    at += 2 + length;
    if (marker === 0xda) {
      // De scan: daarna beelddata tot het volgende echte merkteken. FF 00 is een
      // FF in de data, FF D0-D7 een herstartpunt; die horen er allebei bij.
      segments.push(segment);
      const start = at;
      while (at + 1 < buf.length) {
        if (buf[at] === 0xff) {
          const next = buf[at + 1];
          if (next === 0x00 || (next >= 0xd0 && next <= 0xd7)) { at += 2; continue; }
          if (next !== 0xff) break;
        }
        at += 1;
      }
      if (at + 1 >= buf.length) at = buf.length;   // afgekapt bestand: neem de rest
      segments.push(buf.subarray(start, at));
      scanned = true;
      continue;
    }
    if (marker === 0xe1 && body.toString('latin1', 0, 6) === 'Exif\0\0') {
      orientation = tiffOrientation(body.subarray(6));
    }
    if (keepJpegSegment(marker, body)) segments.push(segment);
  }
  if (!scanned) return null;

  const out = [buf.subarray(0, 2)];
  let rest = segments;
  // JFIF hoort direct na het begin; de stand komt daarachter.
  if (rest.length && rest[0][1] === 0xe0) { out.push(rest[0]); rest = rest.slice(1); }
  if (orientation !== 1) {
    const body = Buffer.concat([Buffer.from('Exif\0\0', 'latin1'), orientationTiff(orientation)]);
    const head = Buffer.from([0xff, 0xe1, 0, 0]);
    head.writeUInt16BE(body.length + 2, 2);
    out.push(head, body);
  }
  out.push(...rest);
  if (ended || buf.subarray(-2).equals(JPEG_EOI)) out.push(JPEG_EOI);
  return Buffer.concat(out);
}

// ── PNG ───────────────────────────────────────────────────────────

/** Deze vijf blokken zeggen iets over de foto en zijn niet de foto. */
const PNG_DROP = new Set(['eXIf', 'tEXt', 'iTXt', 'zTXt', 'tIME']);

const CRC_TABLE = (() => {
  const table = new Uint32Array(256);
  for (let n = 0; n < 256; n++) {
    let c = n;
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    table[n] = c >>> 0;
  }
  return table;
})();

function crc32(bytes) {
  let c = 0xffffffff;
  for (const b of bytes) c = CRC_TABLE[(c ^ b) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}

function pngChunk(name, data) {
  const head = Buffer.alloc(8);
  head.writeUInt32BE(data.length, 0);
  head.write(name, 4, 'latin1');
  const tail = Buffer.alloc(4);
  tail.writeUInt32BE(crc32(Buffer.concat([head.subarray(4), data])), 0);
  return Buffer.concat([head, data, tail]);
}

function png(buf) {
  const chunks = [];
  let orientation = 1;
  let ended = false;
  let at = 8;
  while (at + 12 <= buf.length) {
    const size = buf.readUInt32BE(at);
    const end = at + 12 + size;
    if (end > buf.length) return null;
    const name = buf.toString('latin1', at + 4, at + 8);
    if (name === 'eXIf') orientation = tiffOrientation(buf.subarray(at + 8, at + 8 + size));
    if (!PNG_DROP.has(name)) chunks.push({ name, bytes: buf.subarray(at, end) });
    at = end;
    if (name === 'IEND') { ended = true; break; }   // wat erachter hangt hoort er niet bij
  }
  if (!ended) return null;
  const out = [buf.subarray(0, 8)];
  let placed = orientation === 1;
  for (const { name, bytes } of chunks) {
    // De stand moet voor de beelddata staan, anders kijkt een lezer er niet naar.
    if (!placed && name === 'IDAT') { out.push(pngChunk('eXIf', orientationTiff(orientation))); placed = true; }
    out.push(bytes);
  }
  return Buffer.concat(out);
}

// ── WebP ──────────────────────────────────────────────────────────

/**
 * Een rij blokken met een naam en een lengte; EXIF en XMP gaan eruit, de rest
 * schuift op. De stand gaat mee met EXIF: een WebP-lezer kijkt er niet naar.
 */
function webp(buf) {
  const body = [];
  let at = 12;
  while (at + 8 <= buf.length) {
    const name = buf.toString('latin1', at, at + 4);
    const size = buf.readUInt32LE(at + 4);
    if (at + 8 + size > buf.length) return null;
    const end = Math.min(at + 8 + size + (size & 1), buf.length);   // een oneven blok krijgt een vulbyte
    const chunk = buf.subarray(at, end);
    if (name === 'VP8X' && chunk.length > 8) {
      const head = Buffer.from(chunk);
      head[8] &= ~0x0c;   // de vlaggen "er is EXIF" en "er is XMP"
      body.push(head);
    } else if (name !== 'EXIF' && name !== 'XMP ') {
      body.push(chunk);
    }
    at = end;
  }
  const rest = Buffer.concat(body);
  const head = Buffer.alloc(12);
  head.write('RIFF', 0, 'latin1');
  head.writeUInt32LE(rest.length + 4, 4);
  head.write('WEBP', 8, 'latin1');
  return Buffer.concat([head, rest]);
}

// ── Wat er al staat ───────────────────────────────────────────────

/** Een TIFF-blok met een GPS-wijzer (0x8825) in het eerste rijtje. */
function tiffHasGps(tiff) {
  if (tiff.length < 8) return false;
  const order = tiff.toString('latin1', 0, 2);
  if (order !== 'II' && order !== 'MM') return false;
  const u16 = (at) => (order === 'II' ? tiff.readUInt16LE(at) : tiff.readUInt16BE(at));
  const u32 = (at) => (order === 'II' ? tiff.readUInt32LE(at) : tiff.readUInt32BE(at));
  if (u16(2) !== 42) return false;
  const ifd = u32(4);
  if (ifd + 2 > tiff.length) return false;
  for (let i = 0, n = u16(ifd); i < n && ifd + 2 + i * 12 + 2 <= tiff.length; i++) {
    if (u16(ifd + 2 + i * 12) === 0x8825) return true;
  }
  return false;
}

/**
 * Draagt dit beeld een plek? Voor het opruimen van wat er al onder /media
 * staat (scripts/strip-media-places.mjs); bij het binnenkomen maakt het niet
 * uit, want dan gaat alles eruit.
 */
export function hasPlace(buf) {
  const kind = imageKind(buf);
  if (!kind || kind === 'gif') return false;
  const text = buf.toString('latin1');
  if (/GPS(Latitude|Longitude)/.test(text)) return true;   // XMP
  for (const mark of ['Exif\0\0', 'eXIf', 'EXIF']) {
    for (let at = text.indexOf(mark); at >= 0; at = text.indexOf(mark, at + 1)) {
      // Na 'Exif\0\0' begint het TIFF-blok; na een PNG- of WebP-bloknaam komt
      // eerst nog een lengte, of bij WebP soms alsnog 'Exif\0\0'.
      const from = mark === 'Exif\0\0' ? at + 6 : at + 4;
      for (const skip of [0, 4, 8, 10]) {
        if (tiffHasGps(buf.subarray(from + skip))) return true;
      }
    }
  }
  return false;
}

/** Draagt deze film of dit geluid een plek, voor zover ffmpeg hem laat zien? */
export async function avHasPlace(filePath) {
  const bin = await ffmpeg();
  if (!bin) return null;
  try {
    const text = await run(bin, ['-hide_banner', '-loglevel', 'error', '-i', filePath, '-f', 'ffmetadata', '-'], { timeout: 60 * 1000 });
    return /location/i.test(text);
  } catch {
    return null;
  }
}

// ── Film en geluid ────────────────────────────────────────────────

let ffmpegPath;
async function ffmpeg() {
  if (ffmpegPath !== undefined) return ffmpegPath;
  let bin = process.env.FFMPEG_PATH || null;
  if (!bin) {
    try { bin = (await import('ffmpeg-static')).default || null; } catch { bin = null; }
  }
  ffmpegPath = bin && fs.existsSync(bin) ? bin : null;
  return ffmpegPath;
}

function run(bin, args, { timeout = 5 * 60 * 1000 } = {}) {
  return new Promise((resolve, reject) => {
    execFile(bin, args, { timeout, maxBuffer: 4 * 1024 * 1024 }, (error, stdout) => (error ? reject(error) : resolve(stdout)));
  });
}

/** Wat van het werk is en niet van de telefoon van de maker. */
const KEEP_TAGS = new Set(['title', 'artist', 'album', 'album_artist']);

/** De titels uit ffmpegs eigen metadata-formaat: alleen het algemene deel, ontsnapte tekens terug. */
export function titlesFromFfmetadata(text) {
  const tags = [];
  for (const line of String(text).split(/(?<!\\)\n/)) {
    if (line.startsWith('[')) break;   // per stroom of hoofdstuk: daar blijft niets van
    if (!line || line.startsWith(';') || line.startsWith('#')) continue;
    const at = line.search(/(?<!\\)=/);
    if (at < 1) continue;
    const key = line.slice(0, at).toLowerCase();
    const value = line.slice(at + 1).replace(/\\(.)/gs, '$1');
    if (KEEP_TAGS.has(key) && value.trim()) tags.push([key, value.slice(0, 500)]);
  }
  return tags;
}

/**
 * Hetzelfde bestand zonder de plek en andere persoonlijke gegevens; beeld en
 * geluid gekopieerd, niet opnieuw gecodeerd. Altijd, en niet alleen als we een
 * plek zien: er zijn meerdere plaatsen in zo'n bestand waar hij kan staan.
 * Datastromen (de metadatasporen van een telefoon) gaan er helemaal uit.
 */
async function stripAv(filePath) {
  const bin = await ffmpeg();
  if (!bin) return false;
  const ext = path.extname(filePath);
  const clean = filePath.slice(0, filePath.length - ext.length) + '.clean' + ext;
  try {
    const titles = titlesFromFfmetadata(await run(bin, ['-hide_banner', '-loglevel', 'error', '-i', filePath, '-f', 'ffmetadata', '-'], { timeout: 60 * 1000 }));
    const args = ['-hide_banner', '-loglevel', 'error', '-y', '-i', filePath,
      '-map', '0', '-map', '-0:d', '-map', '-0:t', '-c', 'copy',
      '-map_metadata', '-1', '-map_metadata:s:v', '-1', '-map_metadata:s:a', '-1', '-map_chapters', '-1',
      '-fflags', '+bitexact'];
    for (const [key, value] of titles) args.push('-metadata', `${key}=${value}`);
    if (['.mp4', '.mov', '.m4a'].includes(ext.toLowerCase())) args.push('-movflags', '+faststart');
    args.push(clean);
    await run(bin, args);
    if (!fs.statSync(clean).size) throw new Error('empty output');
    replaceWith(clean, filePath);
    return true;
  } catch (error) {
    console.warn('[media-privacy] could not strip', path.basename(filePath) + ':', error.message);
    try { fs.unlinkSync(clean); } catch { /* er was niets */ }
    return false;
  }
}

// ── Het bestand op schijf ────────────────────────────────────────

/**
 * Zet het schone bestand op de plek van het origineel, met diens rechten en,
 * als dat mag, diens eigenaar: het opruimscript kan als root draaien, en de app
 * moet er daarna nog bij kunnen.
 */
function replaceWith(clean, original) {
  const was = fs.statSync(original);
  fs.chmodSync(clean, was.mode & 0o7777);
  try { fs.chownSync(clean, was.uid, was.gid); } catch { /* geen root: dan is hij al van ons */ }
  fs.renameSync(clean, original);
}

/**
 * Haalt alles eromheen uit het bestand op `filePath`, op zijn plek. Kiest aan
 * de extensie: die kiest Klonkt zelf bij het opslaan.
 *
 * @returns {Promise<boolean>} true als het bestand nu schoon is. Bij false
 *   blijft het bestand zoals het was en moet de aanroeper het weggooien.
 */
export async function stripFile(filePath) {
  const ext = path.extname(filePath).toLowerCase();
  if (AV_EXT.has(ext)) return stripAv(filePath);
  if (!IMAGE_EXT.has(ext)) return false;
  try {
    const before = fs.readFileSync(filePath);
    const after = stripImage(before);
    if (!after) return false;
    if (!after.equals(before)) {
      const clean = filePath + '.clean';
      fs.writeFileSync(clean, after);
      replaceWith(clean, filePath);
    }
    return true;
  } catch (error) {
    console.warn('[media-privacy] could not strip', path.basename(filePath) + ':', error.message);
    return false;
  }
}

/**
 * Voor een multer-bestand: schoonmaken, en lukt dat niet, weggooien. Geeft
 * terug of het bestand er nog is. Zo hoeft een route maar een regel te dragen.
 */
export async function stripUpload(file) {
  if (!file || !file.path) return false;
  if (await stripFile(file.path)) {
    try { file.size = fs.statSync(file.path).size; } catch { /* laat staan */ }
    return true;
  }
  try { fs.unlinkSync(file.path); } catch { /* al weg */ }
  return false;
}

export const STRIP_FAILED = 'This file could not be read, so it was not saved.';

export default { imageKind, stripImage, stripFile, stripUpload, hasPlace, avHasPlace, titlesFromFfmetadata, STRIP_FAILED, IMAGE_EXT, AV_EXT };
