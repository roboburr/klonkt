// De CSP zet script-src-attr op 'none' (server.js): een inline on*-handler
// wordt dan niet uitgevoerd. Bij een onsubmit="return confirm(...)" betekent
// dat geen foutmelding maar een formulier dat zonder de vraag verstuurt -- op
// precies de onomkeerbare acties waar die vraag voor stond (shaer-rcd6). Een
// formulier dat het wil vragen gebruikt data-confirm (zie shell.ejs).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'fs';
import path from 'path';
import { fileURLToPath } from 'url';

const VIEWS = path.join(path.dirname(fileURLToPath(import.meta.url)), '..', 'src', 'views');

function* ejsBestanden(dir) {
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, e.name);
    if (e.isDirectory()) yield* ejsBestanden(p);
    else if (e.name.endsWith('.ejs')) yield p;
  }
}

test('geen enkele view heeft een inline on*-handler', () => {
  const fout = [];
  for (const f of ejsBestanden(VIEWS)) {
    fs.readFileSync(f, 'utf8').split('\n').forEach((regel, i) => {
      if (/<[^>]*\son[a-z]+\s*=\s*["']/i.test(regel) || /^\s*on[a-z]+\s*=\s*["']/i.test(regel)) {
        fout.push(`${path.relative(VIEWS, f)}:${i + 1}: ${regel.trim().slice(0, 100)}`);
      }
    });
  }
  assert.deepEqual(fout, [], 'inline handlers vuren niet onder script-src-attr \'none\':\n' + fout.join('\n'));
});

test('reply-editor.css draagt een versie, zodat een jaar-cache hem niet vasthoudt', () => {
  const kaal = [];
  for (const f of ejsBestanden(VIEWS)) {
    const s = fs.readFileSync(f, 'utf8');
    for (const m of s.matchAll(/href="(\/assets\/[^"]+\.(?:css|js))"/g)) kaal.push(`${path.relative(VIEWS, f)}: ${m[1]}`);
    for (const m of s.matchAll(/src="(\/assets\/[^"]+\.js)"/g)) if (!/htmx\.min\.js$/.test(m[1])) kaal.push(`${path.relative(VIEWS, f)}: ${m[1]}`);
  }
  assert.deepEqual(kaal, [], 'assets zonder ?v= blijven een jaar in de browsercache:\n' + kaal.join('\n'));
});
