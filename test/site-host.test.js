// lia's emoji-domein bevat een ZWJ: Node 20 weigert het in new URL(), Node 24
// neemt het aan (shaer-21r2). De toetsen draaien op 24 en zagen dit dus nooit.
// Daarom doet URL hier voor zulke domeinen wat Node 20 doet, ook in de server.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import http from 'node:http';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import WebSocket from 'ws';

const HOST = 'xn--1ug26vqu9rgp9h.is.wildenvrij.nl';
const LIA = 'https://' + HOST;
const NODE_20 = `
  const Echt = globalThis.URL;
  const weiger = (v) => { if (/^[a-z]+:\\/\\/(?:[^/?#]*@)?[^/?#]*xn--1ug/i.test(String(v ?? ''))) { const e = new TypeError('Invalid URL'); e.code = 'ERR_INVALID_URL'; throw e; } };
  globalThis.URL = class URL extends Echt { constructor(u, b) { weiger(u); weiger(b); super(u, b); } };
`;
const NODE_20_URL = 'data:text/javascript,' + encodeURIComponent(NODE_20);
await import(NODE_20_URL);
const { hostOf, originOf } = await import('../src/services/SiteHost.js');

test('host en origin van een domein dat Node niet leest', () => {
  assert.throws(() => new URL(LIA), /Invalid URL/, 'de nabootsing van Node 20 werkt');
  assert.equal(hostOf(LIA + '/pad?x=1'), HOST);
  assert.equal(originOf(LIA.toUpperCase()), LIA);
  assert.equal(originOf(LIA + ':443'), LIA);
  assert.equal(originOf(LIA + ':8443'), LIA + ':8443');
  // Wat Node wel leest gaat ongewijzigd door new URL().
  assert.equal(hostOf('http://localhost:3000/'), 'localhost:3000');
  assert.equal(originOf('https://liz.is.wildenvrij.nl/a'), 'https://liz.is.wildenvrij.nl');
});

test('de terugval maakt niets toegankelijk dat geweigerd hoort te zijn', () => {
  for (const adres of ['https://evil.test@' + HOST, LIA + ':99999', LIA + '\\@evil.test', LIA + ' .evil.test', LIA + '%2eevil.test',
    'https://a b.test', 'ftp://' + HOST, 'null', '', null, undefined, 5]) {
    assert.equal(hostOf(adres), '', String(adres));
    assert.equal(originOf(adres), '', String(adres));
  }
  assert.equal(originOf('javascript:alert(1)'), '');
  assert.notEqual(originOf(LIA + '.evil.test'), LIA);
});

test('een site op zo\'n domein neemt formulieren, inlog en live-verbinding aan', { timeout: 60000 }, async (t) => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'klonkt-host-'));
  const vrij = net.createServer().listen(0, '127.0.0.1');
  await once(vrij, 'listening');
  const port = vrij.address().port;
  await new Promise((r) => vrij.close(r));
  const child = spawn(process.execPath, ['--import', NODE_20_URL, 'src/server.js'], {
    cwd: path.resolve(path.dirname(new URL(import.meta.url).pathname), '..'),
    env: { ...process.env, NODE_TEST_CONTEXT: '', DATABASE_PATH: path.join(dir, 'db.sqlite'),
      DOTENV_CONFIG_PATH: path.join(dir, '.env'), MEDIA_PATH: path.join(dir, 'media'), AUDIO_PATH: path.join(dir, 'audio'), PORT: String(port), HOST: '127.0.0.1',
      PUBLIC_BASE_URL: LIA, KLONKT_PREMIUM_ENABLED: '0', KLONKT_MODE: '' },
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  let log = '';
  for (const s of [child.stdout, child.stderr]) s.on('data', (d) => { log += d; });
  t.after(async () => {
    if (child.exitCode === null) { child.kill(); await once(child, 'exit'); }
    fs.rmSync(dir, { recursive: true, force: true });
  });
  // http.request en geen fetch: Host is daar een verboden header.
  const vraag = (method, pad, headers = {}) => new Promise((ok, fout) => {
    const req = http.request({ host: '127.0.0.1', port, method, path: pad, headers: { Host: HOST, ...headers } }, (res) => {
      let body = ''; res.on('data', (d) => { body += d; }); res.on('end', () => ok({ status: res.statusCode, headers: res.headers, body }));
    });
    req.on('error', fout); req.end();
  });
  for (let i = 0; ; i++) {
    try { await vraag('GET', '/nodeinfo/2.1'); break; } catch (e) {
      if (i > 150 || child.exitCode !== null) throw new Error('server startte niet: ' + log.slice(-800), { cause: e });
      await new Promise((r) => setTimeout(r, 200));
    }
  }

  const eigen = await vraag('POST', '/bestaat-niet', { Origin: LIA });
  assert.equal(eigen.status, 404, 'een eigen formulier komt langs de origin-controle: ' + eigen.body.slice(0, 80));
  assert.equal((await vraag('POST', '/bestaat-niet', { Origin: 'https://evil.test' })).status, 403);
  assert.equal((await vraag('POST', '/bestaat-niet', { Origin: LIA + '.evil.test' })).status, 403);
  assert.equal((await vraag('POST', '/bestaat-niet', { Origin: 'null' })).status, 403);

  const owt = await vraag('GET', '/a?owt=verlopen&b=1');
  assert.equal(owt.status, 302);
  assert.equal(owt.headers.location, '/a?b=1');

  // Geen account en geen site: de sleutel ontbreekt, dus 403. Dat antwoord komt
  // pas NA de origin-controle; een vreemde origin krijgt een dichte verbinding.
  const live = (origin) => new Promise((ok) => {
    const ws = new WebSocket(`ws://127.0.0.1:${port}/ws/views?view=account`, { origin, headers: { Host: HOST } });
    ws.on('error', (e) => ok(e.message)); ws.on('open', () => { ws.terminate(); ok('open'); });
  });
  assert.match(await live(LIA), /403/);
  assert.doesNotMatch(await live('https://evil.test'), /403|open/);
});
