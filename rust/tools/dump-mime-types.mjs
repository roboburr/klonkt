// Schrijft rust/src/http/mime_types.rs: de tabel van extensie naar type die
// express.static gebruikt (send 0.19, mime 1.6). Met --check alleen kijken of
// het bestand nog klopt.
//
//   node rust/tools/dump-mime-types.mjs [--check]
import fs from 'node:fs';
import path from 'node:path';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const require = createRequire(path.join(root, 'package.json'));
const { mime } = require('send');
const out = path.join(root, 'rust/src/http/mime_types.rs');

const rows = Object.entries(mime.types).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));
const text = `//! De extensies van mime 1.6, zoals send 0.19 (express.static) ze kent.
//! GEGENEREERD door tools/dump-mime-types.mjs; niet met de hand bewerken.

/// Gesorteerd op extensie, voor een binaire zoektocht.
pub const TYPES: [(&str, &str); ${rows.length}] = [
${rows.map(([e, t]) => `    (${JSON.stringify(e)}, ${JSON.stringify(t)}),`).join('\n')}
];
`;
if (process.argv.includes('--check')) {
  const huidig = fs.existsSync(out) ? fs.readFileSync(out, 'utf8') : '';
  if (huidig !== text) { console.error('mime_types.rs loopt achter: node rust/tools/dump-mime-types.mjs'); process.exit(1); }
  console.log('mime_types.rs klopt');
} else {
  fs.writeFileSync(out, text);
  console.log(`${rows.length} extensies naar ${path.relative(root, out)}`);
}
