#!/bin/sh
# The installer pages (ADR-0027) end to end on headless Sway, in the dev
# VM: the real wx-welcome and wx-welcome-helper, on a test folder that
# stands in for a Windows laptop booted from the USB stick (lsblk's answer,
# by-id links, the live-session marker). The helper logs the install's
# commands to the folder's commands.log instead of running them.
# Run inside the VM, from the main checkout or a worktree:
#   dev/installer-run.sh [beside|erase|tpm|try|none] [light|dark]
#     beside  keep Windows, lock with a passphrase (no TPM)   (default)
#     erase   erase the disk, not locked
#     tpm     keep Windows, the TPM locks it
#     try     "Try Wixzel OS": on to the welcome setup
#     none    no disk Wixzel can go on
# Screenshots: installer-run-MODE-*.png in the checkout.
set -eu
here=$(cd "$(dirname "$0")/.." && pwd -P)
cd "$here"
case "$here" in
  */.claude/worktrees/*) target="$HOME/target-$(basename "$here")" ;;
  *) target="$HOME/target" ;;
esac
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$target}" PATH="$HOME/.cargo/bin:$PATH"
mode=${1:-beside}
look=${2:-light}
run=/tmp/installer-run
B="$CARGO_TARGET_DIR/debug"
cargo build -q -p wx-welcome --bins --examples

rm -rf "$run" && mkdir -p -m 700 "$run"
export XDG_RUNTIME_DIR="$run" TMPDIR="$run"
root="$run/root"
mkdir -p "$root/etc/skel/.config/hypr" "$root/usr/lib/wixzel" "$root/probe" "$root/dev/disk/by-id" "$root/run"
printf 'root:x:0:0:root:/root:/bin/bash\nwx-welcome:x:980:980::/var/lib/wx-welcome:/usr/sbin/nologin\n' > "$root/etc/passwd"
printf -- '-- skel\n' > "$root/etc/skel/.config/hypr/hyprland.lua"
: > "$root/usr/lib/wixzel/live-session"
if [ "$mode" = tpm ]; then
  mkdir -p "$root/sys/class/tpm/tpm0" && echo 2 > "$root/sys/class/tpm/tpm0/tpm_version_major"
fi
# A 256 GB disk: EFI, reserved, Windows, 120 GiB free, recovery; and the stick.
MiB=1048576
size=256000000000
c_start=$((277 * MiB)); rec_size=$((600 * MiB))
rec_start=$(( (size / MiB - 1) * MiB - rec_size ))
c_size=$(( rec_start - c_start - 120 * 1024 * MiB ))
windows='{ "name": "nvme0n1", "path": "/dev/nvme0n1", "type": "disk", "size": '$size', "rm": false, "ro": false,
  "tran": "nvme", "model": "Samsung SSD 970 EVO Plus 250GB", "id-link": "nvme-Samsung_SSD_970_EVO_Plus_250GB_S4EUNX0N123456",
  "pttype": "gpt", "mountpoints": [null], "children": [
  { "name": "nvme0n1p1", "type": "part", "size": '$((260 * MiB))', "start": 2048, "parttype": "c12a7328-f81f-11d2-ba4b-00a0c93ec93b",
    "fstype": "vfat", "partuuid": "0a1b2c3d-0000-4000-8000-000000000001", "uuid": "1A2B-3C4D", "mountpoints": [null] },
  { "name": "nvme0n1p2", "type": "part", "size": '$((16 * MiB))', "start": '$((261 * 2048))', "parttype": "e3c9e316-0b5c-4db8-817d-f92df00215ae", "mountpoints": [null] },
  { "name": "nvme0n1p3", "type": "part", "size": '$c_size', "start": '$((c_start / 512))', "parttype": "ebd0a0a2-b9e5-4433-87c0-68b6b72699c7", "fstype": "ntfs", "mountpoints": [null] },
  { "name": "nvme0n1p4", "type": "part", "size": '$rec_size', "start": '$((rec_start / 512))', "parttype": "de94bba4-06d1-4d40-a16a-bfd50179d6ac", "fstype": "ntfs", "mountpoints": [null] } ] }'
stick='{ "name": "sda", "path": "/dev/sda", "type": "disk", "size": 64000000000, "rm": true, "ro": false, "tran": "usb",
  "model": "Flash Drive", "id-link": "usb-Generic_Flash_Drive_0123-0:0", "mountpoints": [null], "children": [
  { "name": "sda1", "type": "part", "size": 3000000000, "start": 0, "fstype": "iso9660", "label": "WIXZEL-OS", "mountpoints": ["/run/initramfs/live"] } ] }'
if [ "$mode" = none ]; then
  printf '{ "blockdevices": [ %s ] }\n' "$stick" > "$root/probe/lsblk.json"
else
  printf '{ "blockdevices": [ %s, %s ] }\n' "$windows" "$stick" > "$root/probe/lsblk.json"
fi
ln -s ../../nvme0n1 "$root/dev/disk/by-id/nvme-Samsung_SSD_970_EVO_Plus_250GB_S4EUNX0N123456"

export WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1
printf 'output HEADLESS-1 resolution 1280x800\nseat * hide_cursor 0\n' > "$run/sway.cfg"
sway -c "$run/sway.cfg" >"$run/sway.log" 2>&1 &
for _ in $(seq 20); do ls "$run"/wayland-[0-9] >/dev/null 2>&1 && break; sleep 0.5; done
WAYLAND_DISPLAY=$(basename "$(ls "$run"/wayland-[0-9] | head -1)")
export WAYLAND_DISPLAY
SWAYSOCK=$(ls "$run"/sway-ipc.* | head -1)
export SWAYSOCK

nm="$here/crates/wx-welcome/tests/fake-nmcli.sh"
RUST_BACKTRACE=1 WX_THEME=$look WX_WELCOME_ROOT="$root" WX_NMCLI="$nm" "$B/wx-welcome" >"$run/welcome.out" 2>"$run/welcome.err" &
ui=$!
sleep 2
mkfifo "$run/pointer"
"$B/examples/vpointer" 1280 800 < "$run/pointer" &
exec 3>"$run/pointer"
sleep 0.5

shot() { sleep "${2:-1}"; grim "$here/installer-run-$mode-$1.png"; }
key() { wtype -s 300 -k "$1"; }
type_() { wtype -s 300 "$1"; }
click() { printf "at %s %s\nclick\n" "$1" "$2" >&3; sleep 0.6; }
# A new wtype loses its first key; Right is harmless on every screen.
key Right

shot 0-try-or-install 1.5
if [ "$mode" = try ]; then
  click 428 442      # Try Wixzel OS
  shot 0b-try-picked
  key Return
  shot 1-welcome 1.5
else
  key Return
  shot 1-where 1.5
  if [ "$mode" = erase ]; then click 868 483; shot 1b-erase-picked; fi
  if [ "$mode" != none ]; then
    key Return
    shot 2-lock
    if [ "$mode" = erase ]; then click 982 377; shot 2b-unlocked; fi
    if [ "$mode" = beside ]; then
      click 640 452; type_ "short"
      click 640 500; type_ "short"
      key Return
      shot 2b-passphrase-short
      click 640 452; wtype -s 100 -k End -k End -k BackSpace -k BackSpace -k BackSpace -k BackSpace -k BackSpace; type_ "a long passphrase"
      click 640 500; wtype -s 100 -k End -k End -k BackSpace -k BackSpace -k BackSpace -k BackSpace -k BackSpace; type_ "a long passphrase"
      shot 2c-passphrase
      key Return
    else
      key Return
    fi
    shot 3-ready
    key Return
    shot 5-installed 2
  fi
fi
exec 3>&-
kill "$ui" 2>/dev/null || true
swaymsg exit >/dev/null 2>&1 || true
echo "== wx-welcome stderr"; cat "$run/welcome.err"
echo "== install commands"; cat "$root/commands.log" 2>/dev/null || true
