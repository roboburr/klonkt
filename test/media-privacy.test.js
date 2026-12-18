// Een foto, film of geluid vertelt niet waar je was (shaer-5la3).
//
// Elk bestand hier draagt een plek op de plaatsen waar een telefoon hem zet:
// EXIF met een GPS-blok, XMP, een PNG-tekstblok, een WebP-EXIF-blok, de
// locatie van een QuickTime-film. Na het schoonmaken mag er niets van over
// zijn, en het beeld zelf moet byte voor byte hetzelfde zijn.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'fs';
import os from 'os';
import path from 'path';
import { execFileSync, spawnSync } from 'child_process';
import ffmpegPath from 'ffmpeg-static';

const { stripImage, stripFile, stripUpload, imageKind, titlesFromFfmetadata, hasPlace } = await import('../src/services/MediaPrivacy.js');

const PLACE = '52.3781';   // zo staat de breedte in een XMP- of tekstblok
const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'klonkt-privacy-'));
const ffmpeg = (...args) => execFileSync(ffmpegPath, ['-hide_banner', '-loglevel', 'error', '-y', ...args]);
const tags = (file) => execFileSync(ffmpegPath, ['-hide_banner', '-loglevel', 'error', '-i', file, '-f', 'ffmetadata', '-']).toString();

// ── bouwstenen ────────────────────────────────────────────────────

/** Een EXIF-TIFF zoals een telefoon hem schrijft: stand, en een GPS-blok met 52°22'41" N. */
function phoneTiff(orientation) {
  const t = Buffer.alloc(8 + 2 + 2 * 12 + 4 + 2 + 2 * 12 + 4 + 24);
  t.write('II', 0, 'latin1'); t.writeUInt16LE(42, 2); t.writeUInt32LE(8, 4);
  t.writeUInt16LE(2, 8);
  const gpsIfd = 8 + 2 + 24 + 4;
  // Orientation
  t.writeUInt16LE(0x0112, 10); t.writeUInt16LE(3, 12); t.writeUInt32LE(1, 14); t.writeUInt16LE(orientation, 18);
  // GPSInfo -> het GPS-rijtje
  t.writeUInt16LE(0x8825, 22); t.writeUInt16LE(4, 24); t.writeUInt32LE(1, 26); t.writeUInt32LE(gpsIfd, 30);
  t.writeUInt32LE(0, 34);
  const rationals = gpsIfd + 2 + 24 + 4;
  t.writeUInt16LE(2, gpsIfd);
  // GPSLatitudeRef 'N'
  t.writeUInt16LE(0x0001, gpsIfd + 2); t.writeUInt16LE(2, gpsIfd + 4); t.writeUInt32LE(2, gpsIfd + 6); t.write('N\0', gpsIfd + 10, 'latin1');
  // GPSLatitude 52/1 22/1 41/1
  t.writeUInt16LE(0x0002, gpsIfd + 14); t.writeUInt16LE(5, gpsIfd + 16); t.writeUInt32LE(3, gpsIfd + 18); t.writeUInt32LE(rationals, gpsIfd + 22);
  t.writeUInt32LE(0, gpsIfd + 26);
  [52, 1, 22, 1, 41, 1].forEach((v, i) => t.writeUInt32LE(v, rationals + i * 4));
  return t;
}

const xmp = `<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF><rdf:Description exif:GPSLatitude="${PLACE}N"/></rdf:RDF></x:xmpmeta>`;

function jpegSegment(marker, body) {
  const head = Buffer.from([0xff, marker, 0, 0]);
  head.writeUInt16BE(body.length + 2, 2);
  return Buffer.concat([head, body]);
}

/** De gecodeerde beelddata: van SOS tot en met EOI. Die mag niet veranderen. */
function scanOf(jpg) {
  const sos = jpg.indexOf(Buffer.from([0xff, 0xda]));
  return jpg.subarray(sos, jpg.lastIndexOf(Buffer.from([0xff, 0xd9])) + 2);
}

/** Wat een decoder ervan maakt: de pixels zelf. */
const pixels = (file) => execFileSync(ffmpegPath, ['-hide_banner', '-loglevel', 'error', '-noautorotate', '-i', file, '-f', 'rawvideo', '-pix_fmt', 'rgb24', '-']);

function orientationOf(jpg) {
  const at = jpg.indexOf(Buffer.from('Exif\0\0', 'latin1'));
  if (at < 0) return 1;
  const t = jpg.subarray(at + 6);
  const be = t.toString('latin1', 0, 2) === 'MM';
  const u16 = (o) => (be ? t.readUInt16BE(o) : t.readUInt16LE(o));
  const ifd = be ? t.readUInt32BE(4) : t.readUInt32LE(4);
  for (let i = 0; i < u16(ifd); i++) if (u16(ifd + 2 + i * 12) === 0x0112) return u16(ifd + 2 + i * 12 + 8);
  return 1;
}

function pngChunks(buf) {
  const out = [];
  for (let at = 8; at + 12 <= buf.length;) {
    const size = buf.readUInt32BE(at);
    out.push({ name: buf.toString('latin1', at + 4, at + 8), data: buf.subarray(at + 8, at + 8 + size), crc: buf.readUInt32BE(at + 8 + size) });
    at += 12 + size;
  }
  return out;
}

function crc32(bytes) {
  let c = 0xffffffff;
  for (const b of bytes) { c ^= b; for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1; }
  return (c ^ 0xffffffff) >>> 0;
}

function pngChunk(name, data) {
  const head = Buffer.alloc(8); head.writeUInt32BE(data.length, 0); head.write(name, 4, 'latin1');
  const tail = Buffer.alloc(4); tail.writeUInt32BE(crc32(Buffer.concat([head.subarray(4), data])), 0);
  return Buffer.concat([head, data, tail]);
}

function riffChunk(name, data) {
  const head = Buffer.alloc(8); head.write(name, 0, 'latin1'); head.writeUInt32LE(data.length, 4);
  return Buffer.concat([head, data, data.length & 1 ? Buffer.alloc(1) : Buffer.alloc(0)]);
}

// ── JPEG ──────────────────────────────────────────────────────────

const plainJpeg = path.join(dir, 'plain.jpg');
ffmpeg('-f', 'lavfi', '-i', 'testsrc=s=96x64', '-frames:v', '1', plainJpeg);

function phoneJpeg(orientation = 6) {
  const plain = fs.readFileSync(plainJpeg);
  return Buffer.concat([
    plain.subarray(0, 2),
    jpegSegment(0xe1, Buffer.concat([Buffer.from('Exif\0\0', 'latin1'), phoneTiff(orientation)])),
    jpegSegment(0xe1, Buffer.from('http://ns.adobe.com/xap/1.0/\0' + xmp, 'latin1')),
    jpegSegment(0xed, Buffer.from(`Photoshop 3.0\0 city ${PLACE}`, 'latin1')),
    jpegSegment(0xe2, Buffer.from('ICC_PROFILE\0\x01\x01kleurprofiel', 'latin1')),
    jpegSegment(0xfe, Buffer.from(`genomen op ${PLACE}`, 'latin1')),
    plain.subarray(2),
    Buffer.from(`aanhangsel ${PLACE}`, 'latin1'),   // wat erachter hangt, zoals een tweede beeld
  ]);
}

test('a JPEG loses its place, keeps its pixels, its colour profile and which way is up', () => {
  const before = phoneJpeg(6);
  assert.ok(before.includes(PLACE) && before.includes(Buffer.from([0x25, 0x88])), 'the fixture really carries a place');
  const after = stripImage(before);
  assert.ok(after, 'it can be read');
  assert.ok(!after.includes(PLACE), 'no latitude in XMP, IPTC, a comment or a trailer');
  assert.ok(!after.includes(Buffer.from([0x25, 0x88])), 'no GPS pointer in EXIF');
  assert.ok(!after.includes('xap/1.0'), 'no XMP at all');
  assert.equal(orientationOf(after), 6, 'still the right way up');
  assert.ok(after.includes('ICC_PROFILE'), 'the colour profile stays');
  assert.ok(scanOf(after).equals(scanOf(before)), 'the image data is byte for byte the same');
  const file = path.join(dir, 'after.jpg');
  fs.writeFileSync(file, after);
  assert.ok(pixels(file).equals(pixels(plainJpeg)), 'and decodes to the same pixels');
});

test('a JPEG that stands upright gets no EXIF back at all', () => {
  const after = stripImage(phoneJpeg(1));
  assert.ok(!after.includes('Exif'));
  assert.ok(scanOf(after).equals(scanOf(fs.readFileSync(plainJpeg))));
});

test('stripping twice changes nothing the second time', () => {
  const once = stripImage(phoneJpeg(6));
  assert.ok(stripImage(once).equals(once));
});

test('scans, restart markers and tables between scans all survive; the rest goes', () => {
  // Een progressieve JPEG heeft meerdere scans met tabellen ertussen, en in de
  // beelddata staan FF 00 (een FF die data is) en FF D0-D7 (herstartpunten).
  const seg = (m, ...b) => jpegSegment(m, Buffer.from(b));
  const dqt = seg(0xdb, 0, 1, 2, 3);
  const sos = seg(0xda, 1, 1, 0, 0, 63, 0);
  const dht = seg(0xc4, 0x10, 9, 9);
  const scan1 = Buffer.from([0x12, 0xff, 0x00, 0x34, 0xff, 0xd0, 0x56]);
  const scan2 = Buffer.from([0x78, 0xff, 0x00]);
  const soi = Buffer.from([0xff, 0xd8]);
  const eoi = Buffer.from([0xff, 0xd9]);
  const exif = jpegSegment(0xe1, Buffer.concat([Buffer.from('Exif\0\0', 'latin1'), phoneTiff(1)]));
  const dirty = Buffer.concat([soi, exif, dqt, sos, scan1, seg(0xfe, 0x41), dht, sos, scan2, eoi, Buffer.from('rest')]);
  assert.deepEqual(stripImage(dirty), Buffer.concat([soi, dqt, sos, scan1, dht, sos, scan2, eoi]));
});

test('something that only calls itself a JPEG is refused', () => {
  assert.equal(stripImage(Buffer.from([0xff, 0xd8, 0xff, 0xe0, 0x00])), null, 'cut off in a header');
  assert.equal(stripImage(Buffer.from('not an image')), null);
  assert.equal(imageKind(Buffer.from('not an image')), null);
});

// ── PNG ───────────────────────────────────────────────────────────

const plainPng = path.join(dir, 'plain.png');
ffmpeg('-f', 'lavfi', '-i', 'testsrc=s=48x32', '-frames:v', '1', plainPng);

function phonePng(orientation) {
  const plain = fs.readFileSync(plainPng);
  const chunks = pngChunks(plain);
  const raw = (c) => pngChunk(c.name, c.data);
  return Buffer.concat([
    plain.subarray(0, 8),
    raw(chunks[0]),                                   // IHDR
    pngChunk('eXIf', phoneTiff(orientation)),
    pngChunk('tEXt', Buffer.from(`Location\0${PLACE}`, 'latin1')),
    pngChunk('iTXt', Buffer.from(`XML:com.adobe.xmp\0\0\0\0\0${xmp}`, 'latin1')),
    pngChunk('tIME', Buffer.from([0x07, 0xea, 12, 17, 12, 0, 0])),
    ...chunks.slice(1).map(raw),                      // IDAT ... IEND
    Buffer.from(`aanhangsel ${PLACE}`, 'latin1'),
  ]);
}

test('a PNG loses its text, EXIF and time blocks, and keeps its pixels', () => {
  const before = phonePng(1);
  const after = stripImage(before);
  assert.ok(after);
  assert.ok(!after.includes(PLACE));
  const names = pngChunks(after).map((c) => c.name);
  for (const gone of ['eXIf', 'tEXt', 'iTXt', 'tIME']) assert.ok(!names.includes(gone), gone + ' is gone');
  assert.equal(names.at(-1), 'IEND', 'nothing after the end');
  const file = path.join(dir, 'after.png');
  fs.writeFileSync(file, after);
  assert.ok(pixels(file).equals(pixels(plainPng)));
});

test('a PNG that was turned keeps only that, before its image data, with a valid checksum', () => {
  const after = stripImage(phonePng(8));
  assert.ok(!after.includes(PLACE) && !after.includes(Buffer.from([0x25, 0x88])));
  const chunks = pngChunks(after);
  const exif = chunks.findIndex((c) => c.name === 'eXIf');
  assert.ok(exif > 0 && exif < chunks.findIndex((c) => c.name === 'IDAT'), 'eXIf comes before IDAT');
  const c = chunks[exif];
  assert.equal(c.crc, crc32(Buffer.concat([Buffer.from('eXIf', 'latin1'), c.data])));
  assert.equal(orientationOf(Buffer.concat([Buffer.from('Exif\0\0', 'latin1'), c.data])), 8);
});

// ── WebP ──────────────────────────────────────────────────────────

test('a WebP loses its EXIF and XMP blocks and the flags that announce them', () => {
  const plain = path.join(dir, 'plain.webp');
  ffmpeg('-f', 'lavfi', '-i', 'testsrc=s=48x32', '-frames:v', '1', '-c:v', 'libwebp', plain);
  const bytes = fs.readFileSync(plain);
  let image = bytes.subarray(12);
  let vp8x = Buffer.alloc(10);
  if (image.toString('latin1', 0, 4) === 'VP8X') { vp8x = Buffer.from(image.subarray(8, 18)); image = image.subarray(18); }
  else { vp8x.writeUIntLE(47, 4, 3); vp8x.writeUIntLE(31, 7, 3); }
  vp8x[0] |= 0x0c;
  const body = Buffer.concat([riffChunk('VP8X', vp8x), image, riffChunk('EXIF', phoneTiff(6)), riffChunk('XMP ', Buffer.from(xmp + 'x', 'latin1'))]);
  const head = Buffer.alloc(12); head.write('RIFF', 0, 'latin1'); head.writeUInt32LE(body.length + 4, 4); head.write('WEBP', 8, 'latin1');
  const before = Buffer.concat([head, body]);
  const after = stripImage(before);
  assert.ok(after && !after.includes(PLACE) && !after.includes('EXIF') && !after.includes('XMP '));
  assert.equal(after.readUInt32LE(4), after.length - 8, 'the RIFF length still adds up');
  assert.equal(after[20] & 0x0c, 0, 'VP8X no longer promises EXIF or XMP');
  const file = path.join(dir, 'after.webp');
  fs.writeFileSync(file, after);
  assert.ok(pixels(file).equals(pixels(plain)));
});

test('a GIF passes untouched', () => {
  const gif = Buffer.from('R0lGODlhAQABAIAAAP///wAAACH5BAEAAAAALAAAAAABAAEAAAICRAEAOw==', 'base64');
  assert.ok(stripImage(gif).equals(gif));
});

// ── film en geluid ────────────────────────────────────────────────

test('a film loses its place and keeps its title, its picture and its sound', async () => {
  const film = path.join(dir, 'film.mov');
  ffmpeg('-f', 'lavfi', '-i', 'testsrc=d=1:s=64x48', '-f', 'lavfi', '-i', 'sine=d=1', '-c:v', 'libx264', '-c:a', 'aac',
    '-metadata', `location=+${PLACE}+004.9001/`, '-metadata', 'title=Strand', '-metadata', 'comment=van mijn telefoon',
    '-metadata:s:a:0', `location=+${PLACE}+004.9001/`, film);
  const frames = (f) => execFileSync(ffmpegPath, ['-hide_banner', '-loglevel', 'error', '-i', f, '-map', '0:v', '-c', 'copy', '-f', 'data', '-']);
  const before = frames(film);
  assert.match(tags(film), /location=/);
  assert.equal(await stripFile(film), true);
  const after = tags(film);
  assert.doesNotMatch(after, /location|comment|52\.37/);
  assert.match(after, /title=Strand/, 'the title is of the work, not of the phone');
  assert.ok(!fs.readFileSync(film).includes(PLACE), 'not anywhere in the file');
  assert.ok(frames(film).equals(before), 'the picture is copied, not encoded again');
  assert.ok(!fs.existsSync(film.replace('.mov', '.clean.mov')), 'no leftovers');
});

test('a voice memo loses its place and keeps its sleeve', async () => {
  const memo = path.join(dir, 'memo.m4a');
  ffmpeg('-f', 'lavfi', '-i', 'sine=d=1', '-f', 'lavfi', '-i', 'color=red:s=32x32:d=0.04', '-map', '0', '-map', '1',
    '-c:a', 'aac', '-c:v', 'mjpeg', '-disposition:v', 'attached_pic',
    '-metadata', 'title=Lied', '-metadata', 'artist=Mila', '-metadata', `location=+${PLACE}+004.9/`, memo);
  assert.equal(await stripFile(memo), true);
  const after = tags(memo);
  assert.doesNotMatch(after, /location/);
  assert.match(after, /title=Lied/);
  assert.match(after, /artist=Mila/);
  const probe = spawnSync(ffmpegPath, ['-hide_banner', '-i', memo]).stderr.toString();
  assert.match(probe, /Audio: aac/, 'the sound is there');
  assert.match(probe, /attached pic/, 'and so is the sleeve');
});

test('an upload that cannot be read is thrown away, not kept with its place', async () => {
  const fake = path.join(dir, 'fake.mp4');
  fs.writeFileSync(fake, `geen film, wel ${PLACE}`);
  assert.equal(await stripUpload({ path: fake }), false);
  assert.ok(!fs.existsSync(fake));
  const fakeJpeg = path.join(dir, 'fake.jpg');
  fs.writeFileSync(fakeJpeg, 'geen foto');
  assert.equal(await stripUpload({ path: fakeJpeg }), false);
  assert.ok(!fs.existsSync(fakeJpeg));
});

test('an upload that can be read is cleaned in place, and its size follows', async () => {
  const file = path.join(dir, 'upload.jpg');
  fs.writeFileSync(file, phoneJpeg(3));
  const upload = { path: file, size: fs.statSync(file).size };
  assert.equal(await stripUpload(upload), true);
  assert.ok(!fs.readFileSync(file).includes(PLACE));
  assert.equal(upload.size, fs.statSync(file).size);
});

test('ffmetadata titles: only the general part, escapes undone', () => {
  const text = ';FFMETADATA1\ntitle=Een \\= twee\\;\nartist=Mila\nlocation=+52+4/\ncomment=x\n[STREAM]\ntitle=stroom\n';
  assert.deepEqual(titlesFromFfmetadata(text), [['title', 'Een = twee;'], ['artist', 'Mila']]);
});

test('what is already stored: a place is found where a phone puts it, and gone after cleaning', () => {
  for (const dirty of [phoneJpeg(6), phonePng(1)]) {
    assert.equal(hasPlace(dirty), true);
    assert.equal(hasPlace(stripImage(dirty)), false);
  }
  assert.equal(hasPlace(fs.readFileSync(plainJpeg)), false);
});
