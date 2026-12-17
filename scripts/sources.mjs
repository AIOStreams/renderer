// Checks out the sources we patch into sources/, at the commits below, with patches/ applied.
import { execFileSync } from 'node:child_process';
import { existsSync, rmSync } from 'node:fs';
import { join } from 'node:path';

const root = join(import.meta.dirname, '..');
const SOURCES = {
  blitz: ['https://github.com/DioxusLabs/blitz', '65464e988936bcda2441eec9c28d488c793279eb'],
  anyrender: ['https://github.com/DioxusLabs/anyrender', '3e5f61e016caf7126a4a20141fa3410727d5f685'],
  stylo: ['https://github.com/servo/stylo', 'f8f9c17694db43ca9fa87c167ff2b0e482ddc846'],
};

for (const [name, [url, commit]] of Object.entries(SOURCES)) {
  const dir = join(root, 'sources', name);
  const git = (...args) => execFileSync('git', ['-C', dir, ...args], { stdio: 'inherit' });
  if (existsSync(dir)) {
    if (!process.argv.includes('--again')) {
      console.log(`${name}: already there, --again replaces it`);
      continue;
    }
    rmSync(dir, { recursive: true, force: true });
  }
  execFileSync('git', ['init', '-q', dir], { stdio: 'inherit' });
  git('config', 'core.autocrlf', 'false');
  git('fetch', '-q', '--depth', '1', url, commit);
  git('checkout', '-q', 'FETCH_HEAD');
  git('apply', '--whitespace=nowarn', join(root, 'patches', `${name}.patch`));
}