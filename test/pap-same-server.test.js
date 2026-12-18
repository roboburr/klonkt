// Twee mensen op een echte Klonkt-PAP, over HTTP (shaer-wy1c): Kid antwoordt op
// een post van Oma met zijn app-token, en Oma leest haar inbox met het hare. De
// lus ertussen ondertekent en wordt nagekeken (shaer-3pa); er is geen testgreep
// die de controle overslaat.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createHash, randomBytes } from 'node:crypto';
import { once } from 'node:events';
import { mkdtemp, rm } from 'node:fs/promises';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import Database from 'better-sqlite3';

const PUBLIC = 'https://www.w3.org/ns/activitystreams#Public';
const AP = 'application/activity+json';

test('op één PAP-server komt een antwoord aan, met bewerking en verwijdering', { timeout: 20000 }, async (t) => {
  const vrij = net.createServer().listen(0, '127.0.0.1');
  await once(vrij, 'listening');
  const { port } = vrij.address();
  await new Promise((r) => vrij.close(r));
  const root = await mkdtemp(path.join(os.tmpdir(), 'klonkt-pap-samen-'));
  const base = `http://127.0.0.1:${port}`;
  const database = path.join(root, 'db.sqlite');
  const child = spawn(process.execPath, ['src/server-pap.js'], { env: {
    ...process.env, NODE_ENV: 'development', HOST: '127.0.0.1', PORT: String(port), PUBLIC_BASE_URL: base,
    DOTENV_CONFIG_PATH: path.join(root, '.env.pap'), DATABASE_PATH: database,
    MEDIA_PATH: path.join(root, 'media'), AUDIO_PATH: path.join(root, 'audio'), KLONKT_SIGNER_GUARD: 'enforce',
  } });
  let log = '';
  child.stdout.on('data', (d) => { log += d; });
  child.stderr.on('data', (d) => { log += d; });
  t.after(async () => {
    if (child.exitCode === null && child.signalCode === null) { const klaar = once(child, 'exit'); child.kill(); await klaar; }
    await rm(root, { recursive: true, force: true });
  });
  let op = null;
  for (let i = 0; i < 100 && !op && child.exitCode === null; i++) {
    op = await fetch(base, { redirect: 'manual' }).catch(() => null);
    if (!op) await new Promise((r) => setTimeout(r, 50));
  }
  assert.ok(op, log);

  const db = new Database(database);
  const tokens = {};
  for (const n of ['oma', 'kid', 'opa']) {
    db.prepare("INSERT INTO users (id, username, email, password_hash, role, pap_status) VALUES (?, ?, ?, 'x', 'user', 'approved')").run(n, n, `${n}@example.test`);
    db.prepare('INSERT INTO sites (id, slug, title, owner_id) VALUES (?, ?, ?, ?)').run(`s-${n}`, n, `Site van ${n}`, n);
    tokens[n] = randomBytes(24).toString('base64url');
    db.prepare("INSERT INTO oauth_tokens (token_hash, client_id, user_id, site_slug, scope) VALUES (?, 'toets', ?, ?, 'c2s')").run(createHash('sha256').update(tokens[n]).digest('base64url'), n, n);
  }
  const stuur = async (n, activity) => {
    const r = await fetch(`${base}/ap/users/${n}/outbox`, { method: 'POST', headers: { 'Content-Type': AP, Authorization: `Bearer ${tokens[n]}` }, body: JSON.stringify({ '@context': 'https://www.w3.org/ns/activitystreams', ...activity }) });
    assert.ok(r.ok, `${n} ${activity.type}: ${r.status} ${await r.clone().text()}\n${log}`);
    return r.headers.get('location');
  };
  const inbox = async (n) => {
    const r = await fetch(`${base}/ap/users/${n}/inbox`, { headers: { Accept: AP, Authorization: `Bearer ${tokens[n]}` } });
    assert.equal(r.status, 200);
    const d = await r.json();
    return (d.orderedItems || d.first?.orderedItems || []).map((i) => i.object).filter((o) => o && typeof o === 'object');
  };
  const van = (n) => ({ to: [`${base}/ap/users/${n}/followers`], cc: [PUBLIC] });
  const schrijver = (o) => (typeof o.attributedTo === 'string' ? o.attributedTo : o.attributedTo?.id);

  await stuur('oma', { type: 'Create', object: { type: 'Note', content: '<p>Taart gebakken</p>', ...van('oma') } });
  const post = db.prepare("SELECT id FROM posts WHERE site_id = 's-oma'").get().id;
  const antwoord = await stuur('kid', { type: 'Create', object: {
    type: 'Note', inReplyTo: `${base}/ap/notes/${post}`, content: '<p>Bewaar je een stuk?</p>', ...van('kid'),
    tag: [{ type: 'Mention', href: `${base}/ap/users/oma` }, { type: 'Mention', href: `${base}/ap/users/opa` }],
  } });

  const bij = async (n) => (await inbox(n)).filter((o) => o.id === antwoord);
  const [o] = await bij('oma');
  assert.ok(o, `oma kreeg het niet\n${log}`);
  assert.match(o.content, /Bewaar je een stuk/);
  assert.equal(schrijver(o), `${base}/ap/users/kid`);
  assert.equal((await bij('opa')).length, 1, 'opa werd genoemd');
  assert.ok(!/REJECTED/.test(log), log);

  await stuur('kid', { type: 'Update', object: { id: antwoord, type: 'Note', content: '<p>Bewaar je twee stukken?</p>' } });
  assert.match((await bij('oma'))[0].content, /twee stukken/);
  assert.match((await bij('opa'))[0].content, /twee stukken/);

  await stuur('kid', { type: 'Delete', object: antwoord });
  assert.equal((await bij('oma')).length, 0);
  assert.equal((await bij('opa')).length, 0);
  db.close();
});
