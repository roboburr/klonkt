#!/usr/bin/env node
// Wat er al onder /media staat met een plek erin: vinden, en alleen DAT
// schoonmaken (shaer-5la3).
//
// Sinds shaer-5la3 gaat bij elke upload alles naast het beeld en het geluid
// eruit. Wat daarvoor binnenkwam staat er nog zoals het kwam, en /media is
// openbaar. Dit script zoekt foto's met een GPS-blok en films en geluid met
// een locatie, en maakt alleen die schoon -- op dezelfde manier als een upload:
// niets opnieuw gecodeerd, de stand blijft. De rest blijft onaangeroerd.
//
// Gebruik:
//   node scripts/strip-media-places.mjs <media-map>           # alleen tellen
//   node scripts/strip-media-places.mjs <media-map> --write   # schoonmaken
//
// De media-map is MEDIA_PATH van de instance; op een split install staat die in
// /var/lib/klonkt/<slug>/.env. Een bestand houdt zijn naam, rechten en eigenaar.
// Wat een browser of een andere server al eerder ophaalde, haalt dit niet terug.

import fs from 'fs';
import path from 'path';
import { hasPlace, avHasPlace, stripFile, IMAGE_EXT, AV_EXT } from '../src/services/MediaPrivacy.js';

const args = process.argv.slice(2);
const write = args.includes('--write');
const root = args.find((a) => !a.startsWith('--'));
if (!root || !fs.existsSync(root) || !fs.statSync(root).isDirectory()) {
  console.error('Gebruik: node scripts/strip-media-places.mjs <media-map> [--write]');
  process.exit(1);
}

function* walk(dir) {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) yield* walk(full);
    else if (entry.isFile()) yield full;   // geen symlinks: die wijzen buiten de map
  }
}

let looked = 0;
let unreadable = 0;
const placed = [];
for (const file of walk(path.resolve(root))) {
  const ext = path.extname(file).toLowerCase();
  if (IMAGE_EXT.has(ext)) {
    looked++;
    if (hasPlace(fs.readFileSync(file))) placed.push(file);
  } else if (AV_EXT.has(ext)) {
    looked++;
    const place = await avHasPlace(file);
    if (place === null) unreadable++;
    else if (place) placed.push(file);
  }
}

console.log(`${looked} bestanden bekeken, ${placed.length} met een plek${unreadable ? `, ${unreadable} niet te lezen voor ffmpeg` : ''}.`);
for (const file of placed) console.log('  ' + path.relative(root, file));
if (!write) {
  if (placed.length) console.log('Niets veranderd. Met --write worden deze bestanden schoongemaakt.');
  process.exit(0);
}

let failed = 0;
for (const file of placed) {
  if (!(await stripFile(file))) { failed++; console.error('  NIET gelukt: ' + path.relative(root, file)); }
}
console.log(`${placed.length - failed} schoongemaakt${failed ? `, ${failed} niet` : ''}.`);
process.exit(failed ? 1 : 0);
