/**
 * De URL van een bestand onder /assets, met de inhoud als versie.
 *
 * /assets staat buiten development een jaar in de cache (immutable). Een
 * bestand bereikt een terugkerende bezoeker dus alleen via een NIEUWE URL. Dat
 * ging eerst met handnummers (?v=68), daarna ook met de build-revisie -- en dat
 * laatste ververste bij elke uitrol ALLES, ook wat niet veranderd was: elke
 * bezoeker haalde alles opnieuw en hield van elk bestand een dode kopie over.
 *
 * Nu is de versie een stukje van de hash van de inhoud. Alleen een bestand dat
 * echt veranderd is krijgt een nieuwe URL; de rest blijft een cachetreffer, ook
 * over releases heen. En er is niets meer om te vergeten op te hogen.
 *
 * De hash wordt per bestand onthouden en alleen opnieuw berekend als de
 * grootte of de wijzigtijd verschuift. Dat is nodig omdat koffieenraar onder
 * `node --watch` draait: een `git pull` die alleen assets raakt herstart de
 * server niet, en dan moet de volgende pagina toch de nieuwe URL noemen.
 */
import fs from 'fs';
import path from 'path';
import crypto from 'crypto';
import { fileURLToPath } from 'url';

const ASSETS = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', 'assets');
const PREFIX = '/assets/';
const LENGTE = 10;

const onthouden = new Map();   // pad -> { mtimeMs, size, hash }
const gemist = new Set();

function bestand(urlPad) {
  if (typeof urlPad !== 'string' || !urlPad.startsWith(PREFIX)) return null;
  const rel = urlPad.slice(PREFIX.length).split(/[?#]/)[0];
  const vol = path.resolve(ASSETS, rel);
  // Alleen binnen /assets: een pad met ../ wijst nergens anders heen.
  return vol.startsWith(ASSETS + path.sep) ? vol : null;
}

/** De versie van een asset: de eerste tekens van de sha256 van zijn inhoud. */
export function assetHash(urlPad) {
  const vol = bestand(urlPad);
  if (!vol) return '';
  let st;
  try { st = fs.statSync(vol); } catch {
    if (!gemist.has(urlPad)) { gemist.add(urlPad); console.warn('[assets] bestaat niet:', urlPad); }
    return '';
  }
  const was = onthouden.get(vol);
  if (was && was.mtimeMs === st.mtimeMs && was.size === st.size) return was.hash;
  const hash = crypto.createHash('sha256').update(fs.readFileSync(vol)).digest('hex').slice(0, LENGTE);
  onthouden.set(vol, { mtimeMs: st.mtimeMs, size: st.size, hash });
  return hash;
}

/** `/assets/js/audio-player.js` -> `/assets/js/audio-player.js?v=3f9c0a1b2d`. */
export function assetUrl(urlPad) {
  const hash = assetHash(urlPad);
  return hash ? `${urlPad}?v=${hash}` : urlPad;
}

/**
 * De importmap voor ALLE modules: elk bestand in js/mod en js/shared naar zijn
 * eigen geversioneerde URL. De bootstrap importeert kaal (`/assets/js/mod/post.js`)
 * en een import binnen een module is relatief (`./lib.js`); allebei komen ze
 * via deze map bij de juiste versie uit, zonder dat de code een nummer kent.
 */
export function moduleImports() {
  const imports = {};
  for (const map of ['js/mod', 'js/shared']) {
    let namen = [];
    try { namen = fs.readdirSync(path.join(ASSETS, map)); } catch { continue; }
    for (const naam of namen.filter((n) => n.endsWith('.js')).sort()) {
      const urlPad = `${PREFIX}${map}/${naam}`;
      imports[urlPad] = assetUrl(urlPad);
    }
  }
  return imports;
}

export default { assetUrl, assetHash, moduleImports };
