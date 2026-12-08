// De replies-collectie en friends-only antwoorden (shaer-sajc, Barts besluit
// 8-12). Op wildenvrij.nl had "Hello lovelies!" twee friends-only antwoorden,
// en boiert.eu zag er nul -- ook als volger, want de lijst liet ze voor
// IEDEREEN weg, terwijl /ap/notes/:id dezelfde antwoorden aan die volger wel
// gaf. Nu volgt de lijst de poort van de note (mayReadSentNote).
//
// Run: npm test

import { test } from 'node:test';
import assert from 'node:assert/strict';

process.env.DATABASE_PATH = ':memory:';
process.env.PUBLIC_BASE_URL = 'https://klonkt.test';

const dbMod = await import('../src/config/database.js');
const db = dbMod.default;
dbMod.initializeDatabase();
const AP = await import('../src/services/ActivityPubService.js');

const BASE = 'https://klonkt.test';
const LOVE = `${BASE}/ap/users/love`;
const BUUR = `${BASE}/ap/users/buur`;
const VOLGER = 'https://elders.test/users/volger';
const VREEMDE = 'https://elders.test/users/vreemde';
const AANGESPROKEN = 'https://elders.test/users/aangesproken';

const POST = 'root-post';
const zet = db.prepare('INSERT INTO ap_outbox (id, site_slug, post_id, in_reply_to, to_actor, content, visibility) VALUES (?,?,?,?,?,?,?)');
zet.run('open', 'buur', POST, `${BASE}/ap/notes/${POST}`, null, '<p>open</p>', null);
zet.run('vriend-love', 'love', POST, `${BASE}/ap/notes/${POST}`, null, '<p>alleen vrienden</p>', 'friends');
zet.run('vriend-buur', 'buur', POST, `${BASE}/ap/notes/${POST}`, AANGESPROKEN, '<p>aan iemand</p>', 'friends');
zet.run('dm', 'love', POST, `${BASE}/ap/notes/${POST}`, VOLGER, '<p>dm</p>', 'direct');
db.prepare('INSERT INTO ap_followers (slug, actor_uri) VALUES (?,?)').run('love', VOLGER);

const ids = (viewer) => AP.getReplyUris(BASE, POST, { viewer }).map((u) => u.split('/').pop());

test('ongetekend: alleen het openbare antwoord, zoals altijd', () => {
  assert.deepEqual(ids(null), ['open']);
  // De oude aanroep zonder opties blijft hetzelfde geven.
  assert.deepEqual(AP.getReplyUris(BASE, POST).map((u) => u.split('/').pop()), ['open']);
});

test('een volger van de schrijver ziet diens friends-only antwoord', () => {
  assert.deepEqual(ids(VOLGER), ['open', 'vriend-love']);
});

test('een vreemde ziet niets extra', () => {
  assert.deepEqual(ids(VREEMDE), ['open']);
});

test('de schrijver ziet zijn eigen antwoord, ook zonder zichzelf te volgen', () => {
  assert.deepEqual(ids(LOVE), ['open', 'vriend-love']);
  assert.deepEqual(ids(BUUR), ['open', 'vriend-buur']);
});

test('aan wie het antwoord gericht was, ziet het ook', () => {
  assert.deepEqual(ids(AANGESPROKEN), ['open', 'vriend-buur']);
});

test('een DM komt nooit in de lijst, ook niet voor de ontvanger', () => {
  assert.ok(!ids(VOLGER).includes('dm'));
});

test('de lijst geeft niets dat de note zelf zou weigeren', () => {
  // Dezelfde poort als /ap/notes/:id: voor elke vrager en elk friends-only
  // antwoord in de lijst zegt mayReadSentNote ja (of het is de schrijver).
  for (const viewer of [VOLGER, VREEMDE, AANGESPROKEN]) {
    for (const id of ids(viewer)) {
      const rij = AP.getSentRow(id);
      assert.ok(AP.mayReadSentNote(rij, viewer), `${id} voor ${viewer}`);
    }
  }
});
