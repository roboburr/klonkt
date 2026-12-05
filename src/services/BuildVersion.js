import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const appDir = fileURLToPath(new URL('../..', import.meta.url));

export function readBuildRevision(root = appDir) {
  const hash = value => /^[a-f0-9]{7,64}$/i.test(value) ? value : null;
  // Een checkout is gezaghebbend. Een uitgepakt pakket draagt de hash in het versiebestand.
  if (fs.existsSync(path.join(root, '.git'))) {
    try {
      return hash(execFileSync('git', ['rev-parse', '--verify', 'HEAD'], {
        cwd: root, encoding: 'utf8', timeout: 2000, stdio: ['ignore', 'pipe', 'ignore'],
      }).trim());
    } catch { return null; }
  }
  try { return hash(fs.readFileSync(path.join(root, '.klonkt-version'), 'utf8').trim()); }
  catch { return null; }
}

// Leg de versie vast bij opstarten, tegelijk met de code die dit proces uitvoert.
export const buildRevision = readBuildRevision();
