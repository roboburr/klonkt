// Meer laden als bewuste handeling (21-12): drie keer spatie onderaan, binnen
// 800 ms, en begrensd. Deze toets houdt de telling vast; de knoppen moeten het
// merkteken dragen waar de module naar zoekt, anders drukt hij op niets.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import { tripleSpace } from '../src/assets/js/mod/load-more-gesture.js';

const onder = { atEnd: true };

test('drie korte tikken onderaan laden', () => {
  const p = tripleSpace();
  assert.equal(p(0, onder), false);
  assert.equal(p(200, onder), false);
  assert.equal(p(400, onder), true, 'precies de derde');
});

test('te traag telt niet, en daarna eerst weer stilte', () => {
  const p = tripleSpace();
  p(0, onder); p(500, onder);
  assert.equal(p(900, onder), false, 'de eerste valt buiten de 800 ms');
  assert.equal(p(1100, onder), false);
  assert.equal(p(1300, onder), false, 'geen drietal uit de stilte: het liep door');
  p(2200, onder); p(2400, onder);
  assert.equal(p(2600, onder), true, 'na een pauze wel');
});

test('niet onderaan telt niet', () => {
  const p = tripleSpace();
  p(0, onder); p(100, onder);
  assert.equal(p(200, { atEnd: false }), false, 'gewoon bladeren');
  assert.equal(p(300, onder), false);
  assert.equal(p(400, onder), false);
  assert.equal(p(500, onder), false);
  p(1400, onder); p(1500, onder);
  assert.equal(p(1600, onder), true);
});

test('al bladerend tegen het eind aan doordrukken laadt niet', () => {
  const p = tripleSpace();
  let t = 0;
  for (; t < 2000; t += 250) assert.equal(p(t, { atEnd: false }), false);
  for (; t < 5000; t += 250) assert.equal(p(t, onder), false, `t=${t}`);
});

test('een ingehouden toets laadt nooit, ook niet bij het loslaten', () => {
  const p = tripleSpace();
  for (let t = 0; t < 3000; t += 33) assert.equal(p(t, { atEnd: true, repeat: t > 0 }), false, `t=${t}`);
  p(3100, onder); p(3200, onder);
  assert.equal(p(3300, onder), false, 'te kort na de ingehouden toets');
});

test('doordrukken na een lading laadt niet opnieuw', () => {
  const p = tripleSpace();
  let geladen = 0;
  for (let t = 1000; t < 5000; t += 150) if (p(t, onder)) geladen++;
  assert.equal(geladen, 1, 'het eerste drietal kwam uit de stilte, de rest niet');
});

test('na een rustpauze kan het weer', () => {
  const p = tripleSpace();
  p(0, onder); p(100, onder); assert.equal(p(200, onder), true);
  assert.equal(p(700, onder), false, 'te kort na de vorige');
  assert.equal(p(1600, onder), false);
  assert.equal(p(1700, onder), false);
  assert.equal(p(1800, onder), true);
});

test('de knoppen dragen het merkteken, en de chrome laadt de module', () => {
  assert.match(fs.readFileSync('src/views/partials/load-more.ejs', 'utf8'), /load-more-btn" data-load-more/);
  assert.match(fs.readFileSync('src/views/pages/news.ejs', 'utf8'), /fd-load-more-btn" data-load-more href="<%= next %>"/);
  assert.match(fs.readFileSync('src/views/partials/dashboard-hub.ejs', 'utf8'), /if \(cursor\) \{ %> data-load-more/,
    'alleen "meer", niet "nieuwste" bovenaan');
  assert.match(fs.readFileSync('src/assets/js/mod/chrome.js', 'utf8'), /^import '\.\/load-more-gesture\.js';$/m);
});
