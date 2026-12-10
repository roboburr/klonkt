#!/usr/bin/env node
// Schrijf de platformen uit src/services/PlatformIcons.js (de pictogrammen van
// de profiellinks) naar rust/data/platforms.json, in dezelfde volgorde. Rust
// neemt het bestand mee bij het compileren (src/platforms.rs).
//
// Na elke wijziging in PlatformIcons.js opnieuw draaien, vanuit de wortel van
// de repo:
//   node rust/tools/dump-platforms.mjs

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const { PLATFORMS } = await import(path.join(root, 'src/services/PlatformIcons.js'));
const uit = path.join(root, 'rust/data/platforms.json');
fs.writeFileSync(uit, JSON.stringify(PLATFORMS, null, 2) + '\n');
console.log(`${Object.keys(PLATFORMS).length} platformen naar ${path.relative(root, uit)}`);
