// Van een nummer naar de post waar het in staat: ook via een bandje of album (shaer-z8fl.2).
import { test, before, after } from 'node:test';
import assert from 'node:assert/strict';
import { once } from 'node:events';

process.env.DATABASE_PATH = ':memory:';
const { default: db, initializeDatabase } = await import('../src/config/database.js');
initializeDatabase();
let app, base;
before(async () => {
  const add = (table, row) => db.prepare(`INSERT INTO ${table} (${Object.keys(row)}) VALUES (${Object.keys(row).map((k) => '@' + k)})`).run(row);
  add('users', { id: 'u', username: 'u', email: 'u@t', password_hash: 'x', role: 'god' });
  add('sites', { id: 's', slug: 's', title: 's', owner_id: 'u' });
  for (const id of ['een', 'twee', 'los', 'stil']) {
    add('media', { id: 'm-' + id, site_id: 's', filename: id + '.mp3', mime_type: 'audio/mpeg', size: 1, storage_path: id });
    add('audio_tracks', { id, site_id: 's', media_id: 'm-' + id, title: id });
  }
  add('playlists', { id: 'band', site_id: 's', title: 'Band', kind: 'mixtape' });
  ['een', 'twee'].forEach((t, i) => add('playlist_tracks', { playlist_id: 'band', track_id: t, position: i }));
  const post = (slug, content, day, more = {}) => add('posts', { id: slug, site_id: 's', author_id: 'u', slug, title: slug, content, status: 'published', published_at: `2026-01-0${day} 12:00:00`, ...more });
  post('het-bandje', '[[playlist:band]]', 1);
  post('nummer-een', '[[track:een]]', 2);
  post('alleen-voor-jou', '[[track:stil]]', 3, { ap_visibility: 'direct' });
  const express = (await import('express')).default;
  const { default: audio } = await import('../src/routes/audio.js');
  app = express().use('/audio', audio).listen(0, '127.0.0.1');
  await once(app, 'listening');
  base = `http://127.0.0.1:${app.address().port}/audio/track/`;
});
after(() => { app?.closeAllConnections(); app?.close(); });
const ask = async (path) => { const r = await fetch(base + path); return r.ok ? (await r.json()).url : r.status; };

test('eerst de post om het nummer zelf, anders het bandje waar het op staat', async () => {
  assert.equal(await ask('een/post'), '/nummer-een');
  assert.equal(await ask('twee/post'), '/het-bandje');
  assert.equal(await ask('los/post'), 404);
  assert.equal(await ask('bestaat-niet/post'), 404);
});
test('speelt het hele bandje, dan de post van het bandje', async () => {
  assert.equal(await ask('een/post?also=twee'), '/het-bandje');
  assert.equal(await ask('een/post?also=los'), '/nummer-een');
});
test('een privébericht verklapt zijn adres niet', async () => {
  assert.equal(await ask('stil/post'), 404);
});
