// Zip-bommen (shaer-rcd6). readArchiveZip pakte alles uit wat erin zat: geen
// grens per ingang, geen totaal, geen teller. In de review werd 200 kB deflate
// 200 MB. De import staat achter requireGod, maar een archief is een
// uitwisselformaat en komt dus van buiten.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import zlib from 'zlib';

const AI = await import('../src/services/ArchiveImportService.js');

/** Een zip uit [{ naam, inhoud, methode?, belooft? }]. `belooft` is de
 *  uitgepakte grootte die de zip over zichzelf opgeeft; een bom liegt daarover. */
function zip(ingangen) {
  const lokaal = [];
  const centraal = [];
  let off = 0;
  for (const i of ingangen) {
    const naam = Buffer.from(i.naam, 'utf8');
    const methode = i.methode ?? 8;
    const data = methode === 8 ? zlib.deflateRawSync(i.inhoud) : i.inhoud;
    const belooft = i.belooft ?? i.inhoud.length;
    const lh = Buffer.alloc(30);
    lh.writeUInt32LE(0x04034b50, 0); lh.writeUInt16LE(20, 4); lh.writeUInt16LE(methode, 8);
    lh.writeUInt32LE(data.length, 18); lh.writeUInt32LE(belooft, 22); lh.writeUInt16LE(naam.length, 26);
    const ch = Buffer.alloc(46);
    ch.writeUInt32LE(0x02014b50, 0); ch.writeUInt16LE(methode, 10);
    ch.writeUInt32LE(data.length, 20); ch.writeUInt32LE(belooft, 24);
    ch.writeUInt16LE(naam.length, 28); ch.writeUInt32LE(off, 42);
    lokaal.push(lh, naam, data);
    centraal.push(ch, naam);
    off += 30 + naam.length + data.length;
  }
  const cd = Buffer.concat(centraal);
  const eocd = Buffer.alloc(22);
  eocd.writeUInt32LE(0x06054b50, 0); eocd.writeUInt16LE(ingangen.length, 8); eocd.writeUInt16LE(ingangen.length, 10);
  eocd.writeUInt32LE(cd.length, 12); eocd.writeUInt32LE(off, 16);
  return Buffer.concat([...lokaal, cd, eocd]);
}

const MB = 1024 * 1024;
const klein = { totaal: 2 * MB, perIngang: 1 * MB, ingangen: 10 };

test('een bom die over zijn grootte liegt wordt bij het uitpakken gestopt', () => {
  // 16 MB nullen, maar de zip zegt 100 bytes. De vroege weigering ziet niets;
  // maxOutputLength moet hem tegenhouden.
  const bom = zip([{ naam: 'media/bom.bin', inhoud: Buffer.alloc(16 * MB), belooft: 100 }]);
  assert.ok(bom.length < 64 * 1024, `de bom zelf is klein (${bom.length} bytes)`);
  assert.throws(() => AI.readArchiveZip(bom, klein), /te groot/);
});

test('een ingang die zegt dat hij te groot wordt, wordt niet eens uitgepakt', () => {
  const z = zip([{ naam: 'media/groot.bin', inhoud: Buffer.alloc(10), belooft: 5 * MB }]);
  assert.throws(() => AI.readArchiveZip(z, klein), /te groot/);
});

test('ingangen die elk mogen, maar samen het budget overschrijden', () => {
  const z = zip([
    { naam: 'a.bin', inhoud: Buffer.alloc(900 * 1024) },
    { naam: 'b.bin', inhoud: Buffer.alloc(900 * 1024) },
    { naam: 'c.bin', inhoud: Buffer.alloc(900 * 1024) },
  ]);
  assert.throws(() => AI.readArchiveZip(z, klein), /te groot/);
});

test('ook een opgeslagen (niet gecomprimeerde) ingang telt mee', () => {
  const z = zip([{ naam: 'a.bin', inhoud: Buffer.alloc(1 * MB + 1), methode: 0 }]);
  assert.throws(() => AI.readArchiveZip(z, klein), /te groot/);
});

test('te veel ingangen wordt geweigerd voordat er iets wordt uitgepakt', () => {
  const z = zip(Array.from({ length: 11 }, (_, i) => ({ naam: `n${i}.txt`, inhoud: Buffer.from('x') })));
  assert.throws(() => AI.readArchiveZip(z, klein), /te veel ingangen/);
});

test('een onbekende compressie wordt geweigerd, niet als ruwe bytes ingelezen', () => {
  const z = zip([{ naam: 'a.bin', inhoud: Buffer.from('BZh91AY&SY'), methode: 12 }]);
  assert.throws(() => AI.readArchiveZip(z, klein), /onbekende compressie/);
});

test('binnen de grenzen leest hij gewoon, met de standaardgrenzen ook', () => {
  const inhoud = Buffer.from('{"formatVersion":1}');
  const z = zip([{ naam: 'manifest.json', inhoud }, { naam: 'media/', inhoud: Buffer.alloc(0), methode: 0 }]);
  assert.deepEqual(AI.readArchiveZip(z, klein).get('manifest.json'), inhoud);
  assert.deepEqual(AI.readArchiveZip(z).get('manifest.json'), inhoud);
  assert.ok(AI.ZIP_LIMIETEN.totaal >= 512 * MB, 'een eigen export van 512 MB past erin');
});
