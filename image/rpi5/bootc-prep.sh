#!/bin/sh
# The Pi 5 bootc experiment (ADR-0021 step 5): lays out Raspberry Pi's
# pinned kernel (image/rpi5/firmware) the way bootc expects, for
# image/rpi5/Containerfile.bootc:
#   OUT/tree/usr/lib/modules/KVER/vmlinuz (kernel_2712.img) and the modules,
#   OUT/tree/usr/share/raspberrypi2-kernel-wixzel/KVER/boot/ (device trees
#   and overlays; rpi-bootc-bootloader copies them from there),
# and the pinned boot hook. Usage: image/rpi5/bootc-prep.sh OUT
set -eu
here=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$1"
out=$(cd "$1" && pwd)
rm -rf "$out/tree" "$out/fw"
mkdir -p "$out/cache" "$out/fw"
read -r name tag sha url <<PIN
$(grep -v '^#' "$here/firmware")
PIN
archive=$out/cache/$name-$tag.tar.gz
if ! echo "$sha  $archive" | sha256sum -c --status 2>/dev/null; then
  curl -fSL --retry 3 -o "$archive.part" "$url"
  echo "$sha  $archive.part" | sha256sum -c --status || { echo "bootc-prep: $name $tag: SHA-256 mismatch" >&2; exit 1; }
  mv "$archive.part" "$archive"
fi
tar -xzf "$archive" -C "$out/fw" --wildcards 'firmware-*/boot/*' 'firmware-*/modules/*-v8-16k+/*'
fw=$(echo "$out"/fw/firmware-*)
kver=$(basename "$(echo "$fw"/modules/*-v8-16k+)")
t=$out/tree
mkdir -p "$t/usr/lib/modules" "$t/usr/share/raspberrypi2-kernel-wixzel/$kver/boot/overlays"
cp -r "$fw/modules/$kver" "$t/usr/lib/modules/"
cp "$fw/boot/kernel_2712.img" "$t/usr/lib/modules/$kver/vmlinuz"
b=$t/usr/share/raspberrypi2-kernel-wixzel/$kver/boot
cp "$fw"/boot/bcm2712*.dtb "$fw/boot/COPYING.linux" "$fw/boot/LICENCE.broadcom" "$b/"
cp -r "$fw/boot/overlays/." "$b/overlays/"
# The boot hook, pinned (BSD-2-Clause or Apache-2.0; ADR-0021 step 5 uses
# it to learn from; wx-boot replaces it).
hook=https://raw.githubusercontent.com/kfox1111/rpi-bootc-bootloader/v0.0.8/rpi-bootc-bootloader
mkdir -p "$t/usr/bin"
curl -fSL --retry 3 -o "$t/usr/bin/rpi-bootc-bootloader" "$hook"
echo "255c566a02a9589b970c59c9a468df613e018497dfa0f616fb104402fe3b25aa  $t/usr/bin/rpi-bootc-bootloader" | sha256sum -c --status \
  || { echo "bootc-prep: rpi-bootc-bootloader: SHA-256 mismatch" >&2; exit 1; }
chmod 755 "$t/usr/bin/rpi-bootc-bootloader"
echo "$kver" > "$out/kver"
echo "bootc-prep: kernel $kver laid out in $t"
