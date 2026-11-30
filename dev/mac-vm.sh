#!/bin/sh
# Boot the Mac VM disk (CI's wixzel-os-arm64-vm artifact; m4-images.md,
# "A VM image for the MacBook Air M2") in QEMU with HVF, in a window: the
# desktop with a virtio GPU, a USB keyboard and tablet. On an Apple Silicon
# Mac with Homebrew's QEMU.
# Usage: dev/mac-vm.sh DISK.qcow2
#   WX_MEM (MiB, default 3072), WX_CPUS (default 4); WX_SIZE, the screen
#   (default: the Mac's own, e.g. 2880x1864, the window scaled to fit);
#   WX_SERIAL=1 shows the serial console in this terminal too.
# The UEFI variables are kept beside the disk as DISK.vars.
set -eu
disk=$1
[ -f "$disk" ] || { echo "mac-vm: no disk at $disk" >&2; exit 1; }
qemu=$(command -v qemu-system-aarch64) || { echo "mac-vm: needs QEMU (brew install qemu)" >&2; exit 1; }
share=$(dirname "$qemu")/../share/qemu
vars=$disk.vars
[ -f "$vars" ] || { cp "$share/edk2-arm-vars.fd" "$vars"; truncate -s 64M "$vars"; }
serial=none
# The main display's pixels, as System Information gives them.
mac=$(system_profiler SPDisplaysDataType 2>/dev/null | sed -n 's/^ *Resolution: \([0-9]*\) x \([0-9]*\).*/\1x\2/p' | head -1)
size=${WX_SIZE:-${mac:-1280x800}}
case $size in *[!0-9x]*|x*|*x) echo "mac-vm: WX_SIZE is WIDTHxHEIGHT" >&2; exit 2 ;; esac
[ "${WX_SERIAL:-0}" = 1 ] && serial=stdio
exec "$qemu" -machine virt,highmem=on -accel hvf -cpu host \
  -smp "${WX_CPUS:-4}" -m "${WX_MEM:-3072}" \
  -drive "if=pflash,format=raw,readonly=on,file=$share/edk2-aarch64-code.fd" \
  -drive "if=pflash,format=raw,file=$vars" \
  -drive "if=virtio,format=qcow2,file=$disk" \
  -netdev user,id=n0 -device virtio-net-pci,netdev=n0 \
  -device "virtio-gpu-pci,xres=${size%x*},yres=${size#*x}" \
  -display cocoa,show-cursor=on,zoom-to-fit=on \
  -device qemu-xhci -device usb-kbd -device usb-tablet \
  -serial "$serial"
