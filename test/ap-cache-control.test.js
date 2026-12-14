// shaer-gwl9: sendAP zette standaard 'public, max-age=120', ook op de
// eigenaars-collecties (inbox, berichten, likes, blokkades) die met een
// app-token worden opgevraagd. Een browser of de URLCache van de app bewaarde
// zo iemands DM's als iets openbaars. Nu: met token privé, en Vary altijd.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import express from 'express';

process.env.DATABASE_PATH = ':memory:';
const AP = await import('../src/services/ActivityPubService.js');

const app = express();
app.get('/kaal', (req, res) => AP.sendAP(res, { type: 'OrderedCollection' }));
app.get('/expliciet', (req, res) => AP.sendAP(res, { type: 'OrderedCollection' }, 'private, no-store'));
const server = app.listen(0, '127.0.0.1');
await new Promise((r) => server.once('listening', r));
const base = `http://127.0.0.1:${server.address().port}`;
test.after(() => server.close());

test('met een app-token: privé en niet bewaren', async () => {
  const r = await fetch(`${base}/kaal`, { headers: { Authorization: 'Bearer x' } });
  assert.equal(r.headers.get('cache-control'), 'private, no-store');
  assert.match(r.headers.get('vary') || '', /Authorization/i);
});

test('zonder token blijft het openbare antwoord cachebaar, maar met Vary', async () => {
  const r = await fetch(`${base}/kaal`);
  assert.match(r.headers.get('cache-control'), /^public/);
  assert.match(r.headers.get('vary') || '', /Authorization/i);
});

test('een aanroep die het zelf zegt, wint', async () => {
  const r = await fetch(`${base}/expliciet`);
  assert.equal(r.headers.get('cache-control'), 'private, no-store');
});
