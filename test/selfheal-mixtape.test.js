// Een bandje dat vóór 7a291a3 (5-12) binnenkwam, ligt in ap_timeline als losse
// nummers: de Mixtape-wrapper werd toen bij de inname weggegooid. Het
// zelfherstel haalt zo'n rij opnieuw op, ook als hij ver buiten de nieuwste 200
// ligt -- op koffieenraar.nl stond het bandje van boiert.eu op plek 594
// (shaer-iwcx).
import { test } from 'node:test';
import assert from 'node:assert/strict';

process.env.DATABASE_PATH = ':memory:';
process.env.PUBLIC_BASE_URL = 'https://test.example';
// Het zelfherstel haalt via safeFetch op (shaer-yawk), en die vraagt eerst de
// DNS of een naam niet naar binnen wijst. tape.example bestaat niet; deze
// precieze host is voor de toets toegestaan, de fetch zelf is gestubd.
process.env.AP_ALLOW_HOSTS = 'tape.example';

const dbMod = await import('../src/config/database.js');
const db = dbMod.default;
dbMod.initializeDatabase();
const AP = (await import('../src/services/ActivityPubService.js')).default;

const AUTHOR = 'https://tape.example/ap/users/boiert';
const TAPE = 'https://tape.example/ap/notes/bandje';
const track = (n) => ({
  type: 'Audio', name: `Nummer ${n}`, duration: 'PT60S',
  url: [
    { type: 'Link', href: `https://tape.example/nummer-${n}`, mediaType: 'text/html' },
    { type: 'Link', href: `https://tape.example/audio/${n}.mp3`, mediaType: 'audio/mpeg' },
  ],
});
const tapeNote = {
  id: TAPE, type: 'Note', attributedTo: AUTHOR, content: '<p>Introducing this Machine</p>',
  attachment: [
    { type: 'Audio', mediaType: 'audio/mpeg', url: 'https://tape.example/audio/1.mp3', name: 'Nummer 1' },
    { type: 'Audio', mediaType: 'audio/mpeg', url: 'https://tape.example/audio/2.mp3', name: 'Nummer 2' },
    { type: 'Mixtape', id: `${AUTHOR}/playlists/7`, name: 'Introducing this Machine',
      totalItems: 2, orderedItems: [track(1), track(2)] },
  ],
};

test('een oud bandje buiten de nieuwste 200 krijgt zijn wrapper terug', async (t) => {
  db.prepare('INSERT INTO users (id, username, email, password_hash, role) VALUES (?,?,?,?,?)').run('u1', 'u1', 'u1@test', 'x', 'god');
  db.prepare('INSERT INTO sites (id, slug, title, owner_id, is_primary) VALUES (?,?,?,?,?)').run('s1', 'robooo', 'Robooo', 'u1', 1);
  // Zoals de inname hem vóór 5-12 opsloeg: twee losse nummers, geen bandje.
  const los = JSON.stringify([
    { url: 'https://tape.example/audio/1.mp3', type: 'audio/mpeg', name: 'Nummer 1' },
    { url: 'https://tape.example/audio/2.mp3', type: 'audio/mpeg', name: 'Nummer 2' },
  ]);
  const insert = db.prepare('INSERT INTO ap_timeline (id, slug, author_uri, content, media_json) VALUES (?,?,?,?,?)');
  insert.run(TAPE, 'robooo', AUTHOR, '<p>Introducing this Machine</p>', los);
  // 210 nieuwere posts zonder geluid: het bandje valt buiten de nieuwste 200.
  for (let i = 0; i < 210; i++) insert.run(`https://tape.example/ap/notes/n${i}`, 'robooo', AUTHOR, `<p>post ${i}</p>`, '[]');

  const opgehaald = [];
  t.mock.method(globalThis, 'fetch', async (url) => {
    opgehaald.push(String(url));
    if (String(url) === TAPE) return Response.json(tapeNote);
    const i = String(url).split('/n').pop();
    return Response.json({ id: String(url), type: 'Note', attributedTo: AUTHOR, content: `<p>post ${i}</p>` });
  });

  db.prepare("INSERT OR REPLACE INTO app_settings (key, value) VALUES ('selfheal_version', '22')").run();
  await AP.selfHealTimeline();

  assert.ok(opgehaald.includes(TAPE), 'het oude bandje is opnieuw opgehaald');
  const media = JSON.parse(db.prepare('SELECT media_json FROM ap_timeline WHERE id = ?').get(TAPE).media_json);
  const band = media.find((m) => m.mixtape)?.mixtape;
  assert.ok(band, 'de rij draagt weer een bandje');
  assert.equal(band.name, 'Introducing this Machine');
  assert.deepEqual(band.orderedItems.map((n) => n.url),
    ['https://tape.example/audio/1.mp3', 'https://tape.example/audio/2.mp3'], 'in de volgorde van het bandje');
  assert.equal(db.prepare("SELECT value FROM app_settings WHERE key = 'selfheal_version'").get().value, '23');
});

test('een volgende start haalt niets opnieuw op', async (t) => {
  const opgehaald = [];
  t.mock.method(globalThis, 'fetch', async (url) => { opgehaald.push(String(url)); return new Response('', { status: 500 }); });
  await AP.selfHealTimeline();
  assert.deepEqual(opgehaald, [], 'v23 is gedaan; alleen een nieuwe versie haalt weer op');
});
