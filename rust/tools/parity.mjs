#!/usr/bin/env node
// Leg de Rust-server naast de Node-server: dezelfde database, dezelfde verzoeken,
// en dan status, headers en body vergelijken.
//
// Een big-bang-herschrijving is pas klaar als hij hetzelfde antwoordt als wat
// hij vervangt. De Rust-toetsen leggen vast wat we denken dat Node doet; dit
// script vraagt het Node zelf, met de echte src/server.js en al zijn middleware
// (helmet, rate limit, ETag), op een database die initializeDatabase() maakt.
// Elke overgezette route krijgt hier zijn gevallen bij.
//
// Gebruik, vanuit de wortel van de repo (node_modules moet er zijn):
//   cargo build --manifest-path rust/Cargo.toml
//   node rust/tools/parity.mjs [pad/naar/klonkt-binary]
//
// PARITY_TMP kiest de map voor de tijdelijke databases (standaard de tmp van het
// systeem), PARITY_KEEP=1 laat ze staan.

import { spawn } from 'node:child_process';
import fs from 'node:fs';
import http from 'node:http';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const binary = path.resolve(process.argv[2] || path.join(root, 'rust/target/debug/klonkt'));
if (!fs.existsSync(binary)) {
  console.error(`Geen Rust-binary op ${binary}. Eerst: cargo build --manifest-path rust/Cargo.toml`);
  process.exit(2);
}
const work = fs.mkdtempSync(path.join(process.env.PARITY_TMP || os.tmpdir(), 'klonkt-parity-'));

// ── De database ──────────────────────────────────────────────────────
//
// Eén keer het schema via Node zelf, daarna per profiel een kopie met zijn
// eigen rijen. database.js is een singleton op DATABASE_PATH, dus het schema
// komt in deze processen maar één keer tot stand; de kopieën bewerken we met
// better-sqlite3 rechtstreeks.

const basis = path.join(work, 'basis.sqlite');
process.env.DATABASE_PATH = basis;
{
  const stil = console.log; console.log = () => {};
  const dbMod = await import(path.join(root, 'src/config/database.js'));
  dbMod.initializeDatabase();
  dbMod.default.close();
  console.log = stil;
}
const Database = (await import(path.join(root, 'node_modules/better-sqlite3/lib/index.js'))).default;
const I = await import(path.join(root, 'src/services/IdentityProof.js'));

const seedOf = (n) => Buffer.alloc(32, n);
const didOf = (n) => I.didKeyFromPublicKey(I.publicKeyFromSeed(seedOf(n)));
function verklaring(n, actor) {
  const did = didOf(n);
  const doc = { '@context': I.STATEMENT_CONTEXT, type: 'VerifiableIdentityStatement', subject: did, alsoKnownAs: actor };
  return I.signEddsaJcs2022(doc, seedOf(n), { created: '2026-10-24T10:00:00Z', verificationMethod: did, proofPurpose: 'assertionMethod' });
}

/** Een Klonkt met een hoofdsite, een tweede, een besloten, sleutels en posts. */
function vul(file, base, extra = () => {}) {
  fs.copyFileSync(basis, file);
  const db = new Database(file);
  const actor = (slug) => `${base}/ap/users/${slug}`;
  db.prepare('INSERT INTO users (id, username, email, password_hash, role) VALUES (?,?,?,?,?)').run('u1', 'u1', 'u1@t', 'x', 'god');
  db.prepare('INSERT INTO users (id, username, email, password_hash, role, pap_suspended_at) VALUES (?,?,?,?,?,?)')
    .run('u2', 'u2', 'u2@t', 'x', 'member', '2026-12-01T00:00:00Z');
  const site = (id, slug, owner, { primary = 0, isPublic = 1, created, proofs = null } = {}) => db.prepare(
    'INSERT INTO sites (id, slug, title, owner_id, is_primary, is_public, created_at, identity_proofs) VALUES (?,?,?,?,?,?,?,?)',
  ).run(id, slug, slug, owner, primary, isPublic, created, proofs && JSON.stringify(proofs));
  site('s1', 'kid', 'u1', { primary: 1, created: '2026-01-01 00:00:00', proofs: [verklaring(7, actor('kid'))] });
  site('s2', 'oma', 'u1', { created: '2026-06-01 00:00:00', proofs: [verklaring(7, actor('oma')), { kapot: true }, 5] });
  site('s3', 'besloten', 'u1', { isPublic: 0, created: '2026-06-02 00:00:00', proofs: [verklaring(9, actor('besloten'))] });
  site('s4', 'leent', 'u1', { created: '2026-06-03 00:00:00', proofs: [verklaring(7, actor('kid'))] });
  site('s5', 'geschorst', 'u2', { created: '2026-06-04 00:00:00' });
  site('s6', 'met spatie', 'u1', { created: '2026-06-05 00:00:00' });
  const post = db.prepare('INSERT INTO posts (id, site_id, author_id, slug, title, status) VALUES (?,?,?,?,?,?)');
  post.run('p1', 's1', 'u1', 'een', 'Een', 'published');
  post.run('p2', 's1', 'u1', 'twee', 'Twee', 'draft');
  post.run('p3', 's5', 'u2', 'drie', 'Drie', 'published');
  extra(db);
  db.close();
}

// ── De verzoeken ─────────────────────────────────────────────────────

function wfCases(host) {
  const wf = (resource) => `/.well-known/webfinger?resource=${encodeURIComponent(resource)}`;
  return [
    '/.well-known/host-meta',
    '/.well-known/host-meta.json',
    '/.well-known/nodeinfo',
    '/nodeinfo/2.1',
    '/nodeinfo/2.1/',
    '//.well-known/nodeinfo',
    wf(`acct:kid@${host}`),
    wf(`acct:oma@${host}`),
    wf(`oma@${host}`),
    wf(`@oma@${host}`),
    wf(`  acct:oma@${host}\n`),
    wf(`acct:${host}@${host}`),
    wf(`acct:met spatie@${host}`),
    wf(`acct:nobody@${host}`),
    wf(`acct:besloten@${host}`),
    wf(`acct:geschorst@${host}`),
    wf('acct:elders.example@elders.example'),
    wf(`https://${host}/ap/users/kid`),
    wf(`https://${host}/`),
    wf(`http://${host}`),
    wf(`https://${host}/?x=1`),
    wf('kaas'),
    wf(''),
    '/.well-known/webfinger',
    `/.well-known/webfinger?resource=acct:kid@${host}&resource=x`,
    wf(didOf(7)),
    wf(didOf(9)),
    wf(didOf(1)),
    wf('did:key:zNietBase58!!'),
    { path: '/.well-known/nodeinfo', conditional: true },
    { path: wf(`acct:kid@${host}`), conditional: true },
    { path: '/nodeinfo/2.1', method: 'HEAD' },
    // Een andere methode op een bestaand pad: Express kent geen 405. OPTIONS
    // krijgt een automatisch antwoord met Allow, de rest valt door naar de 404
    // (de shell-pagina, dus alleen de status).
    { path: '/.well-known/nodeinfo', method: 'OPTIONS' },
    { path: wf(`acct:kid@${host}`), method: 'OPTIONS' },
    { path: '/nodeinfo/2.1', method: 'POST', statusOnly: true },
    { path: '/.well-known/webfinger', method: 'PUT', statusOnly: true },
  ];
}

const profielen = [
  {
    naam: 'ontwikkeling, basis uit het verzoek',
    env: {},
    host: 'klonkt.test',
    base: 'http://klonkt.test',
    cases: wfCases('klonkt.test'),
  },
  {
    naam: 'productie achter een proxy',
    env: { NODE_ENV: 'production', PUBLIC_BASE_URL: 'https://test.example/' },
    host: 'test.example',
    base: 'https://test.example',
    headers: { 'x-forwarded-proto': 'https', 'x-forwarded-for': '203.0.113.7' },
    cases: wfCases('test.example'),
  },
  {
    naam: 'PAP',
    env: { KLONKT_MODE: 'pap', PUBLIC_BASE_URL: 'https://pap.example' },
    host: 'pap.example',
    base: 'https://pap.example',
    cases: wfCases('pap.example'),
  },
  {
    naam: 'federatie uit',
    env: {},
    host: 'klonkt.test',
    base: 'http://klonkt.test',
    extra: (db) => db.prepare("INSERT INTO app_settings (key, value) VALUES ('ap_enabled', '0')").run(),
    // De 404 van Node is de shell-pagina, die nog niet in Rust staat: hier telt
    // alleen dat de route weg is.
    cases: ['/.well-known/nodeinfo', '/nodeinfo/2.1', '/.well-known/webfinger?resource=acct:kid@klonkt.test']
      .map((p) => ({ path: p, statusOnly: true })),
  },
];

// ── Servers ──────────────────────────────────────────────────────────

function vrijePoort() {
  return new Promise((resolve, reject) => {
    const s = net.createServer();
    s.once('error', reject);
    s.listen(0, '127.0.0.1', () => { const { port } = s.address(); s.close(() => resolve(port)); });
  });
}

function vraag(port, { method = 'GET', path: p, headers = {} }) {
  return new Promise((resolve, reject) => {
    const req = http.request({ host: '127.0.0.1', port, method, path: p, headers, agent: false }, (res) => {
      const chunks = [];
      res.on('data', (c) => chunks.push(c));
      res.on('end', () => resolve({ status: res.statusCode, headers: res.headers, body: Buffer.concat(chunks).toString('utf8') }));
    });
    req.on('error', reject);
    req.end();
  });
}

async function start(naam, cmd, args, env) {
  const port = await vrijePoort();
  const log = [];
  const child = spawn(cmd, args, { cwd: work, env: { ...env, PORT: String(port) }, stdio: ['ignore', 'pipe', 'pipe'] });
  child.stdout.on('data', (d) => log.push(d));
  child.stderr.on('data', (d) => log.push(d));
  let gestopt = null;
  child.once('exit', (code) => { gestopt = code; });
  const tot = Date.now() + 30_000;
  for (;;) {
    if (gestopt !== null) throw new Error(`${naam} stopte (${gestopt}):\n${Buffer.concat(log)}`);
    // Een pad buiten de rate limit, zodat de tellers van beide servers gelijk beginnen.
    try { await vraag(port, { path: '/parity-klaar', headers: { host: 'klonkt.test' } }); break; } catch { /* nog niet */ }
    if (Date.now() > tot) { child.kill(); throw new Error(`${naam} kwam niet op:\n${Buffer.concat(log)}`); }
    await new Promise((r) => setTimeout(r, 150));
  }
  return { port, stop: () => new Promise((r) => { child.once('exit', r); child.kill('SIGTERM'); }) };
}

// ── Vergelijken ──────────────────────────────────────────────────────

// Tijd en verbinding, niet het antwoord. RateLimit-Reset en Retry-After hangen
// aan de klok; die moeten er bij beide zijn, de waarde mag een seconde schelen.
const NEGEER = new Set(['date', 'connection', 'keep-alive', 'transfer-encoding']);
const KLOK = new Set(['ratelimit-reset', 'retry-after']);
const normaal = (name, v) => (name === 'content-security-policy' ? String(v).replace(/'nonce-[^']+'/, "'nonce-…'") : String(v));

function verschillen(a, b, statusOnly) {
  const uit = [];
  if (a.status !== b.status) uit.push(`status: node ${a.status}, rust ${b.status}`);
  if (statusOnly) return uit;
  const namen = new Set([...Object.keys(a.headers), ...Object.keys(b.headers)]);
  for (const n of [...namen].sort()) {
    if (NEGEER.has(n)) continue;
    const [x, y] = [a.headers[n], b.headers[n]];
    if (KLOK.has(n)) {
      if ((x === undefined) !== (y === undefined) || Math.abs(Number(x) - Number(y)) > 1) uit.push(`${n}: node ${x}, rust ${y}`);
      continue;
    }
    if (x === undefined || y === undefined || normaal(n, x) !== normaal(n, y)) uit.push(`${n}: node ${x ?? '(geen)'}, rust ${y ?? '(geen)'}`);
  }
  if (a.body !== b.body) uit.push(`body:\n      node ${JSON.stringify(a.body)}\n      rust ${JSON.stringify(b.body)}`);
  return uit;
}

const basisEnv = {
  PATH: process.env.PATH,
  HOME: process.env.HOME,
  HOST: '127.0.0.1',
  SESSION_SECRET: 'p'.repeat(64),
  MEDIA_PATH: path.join(work, 'media'),
  AUDIO_PATH: path.join(work, 'audio'),
  RUST_LOG: 'warn',
};

let fouten = 0;
let getoetst = 0;
try {
  for (const [i, p] of profielen.entries()) {
    const db = path.join(work, `profiel-${i}.sqlite`);
    vul(db, p.base, p.extra);
    const env = { ...basisEnv, DATABASE_PATH: db, ...p.env };
    const node = await start('node', process.execPath, [path.join(root, 'src/server.js')], env);
    const rust = await start('rust', binary, [], env);
    console.log(`\n${p.naam}`);
    try {
      for (const c of p.cases) {
        const geval = typeof c === 'string' ? { path: c } : c;
        const headers = { host: p.host, ...(p.headers || {}) };
        const verzoek = { method: geval.method || 'GET', path: geval.path, headers };
        let [a, b] = await Promise.all([vraag(node.port, verzoek), vraag(rust.port, verzoek)]);
        let label = `${verzoek.method} ${geval.path}`;
        let uit = verschillen(a, b, geval.statusOnly);
        if (geval.conditional && !uit.length) {
          // Nog eens, met de ETag die elke server zelf gaf.
          [a, b] = await Promise.all([
            vraag(node.port, { ...verzoek, headers: { ...headers, 'if-none-match': a.headers.etag } }),
            vraag(rust.port, { ...verzoek, headers: { ...headers, 'if-none-match': b.headers.etag } }),
          ]);
          label += ' (If-None-Match)';
          uit = verschillen(a, b, false);
          if (a.status !== 304) uit.push(`verwacht 304, kreeg ${a.status}`);
        }
        getoetst++;
        if (uit.length) {
          fouten++;
          console.log(`  ✗ ${label} → ${a.status}`);
          for (const r of uit) console.log(`      ${r}`);
        } else {
          console.log(`  ✓ ${label} → ${a.status}`);
        }
      }
    } finally {
      await Promise.all([node.stop(), rust.stop()]);
    }
  }
} finally {
  if (process.env.PARITY_KEEP !== '1') fs.rmSync(work, { recursive: true, force: true });
  else console.log(`\n(databases staan in ${work})`);
}

console.log(`\n${getoetst - fouten}/${getoetst} gelijk${fouten ? `, ${fouten} verschillend` : ''}`);
process.exit(fouten ? 1 : 0);
