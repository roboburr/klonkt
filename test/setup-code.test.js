// Het eerste account maakt wie de server beheert, niet wie er het eerst is
// (shaer-jrnb). Tegen de echte server, zoals een bot hem ook treft.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { spawn, spawnSync, execFile } from 'node:child_process';
import { promisify } from 'node:util';
import { once } from 'node:events';
import Database from 'better-sqlite3';

const root = path.resolve(path.dirname(new URL(import.meta.url).pathname), '..');

async function start(t, dir, extra = {}) {
  const vrij = net.createServer().listen(0, '127.0.0.1');
  await once(vrij, 'listening');
  const { port } = vrij.address();
  await new Promise((r) => vrij.close(r));
  const base = `http://127.0.0.1:${port}`;
  const child = spawn(process.execPath, ['src/server.js'], { cwd: root, stdio: ['ignore', 'pipe', 'pipe'], env: {
    ...process.env, NODE_ENV: 'development', NODE_TEST_CONTEXT: '', HOST: '127.0.0.1', PORT: String(port), PUBLIC_BASE_URL: base, KLONKT_MODE: '',
    KLONKT_PREMIUM_ENABLED: '0', KLONKT_SETUP_CODE: '', DOTENV_CONFIG_PATH: path.join(dir, '.env'),
    DATABASE_PATH: path.join(dir, 'db.sqlite'), MEDIA_PATH: path.join(dir, 'media'), AUDIO_PATH: path.join(dir, 'audio'), ...extra,
  } });
  const srv = { base, port, log: '', stop: async () => { if (child.exitCode === null && child.signalCode === null) { child.kill(); await once(child, 'exit'); } } };
  for (const s of [child.stdout, child.stderr]) s.on('data', (d) => { srv.log += d; });
  t.after(srv.stop);
  srv.vraag = (pad, opts) => fetch(base + pad, { redirect: 'manual', signal: AbortSignal.timeout(8000), ...opts });
  srv.stuur = (velden) => srv.vraag('/auth/register', { method: 'POST', body: new URLSearchParams({
    username: 'eigenaar', email: 'e@example.test', password: 'example-password', siteName: 'Echt', ...velden }) });
  for (let i = 0; i < 150 && child.exitCode === null; i++) {
    if (await srv.vraag('/nodeinfo/2.1').catch(() => null)) return srv;
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error('server startte niet: ' + srv.log.slice(-800));
}

test('zonder de code van de server wordt niemand eigenaar', { timeout: 60000 }, async (t) => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'klonkt-code-'));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const bestand = path.join(dir, '.setup-code');
  let s = await start(t, dir);
  const code = /auth\/register\?code=([0-9A-Z-]+)/.exec(s.log)?.[1];
  assert.match(code || '', /^[0-9A-HJKMNP-TV-Z]{4}-[0-9A-HJKMNP-TV-Z]{4}-[0-9A-HJKMNP-TV-Z]{4}$/, s.log);
  assert.equal(fs.readFileSync(bestand, 'utf8').trim(), code);
  assert.equal(fs.statSync(bestand).mode & 0o777, 0o600);

  const leeg = await (await s.vraag('/auth/register')).text();
  assert.match(leeg, /name="setupCode" required/);
  assert.ok(!leeg.includes(code), 'de pagina verklapt de code niet');
  const fout = await (await s.vraag('/auth/register?code=0000-0000-0000')).text();
  assert.match(fout, /name="setupCode" required/);

  // Wat de bot deed: alleen het formulier invullen. En raden, of een lijst sturen.
  const accounts = () => { const db = new Database(path.join(dir, 'db.sqlite'), { readonly: true }); try { return db.prepare('SELECT username, role FROM users').all(); } finally { db.close(); } };
  for (const velden of [{}, { setupCode: '0000-0000-0000' }]) {
    const r = await s.stuur(velden);
    assert.equal(r.status, 403);
    assert.ok(!(await r.text()).includes(code));
  }
  const lijst = await s.vraag('/auth/register', { method: 'POST', headers: { 'content-type': 'application/x-www-form-urlencoded' },
    body: `username=bot&email=b%40b.test&password=example-password&setupCode=${code}&setupCode=${code}` });
  assert.equal(lijst.status, 403);
  assert.deepEqual(accounts(), []);

  // Een herstart maakt geen nieuwe code: de link uit het log blijft goed.
  await s.stop();
  s = await start(t, dir);
  assert.ok(s.log.includes(code), s.log);
  const link = await (await s.vraag('/auth/register?code=' + code)).text();
  assert.match(link, new RegExp(`type="hidden" name="setupCode" value="${code}"`));

  const goed = await s.stuur({ setupCode: ' ' + code.toLowerCase().replaceAll('-', '') + ' ' });
  assert.equal(goed.status, 302, await goed.text());
  assert.deepEqual(accounts(), [{ username: 'eigenaar', role: 'god' }]);
  assert.equal(fs.existsSync(bestand), false, 'de code is op');
  assert.equal((await s.vraag('/auth/register?code=' + code)).headers.get('location'), '/auth/login');
  assert.equal((await s.stuur({ username: 'tweede', setupCode: code })).headers.get('location'), '/auth/login');
  assert.equal(accounts().length, 1);

  await s.stop();
  s = await start(t, dir);
  assert.doesNotMatch(s.log, /auth\/register\?code=/, 'met een account geen code meer');
});

test('KLONKT_SETUP_CODE kies je zelf, maar niet te kort', { timeout: 60000 }, async (t) => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'klonkt-code-'));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const kort = await start(t, dir, { KLONKT_SETUP_CODE: 'abc' });
  assert.match(kort.log, /KLONKT_SETUP_CODE is shorter/);
  assert.equal((await kort.stuur({ setupCode: 'abc' })).status, 403);
  await kort.stop();
  const eigen = await start(t, dir, { KLONKT_SETUP_CODE: 'mijn-eigen-code' });
  assert.equal((await eigen.stuur({ setupCode: 'Mijn Eigen Code' })).status, 302);
});

// Wat install.sh en klonkt-add-instance.sh aan het eind tonen.
const linkScript = (envFile, extra = {}) => promisify(execFile)('bash', [path.join(root, 'scripts/klonkt-setup-link.sh'), envFile], { env: { ...process.env, KLONKT_SETUP_WAIT: '2', ...extra } })
  .then((r) => ({ code: 0, uit: r.stdout.trim() }), (e) => ({ code: e.code, uit: e.stdout.trim(), fout: e.stderr }));

test('de installer eindigt met de link, en zwijgt als er al een account is', { timeout: 60000 }, async (t) => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'klonkt code-'));   // met een spatie
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const s = await start(t, dir);
  const envFile = path.join(dir, 'site.env');
  const schrijf = (meer = '') => fs.writeFileSync(envFile, `NODE_ENV=production\nPORT=${s.port}\nPUBLIC_BASE_URL="https://blog.example.com/"\nDATABASE_PATH=${dir}/db.sqlite\n${meer}`);
  schrijf();
  const code = fs.readFileSync(path.join(dir, '.setup-code'), 'utf8').trim();
  assert.deepEqual(await linkScript(envFile), { code: 0, uit: `https://blog.example.com/auth/register?code=${code}` });
  schrijf('KLONKT_SETUP_CODE=mijn-eigen-code\n');
  const eigen = await linkScript(envFile);
  assert.match(eigen.uit, /own KLONKT_SETUP_CODE/);
  assert.doesNotMatch(eigen.uit, /mijn-eigen-code/, 'een zelfgekozen code komt niet op het scherm');
  // Geen opdracht uit een .env: hij wordt gelezen, niet uitgevoerd.
  schrijf(`X=$(touch ${dir}/uitgevoerd)\nPUBLIC_BASE_URL_OUD=x\n`);
  assert.equal((await linkScript(envFile)).code, 0);
  assert.equal(fs.existsSync(path.join(dir, 'uitgevoerd')), false);

  assert.equal((await s.stuur({ setupCode: code })).status, 302);
  assert.deepEqual([(await linkScript(envFile)).code, (await linkScript(envFile)).uit], [3, '']);
  await s.stop();
  assert.equal((await linkScript(envFile)).code, 1, 'geen server, geen link');

  for (const f of ['install.sh', 'klonkt-add-instance.sh', 'klonkt-setup-link.sh']) {
    const pad = path.join(root, 'scripts', f);
    assert.equal(spawnSync('bash', ['-n', pad]).status, 0, f);
    if (f !== 'klonkt-setup-link.sh') assert.match(fs.readFileSync(pad, 'utf8'), /bash "\$KLONKT_DIR\/scripts\/klonkt-setup-link\.sh"/);
  }
});
