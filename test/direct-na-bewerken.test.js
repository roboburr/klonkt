// Een direct bericht blijft uit de openbare outbox, ook nadat iemand het op het
// web bewerkte en 'alleen voor fans' uitzette (shaer-3y5a, gevonden bij de
// vraag of /media een poort nodig heeft). Tegen de echte server.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import Database from 'better-sqlite3';

test('een vreemde leest een direct bericht nergens, ook niet na bewerken op het web', { timeout: 60000 }, async (t) => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'klonkt-direct-'));
  const vrij = net.createServer().listen(0, '127.0.0.1');
  await once(vrij, 'listening');
  const { port } = vrij.address();
  await new Promise((r) => vrij.close(r));
  const base = `http://127.0.0.1:${port}`;
  let log = '';
  const child = spawn(process.execPath, ['src/server.js'], {
    cwd: path.resolve(path.dirname(new URL(import.meta.url).pathname), '..'), stdio: ['ignore', 'pipe', 'pipe'],
    env: { ...process.env, NODE_ENV: 'development', NODE_TEST_CONTEXT: '', KLONKT_MODE: '', HOST: '127.0.0.1', PORT: String(port), PUBLIC_BASE_URL: base,
      KLONKT_PREMIUM_ENABLED: '0', KLONKT_SETUP_CODE: 'toets-instelcode', DOTENV_CONFIG_PATH: path.join(dir, '.env'),
      DATABASE_PATH: path.join(dir, 'db.sqlite'), MEDIA_PATH: path.join(dir, 'media'), AUDIO_PATH: path.join(dir, 'audio') },
  });
  for (const s of [child.stdout, child.stderr]) s.on('data', (d) => { log += d; });
  let db;
  t.after(async () => {
    db?.close();
    if (child.exitCode === null) { child.kill(); await once(child, 'exit'); }
    fs.rmSync(dir, { recursive: true, force: true });
  });
  const vraag = (pad, opts) => fetch(base + pad, { redirect: 'manual', signal: AbortSignal.timeout(8000), ...opts });
  for (let i = 0; i < 150 && child.exitCode === null; i++) {
    if (await vraag('/nodeinfo/2.1').catch(() => null)) break;
    await new Promise((r) => setTimeout(r, 100));
  }
  const reg = await vraag('/auth/register', { method: 'POST', body: new URLSearchParams({
    username: 'maker', email: 'm@example.test', password: 'example-password', siteName: 'Maker', setupCode: 'toets-instelcode' }) });
  assert.equal(reg.status, 302, log.slice(-500));
  const cookie = reg.headers.get('set-cookie').split(';')[0];
  db = new Database(path.join(dir, 'db.sqlite'));
  db.pragma('busy_timeout = 5000');
  const site = db.prepare('SELECT * FROM sites').get();
  // Zoals ap-c2s.js ze schrijft: fan_only gaat mee met friends en direct.
  const post = db.prepare(`INSERT INTO posts (id, site_id, author_id, slug, title, content, status, fan_only, ap_visibility, pinned, published_at, created_at)
    VALUES (?, ?, ?, ?, '', ?, 'published', ?, ?, 1, '2026-12-20T10:00:00Z', '2026-12-20T10:00:00Z')`);
  post.run('p-open', site.id, site.owner_id, 'open', '<p>voor iedereen</p>', 0, 'public');
  post.run('p-direct', site.id, site.owner_id, 'n-direct', '<p>alleen voor jou</p>', 1, 'direct');
  // Een rij waar het vinkje al af is: de lijst mag er niet op vertrouwen.
  post.run('p-oud', site.id, site.owner_id, 'n-oud', '<p>alleen voor jou, ooit bewerkt</p>', 0, 'direct');

  const vreemde = async () => {
    const ap = { headers: { Accept: 'application/activity+json' } };
    let alles = '';
    for (const p of ['/outbox', '/outbox?page=1', '/featured', '/featured?page=1']) alles += await (await vraag('/ap/users/maker' + p, ap)).text();
    for (const p of ['/', '/archive', '/feed.xml', '/n-direct', '/n-oud']) alles += await (await vraag(p)).text();
    for (const id of ['p-direct', 'p-oud']) assert.equal((await vraag('/ap/notes/' + id, ap)).status, 404);
    return alles;
  };
  const eerst = await vreemde();
  assert.match(eerst, /voor iedereen/, 'de controle: openbare posts staan er wel');
  assert.doesNotMatch(eerst, /alleen voor jou/);

  // Op het web bewerkt, met 'alleen voor fans' uit.
  const na = await vraag('/posts/n-direct/save', { method: 'POST', headers: { cookie }, body: new URLSearchParams({
    title: '', content: '<p>alleen voor jou, bijgewerkt</p>', status: 'published', type: 'post', slug: 'n-direct' }) });
  assert.ok(na.status < 400, `bewerken gaf ${na.status}`);
  const rij = db.prepare("SELECT content, fan_only, ap_visibility FROM posts WHERE id = 'p-direct'").get();
  assert.match(rij.content, /bijgewerkt/, 'de bewerking is echt aangekomen');
  assert.deepEqual([rij.fan_only, rij.ap_visibility], [1, 'direct']);
  assert.doesNotMatch(await vreemde(), /alleen voor jou/);
});
