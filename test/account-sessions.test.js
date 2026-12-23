// Een nieuw wachtwoord logt overal uit (shaer-az0y). Wie reset, doet dat omdat
// hij denkt dat een ander binnen is; die ander hoort er dan ook uit te vliegen,
// met zijn cookie en met de apps die hij koppelde.
//
// Twee lagen: de helper zelf tegen een database in het geheugen, en de echte
// routes tegen een gestarte PAP-server -- want de fout zat niet in een query
// maar in het ONTBREKEN van een aanroep, en dat ziet alleen een test die de
// route echt doorloopt.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdtemp, rm } from 'node:fs/promises';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import Database from 'better-sqlite3';

test('endSessionsOf: alleen deze gebruiker, en keepSid blijft', async () => {
  process.env.DATABASE_PATH = ':memory:';
  const dbMod = await import('../src/config/database.js');
  const db = dbMod.default;
  { const stil = console.log; console.log = () => {}; try { dbMod.initializeDatabase(); } finally { console.log = stil; } }
  const { endSessionsOf } = await import('../src/services/AccountSessions.js');

  const sessie = db.prepare("INSERT INTO sessions (sid, data, expiresAt) VALUES (?, ?, datetime('now', '+1 day'))");
  sessie.run('a-hier', JSON.stringify({ user: { id: 'u-a' } }));
  sessie.run('a-elders', JSON.stringify({ user: { id: 'u-a' } }));
  sessie.run('b', JSON.stringify({ user: { id: 'u-b' } }));
  sessie.run('anoniem', JSON.stringify({ cookie: {} }));
  sessie.run('kapot', 'geen json');
  const token = db.prepare("INSERT INTO oauth_tokens (token_hash, client_id, user_id, site_slug) VALUES (?, 'c', ?, 's')");
  token.run('t-a', 'u-a'); token.run('t-b', 'u-b');
  const code = db.prepare("INSERT INTO oauth_codes (code, client_id, user_id, site_slug, redirect_uri, expires_at) VALUES (?, 'c', ?, 's', 'x', datetime('now', '+1 hour'))");
  code.run('c-a', 'u-a'); code.run('c-b', 'u-b');

  assert.deepEqual(endSessionsOf('u-a', { keepSid: 'a-hier' }), { sessions: 1, tokens: 1, codes: 1 });
  const sids = db.prepare('SELECT sid FROM sessions ORDER BY sid').all().map((r) => r.sid);
  assert.deepEqual(sids, ['a-hier', 'anoniem', 'b', 'kapot']);
  assert.deepEqual(db.prepare('SELECT token_hash FROM oauth_tokens').all().map((r) => r.token_hash), ['t-b']);
  assert.deepEqual(db.prepare('SELECT code FROM oauth_codes').all().map((r) => r.code), ['c-b']);

  // Zonder keepSid gaat ook de eigen sessie: de reset-link heeft er geen.
  assert.equal(endSessionsOf('u-a').sessions, 1);
  assert.equal(db.prepare("SELECT COUNT(*) AS n FROM sessions WHERE sid = 'a-hier'").get().n, 0);
});

test('wachtwoord wijzigen en resetten loggen de rest uit (routes)', { timeout: 30000 }, async (t) => {
  const listener = net.createServer().listen(0, '127.0.0.1');
  await once(listener, 'listening');
  const { port } = listener.address();
  await new Promise((resolve) => listener.close(resolve));

  const root = await mkdtemp(path.join(os.tmpdir(), 'klonkt-sessions-test-'));
  const database = path.join(root, 'db.sqlite');
  const base = `http://127.0.0.1:${port}`;
  const env = { ...process.env };
  for (const k of Object.keys(env)) if (k.startsWith('SMTP_')) delete env[k]; // dev zonder mailer: de link staat op de pagina
  const child = spawn(process.execPath, ['src/server-pap.js'], {
    env: {
      ...env,
      NODE_ENV: 'development',
      HOST: '127.0.0.1',
      PORT: String(port),
      PUBLIC_BASE_URL: base,
      KLONKT_SETUP_CODE: 'toets-instelcode',
      DOTENV_CONFIG_PATH: path.join(root, '.env.pap'),
      DATABASE_PATH: database,
      MEDIA_PATH: path.join(root, 'media'),
      AUDIO_PATH: path.join(root, 'audio'),
    },
  });
  let log = '';
  child.stdout.on('data', (d) => { log += d; });
  child.stderr.on('data', (d) => { log += d; });
  t.after(async () => {
    if (child.exitCode === null && child.signalCode === null) {
      const exited = once(child, 'exit');
      child.kill();
      await exited;
    }
    await rm(root, { recursive: true, force: true });
  });

  const request = (url, opts) => fetch(new URL(url, base), { redirect: 'manual', ...opts });
  const form = (url, fields, headers) => request(url, { method: 'POST', headers, body: new URLSearchParams(fields) });
  const cookie = (res) => ({ Cookie: res.headers.get('set-cookie').split(';')[0] });
  const binnen = async (wie) => (await request('/account', { headers: wie })).status === 200;

  for (let i = 0; i < 100; i++) {
    if (await request('/').catch(() => null) || child.exitCode !== null) break;
    await new Promise((r) => setTimeout(r, 50));
  }
  const password = 'example-password';
  const telefoon = cookie(await form('/auth/register', { username: 'admin', email: 'admin@example.test', password, siteName: 'Admin', setupCode: 'toets-instelcode' }));
  const indringer = cookie(await form('/auth/login', { username: 'admin', password }));
  assert.ok(await binnen(telefoon), log);
  assert.ok(await binnen(indringer), log);

  // Een app die de indringer koppelde: een bearer-token, rechtstreeks in de db.
  const db = new Database(database);
  t.after(() => db.close());
  const userId = db.prepare("SELECT id FROM users WHERE username = 'admin'").get().id;
  const geefToken = () => db.prepare("INSERT INTO oauth_tokens (token_hash, client_id, user_id, site_slug) VALUES (?, 'app', ?, 'admin')")
    .run('h-' + Math.random(), userId);
  const tokens = () => db.prepare('SELECT COUNT(*) AS n FROM oauth_tokens WHERE user_id = ?').get(userId).n;
  geefToken();

  // Wijzigen in /account: de andere sessie en de app eruit, deze blijft.
  const gewijzigd = await form('/account/password', { current: password, new_password: 'tweede-wachtwoord', confirm: 'tweede-wachtwoord' }, telefoon);
  assert.match(gewijzigd.headers.get('location') || '', /success=/, log);
  assert.ok(await binnen(telefoon), 'wie zelf wijzigt blijft ingelogd');
  assert.equal(await binnen(indringer), false, 'de andere sessie is uitgelogd');
  assert.equal(tokens(), 0, 'het app-token is ingetrokken');

  // Resetten via de link: iedereen eruit, ook de sessie die er nog was.
  geefToken();
  const aanvraag = await (await form('/auth/reset-request', { email: 'admin@example.test' })).text();
  const link = aanvraag.match(/href="([^"]*\/auth\/reset\/[0-9a-f]+)"/);
  assert.ok(link, 'de dev-pagina toont de reset-link');
  const reset = await form(new URL(link[1]).pathname, { new_password: 'derde-wachtwoord', confirm: 'derde-wachtwoord' });
  assert.equal(reset.status, 302, log);
  assert.equal(await binnen(telefoon), false, 'na een reset is ook deze sessie weg');
  assert.equal(tokens(), 0);
  assert.ok(await binnen(cookie(await form('/auth/login', { username: 'admin', password: 'derde-wachtwoord' }))));
});
