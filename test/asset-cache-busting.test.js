// Geen asset-URL zonder cache-buster (shaer-724).
//
// /assets wordt buiten ontwikkeling een JAAR gecachet. Een pad zonder `?v=`
// blijft dus een jaar staan bij iedereen die het ooit ophaalde, en dan draait
// een terugkerende bezoeker oude code tegen nieuwe templates -- onreproduceerbaar
// per bezoeker, want het hangt af van wanneer hij hier voor het laatst was.
//
// De bootstrap hangt ?v= aan de modules die hij ZELF laadt. Twee soorten paden
// ontsnappen daaraan, en allebei zijn ze een keer misgegaan:
//
//   een import BINNEN een module is relatief, en een relatieve specifier erft
//   de query niet: `./lib.js` naast `post.js?v=63` wordt `/assets/js/mod/lib.js`.
//   Daar is de importmap in de shell voor.
//
//   een vendorbestand dat een module zelf ophaalt (import, script- of
//   link-element). Die hoort ?v=${VENDOR_V} te dragen.
//
// Deze toets leest de bron, en dat is hier op zijn plaats: het gaat om de vorm
// van een URL in de code, niet om gedrag dat je kunt aanroepen.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import crypto from 'node:crypto';
import { assetUrl, assetHash, moduleImports } from '../src/services/AssetUrl.js';

const WORTEL = path.join(path.dirname(fileURLToPath(import.meta.url)), '..');
const MOD_DIR = path.join(WORTEL, 'src', 'assets', 'js', 'mod');
const SHELL = fs.readFileSync(path.join(WORTEL, 'src', 'views', 'shell.ejs'), 'utf8');

const modules = fs.readdirSync(MOD_DIR).filter((n) => n.endsWith('.js'));
const bron = (naam) => fs.readFileSync(path.join(MOD_DIR, naam), 'utf8');

test('elke relatieve import tussen modules staat in de importmap', () => {
  // De importmap is de enige plek waar zo\'n pad zijn versie kan krijgen, want
  // de import zelf kan hem niet meedragen.
  const ontbreekt = [];
  for (const naam of modules) {
    for (const m of bron(naam).matchAll(/from\s+'(\.\.?\/[^']+)'/g)) {
      const doel = path.posix.normalize(path.posix.join('/assets/js/mod', m[1]));
      if (!(doel in moduleImports())) ontbreekt.push(`${naam} -> ${doel}`);
    }
  }
  assert.deepEqual(ontbreekt, [],
    'zonder ingang in de importmap wordt dit pad kaal opgehaald en een jaar bewaard');
});

test('elk vendorbestand dat een module ophaalt draagt een versie', () => {
  const kaal = [];
  for (const naam of modules) {
    for (const m of bron(naam).matchAll(/['"`]\/assets\/vendor\/[^'"`]+['"`]/g)) {
      if (!m[0].includes('?v=')) kaal.push(`${naam}: ${m[0]}`);
    }
  }
  assert.deepEqual(kaal, [], 'voeg ?v=${VENDOR_V} toe, anders blijft de oude bibliotheek een jaar staan');
});

test('de importmap komt uit de inhoud, en de bootstrap importeert kaal', () => {
  // Geen nummer meer in de shell: de map wordt per pagina uit de bestanden
  // gebouwd, en de bootstrap laat hem het werk doen.
  assert.match(SHELL, /<script type="importmap"><%- JSON\.stringify\(\{ imports: assetImports\(\) \}\) %><\/script>/);
  assert.match(SHELL, /import\('\/assets\/js\/mod\/' \+ name \+ '\.js'\)/, 'de bootstrap hangt zelf geen versie aan een module');
  assert.doesNotMatch(SHELL, /MOD_V|assetSuffix/, 'geen handnummer en geen revisie meer');
  const kaart = moduleImports();
  for (const naam of modules) {
    assert.match(kaart[`/assets/js/mod/${naam}`] || '', /\?v=[0-9a-f]{10}$/, `${naam} staat in de importmap met zijn hash`);
  }
});

test('alle client-JS-bestanden zijn geldige JavaScript-syntax', () => {
  // Eén verdwaalde accolade in een module breekt heel de pagina zonder dat
  // domeintests die module ooit parsen.
  const dirs = [
    path.join(WORTEL, 'src', 'assets', 'js'),
    MOD_DIR,
    path.join(WORTEL, 'src', 'assets', 'js', 'shared'),
  ];
  for (const dir of dirs) {
    if (!fs.existsSync(dir)) continue;
    for (const entry of fs.readdirSync(dir)) {
      if (!entry.endsWith('.js')) continue;
      const file = path.join(dir, entry);
      execFileSync(process.execPath, ['--check', file], { stdio: 'pipe' });
    }
  }
});

// Elke script-, stylesheet- en beeld-URL in de views komt uit asset(): de
// versie is de hash van de inhoud. Op 18-12 draaide de oude audio-player.js
// (?v=68, een vergeten handnummer) naast nieuwe modules; daarna ververste een
// build-revisie bij elke uitrol alles, ook wat niet veranderd was. Nu krijgt
// alleen een gewijzigd bestand een nieuwe URL.
test('elke asset-URL in de views komt uit asset(), met de hash van de inhoud', () => {
  const VIEWS = path.join(WORTEL, 'src', 'views');
  const vast = [];
  const loop = (dir) => {
    for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
      const f = path.join(dir, e.name);
      if (e.isDirectory()) { loop(f); continue; }
      if (!f.endsWith('.ejs')) continue;
      const s = fs.readFileSync(f, 'utf8');
      // Lettertypen niet: de CSS noemt ze kaal, en een preload moet daarmee gelijk zijn.
      for (const m of s.matchAll(/\/assets\/(?:js|css|img)\/[^"'\s)]+\?v=[^"'\s>]*/g)) vast.push(`${path.relative(VIEWS, f)}: ${m[0]}`);
      for (const m of s.matchAll(/(?:src|href)="\/assets\/(?:js|css|img)\/[^"]*"/g)) vast.push(`${path.relative(VIEWS, f)}: ${m[0]}`);
    }
  };
  loop(VIEWS);
  assert.deepEqual(vast, [], 'deze URL hoort uit asset() te komen');
});

test('asset() hangt de eerste tien tekens van de sha256 van de inhoud aan de URL', () => {
  const pad = '/assets/js/audio-player.js';
  const bytes = fs.readFileSync(path.join(WORTEL, 'src', pad));
  const verwacht = crypto.createHash('sha256').update(bytes).digest('hex').slice(0, 10);
  assert.equal(assetUrl(pad), `${pad}?v=${verwacht}`);
  assert.equal(assetHash(pad), verwacht);
  assert.equal(assetUrl('/assets/js/bestaat-niet.js'), '/assets/js/bestaat-niet.js', 'zonder bestand geen verzonnen versie');
  assert.equal(assetHash('/assets/../package.json'), '', 'en niets buiten /assets');
});

test('alleen een gewijzigd bestand krijgt een nieuwe URL, ook zonder herstart', () => {
  // koffieenraar draait onder node --watch: een pull die alleen assets raakt
  // herstart de server niet. De volgende pagina moet de nieuwe URL toch noemen.
  const naam = `toets-${process.pid}-${Date.now()}.js`;
  const vol = path.join(WORTEL, 'src', 'assets', 'js', naam);
  const pad = `/assets/js/${naam}`;
  try {
    fs.writeFileSync(vol, 'export const a = 1;\n');
    const eerst = assetUrl(pad);
    assert.equal(assetUrl(pad), eerst, 'ongewijzigd: dezelfde URL');
    assert.equal(assetUrl('/assets/js/audio-player.js'), assetUrl('/assets/js/audio-player.js'));
    fs.writeFileSync(vol, 'export const a = 2; // langer\n');
    assert.notEqual(assetUrl(pad), eerst, 'gewijzigd: een nieuwe URL');
  } finally {
    fs.rmSync(vol, { force: true });
  }
});
