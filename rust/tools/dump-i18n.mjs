#!/usr/bin/env node
// Schrijf de interfaceteksten uit src/services/i18n.js naar rust/locales/i18n.json.
//
// Het woordenboek (DICT) staat als object in i18n.js en wordt niet
// geëxporteerd. Dit script leest de bron, evalueert alleen dat object, en
// schrijft het als JSON in dezelfde volgorde. Rust neemt het bestand mee bij
// het compileren (src/i18n.rs).
//
// Na elke wijziging in i18n.js opnieuw draaien, vanuit de wortel van de repo:
//   node rust/tools/dump-i18n.mjs
// De diff laat zien wat er veranderde; parity.mjs ziet het ook.

import fs from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const bron = fs.readFileSync(path.join(root, 'src/services/i18n.js'), 'utf8');
const begin = bron.indexOf('const DICT = {');
const eind = bron.indexOf('\n};\n', begin);
if (begin < 0 || eind < 0) throw new Error('DICT niet gevonden in src/services/i18n.js');
const dict = vm.runInNewContext(`(${bron.slice(begin + 'const DICT = '.length, eind + 2)})`);

// Alleen tekst: t() doet er String.replace op.
for (const [taal, teksten] of Object.entries(dict)) {
  for (const [sleutel, tekst] of Object.entries(teksten)) {
    if (typeof tekst !== 'string') throw new Error(`${taal}.${sleutel} is geen tekst maar ${typeof tekst}`);
  }
}

// En de controle dat het object hetzelfde is als wat t() gebruikt.
const { t, SUPPORTED } = await import(path.join(root, 'src/services/i18n.js'));
for (const taal of SUPPORTED) {
  for (const sleutel of Object.keys(dict[taal])) {
    if (t(taal, sleutel) !== dict[taal][sleutel]) throw new Error(`${taal}.${sleutel} wijkt af van t()`);
  }
}

const uit = path.join(root, 'rust/locales/i18n.json');
fs.writeFileSync(uit, JSON.stringify(dict, null, 1) + '\n');
const tel = Object.entries(dict).map(([taal, teksten]) => `${taal} ${Object.keys(teksten).length}`).join(', ');
console.log(`${path.relative(root, uit)}: ${tel}`);
