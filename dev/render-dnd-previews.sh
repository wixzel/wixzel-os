#!/bin/sh
# Render the drag-and-drop previews (ADR-0018), light and dark (needs slint-viewer).
#   dev/render-dnd-previews.sh [out-dir]   (default: ui/previews/dnd)
set -eu
cd "$(dirname "$0")/.."
out=${1:-ui/previews/dnd}
mkdir -p "$out"
shot() { # name component json
    printf '%s\n' "$3" > "$out/p.json"
    slint-viewer -p ui/slint-project.json --component "$2" --load-data "$out/p.json" \
        --screenshot "$out/$1.png" ui/previews/dnd-preview.slint 2>&1 | grep -B2 -A8 'error' && exit 1 || true
}
for t in light dark; do
    dark=false; [ "$t" = dark ] && dark=true
    shot "1-select-$t" DndSelect "{\"dark\":$dark}"
    shot "2-between-windows-$t" DndBetween "{\"dark\":$dark}"
    shot "3-sidebar-drive-$t" DndSidebar "{\"dark\":$dark}"
    shot "4-desktop-$t" DndDesktop "{\"dark\":$dark}"
    shot "5-dock-reorder-$t" DndDockReorder "{\"dark\":$dark}"
    shot "6-dock-open-in-$t" DndDockOpen "{\"dark\":$dark}"
    shot "7-ask-$t" DndAsk "{\"dark\":$dark}"
    shot "8-home-reorder-$t" DndHomeReorder "{\"dark\":$dark}"
done
rm -f "$out/p.json"
echo "rendered to $out"
