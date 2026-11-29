#!/bin/sh
# Build the Raspberry Pi 5 SD-card image (docs/milestones/m4-rpi5.md):
# our services' RPM, Raspberry Pi's pinned kernel and boot files, then
# mkosi. Runs as root on an arm64 Fedora 44 host or container (CI's
# rpi5 job). Needs: mkosi, systemd-repart, dosfstools, e2fsprogs, curl,
# xz, and what image/build-rpm.sh needs.
# Usage: image/rpi5/build.sh OUT
# Writes OUT/wixzel-os-rpi5.img.xz and its .sha256.
# $WX_EXTRA_RPMS: a folder of more RPMs to install (wx-hyprland, from
# .github/workflows/hyprland.yml), when there is one.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
src=$(cd "$here/../.." && pwd)
mkdir -p "$1"
out=$(cd "$1" && pwd)
work=$out/work
rm -rf "$work"
mkdir -p "$work/packages" "$out/cache"

# 1. Our services, as an RPM.
if ! ls "$out"/pkg/rpms/*.rpm >/dev/null 2>&1; then
  "$src/image/build-rpm.sh" "$out/pkg"
fi
cp "$out"/pkg/rpms/*.rpm "$work/packages/"
set --
if [ -n "${WX_EXTRA_RPMS:-}" ] && ls "$WX_EXTRA_RPMS"/*.rpm >/dev/null 2>&1; then
  for r in "$WX_EXTRA_RPMS"/*.rpm; do
    cp "$r" "$work/packages/"
    case $r in *.src.rpm) continue ;; esac
    set -- "$@" "--package=$(rpm -qp --qf '%{NAME}' "$r")"
  done
  echo "rpi5: also installing $*"
fi
# The desktop's packages, shared with the bootc image.
for p in $(sed 's/#.*//' "$src/image/desktop-packages.txt"); do
  set -- "$@" "--package=$p"
done

# 2. Raspberry Pi's kernel, modules, device trees and overlays, pinned.
read -r name tag sha url <<PIN
$(grep -v '^#' "$here/firmware")
PIN
archive=$out/cache/$name-$tag.tar.gz
if ! echo "$sha  $archive" | sha256sum -c --status 2>/dev/null; then
  curl -fSL --retry 3 -o "$archive.part" "$url"
  if ! echo "$sha  $archive.part" | sha256sum -c --status; then
    rm -f "$archive.part"
    echo "rpi5: $name $tag: SHA-256 mismatch, refusing it" >&2
    exit 1
  fi
  mv "$archive.part" "$archive"
fi
tar -xzf "$archive" -C "$work" --wildcards 'firmware-*/boot/*' 'firmware-*/modules/*-v8-16k+/*'
fw=$(echo "$work"/firmware-*)
tree=$work/tree
mkdir -p "$tree/boot/firmware/overlays" "$tree/usr/lib/modules" "$tree/usr/share/wixzel"
cp "$fw/boot/kernel_2712.img" "$fw"/boot/bcm2712*.dtb "$fw/boot/COPYING.linux" \
   "$fw/boot/LICENCE.broadcom" "$tree/boot/firmware/"
cp -r "$fw/boot/overlays/." "$tree/boot/firmware/overlays/"
cp -r "$fw"/modules/*-v8-16k+ "$tree/usr/lib/modules/"
cp "$here/config.txt" "$tree/boot/firmware/config.txt"
uuid=$(sed -n 's/^UUID=//p' "$here/mkosi.repart/10-root.conf")
echo "console=ttyAMA10,115200 console=tty1 root=PARTUUID=$uuid rootfstype=ext4 rootwait quiet loglevel=3 systemd.show_status=auto" \
  > "$tree/boot/firmware/cmdline.txt"

# 3. The shared settings and desktop files (image/rootfs), the Pi's own,
# and our name.
cp -r "$src/image/rootfs/." "$tree/"
rm -rf "$tree/usr/lib/bootc"
cp -r "$here/rootfs/." "$tree/"
cp "$src/image/os-release" "$tree/usr/share/wixzel/os-release"
# When it was built, for Settings, Updates (UTC; os-release's BUILD_ID).
echo "BUILD_ID=$(date -u +%Y-%m-%d.%H%M)" >> "$tree/usr/share/wixzel/os-release"
# The desktop's shared setup, run and removed by mkosi.postinst.chroot.
install -Dm755 "$src/image/desktop-setup.sh" "$tree/usr/lib/wixzel-image/desktop-setup.sh"

# 4. The disk image.
mkosi --force --directory="$here" --output-directory="$out" \
  --extra-tree="$tree" --package-directory="$work/packages" "$@" build
raw=$out/wixzel-os-rpi5.raw
[ -f "$raw" ] || raw=$(ls "$out"/wixzel-os-rpi5*.raw | head -1)
mv "$raw" "$out/wixzel-os-rpi5.img"
echo "rpi5: $(du -h --apparent-size "$out/wixzel-os-rpi5.img" | cut -f1) image in $out/wixzel-os-rpi5.img"
