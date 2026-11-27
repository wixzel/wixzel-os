#!/bin/sh
# Render the Wixzel Home previews to ui/home/previews/ (needs slint-viewer).
#   dev/render-home-previews.sh
set -eu
cd "$(dirname "$0")/.."
out=ui/home/previews
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$out"
shot() { # name json [component]
    echo "$2" > "$tmp/p.json"
    slint-viewer -p ui/slint-project.json --component "${3:-HomePreview}" \
        --load-data "$tmp/p.json" --screenshot "$out/$1.png" ui/home/home-preview.slint 2>&1 \
        | grep -A5 '^error' && exit 1 || true
}
for t in light dark; do
    dark=false; [ "$t" = dark ] && dark=true
    for d in 0 1 2 3; do shot "dir-$d-$t" "{\"dark\":$dark,\"dir\":$d}"; done
    for s in 0 1 2 3 4 6; do shot "home-$s-$t" "{\"dark\":$dark,\"dir\":2,\"state\":$s}"; done
done
for t in light dark; do
    dark=false; [ "$t" = dark ] && dark=true
    shot "directions-$t" "{\"dark\":$dark}" HomeDirections
done
echo "rendered to $out"
