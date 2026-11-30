#!/bin/sh
# Package /usr/lib/wixzel/hyprland (built by build.sh) as the wx-hyprland RPM.
# Headers, pkg-config and CMake files are left out: only what runs ships.
set -eu

HERE="$(cd "$(dirname "$0")" && pwd)"
OUT="${1:-$HERE/out}"
PREFIX=/usr/lib/wixzel/hyprland
VERSION="$(grep '^Hyprland ' "$HERE/sources" | cut -d' ' -f2)"
# Hyprland's version stays the same while our patches change, so each build
# gets its own release (CI's run number): the Pi's updater installs only a
# package whose name, version and release differ from what's installed, and
# skipped build 135's new title bars when every build was release 1.
RELEASE="${WX_HYPR_RELEASE:-1}"
case "$RELEASE" in *[!0-9]* | '') echo "WX_HYPR_RELEASE must be a number" >&2; exit 1 ;; esac
TOP="$OUT/rpmbuild"
mkdir -p "$TOP/SPECS" "$TOP/RPMS"

sed -e "s|@VERSION@|$VERSION|" -e "s|@RELEASE@|$RELEASE|" -e "s|@PREFIX@|$PREFIX|g" \
  "$HERE/wx-hyprland.spec.in" > "$TOP/SPECS/wx-hyprland.spec"
rpmbuild -bb --quiet --define "_topdir $TOP" "$TOP/SPECS/wx-hyprland.spec"
find "$TOP/RPMS" -name 'wx-hyprland-*.rpm' -exec cp {} "$OUT/" \;
ls -l "$OUT"/wx-hyprland-*.rpm
