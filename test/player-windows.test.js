// Eén speler over alle vensters (shaer-fz0t): de afspraken tussen de vensters, met
// nagebouwde vensters in een proces. Hoe het in een echte browser klinkt meet
// tools/player-windows.mjs; daar hoort een Firefox bij, dus dat draait niet mee.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import vm from 'node:vm';

const source = fs.readFileSync(new URL('../src/assets/js/player-windows.js', import.meta.url), 'utf8');
const settle = (ms = 25) => new Promise((r) => { setTimeout(r, ms); });

/** Web Locks, zoals de browser ze geeft: een houder, een rij, en afpakken. */
function lockManager() {
  let held = null;
  const line = [];
  const grant = (r) => {
    held = r;
    Promise.resolve().then(() => r.run({})).then((x) => { if (held === r) { held = null; next(); } r.done(x); }, r.fail);
  };
  const next = () => { if (!held && line.length) grant(line.shift()); };
  return {
    held: () => held?.who,
    request: (who) => (name, options, run) => new Promise((done, fail) => {
      const r = { who, run: run || options, done, fail };
      if (options.steal) { const old = held; held = null; if (old) old.fail(new Error('gestolen')); grant(r); return; }
      options.signal?.addEventListener('abort', () => { const i = line.indexOf(r); if (i >= 0) { line.splice(i, 1); fail(new Error('weg')); } });
      line.push(r);
      next();
    }),
  };
}

let round = 0;
function world(t) {
  const locks = lockManager();
  const name = `test-${++round}`;
  const open = [];
  t.after(() => { for (const w of open) w.close(); });
  return {
    locks,
    window(id, playing = null) {
      const on = {};
      const w = { id, state: playing && { qid: id, index: 0, cur: 0, playing: false, ...playing }, shown: undefined, log: [], turns: [], told: [] };
      const window = { addEventListener: (type, fn) => { (on[type] ||= []).push(fn); } };
      const context = {
        window, navigator: { locks: { request: locks.request(id) } }, AbortController, setTimeout, clearTimeout, Date, Promise, Math,
        BroadcastChannel: class extends BroadcastChannel { constructor(n) { super(`${name}-${n}`); } },
      };
      vm.runInNewContext(source, context);
      w.link = window.pcmsPlayerWindows.join({
        report: () => w.state,
        show: (s) => { w.shown = s; w.log.push('show'); },
        silence: () => { w.log.push('silence'); if (w.state) w.state.playing = false; },
        inherit: () => w.log.push('inherit'),
        obey: (what, args) => w.log.push([what, ...args].join(' ')),
        turn: (on) => w.turns.push(on),
        told: (m) => w.told.push(m),
      });
      w.start = (qid) => { w.state = { qid, index: 0, cur: 0, playing: true, queue: [qid] }; w.link.claim(); w.link.changed(); };
      w.close = () => on.pagehide.forEach((f) => f({}));
      w.back = () => on.pageshow.forEach((f) => f({ persisted: true }));
      open.push(w);
      return w;
    },
  };
}

test('wie iets start krijgt de luidspreker, de ander zwijgt en toont het', async (t) => {
  const { window, locks } = world(t);
  const a = window('a'), b = window('b');
  await settle();
  a.start('lied-a');
  await settle();
  assert.equal(b.shown.qid, 'lied-a');
  assert.equal(b.link.speaking(), false);
  b.start('lied-b');
  await settle();
  assert.equal(locks.held(), 'b');
  assert.ok(a.log.includes('silence'));
  assert.equal(a.shown.qid, 'lied-b');
  assert.equal(b.log.includes('silence'), false);
});

test('twee tegelijk: er blijft er precies een over', async (t) => {
  const { window } = world(t);
  const all = ['a', 'b', 'c'].map((id) => window(id));
  await settle();
  for (const w of all) w.start(`lied-${w.id}`);
  await settle();
  const speaking = all.filter((w) => w.link.speaking());
  assert.equal(speaking.length, 1);
  for (const w of all) if (w !== speaking[0]) assert.equal(w.shown.qid, speaking[0].state.qid);
});

test('knoppen gaan naar het venster met de luidspreker, en alleen daarheen', async (t) => {
  const { window } = world(t);
  const [a, b, c] = ['a', 'b', 'c'].map((id) => window(id));
  await settle();
  a.start('lied');
  await settle();
  c.link.send('seekToRatio', 0.5);
  await settle();
  assert.ok(a.log.includes('seekToRatio 0.5'));
  assert.equal(b.log.includes('seekToRatio 0.5'), false);
});

test('een venster weet wanneer het namens de browser mag praten (shaer-z8fl.1)', async (t) => {
  const { window } = world(t);
  const a = window('a'), b = window('b');
  await settle();
  assert.deepEqual([a.turns, b.turns], [[true], []]);
  b.start('lied');
  await settle();
  assert.deepEqual([a.turns, b.turns], [[true, false], [true]]);
  assert.equal(b.told.at(-1).s.qid, 'lied', 'en hoort wat het de andere vensters vertelt, om door te geven');
  b.close();
  await settle();
  assert.deepEqual([a.turns, b.turns], [[true, false, true], [true, false]]);
});

test('gaat het venster dicht, dan krijgt het eerste in de rij de luidspreker', async (t) => {
  const { window, locks } = world(t);
  const [a, b, c] = ['a', 'b', 'c'].map((id) => window(id));
  await settle();
  c.start('lied');
  await settle();
  c.state.cur = 42;
  c.link.changed();
  await settle();
  c.close();
  await settle();
  assert.equal(locks.held(), 'b', 'a had hem al en sluit weer achteraan aan');
  assert.equal(b.shown.cur, 42, 'met de laatste stand');
  assert.ok(b.log.lastIndexOf('inherit') > b.log.lastIndexOf('show'));
  assert.equal(a.log.filter((x) => x === 'inherit').length, 1, 'alleen toen hij als eerste openging');
});

test('een nieuw venster hoort meteen wat er speelt', async (t) => {
  const { window } = world(t);
  const a = window('a');
  await settle();
  a.start('lied');
  await settle();
  const b = window('b');
  assert.equal((await b.link.ask()).qid, 'lied');
  assert.equal(await a.link.ask(), null, 'de luidspreker zelf hoeft niets te vragen');
});

test('de plek gaat hooguit een keer per seconde rond, een sprong meteen', async (t) => {
  const { window } = world(t);
  const a = window('a'), b = window('b');
  await settle();
  a.start('lied');
  await settle();
  b.log.length = 0;
  for (let i = 0; i < 20; i++) a.link.changed();
  await settle();
  assert.equal(b.log.length, 0);
  a.state.cur = 30;
  a.link.changed();
  await settle();
  assert.equal(b.log.length, 1);
  assert.equal(b.shown.cur, 30);
  assert.deepEqual([...b.shown.queue], ['lied'], 'de wachtrij kent hij nog');
});

test('de speler sluiten sluit hem overal', async (t) => {
  const { window } = world(t);
  const a = window('a'), b = window('b');
  await settle();
  a.start('lied');
  await settle();
  a.state = null;
  a.link.changed();
  await settle();
  assert.equal(b.shown, null);
});

test('terug uit de geschiedenis van de browser doet een venster weer mee', async (t) => {
  const { window, locks } = world(t);
  const a = window('a'), b = window('b');
  await settle();
  a.start('lied-a');
  await settle();
  a.close();
  await settle();
  b.start('lied-b');
  a.back();
  await settle();
  assert.equal(locks.held(), 'b');
  assert.equal(a.shown.qid, 'lied-b');
});

test('zonder https zijn er geen sloten: dan blijft elk venster een eigen speler', () => {
  const window = {};
  vm.runInNewContext(source, { window, navigator: {}, BroadcastChannel });
  assert.equal(window.pcmsPlayerWindows.join({}), null);
});
