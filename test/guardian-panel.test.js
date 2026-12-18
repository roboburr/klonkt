// The Guardian PWA is built in the browser from a state blob, so the usual
// tests cannot reach it. These two failure modes bit during the rebuild and are
// cheap to guard: a renderer writing into a section that no longer exists, and
// a grouping key quietly dropped from a route so every panel comes up empty.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'fs';

const read = (p) => fs.readFileSync(new URL(p, import.meta.url), 'utf8');
const client = read('../src/assets/js/guardian.js');
const page = read('../src/views/pages/guardian.ejs');
const route = read('../src/routes/guardian.js');

test('the client only touches element ids the page actually has', () => {
  // g-fatal is the exception: the crash banner is created by the client itself
  // (getElementById || createElement), precisely because the page may be too
  // broken to have it.
  const ids = new Set([...page.matchAll(/id="([^"]+)"/g)].map((m) => m[1])).add('g-fatal');
  const used = [...client.matchAll(/getElementById\('([^']+)'\)/g)].map((m) => m[1]);
  const missing = [...new Set(used)].filter((id) => !ids.has(id));
  assert.deepEqual(missing, [], `guardian.js writes into ${missing.join(', ')}, which the page does not have`);
});

test('the sections that moved into the panels are gone from the page', () => {
  for (const id of ['feed-section', 'follow-section', 'feed-list', 'follow-list']) {
    assert.ok(!page.includes(`id="${id}"`), `${id} moved into the per-ward panel and must not be a section of its own`);
  }
});

test('every panel section has something to group by', () => {
  // A child's panel is filled by matching these against the ward's actor URI.
  // Lose one and that section silently shows "nothing yet" for every child.
  assert.match(route, /authorUri: p\.author_uri/, "the wards' posts");
  assert.match(route, /wardUri: w\.uri/, 'follow requests on a local ward');
  assert.match(route, /wardUri: rev\.ward_uri/, 'follow requests forwarded from a remote ward');
  for (const key of ['authorUri', 'wardUri', 'actor_uri']) {
    assert.ok(client.includes(key), `the panel groups on ${key}`);
  }
});

test('releasing a ward is two steps, not a browser confirm', () => {
  // Robins besluit: letting a child go is a decision. window.confirm hides a
  // long explanation behind an OK button people press to make it go away.
  // A call, not the word: the comment above the release button names it too.
  assert.ok(!/window\.confirm\s*\(/.test(client), 'the release must ask in the panel, with its own yes and no');
  assert.match(client, /release-check/, 'and it first asks the server what releasing this ward actually does');
  for (const k of ['release_last', 'release_step_down', 'release_unknown']) {
    assert.ok(client.includes(k), `the warning must cover the ${k} case`);
  }
  assert.match(route, /not_my_ward/, 'and the check refuses a ward that is not yours');
});

test('every CSS variable the PWA uses is one it defines', () => {
  // The dashboard is standalone: it never inherits the site theme, so an
  // undefined var silently renders as nothing. --danger did exactly that: the
  // warning box lost its border and the confirm button its background.
  const css = read('../src/assets/css/guardian.css');
  const root = (css.match(/:root\s*\{([\s\S]*?)\}/) || [])[1] || '';
  const defined = new Set([...root.matchAll(/(--[a-z0-9-]+)\s*:/g)].map((m) => m[1]));
  const used = [...new Set([...css.matchAll(/var\((--[a-z0-9-]+)(\s*,)?/g)]
    .filter((m) => !m[2])            // one with a fallback is fine
    .map((m) => m[1]))];
  const missing = used.filter((v) => !defined.has(v));
  assert.deepEqual(missing, [], `guardian.css uses ${missing.join(', ')} without defining it`);
});

test('the labels the panel renders are all served to it', () => {
  // uiStrings() picks the keys by hand, so a label used in the client but not
  // listed there renders as an empty string with no error anywhere. Two shapes
  // count as served: an entry in the keys array, and a direct s.foo = ...
  // assignment underneath it (wave/waved arrived that way).
  const served = new Set([
    ...[...route.matchAll(/'([a-z_]+)'/g)].map((m) => m[1]),
    ...[...route.matchAll(/\bs\.([a-z_]+)\s*=/g)].map((m) => m[1]),
  ]);
  const used = [...new Set([...client.matchAll(/T\.([a-z_]+)/g)].map((m) => m[1]))];
  const missing = used.filter((k) => !served.has(k));
  assert.deepEqual(missing, [], `uiStrings() does not serve: ${missing.join(', ')}`);
});

test('every gate in GATE_CATALOGUE has a title and plain-language description in nl, en, and de, and is served to the client', async () => {
  const { t, SUPPORTED } = await import('../src/services/i18n.js');
  const gatedSrc = read('../src/services/guardianship/gated.js');
  const catalogueBlock = (gatedSrc.match(/export const GATE_CATALOGUE = \[([\s\S]*?)\];/) || [])[1] || '';
  const features = [...catalogueBlock.matchAll(/feature:\s*'shaer:([A-Za-z0-9_]+)'/g)].map((m) => m[1]);
  assert.ok(features.length >= 15, 'catalogue features extracted');

  const served = new Set([...route.matchAll(/'([A-Za-z0-9_]+)'/g)].map((m) => m[1]));
  for (const feat of features) {
    assert.ok(served.has(`gate_${feat}`), `uiStrings() must serve gate_${feat}`);
    assert.ok(served.has(`desc_${feat}`), `uiStrings() must serve desc_${feat}`);
    for (const lang of SUPPORTED) {
      const label = t(lang, `guardian.gate_${feat}`);
      const desc = t(lang, `guardian.desc_${feat}`);
      assert.notEqual(label, `guardian.gate_${feat}`, `missing guardian.gate_${feat} in ${lang}`);
      assert.notEqual(desc, `guardian.desc_${feat}`, `missing guardian.desc_${feat} in ${lang}`);
      assert.ok(desc.length >= 20, `guardian.desc_${feat} in ${lang} should be a clear explanation`);
    }
  }
});

test('Material 3 multi-ward layout supports overview, per-person workspace tabs, mobile switcher, and light/dark themes', () => {
  const css = read('../src/assets/css/guardian.css');
  for (const id of ['nav-drawer', 'nav-wards-list', 'mobile-ward-strip', 'view-overview', 'view-ward', 'ward-tabs', 'ward-tab-body', 'theme-toggle']) {
    assert.ok(page.includes(`id="${id}"`), `guardian.ejs must include #${id}`);
  }
  assert.match(css, /:root\[data-theme="dark"\]/, 'explicit dark theme rules present');
  assert.match(css, /@media\s*\(prefers-color-scheme:\s*dark\)/, 'system dark theme rules present');
  assert.match(client, /role',\s*'switch'/, 'access controls render accessible Material 3 switches');
});
