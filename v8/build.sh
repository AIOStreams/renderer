#!/bin/bash
# build.sh <folder for V8's source, about 12 GB> <output folder> [processor...]
#
# Builds libscript.so, V8 with script.h as its only interface, for Android, and with linux-arm for the TVs.
# Runs on x64 Linux, where arm needs 32-bit libraries (libc6-i386 and lib32gcc-s1 on Debian and Ubuntu).
# linux-arm takes SYSROOT, a softfp sysroot with glibc no newer than the oldest TV's.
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

mkdir -p "$work/src"
cd "$work/src"
if [ "$(cat version.txt 2>/dev/null)" != "$version" ]; then
  cat > .gclient <<EOF
solutions = [{
  "name": "v8",
  "url": "https://chromium.googlesource.com/v8/v8.git@refs/tags/$version",
  "deps_file": "DEPS",
  "managed": False,
}]
target_os = ["android"]
target_cpu = ["arm", "arm64", "x64"]
EOF
  gclient sync --no-history --shallow -D
  echo "$version" > version.txt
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
        sysroot=\"${SYSROOT:?linux-arm takes SYSROOT}\"
      " ;;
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
  ninja -C "out/$target" ${JOBS:+-j "$JOBS"} renderer:script
  mkdir -p "$out/${abis[$target]}"
  cp "out/$target/libscript.so" "$out/${abis[$target]}/"
done
