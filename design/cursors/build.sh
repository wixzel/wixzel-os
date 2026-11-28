#!/bin/sh
# Build the Wixzel cursor theme (XCursor) from design/cursors/src/*.svg.
# Needs rsvg-convert and xcursorgen (Fedora: librsvg2-tools, xcursorgen); the
# dev VM has both. The output, design/cursors/Wixzel, is committed, so the
# image build only copies it to /usr/share/icons/Wixzel.
#   design/cursors/build.sh
# Aqeel chose the classic arrow, A (m4-gui-checklist.md, 2026-11-28).
set -eu
here=$(cd "$(dirname "$0")" && pwd -P)
src=$here/src
out=$here/Wixzel
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

sizes="24 32 48"
rm -rf "$out"
mkdir -p "$out/cursors"

# name  source  hotspot-x hotspot-y (in the sources' 32-unit grid)
while read -r name svg hx hy; do
  [ -n "$name" ] || continue
  cfg=$tmp/$name.cfg
  : > "$cfg"
  for s in $sizes; do
    png=$tmp/$name-$s.png
    rsvg-convert -w "$s" -h "$s" "$src/$svg.svg" -o "$png"
    echo "$s $((hx * s / 32)) $((hy * s / 32)) $png" >> "$cfg"
  done
  xcursorgen "$cfg" "$out/cursors/$name"
done <<EOF
default     arrow-a      6  3
pointer     link        14  4
text        text        16 16
wait        wait        16 16
progress    progress     6  3
move        move        16 16
ew-resize   resize-ew   16 16
ns-resize   resize-ns   16 16
nwse-resize resize-nwse 16 16
nesw-resize resize-nesw 16 16
grab        grab        16 16
grabbing    grabbing    16 16
not-allowed not-allowed 16 16
crosshair   crosshair   16 16
EOF

# Every other name apps ask for (CSS cursor names, cursor-shape-v1 and the
# old X11 names), pointing at the nearest of the shapes above.
cd "$out/cursors"
while read -r target names; do
  for n in $names; do ln -sf "$target" "$n"; done
done <<EOF
default left_ptr arrow top_left_arrow context-menu help question_arrow alias copy cell vertical-text zoom-in zoom-out all-scroll dnd-ask dnd-copy dnd-link default-cursor
pointer hand1 hand2 pointing_hand e29285e634086352946a0e7090d73106 9d800788f1b08800ae810202380a0822
text xterm ibeam
wait watch
progress left_ptr_watch half-busy 08e8e1c95fe2fc01f976f1e063a24ccd 3ecb610c1bf2410f44200f48c40d3599
move fleur size_all all-resize dnd-move 4498f0e0c1937ffe01fd06f973665830 9081237383d90e509aa00f00170e968f
ew-resize col-resize e-resize w-resize sb_h_double_arrow h_double_arrow size_hor left_side right_side 028006030e0e7ebffc7f7070c0600140
ns-resize row-resize n-resize s-resize sb_v_double_arrow v_double_arrow size_ver top_side bottom_side 00008160000006810000408080010102
nwse-resize nw-resize se-resize size_fdiag top_left_corner bottom_right_corner c7088f0f3e6c8088236ef8e1e3e70000
nesw-resize ne-resize sw-resize size_bdiag top_right_corner bottom_left_corner fcf1c3c7cd4491d801f1e1c78f100000
grab openhand
grabbing closedhand dnd-none
not-allowed no-drop crossed_circle forbidden circle 03b6e0fcb3499374a867c041f52298f0
crosshair cross tcross cross_reverse diamond_cross
EOF

cat > "$out/index.theme" <<EOF
[Icon Theme]
Name=Wixzel
Comment=The Wixzel OS pointer
EOF
echo "built $out"
