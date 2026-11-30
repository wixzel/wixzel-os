#!/bin/sh
# Makes the Pi's update bundle (ADR-0026) from a build of image/rpi5/build.sh:
# our packages and the extra ones (wx-hyprland), and manifest.json listing
# each by name, NEVRA, size and SHA-256. Signing is image/rpi5/sign-bundle.sh.
# Usage: image/rpi5/bundle.sh OUT   (build.sh's OUT; writes OUT/bundle)
# $WX_BUILD: the build number (as given to build.sh). $WX_EXTRA_RPMS: as
# for build.sh. $WX_CHANNEL: default dev.
set -eu
out=$(cd "$1" && pwd)
src=$(cd "$(dirname "$0")/../.." && pwd)
build=${WX_BUILD:?WX_BUILD must be the build number the packages were built with}
channel=${WX_CHANNEL:-dev}
b=$out/bundle
rm -rf "$b"
mkdir -p "$b"
for r in "$out"/pkg/rpms/*.rpm ${WX_EXTRA_RPMS:+"$WX_EXTRA_RPMS"/*.rpm}; do
  case $r in *.src.rpm|*-debuginfo-*|*-debugsource-*) continue ;; esac
  [ -f "$r" ] && cp "$r" "$b/"
done
# The packages' own Release must be this build, or the update installs
# nothing new.
rel=$(rpm -qp --qf '%{RELEASE}' "$b"/wixzel-os-[0-9]*.rpm)
case $rel in "$build".*|"$build") ;; *) echo "bundle: wixzel-os is release $rel, not build $build" >&2; exit 1 ;; esac
esc() { tr -d '\000-\037' | sed -e 's/\\/\\\\/g' -e 's/"/\\"/g'; }
version=$(rpm -qp --qf '%{VERSION}' "$b"/wixzel-os-[0-9]*.rpm)
# CI's checkout (in the Fedora container, before git is installed) has no
# .git, so fall back to what GitHub Actions says.
commit=$(git -C "$src" -c safe.directory='*' rev-parse --short=12 HEAD 2>/dev/null) \
  || commit=$(printf '%s' "${GITHUB_SHA:-unknown}" | cut -c1-12)
notes=$(git -C "$src" -c safe.directory='*' log -1 --format=%s 2>/dev/null | esc)
[ -n "$notes" ] || notes=$(printf 'Build %s from %s' "$build" "${GITHUB_REF_NAME:-a local build}" | esc)
{
  printf '{\n  "format": 1,\n  "target": "arm64-rpi5",\n  "channel": "%s",\n  "build": %s,\n' "$channel" "$build"
  printf '  "version": "%s",\n  "commit": "%s",\n  "built": "%s",\n  "notes": "%s",\n  "files": [' \
    "$version" "$commit" "$(date -u +%Y-%m-%d.%H%M)" "$notes"
  sep=
  for r in "$b"/*.rpm; do
    name=$(basename "$r")
    nevra=$(rpm -qp --qf '%{NAME}-%{VERSION}-%{RELEASE}.%{ARCH}' "$r")
    size=$(wc -c < "$r" | tr -d ' ')
    sha=$(sha256sum "$r" | cut -d' ' -f1)
    printf '%s\n    { "name": "%s", "nevra": "%s", "size": %s, "sha256": "%s" }' "$sep" "$name" "$nevra" "$size" "$sha"
    sep=,
  done
  printf '\n  ]\n}\n'
} > "$b/manifest.json"
cat "$b/manifest.json"
