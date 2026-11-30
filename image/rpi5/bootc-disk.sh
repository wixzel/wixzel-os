#!/bin/sh
# The Pi 5 bootc experiment's card image (ADR-0021 step 5): a GPT disk with
# the FAT boot partition the Pi's firmware reads (512-byte sectors) and an
# ext4 root, bootc installed onto it with no bootloader, and the first
# deployment's kernel, initrd, device trees and cmdline.txt in slot
# bootc/entries/ostree-1 on the FAT, laid out as rpi-bootc-bootloader
# lays out later ones. Runs as root on an arm64 Linux machine with podman
# (CI's runner), with IMAGE in root's podman storage.
# Usage: image/rpi5/bootc-disk.sh IMAGE OUT.img
# The root stays at the image's size (not grown to the card): an
# experiment, not the shipped image.
set -eu
image=$1
img=$2
here=$(cd "$(dirname "$0")" && pwd)
rm -f "$img"
truncate -s 8G "$img"
sfdisk -q "$img" <<PARTS
label: gpt
size=512MiB, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, name=boot
type=B921B045-1DF0-41C3-AF44-4C6F280D3FAE, name=root
PARTS
loop=$(losetup -fP --show "$img")
mnt=$(mktemp -d)
cleanup() {
  umount "$mnt/fat" "$mnt/root" 2>/dev/null || true
  losetup -d "$loop" 2>/dev/null || true
  rm -rf "$mnt"
}
trap cleanup EXIT
mkfs.vfat -F 32 -S 512 -n BOOT "${loop}p1" >/dev/null
mkfs.ext4 -q -L root "${loop}p2"
mkdir -p "$mnt/root" "$mnt/fat"
mount "${loop}p2" "$mnt/root"
podman run --rm --privileged --pid=host --security-opt label=type:unconfined_t \
  -v /dev:/dev -v /var/lib/containers:/var/lib/containers -v "$mnt/root:/target" \
  "$image" bootc install to-filesystem --bootloader none --disable-selinux --skip-fetch-check \
    --target-imgref ghcr.io/wixzel/wixzel-os:dev-arm64-rpi5 /target
r=$mnt/root
e=$r/boot/loader/entries/ostree-1.conf
[ -f "$e" ] || { echo "bootc-disk: no $e"; ls -R "$r/boot" | head -40; exit 1; }
echo "bootc-disk: $(cat "$e")"
# A path in the entry, on the installed root (with or without /boot first).
file() { if [ -e "$r/boot$1" ]; then echo "$r/boot$1"; else echo "$r$1"; fi; }
mount "${loop}p1" "$mnt/fat"
f=$mnt/fat
s=$f/bootc/entries/ostree-1
mkdir -p "$s/overlays"
cp "$(file "$(sed -n 's/^linux //p' "$e")")" "$s/vmlinuz"
cp "$(file "$(sed -n 's/^initrd //p' "$e")")" "$s/initrd"
opts=$(sed -n 's/^options //p' "$e")
echo "$opts" > "$s/cmdline.txt"
dep=$(echo "$opts" | sed 's/.*ostree=\([^ ]*\).*/\1/')
dep=$(cd "$r" && readlink -f ".$dep" | sed "s|^$r||")
dtb=$(echo "$r$dep"/usr/share/raspberrypi2-kernel-wixzel/*/boot)
cp "$dtb"/*.dtb "$s/"
cp -r "$dtb/overlays/." "$s/overlays/"
# config.txt as rpi-bootc-bootloader v0.0.8 writes it, with our settings
# as its common part.
cp "$r$dep/usr/share/wixzel/rpi5-boot/config-bootc-common.txt" "$f/config-bootc-common.txt"
cat > "$f/config.txt" <<CFG
# Do not edit. This is an Automatically generated config file.
# Put your own customization in your image or config-bootc-common.txt

[all]
arm_64bit=1
dtparam=watchdog=on
include config-bootc-common.txt
[all]

# Default boot entry and button check code.
include config-bootc-default.txt

# Include only if config-bootc-default.txt is missing OR if the filter
# [gpio6=0] in config-bootc-default.txt and the fallback button is pressed.
include config-bootc-fallback.txt

[all]
kernel=vmlinuz
initramfs initrd followkernel
CFG
printf '[all]\nos_prefix=bootc/entries/ostree-1/\n[gpio6=1]\ninclude bootc/entries/ostree-1/rpi-config.txt\n[all]\n[gpio6=0]\n' > "$f/config-bootc-default.txt"
printf 'os_prefix=bootc/entries/ostree-1/\ninclude bootc/entries/ostree-1/rpi-config.txt\n[all]\n' > "$f/config-bootc-fallback.txt"
printf '[all]\ndtparam=watchdog=on\ninclude config-bootc-common.txt\n\n[all]\nos_prefix=bootc/entries/ostree-1/\ninclude bootc/entries/ostree-1/rpi-config.txt\n\n[all]\nkernel=vmlinuz\ninitramfs initrd followkernel\n' > "$f/tryboot.txt"
ls -la "$f" "$s" | head -40
sync
echo "bootc-disk: $img"
