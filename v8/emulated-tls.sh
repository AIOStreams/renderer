#!/bin/bash
# The compiler wrapper for linux-arm: thread-local variables that need no loader support, as a TV may load
# the library itself.
for arg in "$@"; do
  [ "$arg" = "--target=arm-linux-gnueabi" ] && exec "$@" -femulated-tls
done
exec "$@"
