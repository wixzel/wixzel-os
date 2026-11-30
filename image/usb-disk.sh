#!/bin/sh
# The x86-64 image as a disk to write to a USB stick and boot a PC from,
# the Surface Laptop 2 first (docs/milestones/m4-images.md, "A USB image for
# the Surface Laptop 2"). bootc installs IMAGE onto a raw disk file with the
# bootloader at the removable-media path (--generic-image), so a UEFI PC
# boots it from the stick; the installed system follows
# ghcr.io/wixzel/wixzel-os:dev-x86-64 for updates. Runs as root on a Linux machine
# of the image's architecture with podman (CI's runner), with IMAGE in root's storage.
# Also the arm64-generic image as the Mac VM's disk (m4-images.md, "A VM
# image for the MacBook Air M2"): TARGET names the image it follows.
# Usage: image/usb-disk.sh IMAGE OUT.img [TARGET]
#   TARGET default ghcr.io/wixzel/wixzel-os:dev-x86-64
set -eu
image=$1
img=$2
target=${3:-ghcr.io/wixzel/wixzel-os:dev-x86-64}
dir=$(cd "$(dirname "$img")" && pwd)
name=$(basename "$img")
rm -f "$img"
# 14 GiB: fits a stick sold as 16 GB.
truncate -s 14G "$img"
podman run --rm --privileged --pid=host --security-opt label=type:unconfined_t \
  -v /var/lib/containers:/var/lib/containers -v /dev:/dev -v "$dir:/out" \
  "$image" bootc install to-disk --via-loopback --generic-image \
  --filesystem xfs --wipe --target-imgref "$target" \
  "/out/$name"
ls -lhs "$img"
