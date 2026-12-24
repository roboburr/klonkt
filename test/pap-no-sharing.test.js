// Klonkt-PAP krijgt het deeloppervlak nooit (Barts besluit, 24-12-2026): geen
// tracker, geen STUN-poort, geen torrent en geen videokanaal. Ook niet als de
// instelling in een overgezette database al aan stond -- daarom staat hij hier aan.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import dgram from 'node:dgram';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { once } from 'node:events';
import WebSocket from 'ws';

const free = async () => { const s = net.createServer().listen(0, '127.0.0.1'); await once(s, 'listening'); const { port } = s.address(); s.close(); return port; };

test('delen bestaat niet op PAP, wat er ook in de database staat', async (t) => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'klonkt-pap-delen-'));
  const [port, stun] = [await free(), await free()];
  const base = `http://127.0.0.1:${port}`;
  const env = { ...process.env, NODE_ENV: 'development', HOST: '127.0.0.1', PORT: String(port), PUBLIC_BASE_URL: base, VIDEO_STUN_PORT: String(stun), VIDEO_STUN: '',
    DOTENV_CONFIG_PATH: path.join(root, '.env.pap'), DATABASE_PATH: path.join(root, 'pap.sqlite'), MEDIA_PATH: path.join(root, 'media'), AUDIO_PATH: path.join(root, 'audio') };
  const child = spawn(process.execPath, ['-e', `
    process.env.KLONKT_MODE = 'pap';
    const { initializeDatabase } = await import('./src/config/database.js'); initializeDatabase();
    const { setSetting } = await import('./src/services/SettingsService.js'); setSetting('video_sharing', '1');
    const swarm = await import('./src/services/VideoSwarm.js');
    swarm.setSharing(true);
    if (swarm.sharingOn()) throw new Error('delen staat aan');
    await import('./src/server-pap.js');`, '--input-type=module'], { env });
  let log = '';
  child.stdout.on('data', (d) => { log += d; }); child.stderr.on('data', (d) => { log += d; });
  t.after(async () => { if (child.exitCode === null) { child.kill(); await once(child, 'exit'); } fs.rmSync(root, { recursive: true, force: true }); });
  for (let i = 0; i < 200 && child.exitCode === null; i++) {
    if (await fetch(base, { redirect: 'manual' }).catch(() => null)) break;
    await new Promise((r) => setTimeout(r, 50));
  }

  const id = '00000001-0000-4000-8000-000000000000';
  for (const url of [`/media/video/${id}.mp4.torrent`, `/media/video/${id}.mp4.viewers?me=kijker-een`, `/ap/videos/${id}`, '/ap/users/iemand/videos', '/.well-known/webfinger?resource=acct:iemand.video@127.0.0.1']) {
    assert.equal((await fetch(base + url)).status, 404, `${url}\n${log}`);
  }
  const ws = new WebSocket(`${base.replace('http', 'ws')}/tracker`, { origin: base });
  assert.equal(await new Promise((r) => { ws.on('open', () => r('open')); ws.on('error', () => r('dicht')); }), 'dicht');

  // Was de poort bezet, dan luisterde er toch iemand.
  const udp = dgram.createSocket('udp4').bind(stun, '0.0.0.0');
  assert.equal(await new Promise((r) => { udp.on('listening', () => r('vrij')); udp.on('error', () => r('bezet')); }), 'vrij', log);
  udp.close();
});

test('het PAP-composebestand opent alleen de webpoort', () => {
  const ports = fs.readFileSync(new URL('../docker-compose.pap.yml', import.meta.url), 'utf8').split('ports:')[1].split('volumes:')[0];
  assert.deepEqual(ports.match(/^\s+- .*/gm).map((l) => l.trim()), ['- "127.0.0.1:${KLONKT_PAP_HOST_PORT:-3001}:3001"']);
});
