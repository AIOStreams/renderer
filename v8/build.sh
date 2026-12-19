#!/bin/bash
# build.sh <folder for V8's source, about 12 GB> <output folder> [processor...]
#
# Builds libscript.so, V8 with script.h as its only interface, for Android, and with linux-arm for the TVs.
# Runs on x64 Linux, where arm needs 32-bit libraries (libc6-i386 and lib32gcc-s1 on Debian and Ubuntu).
# linux-arm takes SYSROOT (see sysroot.sh), and is built on its own.
# Each processor's licences go to licenses-<processor>.json; LICENSES_ONLY lists them without building.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
version=$(cat "$here/version.txt")
work=$(mkdir -p "$1" && cd "$1" && pwd)
out=$(mkdir -p "$2" && cd "$2" && pwd)
shift 2
[ $# -gt 0 ] || set -- arm64 arm x64

export PATH="$work/depot_tools:$PATH" DEPOT_TOOLS_UPDATE=0
if [ ! -d "$work/depot_tools" ]; then
  git clone --depth 1 https://chromium.googlesource.com/chromium/tools/depot_tools.git "$work/depot_tools"
  "$work/depot_tools/ensure_bootstrap"
fi

os=android
[ "$*" = linux-arm ] && os=linux
mkdir -p "$work/src"
cd "$work/src"
if [ "$(cat version.txt 2>/dev/null)" != "$version-$os" ]; then
  cat > .gclient <<EOF
solutions = [{
  "name": "v8",
  "url": "https://chromium.googlesource.com/v8/v8.git@refs/tags/$version",
  "deps_file": "DEPS",
  "managed": False,
}]
target_os = ["$os"]
target_cpu = ["arm", "arm64", "x64"]
EOF
  gclient sync --no-history --shallow -D
  echo "$version-$os" > version.txt
fi

cd v8
rm -rf renderer
mkdir renderer
cp "$here"/{BUILD.gn,exports.txt,script.cc} "$here/../crates/script/include/script.h" renderer/

declare -A abis=([arm64]=arm64-v8a [arm]=armeabi-v7a [x64]=x86_64 [linux-arm]=linux-arm)
for target in "$@"; do
  case "$target" in
    linux-arm)
      platform="
        target_os=\"linux\"
        target_cpu=\"arm\"
        arm_float_abi=\"softfp\"
        arm_use_neon=true
        use_sysroot=true
        target_sysroot=\"${SYSROOT:?linux-arm takes SYSROOT}\"
        cc_wrapper=\"$work/emulated-tls.sh\"
        use_glib=false
        use_thin_lto=false
      "
      # GN splits the wrapper's path at spaces, which a checkout's path may have.
      cp "$here/emulated-tls.sh" "$work/"
      # Chromium names the hard-float triple, whose libraries an armel sysroot doesn't have.
      sed -i 's/--target=arm-linux-gnueabihf/--target=arm-linux-gnueabi/' build/config/compiler_cpu_abi.gn
      # And the Rust target, which for soft floats Rust has under another name.
      sed -i 's/"thumbv7neon-unknown-linux-gnueabi" + float_suffix/"armv7-unknown-linux-gnueabi" + float_suffix/' build/config/rust.gni
      grep -qx armv7-unknown-linux-gnueabi build/rust/known-target-triples.txt ||
        echo armv7-unknown-linux-gnueabi >> build/rust/known-target-triples.txt ;;

    *)
      platform="
        target_os=\"android\"
        target_cpu=\"$target\"
        default_min_sdk_version=24
      " ;;
  esac
  gn gen "out/$target" --root-target=//renderer:script --args="
    $platform
    is_debug=false
    is_official_build=true
    chrome_pgo_phase=0
    is_component_build=false
    symbol_level=0
    treat_warnings_as_errors=false
    use_remoteexec=false
    use_siso=false
    icu_use_data_file=false
    v8_enable_temporal_support=false
    v8_enable_webassembly=false
    v8_use_external_startup_data=false
  "
  node "$here/licenses.mjs" . "out/$target" "$out/licenses-$target.json"
  [ -z "${LICENSES_ONLY:-}" ] || continue
  ninja -C "out/$target" ${JOBS:+-j "$JOBS"} renderer:script
  mkdir -p "$out/${abis[$target]}"
  cp "out/$target/libscript.so" "$out/${abis[$target]}/"
  if [ "$target" = linux-arm ]; then
    lib="$out/${abis[$target]}/libscript.so"
    ! readelf -lW "$lib" | grep -q ' TLS ' || { echo "libscript.so has thread-local storage" >&2; exit 1; }
    # The toolchain's only ARM builtins have the linker mark the library hard-float, though they pass
    # arguments in core registers. The TVs' loaders refuse a hard-float library.
    if readelf -h "$lib" | grep -q 'hard-float ABI'; then
      printf '\x02' | dd of="$lib" bs=1 seek=37 conv=notrunc status=none
    fi
    readelf -h "$lib" | grep -q 'soft-float ABI' || { echo "libscript.so is not soft-float" >&2; exit 1; }
    readelf -VW "$lib" | grep -o 'GLIBC_[0-9.]*' | sort -uV | tail -1
  fi
done
