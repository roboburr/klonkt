import { test } from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const generator = fileURLToPath(new URL('../scripts/klonkt-refresh-updater.sh', import.meta.url));

function fixture(t, { split = false } = {}) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'klonkt-updater-'));
  t.after(() => fs.rmSync(root, { force: true, recursive: true }));
  const bin = path.join(root, 'bin');
  const source = path.join(root, 'source');
  const app = path.join(root, "Klonkt's checkout");
  const data = path.join(root, 'instances');
  const modules = path.join(app, 'node_modules');
  const log = path.join(root, 'log');
  const updater = path.join(root, 'klonkt-update');
  const env = {
    ...process.env,
    PATH: bin + path.delimiter + process.env.PATH,
    KLONKT_BRANCH: 'main',
    KLONKT_DIR: app,
    KLONKT_USER: 'klonkt',
    KLONKT_DATA_ROOT: data,
    KLONKT_TEST_LOG: log,
    KLONKT_TEST_FAIL_NPM: '0',
    KLONKT_TEST_EMPTY_NPM: '0',
  };
  fs.mkdirSync(bin);
  if (split) {
    for (const slug of ['blog', 'music']) {
      const dir = path.join(data, slug);
      fs.mkdirSync(dir, { recursive: true });
      fs.writeFileSync(path.join(dir, '.env'), 'PORT=3000\n');
    }
  }
  function stub(name, script) {
    fs.writeFileSync(path.join(bin, name), '#!/usr/bin/env bash\nset -euo pipefail\n' + script, { mode: 0o755 });
  }
  stub('runuser', 'test "$1" = -u && test "$3" = --\necho "$2" >> "$KLONKT_TEST_LOG.users"\nshift 3\nexec "$@"\n');
  stub('systemctl', 'printf "%s\n" "$*" >> "$KLONKT_TEST_LOG"\n[ "${KLONKT_TEST_FAIL_RESTART:-0}" = 0 ]\n');
  stub('npm', `
test "$1" = --prefix && test "$3" = ci && test "$4" = --omit=dev
prefix=$2
version=$(cd "$prefix" && node -p 'require("./package-lock.json").packages["node_modules/better-sqlite3"].version')
echo "npm $version" >> "$KLONKT_TEST_LOG"
module="$prefix/node_modules/better-sqlite3"
mkdir -p "$module"
# Zo liet npm het op 9 december 2026 achter: exit 0, en een lege modulemap.
[ "$KLONKT_TEST_EMPTY_NPM" = 0 ] || exit 0
printf '{"version":"%s"}\n' "$version" > "$module/package.json"
[ "$KLONKT_TEST_FAIL_NPM" = 0 ] || exit 17
echo 'module.exports = class { prepare() { return { get() {} }; } close() {} };' > "$module/index.js"
`);
  function git(cwd, ...args) {
    return execFileSync('git', ['-C', cwd, ...args], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] }).trim();
  }
  function release(version, appVersion = '1.8.0') {
    if (version) {
      const packageJson = { name: 'klonkt', version: appVersion, dependencies: { 'better-sqlite3': version } };
      fs.writeFileSync(path.join(source, 'package.json'), JSON.stringify(packageJson));
      fs.writeFileSync(path.join(source, 'package-lock.json'), JSON.stringify({
        lockfileVersion: 3, packages: { '': packageJson, 'node_modules/better-sqlite3': { version } },
      }));
    }
    fs.appendFileSync(path.join(source, 'server.js'), '// nieuwe release\n');
    git(source, 'add', '.');
    git(source, '-c', 'user.name=Klonkt Test', '-c', 'user.email=test@example.test', 'commit', '-qm', 'Release');
    return git(source, 'rev-parse', 'HEAD');
  }
  fs.mkdirSync(source);
  git(source, 'init', '-qb', 'main');
  release('11.10.0');
  git(root, 'clone', '-q', source, app);
  fs.writeFileSync(updater, execFileSync('bash', [generator, '--print'], { env }));
  return {
    release, modules, source, app,
    git: (cwd, ...args) => git(cwd, ...args),
    regenerate(options = {}) {
      fs.writeFileSync(updater, execFileSync('bash', [generator, '--print'], { env: { ...env, ...options } }));
      return fs.readFileSync(updater, 'utf8');
    },
    users() { return [...new Set(fs.readFileSync(log + '.users', 'utf8').trim().split('\n'))]; },
    run(options = {}) {
      return spawnSync('bash', [updater], { env: { ...env, ...options }, encoding: 'utf8', timeout: 15000 });
    },
    pull() { git(app, 'pull', '--ff-only', 'origin', 'main'); },
    head() { return git(app, 'rev-parse', 'HEAD'); },
    version() { return JSON.parse(fs.readFileSync(path.join(modules, 'better-sqlite3/package.json'))).version; },
    calls() { return fs.readFileSync(log, 'utf8').trim().split('\n'); },
    stages() { return fs.readdirSync(app).filter(name => name.startsWith('.klonkt-deps.')); },
  };
}

function succeeded(result) {
  assert.equal(result.status, 0, result.error?.message || result.stderr);
}

test('repareert oude dependencies nadat de code al handmatig is opgehaald', t => {
  const f = fixture(t);
  succeeded(f.run());
  const target = f.release('12.11.1');
  f.pull();
  assert.equal(f.head(), target);
  assert.equal(f.version(), '11.10.0');
  succeeded(f.run());
  assert.equal(f.version(), '12.11.1');
  assert.match(f.run().stdout, /already up to date/);
  assert.deepEqual(f.calls(), ['npm 11.10.0', 'restart klonkt', 'npm 12.11.1', 'restart klonkt']);
});

test('mislukte npm ci laat de oude checkout en modules bruikbaar voor de volgende poging', t => {
  const f = fixture(t);
  succeeded(f.run());
  const old = f.head();
  const target = f.release('12.11.1');
  const failed = f.run({ KLONKT_TEST_FAIL_NPM: '1' });
  assert.equal(failed.status, 1, failed.stderr);
  assert.match(failed.stderr, /Dependency installation failed/);
  assert.equal(f.head(), old);
  assert.equal(f.version(), '11.10.0');
  assert.deepEqual(f.stages(), []);
  assert.deepEqual(f.calls(), ['npm 11.10.0', 'restart klonkt', 'npm 12.11.1']);
  succeeded(f.run());
  assert.equal(f.head(), target);
  assert.equal(f.version(), '12.11.1');
});

// De tijdelijke map ligt binnen de checkout. Een gewone require zoekt daar
// omhoog en vindt dan de OUDE, werkende module. Bij dezelfde better-sqlite3-
// versie (alleen het versienummer van de app veranderde, zoals bij 2.0.0) klopte
// ook de versievergelijking, dus een lege nieuwe module werd goedgekeurd en na
// de wissel startte de site niet meer.
test('npm ci met exit 0 maar een lege module wordt niet goedgekeurd', t => {
  const f = fixture(t);
  succeeded(f.run());
  const old = f.head();
  const target = f.release('11.10.0', '2.0.0');
  const failed = f.run({ KLONKT_TEST_EMPTY_NPM: '1' });
  assert.equal(failed.status, 1, failed.stderr);
  assert.match(failed.stderr, /Dependency installation failed/);
  assert.equal(f.head(), old);
  assert.equal(f.version(), '11.10.0');
  assert.ok(fs.existsSync(path.join(f.modules, 'better-sqlite3/index.js')), 'de oude module staat er nog');
  assert.deepEqual(f.stages(), []);
  assert.deepEqual(f.calls(), ['npm 11.10.0', 'restart klonkt', 'npm 11.10.0']);
  succeeded(f.run());
  assert.equal(f.head(), target);
  assert.equal(f.version(), '11.10.0');
});

test('een code-update herinstalleert niets en probeert een mislukte restart opnieuw', t => {
  const f = fixture(t, { split: true });
  succeeded(f.run());
  const target = f.release();
  assert.equal(f.run({ KLONKT_TEST_FAIL_RESTART: '1' }).status, 1);
  assert.equal(f.head(), target);
  succeeded(f.run());
  assert.deepEqual(f.calls(), [
    'npm 11.10.0', 'restart klonkt@blog klonkt@music',
    'restart klonkt@blog klonkt@music', 'restart klonkt@blog klonkt@music',
  ]);
});

test('repareert een onbruikbare SQLite-module ook bij een passende lockfile', t => {
  const f = fixture(t);
  succeeded(f.run());
  fs.writeFileSync(path.join(f.modules, 'better-sqlite3/index.js'), 'throw new Error("Cannot load native module");');
  assert.equal(f.run({ KLONKT_TEST_FAIL_RESTART: '1' }).status, 1);
  succeeded(f.run());
  assert.deepEqual(f.calls(), [
    'npm 11.10.0', 'restart klonkt', 'npm 11.10.0', 'restart klonkt', 'restart klonkt',
  ]);
});

// Op de VPS komt main van pruts, niet van GitHub-origin. Een updater die
// origin haalde, zette pruts-commits die nog niet op GitHub staan terug.
test('haalt op bij de remote waar de branch zelf naar kijkt', t => {
  const f = fixture(t);
  const mirror = path.join(path.dirname(f.source), 'mirror');
  f.git(path.dirname(f.source), 'clone', '-q', f.source, mirror);
  f.git(f.app, 'remote', 'add', 'pruts', mirror);
  f.git(f.app, 'fetch', '-q', 'pruts');
  f.git(f.app, 'branch', '-q', '-u', 'pruts/main', 'main');
  fs.appendFileSync(path.join(mirror, 'server.js'), '// alleen op pruts\n');
  f.git(mirror, '-c', 'user.name=Klonkt Test', '-c', 'user.email=test@example.test', 'commit', '-qam', 'Pruts');
  const pruts = f.git(mirror, 'rev-parse', 'HEAD');
  f.release();   // origin beweegt ook, en mag NIET winnen
  assert.match(f.regenerate(), /^REMOTE=pruts$/m);
  succeeded(f.run());
  assert.equal(f.head(), pruts);
});

// De app-gebruiker mag zijn eigen code niet schrijven; git en npm draaien als
// de eigenaar van de checkout.
test('draait git en npm als de eigenaar van de code, niet als de app', t => {
  const f = fixture(t);
  assert.match(f.regenerate({ KLONKT_DEPLOY_USER: 'klonkt-deploy' }), /^CODE_USER=klonkt-deploy$/m);
  succeeded(f.run());
  assert.deepEqual(f.users(), ['klonkt-deploy']);
});
