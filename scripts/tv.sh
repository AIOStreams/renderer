#!/bin/bash
# tv.sh <crate> [cargo option...]
#
# Builds a TV crate in release for targets/armv7-tv-linux-gnueabi.json, on Linux with zig and Rust nightly (with
# rust-src). The library comes out at target/armv7-tv-linux-gnueabi/release/.
# glibc 2.17 is the oldest it links against. Every thread-local is emulated, so a TV that refuses our library's
# own file can load it itself.
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
crate=$1
shift

tools=$(mktemp -d)
trap 'rm -rf "$tools"' EXIT
cat > "$tools/cc" <<'EOF'
#!/bin/bash
args=()
for arg in "$@"; do
  case "$arg" in
    --target=*) ;;
    *) args+=("$arg") ;;
  esac
done
exec zig cc -target arm-linux-gnueabi.2.17 -mcpu=cortex_a7 -mfloat-abi=softfp -femulated-tls -fno-sanitize=all "${args[@]}"
EOF
printf '#!/bin/sh\nexec zig ar "$@"\n' > "$tools/ar"
chmod +x "$tools/cc" "$tools/ar"

# The TV's own libraries, empty, so that the library names none of them: the host loads them for everyone
# first, by whichever name each TV gives them.
mkdir -p "$tools/lib"
for name in dlog ecore ecore_input ecore_wl2 EGL wayland-egl; do
  "$tools/cc" -shared -x c /dev/null -o "$tools/lib/lib$name.so"
done
# Stubs under the soname of the TV's own SDL2, which the LG program runs with.
sed -n 's/^ *pub fn \(SDL_[A-Za-z0-9_]*\)(.*/void \1(void) {}/p' "$root/crates/webos/src/sdl.rs" > "$tools/sdl.c"
"$tools/cc" -shared "$tools/sdl.c" -Wl,-soname,libSDL2-2.0.so.0 -o "$tools/lib/libSDL2.so"

export CC_armv7_tv_linux_gnueabi="$tools/cc" AR_armv7_tv_linux_gnueabi="$tools/ar"
export CARGO_TARGET_ARMV7_TV_LINUX_GNUEABI_LINKER="$tools/cc"
export CARGO_PROFILE_RELEASE_DEBUG=0
# The kernel's getrandom: glibc before 2.25 has none, and a TV app may have no /dev/random to fall back on.
export RUSTFLAGS="${RUSTFLAGS:-} --cfg getrandom_backend=\"linux_raw\" -L native=$tools/lib -C link-arg=-Wl,--hash-style=both -C link-arg=-Wl,-rpath,\$ORIGIN:\$ORIGIN/lib"
cd "$root"
cargo +nightly build --release -p "$crate" \
  -Z build-std=std,panic_abort -Z json-target-spec \
  --target "$root/targets/armv7-tv-linux-gnueabi.json" "$@"
