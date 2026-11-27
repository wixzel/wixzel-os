#!/bin/sh
# Package /usr/lib/wixzel/hyprland (built by build.sh) as the wx-hyprland RPM.
# Headers, pkg-config and CMake files are left out: only what runs ships.
set -eu

HERE="$(cd "$(dirname "$0")" && pwd)"
OUT="${1:-$HERE/out}"
PREFIX=/usr/lib/wixzel/hyprland
VERSION="$(grep '^Hyprland ' "$HERE/sources" | cut -d' ' -f2)"
TOP="$OUT/rpmbuild"
mkdir -p "$TOP/SPECS" "$TOP/RPMS"

sed -e "s|@VERSION@|$VERSION|" -e "s|@PREFIX@|$PREFIX|g" \
  "$HERE/wx-hyprland.spec.in" > "$TOP/SPECS/wx-hyprland.spec"
rpmbuild -bb --quiet --define "_topdir $TOP" "$TOP/SPECS/wx-hyprland.spec"
find "$TOP/RPMS" -name 'wx-hyprland-*.rpm' -exec cp {} "$OUT/" \;
ls -l "$OUT"/wx-hyprland-*.rpm
