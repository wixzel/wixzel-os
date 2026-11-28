#!/bin/sh
# Render the dock and its panels with sample data (needs slint-viewer).
#   dev/render-dock-previews.sh [out-dir]   (default: a temporary folder)
set -eu
cd "$(dirname "$0")/.."
out=${1:-$(mktemp -d)}
mkdir -p "$out"
shot() { # name component json
    printf '%s\n' "$3" > "$out/p.json"
    slint-viewer -p ui/slint-project.json --component "$2" --load-data "$out/p.json" \
        --screenshot "$out/$1.png" ui/shell/dock-preview.slint 2>&1 | grep -A5 '^error' && exit 1 || true
}
q='"quick":{"wifi-on":true,"wifi-name":"wifi.exe","wifi-level":3,"bt-ready":true,"volume":0.62,"sound-ready":true,"dnd-choice":-1}'
cal='"month":"November 2026","notes":[{"title":"Claude Code finished","detail":"Edited 3 files · 2 min ago"}]'
for t in light dark; do
    dark=false; [ "$t" = dark ] && dark=true
    shot "dock-$t" DockPreview "{\"dark\":$dark}"
    shot "dock-idle-$t" DockPreview "{\"dark\":$dark,\"busy\":false,\"panel\":1}"
    for v in main wifi bt dark dnd sound; do
        shot "quick-$v-$t" StatusWindow "{\"dark\":$dark,\"open\":true,\"panel\":1,\"right-x\":1100,\"view\":\"$v\",$q}"
    done
    shot "clock-$t" StatusWindow "{\"dark\":$dark,\"open\":true,\"panel\":2,\"right-x\":1100,$q,$cal}"
done
rm -f "$out/p.json"
echo "rendered to $out"
