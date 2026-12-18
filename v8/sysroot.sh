#!/bin/bash
# sysroot.sh <folder>
#
# Debian 9's armel libraries and headers, as a sysroot for linux-arm: its glibc 2.24 is no newer than the
# TVs', and armel is the soft-float ABI they use. Runs on Debian or Ubuntu as root, with debootstrap.
set -euo pipefail

root=$(mkdir -p "$1" && cd "$1" && pwd)
debootstrap --arch=armel --variant=minbase --foreign --no-check-gpg \
  --include=libc6-dev,linux-libc-dev,libgcc-6-dev \
  stretch "$root" http://archive.debian.org/debian
for deb in "$root"/var/cache/apt/archives/*.deb; do
  dpkg-deb -x "$deb" "$root"
done

# The compiler reads the sysroot from outside it, where absolute links point at the build machine.
find "$root" -type l | while read -r link; do
  target=$(readlink "$link")
  case "$target" in
    /*) ln -sfn "$(realpath -m --relative-to="$(dirname "$link")" "$root$target")" "$link" ;;
  esac
done
