// Checks out the sources we patch into sources/, at the commits and releases below, with patches/ applied.
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

const root = join(import.meta.dirname, '..');
const SOURCES = {
  blitz: ['https://github.com/DioxusLabs/blitz', '65464e988936bcda2441eec9c28d488c793279eb'],
  anyrender: ['https://github.com/DioxusLabs/anyrender', '3e5f61e016caf7126a4a20141fa3410727d5f685'],
  stylo: ['https://github.com/servo/stylo', 'f8f9c17694db43ca9fa87c167ff2b0e482ddc846'],
};
// As published, with the SHA-256 Cargo.lock holds: the commits they were released from aren't in their repository.
const CRATES = {
  'zune-core': ['0.5.5', '3514e5fd6f1c692bc739bae3db0800e91556c305919b06c4d757f69be1da4453'],
  'zune-jpeg': ['0.5.17', '6eb1cee40a2340f6da285a47e41ff72a40a3a62b23ded56a1612683014489165'],
};

function place(name) {
  const dir = join(root, 'sources', name);
  if (existsSync(dir)) {
    if (!process.argv.includes('--again')) {
      console.log(`${name}: already there, --again replaces it`);
      return null;
    }
    rmSync(dir, { recursive: true, force: true });
  }
  return dir;
}

const git = (dir, ...args) => execFileSync('git', ['-C', dir, ...args], { stdio: 'inherit' });

function patch(dir, name) {
  git(dir, 'apply', '--whitespace=nowarn', join(root, 'patches', `${name}.patch`));
}

for (const [name, [url, commit]] of Object.entries(SOURCES)) {
  const dir = place(name);
  if (!dir) continue;
  execFileSync('git', ['init', '-q', dir], { stdio: 'inherit' });
  git(dir, 'config', 'core.autocrlf', 'false');
  git(dir, 'fetch', '-q', '--depth', '1', url, commit);
  git(dir, 'checkout', '-q', 'FETCH_HEAD');
  patch(dir, name);
}

for (const [name, [version, sha256]] of Object.entries(CRATES)) {
  const dir = place(name);
  if (!dir) continue;
  const answer = await fetch(`https://static.crates.io/crates/${name}/${name}-${version}.crate`);
  const file = Buffer.from(await answer.arrayBuffer());
  if (createHash('sha256').update(file).digest('hex') !== sha256) throw new Error(`${name} ${version} isn't the release Cargo.lock names`);
  mkdirSync(dir, { recursive: true });
  const archive = join(dir, '.crate');
  writeFileSync(archive, file);
  execFileSync('tar', ['-xzf', archive, '-C', dir, '--strip-components=1'], { stdio: 'inherit' });
  rmSync(archive);
  // A commit to diff against, as the checkouts have.
  execFileSync('git', ['init', '-q', dir], { stdio: 'inherit' });
  git(dir, 'config', 'core.autocrlf', 'false');
  git(dir, 'add', '-A');
  git(dir, '-c', 'user.name=sources', '-c', 'user.email=sources@invalid', '-c', 'commit.gpgsign=false', 'commit', '-q', '-m', `${name} ${version}`);
  patch(dir, name);
}
