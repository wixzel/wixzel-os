#!/bin/sh
# Scales the Wixzel OS text logo (out/full, 1355 x 234) down to the heights
# Lockup (ui/components/brand.slint) needs: it picks the smallest copy at
# least twice as tall as it's drawn, so the software renderer shrinks it at
# most 2x at scale 1 and draws it 1:1 at scale 2. Shrunk 11 times at run
# time, or stretched up on a scaled monitor, the letters came out jagged on
# the Pi (2026-11-28). macOS (sips); the output is committed.
set -eu
cd "$(dirname "$0")/out"
for h in 21 24 32 42 64 128 160; do
  mkdir -p "h$h"
  for v in b w; do
    sips --resampleHeight "$h" "full/wixzel-os-textlogo_$v.png" --out "h$h/wixzel-os-textlogo_$v.png" >/dev/null
  done
done
