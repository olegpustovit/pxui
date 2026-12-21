#!/bin/sh
filtered=
for arg in "$@"; do
  case "$arg" in
    --target=*) ;;
    *) filtered="$filtered $(printf %q "$arg")";;
  esac
done
eval exec /opt/homebrew/bin/zig c++ -target x86_64-linux-gnu $filtered
