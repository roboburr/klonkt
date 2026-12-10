// Wat MarkdownService.render (marked 11, gfm en breaks) van een rij invoer
// maakt, voor tests/markdown.rs. Vanuit de wortel van de repo:
//
//   node rust/tools/dump-markdown-cases.mjs
//
// De changelogs staan er zelf in, en daarnaast losse gevallen voor wat de
// changelogs (nog) niet gebruiken.

import fs from 'fs';
import path from 'path';
import { fileURLToPath } from 'url';
import { MarkdownService } from '../../src/services/MarkdownService.js';

const hier = path.dirname(fileURLToPath(import.meta.url));
const wortel = path.join(hier, '..', '..');

const los = [
  '# Kop\n\n## Twee\n\n### Drie\n\n#### Vier',
  'Regel een\nregel twee  \nregel drie',
  "Aanhalingstekens 'enkel' en \"dubbel\", & en < en >.",
  '*schuin* en _ook_, **vet** en __ook__, ~~weg~~, `code <b>` en ``dubbel ` code``',
  '- a\n- b\n  - b1\n  - b2\n- c',
  '- los\n\n- lijst\n\n  met een alinea',
  '1. een\n2. twee\n\n3) drie',
  '7. zeven\n8. acht',
  '- [ ] open\n- [x] klaar',
  '> citaat\n> over twee regels\n\n> - met lijst',
  '```js\nconst x = "<y>";\n```',
  '```\nzonder taal\n\nmet lege regel\n```',
  '    ingesprongen code\n    tweede regel',
  'boven\n\n---\n\nonder',
  '| a | b | c |\n|:--|:-:|--:|\n| 1 | 2 | 3 |\n| x | | z |',
  '| alleen | kop |\n|---|---|',
  '[link](https://voorbeeld.example/pad?q=1&r=2 "titel") en [ander](/rel) en <https://auto.example/x>',
  '![plaatje *met* opmaak](/media/x.png "t") en [![in link](/a.png)](/b)',
  'Ruwe <span class="x">html</span> en <link> in tekst.',
  '<div>\nblok html\n</div>\n\nerna',
  'Een <script>alert(1)</script>script en <img src=x onerror="kwaad()"> en <a onclick=foo>a</a> en javascript:void(0)',
  'Backslash \\*geen nadruk\\* en \\# geen kop',
  '[Unreleased] en [2.0.0] · 2026-12-09',
  'Ünïcödé — “typografisch” ‘ook’ … en 😀',
  'Email <mail@voorbeeld.example> en www.voorbeeld.example en https://kaal.example/pad',
  'Spaties    in    tekst\n\n\n\nna lege regels',
  '* ster\n* lijst\n\n+ plus\n+ lijst',
  'Tekst\n- lijst direct eronder',
  '1. een\n   - genest\n2. twee',
  '',
];

const gevallen = [];
for (const naam of ['CHANGELOG.md', 'CHANGELOG.nl.md', 'CHANGELOG.de.md']) {
  const md = fs.readFileSync(path.join(wortel, naam), 'utf8');
  gevallen.push({ naam, md, html: MarkdownService.render(md) });
}
los.forEach((md, i) => gevallen.push({ naam: `los ${i + 1}`, md, html: MarkdownService.render(md) }));

fs.writeFileSync(path.join(hier, '..', 'tests', 'fixtures', 'markdown-cases.json'), JSON.stringify(gevallen, null, 1) + '\n');
console.log(`${gevallen.length} gevallen`);
