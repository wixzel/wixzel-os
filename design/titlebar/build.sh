#!/bin/sh
# The title bar's button icons for wx-hyprland's hyprbars (m4-gui-checklist.md,
# "Title bar on every window"): Phosphor bold minus, square, copy and x from
# ui/icons, as black PNG masks the plugin tints per state. One file per pixel
# size it picks from (14 px at scales 1, 1.5, 2, 3 and 4).
# The output is committed, so the image build only copies it. Needs rsvg-convert.
#   design/titlebar/build.sh
set -eu
here=$(cd "$(dirname "$0")" && pwd -P)
icons="$here/../../ui/icons"
for name in minus-bold square-bold copy-bold x-bold; do
  for px in 14 21 28 42 56; do
    rsvg-convert -w "$px" -h "$px" "$icons/$name.svg" -o "$here/$name-$px.png"
  done
done
