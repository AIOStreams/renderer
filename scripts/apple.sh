#!/bin/bash
# apple.sh [ios|tvos...] [cargo option...]
#
# Builds target/apple/Renderer.xcframework for iOS and tvOS 17.4 and later, or the systems named: the view in apple/
# over crates/apple, for arm64 devices and arm64 and x86_64 simulators, each a dynamic Renderer.framework that Swift
# imports as Renderer. It links ANGLE and libass from libs/prebuilt/<system>, and takes a Mac with Xcode and Rust
# nightly with rust-src, as tvOS builds its own standard library.
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
systems=()
while [ $# -gt 0 ] && [[ $1 == ios || $1 == tvos ]]; do
  systems+=("$1")
  shift
done
[ ${#systems[@]} -gt 0 ] || systems=(ios tvos)
version=17.4
out=$root/target/apple
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
rm -rf "$out/Renderer.xcframework"
mkdir -p "$out"
npm run build --prefix "$root/dom"

# <system> <cpu> [simulator] : a Renderer.framework in $work/<system>-<cpu><-simulator>.
framework () {
  local system=$1 cpu=$2 simulator=${3:-} sdk target triple slice
  case $system in
    ios) sdk=iphoneos target=$cpu-apple-ios; export IPHONEOS_DEPLOYMENT_TARGET=$version ;;
    tvos) sdk=appletvos target=$cpu-apple-tvos; export TVOS_DEPLOYMENT_TARGET=$version ;;
  esac
  target=${target/arm64/aarch64}
  triple=$cpu-apple-$system$version
  slice=$system-arm64
  if [ -n "$simulator" ]; then
    sdk=${sdk%os}simulator triple+=-simulator slice=$system-arm64_x86_64-simulator
    [ $cpu = arm64 ] && target+=-sim
  fi
  local std=()
  [ $system = tvos ] && std=(-Zbuild-std=std,panic_abort)
  # macOS's bash 3.2 calls an empty array unbound.
  (cd "$root" && cargo +nightly build ${std[@]+"${std[@]}"} --release --target $target -p apple ${options[@]+"${options[@]}"})
  local libs=$root/libs/prebuilt/$system
  local bundle=$work/$system-$cpu${simulator:+-simulator}/Renderer.framework
  mkdir -p "$bundle/Headers" "$bundle/Modules"
  xcrun -sdk $sdk clang -target $triple -fobjc-arc -O2 -dynamiclib -install_name @rpath/Renderer.framework/Renderer \
    -I "$root/apple" -I "$libs/ANGLE.xcframework/$slice/Headers" "$root"/apple/*.m \
    "$root/target/$target/release/librenderer.a" "$libs"/*.xcframework/$slice/*.a -o "$bundle/Renderer" \
    -framework UIKit -framework Foundation -framework QuartzCore -framework CoreGraphics -framework CoreText \
    -framework CoreFoundation -framework Metal -framework IOSurface -framework JavaScriptCore -framework Security \
    -framework SystemConfiguration -framework UniformTypeIdentifiers -lc++ -liconv -lz -lbz2 -lhvf
  cp "$root/apple/RendererView.h" "$bundle/Headers/"
  printf 'framework module Renderer {\n  header "RendererView.h"\n  export *\n}\n' >"$bundle/Modules/module.modulemap"
  cat >"$bundle/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>io.github.aiostreams.renderer</string>
<key>CFBundleName</key><string>Renderer</string>
<key>CFBundleExecutable</key><string>Renderer</string>
<key>CFBundlePackageType</key><string>FMWK</string>
<key>CFBundleShortVersionString</key><string>1.0</string>
<key>CFBundleVersion</key><string>1</string>
<key>MinimumOSVersion</key><string>$version</string>
</dict></plist>
EOF
}

options=("$@")
frameworks=()
for system in "${systems[@]}"; do
  framework $system arm64
  framework $system arm64 simulator
  framework $system x86_64 simulator
  frameworks+=(-framework "$work/$system-arm64/Renderer.framework")
  # The simulators' two architectures in one framework.
  cp -R "$work/$system-arm64-simulator" "$work/$system-simulator"
  lipo -create "$work/$system-arm64-simulator/Renderer.framework/Renderer" \
    "$work/$system-x86_64-simulator/Renderer.framework/Renderer" -output "$work/$system-simulator/Renderer.framework/Renderer"
  frameworks+=(-framework "$work/$system-simulator/Renderer.framework")
done
xcodebuild -create-xcframework "${frameworks[@]}" -output "$out/Renderer.xcframework"
