// node licenses.mjs <V8 checkout> <build folder> <output>: the licences of what a build compiles: V8's own, and those
// a README.chromium names for each of its third-party folders.
import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { licenceList } from '../scripts/licenses.mjs';

const CODE = /\.(c|cc|cpp|cxx|s|asm|rs|dat)$/i;

const [checkout, folder, output] = process.argv.slice(2);
const root = resolve(checkout);
const read = (path) => readFileSync(path, 'utf8').trim();

/** The folder of the nearest README.chromium above a file, or null for V8's own. */
function owner(file) {
  for (let dir = dirname(file); dir.startsWith(root) && dir !== root; dir = dirname(dir)) {
    if (existsSync(join(dir, 'README.chromium'))) return dir;
  }
  return null;
}

const inputs = execFileSync('ninja', ['-C', folder, '-t', 'inputs', 'renderer:script'], { cwd: root, encoding: 'utf8', maxBuffer: 1 << 28 });
const owners = new Set();
for (const line of inputs.split('\n')) {
  const file = resolve(root, folder, line.trim());
  if (CODE.test(file) && file.startsWith(root)) owners.add(owner(file));
}

const out = licenceList();
const version = read(join(root, 'include/v8-version.h'));
const part = (name) => version.match(new RegExp(`#define ${name} (\\d+)`))[1];
out.add(
  {
    name: 'V8',
    version: ['V8_MAJOR_VERSION', 'V8_MINOR_VERSION', 'V8_BUILD_NUMBER', 'V8_PATCH_LEVEL'].map(part).join('.'),
    licence: 'BSD-3-Clause',
    url: 'https://v8.dev',
  },
  ['LICENSE', 'LICENSE.fdlibm', 'LICENSE.strongtalk'].filter((f) => existsSync(join(root, f))).map((f) => read(join(root, f))),
);
for (const dir of [...owners].filter(Boolean).sort()) {
  // One README can name several libraries.
  for (const block of read(join(dir, 'README.chromium')).split(/^-+ DEPENDENCY DIVIDER -+$/m)) {
    const field = (name) => block.match(new RegExp(`^${name}:[ \\t]*(.+)$`, 'm'))?.[1].trim();
    const files = (field('License File') ?? '')
      .split(',')
      .map((f) => f.trim())
      .filter((f) => f && f !== 'NOT_SHIPPED')
      .map((f) => (f.startsWith('/') ? join(root, f.replace(/^\/+/, '')) : join(dir, f)))
      .filter((f) => existsSync(f));
    if (!field('Name') || !files.length) continue;
    // Some name no release, as `N/A` or a git checkout.
    const release = /^(N\/A|git)\b/i.test(field('Version') ?? '') ? undefined : field('Version');
    out.add({ name: field('Name'), version: release, licence: field('License'), url: field('URL') }, files.map(read));
  }
}
writeFileSync(output, out.json());
