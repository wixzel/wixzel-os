#!/bin/sh
# Install a built image (dev/image-build.sh) onto a disk image with
# `bootc install to-disk`, as a UEFI disk for a VM: OUT.raw, then OUT.qcow2.
# Usage: dev/image-disk.sh [IMAGE] [OUT]
#   default IMAGE localhost/wixzel-os-dev:latest, OUT $HOME/wixzel-os-<arch>
# Adds the serial console to the kernel arguments and, for the dev image,
# root's SSH key from $WX_SSH_KEY (default ~/.ssh/id_ed25519.pub).
set -eu
image=${1:-localhost/wixzel-os-dev:latest}
out=${2:-$HOME/wixzel-os-$(uname -m)}
case "$(uname -m)" in
  aarch64) console=ttyAMA0 ;;
  *) console=ttyS0 ;;
esac
key=${WX_SSH_KEY:-$HOME/.ssh/id_ed25519.pub}
dir=$(dirname "$out")
name=$(basename "$out")
rm -f "$out.raw" "$out.qcow2"
truncate -s 12G "$out.raw"
set -- --karg "console=$console"
if [ -f "$key" ]; then
  cp "$key" "$dir/.$name.key"
  set -- "$@" --root-ssh-authorized-keys "/out/.$name.key"
fi
sudo podman run --rm --privileged --pid=host --security-opt label=type:unconfined_t \
  -v /var/lib/containers:/var/lib/containers -v /dev:/dev -v "$dir:/out" \
  "$image" bootc install to-disk --via-loopback --generic-image \
  --filesystem xfs --wipe "$@" "/out/$name.raw"
rm -f "$dir/.$name.key"
qemu-img convert -O qcow2 "$out.raw" "$out.qcow2" 2>/dev/null && rm -f "$out.raw" \
  || echo "image-disk: no qemu-img here, leaving $out.raw"
ls -lh "$out".*
