import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'fs';
import path from 'path';
import { fileURLToPath } from 'url';

process.env.DATABASE_PATH = ':memory:';

const { THUMB_SIZES } = await import('../src/services/ThumbnailService.js');

const root = path.join(path.dirname(fileURLToPath(import.meta.url)), '..', 'src');

function filesUnder(dir, ext) {
  const out = [];
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, e.name);
    if (e.isDirectory()) out.push(...filesUnder(p, ext));
    else if (e.name.endsWith(ext)) out.push(p);
  }
  return out;
}

// avatar(url, w) maakt /img/a/<w> of /media/thumb/<w>/…, en beide routes
// weigeren met 400 elke maat buiten THUMB_SIZES. Zo'n avatar laadt dan nooit:
// My Activity vroeg om 64 en toonde daardoor bij niemand een gezicht.
test('elke avatar()-maat in de weergaven is een maat die de server levert', () => {
  const calls = /\bavatar\((?:[^()]|\([^()]*\))*?,\s*(\d+)\s*\)/g;
  const found = [];
  for (const file of filesUnder(path.join(root, 'views'), '.ejs')) {
    const src = fs.readFileSync(file, 'utf8');
    for (const m of src.matchAll(calls)) {
      found.push({ file: path.relative(root, file), w: Number(m[1]) });
    }
  }
  assert.ok(found.length > 10, 'de zoekregel vindt de avatar()-aanroepen niet meer');
  const wrong = found.filter((f) => !THUMB_SIZES.has(f.w));
  assert.deepEqual(wrong, [], `maten buiten THUMB_SIZES (${[...THUMB_SIZES].join(', ')})`);
});
