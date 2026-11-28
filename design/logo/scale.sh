#!/bin/sh
# Scales the Wixzel OS text logo (out/full, 1355 x 234) down to the heights
# the UI draws it at, so the software renderer never shrinks it more than
# about 1.5 times on screen: shrunk 11 times at run time, the letters came out
# jagged on the Pi (2026-11-28). Lockup (ui/components/brand.slint) picks the
# smallest one at least as tall as it is drawn. macOS (sips); the output is
# committed.
set -eu
cd "$(dirname "$0")/out"
for h in 21 24 32 42 64 128; do
  mkdir -p "h$h"
  for v in b w; do
    sips --resampleHeight "$h" "full/wixzel-os-textlogo_$v.png" --out "h$h/wixzel-os-textlogo_$v.png" >/dev/null
  done
done
