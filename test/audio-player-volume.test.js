// Het volumeschuifje van de onderste speler springt BOVEN de balk open
// (bottom: calc(100% + 8px)). Knipt een van zijn voorouders verticaal af, dan
// valt het buiten beeld en is er geen volumeregeling meer, terwijl de
// luidsprekerknop er gewoon staat. Zo ging het op 9-12-2026: overflow: hidden
// op .audio-player-inner, bedoeld voor lange titels.
//
// Dit leest de stylesheet, want het gebeurt alleen in de browser: geen enkele
// andere toets in de suite merkt het.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';

const css = fs.readFileSync(new URL('../src/assets/css/audio.css', import.meta.url), 'utf8')
  .replace(/\/\*[\s\S]*?\*\//g, '');

// De voorouders van het schuifje binnen de speler, van dichtbij naar ver.
const ANCESTORS = ['audio-player-volume', 'audio-player-inner', 'audio-player'];

function rulesFor(className) {
  const found = [];
  for (const [, selectors, body] of css.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    const hit = selectors.split(',').some((selector) => {
      const last = selector.trim().split(/[\s>+~]+/).pop() || '';
      return last.split(/(?=[.:#[])/).includes('.' + className);
    });
    if (hit) found.push({ selector: selectors.trim(), body });
  }
  return found;
}

function clipsVertically(body) {
  for (const [, prop, value] of body.matchAll(/(overflow(?:-y|-block)?)\s*:\s*([^;]+)/g)) {
    const parts = value.trim().split(/\s+/);
    const y = prop === 'overflow' ? (parts[1] || parts[0]) : parts[0];
    if (y !== 'visible') return `${prop}: ${value.trim()}`;
  }
  return null;
}

test('het volumeschuifje springt boven de balk open', () => {
  // De premisse van de volgende toets: verhuist het schuifje naar binnen de
  // balk, dan mag deze toets mee veranderen.
  const popup = rulesFor('audio-volume-popup').map((r) => r.body).join(';');
  assert.match(popup, /bottom:\s*calc\(100%/);
});

test('geen voorouder van het volumeschuifje knipt verticaal af', () => {
  for (const name of ANCESTORS) {
    const rules = rulesFor(name);
    assert.ok(rules.length, `geen regels gevonden voor .${name}; klopt de selector nog?`);
    for (const { selector, body } of rules) {
      const clip = clipsVertically(body);
      assert.equal(clip, null, `${selector} { ${clip} } knipt het volumeschuifje weg`);
    }
  }
});
