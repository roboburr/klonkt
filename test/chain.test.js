// De keten boven een note, ondertekend en op de server (shaer-5ng4).
//
// De app liep de inReplyTo-keten zelf af met kale GETs: een ouder die alleen
// een ondertekend verzoek beantwoordt (friends-only, of secure mode) was een
// gat. Hier loopt Klonkt die keten met zijn sleutel. Wat er niet mag breken:
// de volgorde (oudste eerst), de grenzen (cyclus, maximum, een ouder die niet
// komt), de kring van een ward (stoppen, niet overslaan, en tellen), en de
// route zelf (eigen bearer, weigering vs. storing).
//
// In-memory SQLite, gestubde fetch op TEST-NET-3. Run: npm test

import { test } from 'node:test';
import assert from 'node:assert/strict';

process.env.DATABASE_PATH = ':memory:';
process.env.PUBLIC_BASE_URL = 'https://klonkt.test';

const dbMod = await import('../src/config/database.js');
const db = dbMod.default;
dbMod.initializeDatabase();
const AP = await import('../src/services/ActivityPubService.js');

db.prepare('INSERT INTO users (id, username, email, password_hash, role) VALUES (?,?,?,?,?)')
  .run('u1', 'u1', 'u1@test', 'x', 'god');
db.prepare('INSERT INTO sites (id, slug, title, owner_id) VALUES (?,?,?,?)').run('s1', 'lezer', 'Lezer', 'u1');

const H = 'https://203.0.113.70';
const AUTEUR = `${H}/users/auteur`;
const GEBLOKT = `${H}/users/naar`;
const n = (id, parent, extra = {}) => ({
  id: `${H}/notes/${id}`, type: 'Note', attributedTo: AUTEUR, content: `<p>${id}</p>`,
  ...(parent ? { inReplyTo: `${H}/notes/${parent}` } : {}), ...extra,
});
// wortel <- midden <- ouder; "vriend" geeft alleen een ondertekend verzoek
// antwoord, zoals een friends-only note of een server in secure mode.
const notes = {
  wortel: n('wortel'),
  vriend: n('vriend', 'wortel'),
  midden: n('midden', 'vriend'),
  ouder: n('ouder', 'midden'),
  wees: n('wees', 'weg'),               // de ouder bestaat niet (meer)
  ping: n('ping', 'pong'), pong: n('pong', 'ping'),   // een cyclus
  vanNaar: n('vanNaar', 'wortel', { attributedTo: GEBLOKT }),
  onderNaar: n('onderNaar', 'vanNaar'),
};
db.prepare("INSERT INTO ap_blocks (slug, kind, target) VALUES ('lezer', 'actor', ?)").run(GEBLOKT);

let kaal = [];   // wat er ONondertekend gevraagd werd
const realFetch = globalThis.fetch;
globalThis.fetch = async (url, opts = {}) => {
  const u = String(url);
  const getekend = !!(opts.headers && (opts.headers.Signature || opts.headers.signature));
  if (!getekend) kaal.push(u);
  const json = (o) => new Response(JSON.stringify(o), { status: 200, headers: { 'content-type': 'application/activity+json' } });
  if (u === AUTEUR || u === GEBLOKT) return json({ id: u, type: 'Person', preferredUsername: 'auteur', name: 'Auteur', inbox: `${u}/inbox` });
  const m = u.match(/\/notes\/([^/?#]+)$/);
  if (m && notes[m[1]]) {
    if (m[1] === 'vriend' && !getekend) return new Response('unauthorized', { status: 401 });
    return json(notes[m[1]]);
  }
  return new Response('not found', { status: 404 });
};

const ids = (uit) => uit.notes.map((x) => x.id.split('/').pop());

test('de keten komt oudste eerst, ook langs een ouder die alleen ondertekend antwoordt', async () => {
  kaal = [];
  const uit = await AP.getChain('lezer', `${H}/notes/ouder`);
  assert.equal(uit.found, true);
  assert.deepEqual(ids(uit), ['wortel', 'vriend', 'midden', 'ouder']);
  assert.deepEqual(kaal, [], 'geen enkel kaal verzoek: elke stap draagt onze naam');
  assert.equal(uit.notes[0].attributedTo.name, 'Auteur', 'met byline');
});

test('een ouder die niet komt, beëindigt de keten zonder hem op te geven', async () => {
  const uit = await AP.getChain('lezer', `${H}/notes/wees`);
  assert.equal(uit.found, true);
  assert.deepEqual(ids(uit), ['wees']);
});

test('komt de eerste al niet, dan zegt de status van de bron wiens besluit dat was', async () => {
  const uit = await AP.getChain('lezer', `${H}/notes/bestaatniet`);
  assert.equal(uit.found, false);
  assert.equal(uit.sourceStatus, 404);
});

test('een cyclus loopt niet rond, en het maximum houdt stand', async () => {
  assert.deepEqual(ids(await AP.getChain('lezer', `${H}/notes/ping`)), ['pong', 'ping']);
  assert.deepEqual(ids(await AP.getChain('lezer', `${H}/notes/ouder`, { limit: 2 })), ['midden', 'ouder']);
});

test('een geblokkeerde in de keten is een ouder die niet komt', async () => {
  assert.deepEqual(ids(await AP.getChain('lezer', `${H}/notes/onderNaar`)), ['onderNaar']);
});

test('de kring van een ward: stoppen bij de eerste daarbuiten, en tellen', async () => {
  // Alleen "ouder" en "midden" in de kring: "vriend" stopt de keten, en de
  // wortel erboven komt er dus ook niet in -- niet overslaan.
  const kring = new Set([`${H}/notes/ouder`, `${H}/notes/midden`]);
  const uit = await AP.getChain('lezer', `${H}/notes/ouder`, { keep: (x) => kring.has(x.id) });
  assert.deepEqual(ids(uit), ['midden', 'ouder']);
  assert.equal(uit.hidden, 1);
});

test('de chain-route: eigen bearer, oudste eerst, en een weigering is 404', async (t) => {
  const crypto = await import('crypto');
  const express = (await import('express')).default;
  const routes = (await import('../src/routes/activitypub.js')).default;
  db.prepare('INSERT INTO sites (id, slug, title, owner_id) VALUES (?,?,?,?)').run('s2', 'ander', 'Ander', 'u1');
  const bearer = 'test-token-' + 'c'.repeat(24);
  db.prepare('INSERT INTO oauth_tokens (token_hash, client_id, user_id, site_slug, scope) VALUES (?,?,?,?,?)')
    .run(crypto.createHash('sha256').update(bearer).digest('base64url'), 'c', 'u1', 'lezer', 'read write');

  const app = express();
  app.use(routes);
  const server = app.listen(0);
  t.after(() => server.close());
  await new Promise((r) => server.once('listening', r));

  const ask = async (slug, uri, auth = `Bearer ${bearer}`) => {
    const r = await realFetch(
      `http://127.0.0.1:${server.address().port}/ap/users/${slug}/chain?object=${encodeURIComponent(uri)}`,
      { headers: auth ? { Authorization: auth } : {} });
    return { status: r.status, cache: r.headers.get('cache-control'), body: r.status === 403 ? null : await r.json() };
  };

  assert.equal((await ask('lezer', `${H}/notes/ouder`, null)).status, 403, 'zonder bearer niets');
  assert.equal((await ask('ander', `${H}/notes/ouder`)).status, 403, 'niet met de bearer van een ander');
  assert.equal((await ask('lezer', 'http://203.0.113.70/notes/ouder')).status, 400, 'alleen https');

  const ok = await ask('lezer', `${H}/notes/ouder`);
  assert.equal(ok.status, 200);
  assert.equal(ok.cache, 'private, no-store');
  assert.deepEqual(ok.body.orderedItems.map((x) => x.id.split('/').pop()), ['wortel', 'vriend', 'midden', 'ouder']);
  assert.equal(ok.body.orderedItems[0]['shaer:liked'], false);

  const dicht = await ask('lezer', `${H}/notes/bestaatniet`);
  assert.equal(dicht.status, 404);
  assert.equal(dicht.body.error, 'not shared by source');
});
