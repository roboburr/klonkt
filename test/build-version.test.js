import { test } from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { readBuildRevision } from '../src/services/BuildVersion.js';

test('de getoonde versie volgt HEAD in een checkout en het versiebestand in een pakket', t => {
  const dir = mkdtempSync(join(tmpdir(), 'klonkt-version-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const stale = '1'.repeat(40);
  writeFileSync(join(dir, '.klonkt-version'), stale + '\n');
  assert.equal(readBuildRevision(dir), stale);
  const git = (...args) => execFileSync('git', args, { cwd: dir, encoding: 'utf8' }).trim();
  git('init', '-q');
  git('-c', 'user.name=Test', '-c', 'user.email=test@example.test', 'commit', '-qm', 'Test', '--allow-empty');
  assert.equal(readBuildRevision(dir), git('rev-parse', 'HEAD'));
});
