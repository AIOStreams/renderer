/*
 * node scripts/android.mjs [--inspect] [--libass] [--check] [abi...]
 *
 * Builds the native libraries into android/src/main/jniLibs, which Gradle packages. They need V8 in
 * v8/prebuilt, from v8/build.sh or a release. --inspect adds the port that scripts can be sent to,
 * --libass lets pages draw subtitles with the app's own libass.so, from LIBASS_DIR/<abi>, --check
 * only checks that the code compiles.
 */
import { spawnSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, readdirSync, rmSync } from 'node:fs';
import { homedir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = dirname(dirname(fileURLToPath(import.meta.url)));
const MIN_API = 24;
const TARGETS = {
  'arm64-v8a': { rust: 'aarch64-linux-android', clang: 'aarch64-linux-android' },
  // The one named armv7 has no NEON, whose intrinsics the zune crates' JPEG decoding and the painter's subtitle
  // blending use and stable Rust holds back.
  'armeabi-v7a': {
    rust: 'thumbv7neon-linux-androideabi',
    clang: 'armv7a-linux-androideabi',
    env: { RUSTC_BOOTSTRAP: 'zune_core,zune_jpeg,paint' },
  },
  x86_64: { rust: 'x86_64-linux-android', clang: 'x86_64-linux-android' },
};
const [isWindows, isMac] = [process.platform === 'win32', process.platform === 'darwin'];

function findNdk() {
  if (process.env.ANDROID_NDK_HOME) return process.env.ANDROID_NDK_HOME;
  const home = isWindows ? join(process.env.LOCALAPPDATA, 'Android', 'Sdk') : join(homedir(), isMac ? 'Library/Android/sdk' : 'Android/Sdk');
  const folder = join(process.env.ANDROID_HOME ?? home, 'ndk');
  const versions = existsSync(folder) ? readdirSync(folder).sort((a, b) => parseInt(a) - parseInt(b)) : [];
  if (!versions.length) throw new Error('no NDK: set ANDROID_NDK_HOME');
  return join(folder, versions.at(-1));
}

const options = process.argv.slice(2).filter((arg) => arg.startsWith('--'));
const named = process.argv.slice(2).filter((arg) => !arg.startsWith('--'));
const abis = named.length ? named : Object.keys(TARGETS);
const prebuilt = join(findNdk(), 'toolchains/llvm/prebuilt');
const bin = join(prebuilt, readdirSync(prebuilt)[0], 'bin');
const [script, program] = isWindows ? ['.cmd', '.exe'] : ['', ''];

function run(command, args, cwd = root, env = {}) {
  // Windows only runs npm through a shell, whose arguments go in its command.
  const options = { cwd, shell: !args.length, stdio: 'inherit', env: { ...process.env, ...env } };
  const { status } = spawnSync(command, args, options);
  if (status !== 0) process.exit(status ?? 1);
}

run('npm run --silent build', [], join(root, 'dom'));
for (const abi of abis) {
  const { rust, clang, env: own } = TARGETS[abi];
  const cc = join(bin, `${clang}${MIN_API}-clang${script}`);
  const env = {
    ...own,
    [`CARGO_TARGET_${rust.toUpperCase().replaceAll('-', '_')}_LINKER`]: cc,
    [`CC_${rust}`]: cc,
    [`CXX_${rust}`]: join(bin, `${clang}${MIN_API}-clang++${script}`),
    [`AR_${rust}`]: join(bin, `llvm-ar${program}`),
  };
  const isCheck = options.includes('--check');
  const features = ['inspect', 'libass'].filter((feature) => options.includes(`--${feature}`));
  if (features.includes('libass')) env.LIBASS_DIR = join(process.env.LIBASS_DIR ?? '', abi);
  const featureArgs = features.length ? ['--features', features.join(',')] : [];
  run('cargo', [isCheck ? 'check' : 'build', '--release', '--package', 'android', '--target', rust, ...featureArgs], root, env);
  if (isCheck) continue;

  const to = join(root, 'android/src/main/jniLibs', abi);
  rmSync(to, { recursive: true, force: true });
  mkdirSync(to, { recursive: true });
  run(join(bin, `llvm-strip${program}`), ['-o', join(to, 'librenderer.so'), join(root, 'target', rust, 'release/librenderer.so')]);
  copyFileSync(join(root, 'v8/prebuilt', abi, 'libscript.so'), join(to, 'libscript.so'));
}
