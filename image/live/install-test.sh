#!/bin/sh
# Installs Wixzel OS from the installer ISO in a VM, then starts the
# installed disk (ADR-0027, "Steps 2–4"; CI's installer-test job). QEMU
# with KVM and UEFI (OVMF); the ISO is a removable USB stick. The live
# session and the installed system each get a root shell on a second
# serial port (systemd.debug_shell), which this script types into; the
# install itself goes through the welcome setup's own path: as the
# wx-welcome user, `sudo -n wx-welcome-helper install`.
#
# Usage: image/live/install-test.sh ISO OUTDIR MODE
#   MODE whole    an empty 48 GB disk, the whole disk, not locked
#        beside   a 64 GB disk laid out like a Windows laptop's (EFI,
#                 reserved, a 20 GB "Windows" part with a marker in it,
#                 the rest free): Wixzel goes beside it, which must not
#                 change, and GRUB gets a Windows entry
#        probe    only look at the live session (container storage, bootc,
#                 the disks) and stop
# WX_KARGS: more kernel arguments for the stick's boot, to try one out
# (for example enforcing=0) without rebuilding the ISO.
# Writes OUTDIR/MODE-*.log and screenshots (MODE-*.png). Exits non-zero
# when a check fails. Linux, x86-64, with qemu-system-x86_64, OVMF,
# xorriso, qemu-img, and /dev/kvm.
#
# The test shell is added from outside (QEMU's -append for the stick, and
# for the installed disk an edit of its boot entries from the live
# session, after the install); nothing in the image enables it.
set -eu
iso=$1
out=$2
mode=$3
case $mode in whole|beside|probe) ;; *) echo "install-test: MODE is whole, beside or probe" >&2; exit 2 ;; esac
mkdir -p "$out"
out=$(cd "$out" && pwd)
w=$(mktemp -d)
trap 'kill $(cat "$w"/qemu.pid 2>/dev/null) 2>/dev/null || true; kill $(jobs -p) 2>/dev/null || true' EXIT

code=""
for f in /usr/share/OVMF/OVMF_CODE_4M.fd /usr/share/OVMF/OVMF_CODE.fd /usr/share/edk2/ovmf/OVMF_CODE.fd; do
  [ -f "$f" ] && { code=$f; break; }
done
[ -n "$code" ] || { echo "install-test: no OVMF" >&2; exit 1; }
vars_src=$(echo "$code" | sed 's/CODE/VARS/')
cp "$vars_src" "$w/vars.fd"

xorriso -osirrox on -indev "$iso" \
  -extract /images/pxeboot/vmlinuz "$w/vmlinuz" \
  -extract /images/pxeboot/initrd.img "$w/initrd.img" >/dev/null 2>&1
chmod u+w "$w/vmlinuz" "$w/initrd.img"

disk=$w/disk.qcow2
case $mode in
  beside) qemu-img create -q -f qcow2 "$disk" 64G ;;
  *) qemu-img create -q -f qcow2 "$disk" 48G ;;
esac

n=0
# One boot: $1 a name for its logs, the rest QEMU's boot arguments.
boot() {
  name=$1; shift
  log=$out/$mode-$name
  rm -f "$w"/sh.in "$w"/sh.out "$w"/mon.in "$w"/mon.out
  mkfifo "$w/sh.in" "$w/sh.out" "$w/mon.in" "$w/mon.out"
  qemu-system-x86_64 -machine q35,accel=kvm -cpu host -smp 4 -m 6144 \
    -drive "if=pflash,format=raw,readonly=on,file=$code" \
    -drive "if=pflash,format=raw,file=$w/vars.fd" \
    -device qemu-xhci \
    -drive "if=none,id=target,format=qcow2,file=$disk" \
    -device "virtio-blk-pci,drive=target,serial=wixzeltest" \
    -netdev user,id=n0 -device virtio-net-pci,netdev=n0 \
    -device virtio-vga -display none \
    -serial "file:$log-console.log" \
    -chardev "pipe,id=sh,path=$w/sh" -device isa-serial,chardev=sh \
    -chardev "pipe,id=mon,path=$w/mon" -mon chardev=mon,mode=readline \
    -pidfile "$w/qemu.pid" "$@" &
  cat "$w/sh.out" > "$log-shell.log" &
  cat "$w/mon.out" > /dev/null &
  exec 3>"$w/sh.in" 4>"$w/mon.in"
  shell=$log-shell.log
  # Type nothing before the debug shell's prompt: GRUB reads the serial
  # ports too, and an "e" there opens its entry editor.
  j=0
  until grep -aq 'sh-[0-9]' "$shell" 2>/dev/null; do
    j=$((j + 1)); [ $j -lt 150 ] || break
    sleep 2
  done
  # The debug shell comes up early; wait for the rest of the boot.
  i=0
  until grep -q '@@up@@' "$shell" 2>/dev/null; do
    printf 'echo @@u""p@@\n' >&3
    i=$((i + 1))
    [ $i -lt 300 ] || { echo "install-test: $name: no shell after 600 s" >&2; tail -40 "$log-console.log" >&2; return 1; }
    sleep 2
  done
  sh_run "timeout 300 systemctl is-system-running --wait; true" 320
}

# Types a command into the VM's shell and waits for it; returns its status.
sh_run() {
  n=$((n + 1))
  printf '%s; echo "@@done-%s-$?@@"\n' "$1" "$n" >&3
  i=0
  while ! grep -Eq "@@done-$n-[0-9]+@@" "$shell"; do
    i=$((i + 1))
    [ "$i" -lt "${2:-600}" ] || { echo "install-test: timed out: $1" >&2; return 1; }
    sleep 1
  done
  s=$(grep -Eo "@@done-$n-[0-9]+@@" "$shell" | head -1 | sed -E 's/@@done-[0-9]+-([0-9]+)@@/\1/')
  return "$s"
}

check() { # what command
  if sh_run "$2" "${3:-600}"; then echo "ok: $1"; else echo "FAILED: $1" >&2; failed=1; fi
}

shot() {
  printf 'screendump %s\n' "$w/$1.ppm" >&4
  sleep 2
  if command -v convert >/dev/null; then convert "$w/$1.ppm" "$out/$mode-$1.png" 2>/dev/null || cp "$w/$1.ppm" "$out/$mode-$1.ppm"
  else cp "$w/$1.ppm" "$out/$mode-$1.ppm"; fi
}

halt() {
  printf 'systemctl poweroff\n' >&3
  i=0
  while kill -0 "$(cat "$w/qemu.pid")" 2>/dev/null; do
    i=$((i + 1)); [ $i -lt 120 ] || { kill "$(cat "$w/qemu.pid")"; break; }
    sleep 1
  done
  exec 3>&- 4>&-
  wait 2>/dev/null || true
}

failed=0
helper='runuser -u wx-welcome -- sudo -n /usr/libexec/wixzel/wx-welcome-helper'

# 1. The live session, from the stick.
boot live \
  -drive "if=none,id=stick,format=raw,readonly=on,file=$iso" \
  -device usb-storage,drive=stick,removable=on \
  -kernel "$w/vmlinuz" -initrd "$w/initrd.img" \
  -append "root=live:CDLABEL=WIXZEL-OS rd.live.image enforcing=0 ${WX_KARGS:-} console=ttyS0 systemd.debug_shell=ttyS1"
sleep 20
shot live-welcome
sh_run "cat /proc/cmdline; findmnt / /run/initramfs/live; bootc --version; rpm -q bootc podman; lsblk -o NAME,TYPE,SIZE,RM,TRAN,ID-LINK,LABEL,MOUNTPOINTS" 60 || true
sh_run "podman images; ls /var/lib/containers/storage; podman info --format '{{.Store.GraphDriverName}} {{.Store.GraphRoot}}'" 120 || true
check "the live session is marked" "test -f /usr/lib/wixzel/live-session"
check "the image to install is on the stick" "podman image exists localhost/wixzel-os:ci" 120
if [ "$mode" = probe ]; then
  sh_run "getenforce; id -Z; ps -eZ | head -5; getfattr -n security.selinux /usr/lib/systemd/systemd /usr/bin/bash /etc/passwd; ls -Z /usr/lib/systemd/systemd" 60 || true
  sh_run "skopeo inspect containers-storage:localhost/wixzel-os:ci | head -20" 120 || true
  halt
  exit "$failed"
fi
check "the welcome user may list the disks" "echo '{}' | $helper disks | tee /tmp/disks.json" 60
check "the target disk is offered" "grep -q virtio-wixzeltest /tmp/disks.json"
check "the stick isn't" "! grep -qi 'usb-' /tmp/disks.json"
check "an installed system's rule doesn't let the welcome user install anything else" \
  "! echo '{}' | runuser -u wx-welcome -- sudo -n /usr/libexec/wixzel/wx-welcome-helper finish-and-more" 30

if [ "$mode" = beside ]; then
  # A Windows laptop's layout, the "Windows" part holding a marker.
  check "a Windows-like disk is made" "printf 'label: gpt\nsize=260MiB, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B\nsize=16MiB, type=E3C9E316-0B5C-4DB8-817D-F92DF00215AE\nsize=20GiB, type=EBD0A0A2-B9E5-4433-87C0-68B6B72699C7\n' | sfdisk -q /dev/vda && udevadm settle && mkfs.fat -F 32 -n SYSTEM /dev/vda1 && mkdir -p /tmp/esp && mount /dev/vda1 /tmp/esp && mkdir -p /tmp/esp/EFI/Microsoft/Boot && echo not-really-windows > /tmp/esp/EFI/Microsoft/Boot/bootmgfw.efi && umount /tmp/esp && head -c 4194304 /dev/urandom > /tmp/marker && dd if=/tmp/marker of=/dev/vda3 bs=1M conv=fsync status=none && sha256sum /tmp/marker | cut -d' ' -f1 > /tmp/marker.sum && sfdisk -d /dev/vda | head -20" 120
  check "beside Windows is offered" "echo '{}' | $helper disks | tee /tmp/disks.json | grep -q '\"beside\":true'" 60
  input='{"disk":"/dev/disk/by-id/virtio-wixzeltest","mode":"beside","encrypt":false}'
else
  input='{"disk":"/dev/disk/by-id/virtio-wixzeltest","mode":"whole","encrypt":false}'
fi

# 2. The install, as the welcome setup runs it.
if sh_run "echo '$input' | $helper install" 1800; then echo "ok: Wixzel OS installs ($mode)"; else
  echo "FAILED: Wixzel OS installs ($mode)" >&2
  sh_run "tail -60 /run/wixzel-install.log" 30 || true
  shot live-failed
  halt
  exit 1
fi
sh_run "tail -30 /run/wixzel-install.log; lsblk -o NAME,SIZE,TYPE,FSTYPE,LABEL,PARTLABEL /dev/vda" 30 || true
if [ "$mode" = beside ]; then
  check "the Windows part is unchanged" "test \"\$(head -c 4194304 /dev/vda3 | sha256sum | cut -d' ' -f1)\" = \"\$(cat /tmp/marker.sum)\"" 60
  check "Windows' boot files are still there" "mount /dev/vda1 /tmp/esp && test -f /tmp/esp/EFI/Microsoft/Boot/bootmgfw.efi && ls -R /tmp/esp/EFI | head -30; umount /tmp/esp" 60
fi
# The test shell for the installed system's first start (the test's own
# edit, not the install's).
check "the installed boot entries get the test shell" \
  "mkdir -p /tmp/boot && mount \"\$(blkid -L boot)\" /tmp/boot && sed -i '/^options /s/\$/ console=ttyS0 systemd.debug_shell=ttyS1/' /tmp/boot/loader/entries/*.conf && cat /tmp/boot/loader/entries/*.conf && { [ ! -f /tmp/boot/grub2/custom.cfg ] || cat /tmp/boot/grub2/custom.cfg; } && umount /tmp/boot" 60
halt

# 3. The installed system, without the stick.
boot installed
sleep 20
shot installed-welcome
sh_run "bootc status; cat /proc/cmdline; lsblk" 120 || true
check "bootc follows GHCR" "bootc status --format=json | grep -q '\"image\": *\"ghcr.io/wixzel/wixzel-os:dev-x86-64\"'" 120
check "the welcome setup runs" "systemctl show -p ActiveState --value wixzel-welcome.service | grep -Eq '^(active|activating)\$'" 60
check "the installed system enforces SELinux" "test \"\$(getenforce)\" = Enforcing"
check "it isn't the live session" "test ! -e /usr/lib/wixzel/live-session && test ! -e /etc/sudoers.d/wixzel-installer"
check "the installed system refuses to install" "! echo '{}' | $helper disks" 60
if [ "$mode" = beside ]; then
  check "GRUB has a Windows entry" "grep -q bootmgfw.efi /boot/grub2/custom.cfg"
fi
halt
[ "$failed" = 0 ] && echo "install-test: $mode passed" || echo "install-test: $mode FAILED" >&2
exit "$failed"
