// De reset-aanvraag verraadt niet via de tijd of een adres bestaat (shaer-brtc).
//
// Het antwoord was al hetzelfde voor een bekend en een onbekend adres, maar
// bij een bekend adres wachtte de route eerst op de SMTP-server. Deze test zet
// daarvoor een SMTP-server neer die verbindingen aanneemt en dan zwijgt: wacht
// de route op de mail, dan hangt het verzoek; zo niet, dan komt het antwoord
// meteen en blijkt uit de verbinding dat de mail wel degelijk vertrok.
//
// En het reset-formulier zelf heeft nu een rem.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdtemp, rm } from 'node:fs/promises';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';

async function vrijePoort() {
  const l = net.createServer().listen(0, '127.0.0.1');
  await once(l, 'listening');
  const { port } = l.address();
  await new Promise((r) => l.close(r));
  return port;
}

test('reset-aanvraag: geen wachten op SMTP, en een rem op het formulier', { timeout: 30000 }, async (t) => {
  // Een SMTP-server die aanneemt en zwijgt (geen 220-groet).
  const smtpVerbindingen = [];
  const smtp = net.createServer((s) => { smtpVerbindingen.push(Date.now()); s.on('error', () => {}); });
  smtp.listen(0, '127.0.0.1');
  await once(smtp, 'listening');

  const port = await vrijePoort();
  const root = await mkdtemp(path.join(os.tmpdir(), 'klonkt-reset-timing-'));
  const base = `http://127.0.0.1:${port}`;
  const env = { ...process.env };
  for (const k of Object.keys(env)) if (k.startsWith('SMTP_')) delete env[k];
  const child = spawn(process.execPath, ['src/server-pap.js'], {
    env: {
      ...env,
      NODE_ENV: 'development',
      HOST: '127.0.0.1',
      PORT: String(port),
      PUBLIC_BASE_URL: base,
      KLONKT_SETUP_CODE: 'toets-instelcode',
      DOTENV_CONFIG_PATH: path.join(root, '.env.pap'),
      DATABASE_PATH: path.join(root, 'db.sqlite'),
      MEDIA_PATH: path.join(root, 'media'),
      AUDIO_PATH: path.join(root, 'audio'),
      SMTP_HOST: '127.0.0.1',
      SMTP_PORT: String(smtp.address().port),
      SMTP_USER: 'toets',
      SMTP_PASS: 'toets',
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
    await new Promise((r) => smtp.close(r));
    await rm(root, { recursive: true, force: true });
  });

  const request = (url, opts) => fetch(new URL(url, base), { redirect: 'manual', signal: AbortSignal.timeout(5000), ...opts });
  const form = (url, fields) => request(url, { method: 'POST', body: new URLSearchParams(fields) });
  for (let i = 0; i < 100; i++) {
    if (await request('/').catch(() => null) || child.exitCode !== null) break;
    await new Promise((r) => setTimeout(r, 50));
  }
  await form('/auth/register', { username: 'admin', email: 'admin@example.test', password: 'example-password', siteName: 'Admin', setupCode: 'toets-instelcode' });

  const meet = async (email) => {
    const t0 = Date.now();
    const r = await form('/auth/reset-request', { email });
    await r.text();
    return { status: r.status, ms: Date.now() - t0 };
  };

  const bekend = await meet('admin@example.test');
  assert.equal(bekend.status, 200, log);
  assert.ok(bekend.ms < 2000, `een bekend adres wacht niet op de mailserver (${bekend.ms} ms)`);
  for (let i = 0; i < 40 && !smtpVerbindingen.length; i++) await new Promise((r) => setTimeout(r, 50));
  assert.equal(smtpVerbindingen.length, 1, 'en de mail vertrok wel degelijk');

  const onbekend = await meet('niemand@example.test');
  assert.equal(onbekend.status, 200);
  assert.equal(smtpVerbindingen.length, 1, 'voor een onbekend adres gaat er niets uit');

  // De rem op POST /auth/reset/:token: tien pogingen, dan 429.
  for (let i = 0; i < 10; i++) assert.equal((await form('/auth/reset/' + 'ab'.repeat(32), { new_password: 'x'.repeat(8), confirm: 'x'.repeat(8) })).status, 200);
  const elfde = await form('/auth/reset/' + 'ab'.repeat(32), { new_password: 'x'.repeat(8), confirm: 'x'.repeat(8) });
  assert.equal(elfde.status, 429);
  assert.match(await elfde.text(), /Te veel pogingen/);
});
