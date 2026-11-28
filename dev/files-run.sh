#!/bin/sh
# Files on headless Sway in the dev VM: the real wx-files on a made-up Home
# and a made-up USB drive, driven by a virtual pointer and wtype, with a
# screenshot of each approved screen (ui/previews/screens/27-files-*).
# Run inside the VM, from the main checkout or a worktree:
#   dev/files-run.sh [light|dark]
# Needs sudo for the drive: a sparse 32 GB ext4 image on a loop device,
# mounted at /run/media/$USER/TRAVEL USB as udisks2 would, with about 20 GB
# taken by fallocate (no data written, so it costs the VM nothing).
# Sway draws no title bar here (default_border none); on the Pi, Hyprland's
# hyprbars draws the Wixzel one above the window.
set -eu
here=$(cd "$(dirname "$0")/.." && pwd -P)
cd "$here"
case "$here" in
  */.claude/worktrees/*) target="$HOME/target-$(basename "$here")" ;;
  *) target="$HOME/target" ;;
esac
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$target}" PATH="$HOME/.cargo/bin:$PATH"
mode=${1:-light}
run=/tmp/files-run-$mode
B="$CARGO_TARGET_DIR/debug"
out="$here/ui/previews/screens"
cargo build -q -p wx-files --bins
# The test pointer (wx-shell's example); VPOINTER= reuses one already built.
vp=${VPOINTER:-}
if [ -z "$vp" ]; then cargo build -q -p wx-shell --example virtual-pointer; vp="$B/examples/virtual-pointer"; fi

# A clean run folder, and the drive from any earlier run taken down.
drive="/run/media/$(id -un)/TRAVEL USB"
if mountpoint -q "$drive" 2>/dev/null; then sudo umount "$drive"; fi
for l in $(losetup -j "$run/usb.img" 2>/dev/null | cut -d: -f1); do sudo losetup -d "$l"; done
rm -rf "$run" && mkdir -p -m 700 "$run"
export XDG_RUNTIME_DIR="$run" TMPDIR="$run"

# Home: Downloads with folders and files, Documents, an empty Pictures.
h="$run/home"
mkdir -p "$h/Downloads/Photos from the trip" "$h/Downloads/Receipts" "$h/Documents" "$h/Pictures" "$h/Desktop" "$h/Music"
mk() { # path bytes when
  mkdir -p "$(dirname "$1")"
  head -c "$2" /dev/urandom > "$1"
  touch -d "$3" "$1"
}
mk "$h/Downloads/Photos from the trip/IMG_2210.jpg" 2400000 "2 days ago"
mk "$h/Downloads/Photos from the trip/IMG_2211.jpg" 2100000 "2 days ago"
mk "$h/Downloads/Receipts/March.pdf" 88000 "20 days ago"
mk "$h/Downloads/Bank statement.pdf" 412000 "today 09:12"
mk "$h/Downloads/Holiday plan.docx" 38000 "yesterday 18:40"
mk "$h/Downloads/IMG_2041.jpg" 3100000 "yesterday 11:05"
mk "$h/Downloads/notes.txt" 1200 "today 14:02"
mk "$h/Downloads/pi-backup.zip" 182000000 "8 days ago"
mk "$h/Downloads/Podcast episode 12.mp3" 54000000 "3 days ago"
touch -d "3 days ago" "$h/Downloads/Photos from the trip" "$h/Downloads/Receipts"
mk "$h/Documents/Letter to the council.odt" 24000 "5 days ago"
mk "$h/Documents/Budget 2026.xlsx" 61000 "12 days ago"
mk "$h/Desktop/todo.txt" 300 "today 08:00"
export HOME="$h" XDG_CONFIG_HOME="$h/.config" XDG_DATA_HOME="$h/.local/share"
# The only app that says it opens folders here is Files itself.
mkdir -p "$h/.local/share/applications"
cp crates/wx-files/dist/org.wixzel.Files.desktop "$h/.local/share/applications/"
export XDG_DATA_DIRS="$h/.local/share" XDG_CONFIG_DIRS="$here/crates/wx-files/dist"

# The drive: 32.6 GB sparse, ext4, about 12 GB left free.
truncate -s 32600000000 "$run/usb.img"
mkfs.ext4 -q -m 0 -T largefile -L "TRAVEL USB" -E nodiscard "$run/usb.img"
loop=$(sudo losetup --find --show "$run/usb.img")
sudo mkdir -p "$drive"
sudo mount "$loop" "$drive"
sudo chown "$(id -u):$(id -g)" "$drive"
mkdir -p "$drive/Films" "$drive/Slides"
mk "$drive/Talk.pdf" 2200000 "4 days ago"
mk "$drive/Map of the route.png" 900000 "4 days ago"
total=$(df -B1 --output=size "$drive" | tail -1)
avail=$(df -B1 --output=avail "$drive" | tail -1)
fallocate -l $((avail - 12000000000)) "$drive/Films/Holiday film.mkv"
touch -d "6 days ago" "$drive/Films/Holiday film.mkv" "$drive/Films"
echo "drive: $total bytes, $(df -B1 --output=avail "$drive" | tail -1) free"

export WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1
printf 'output HEADLESS-1 resolution 1000x640\nseat * hide_cursor 0\ndefault_border none\ngaps inner 0\n' > "$run/sway.cfg"
sway -c "$run/sway.cfg" >"$run/sway.log" 2>&1 &
for _ in $(seq 20); do ls "$run"/wayland-[0-9] >/dev/null 2>&1 && break; sleep 0.5; done
WAYLAND_DISPLAY=$(basename "$(ls "$run"/wayland-[0-9] | head -1)")
export WAYLAND_DISPLAY
SWAYSOCK=$(ls "$run"/sway-ipc.* | head -1)
export SWAYSOCK

theme=light
[ "$mode" = dark ] && theme=dark
RUST_BACKTRACE=1 WX_THEME=$theme "$B/wx-files" "$h/Downloads" >"$run/files.out" 2>"$run/files.err" &
ui=$!
echo "$ui" > "$run/files.pid"
sleep 2
mkfifo "$run/pointer"
"$vp" 1000 640 < "$run/pointer" &
exec 3>"$run/pointer"
sleep 0.5

shot() { sleep "${2:-1}"; grim "$out/27-files-$1-$mode.png"; }
key() { wtype -s 300 -k "$1"; }
move() { printf "move %s %s\n" "$1" "$2" >&3; sleep 0.2; }
click() { move "$1" "$2"; printf "down\nup\n" >&3; sleep 0.5; }
rclick() { move "$1" "$2"; printf "rdown\nrup\n" >&3; sleep 0.6; }
# Grid tile i (5 a row at this width) and list row i, from ui/files/files.slint.
tile() { echo $((176 + ($1 % 5) * 163 + 76)) $((56 + ($1 / 5) * 150 + 50)); }
row() { echo 400 $((56 + 32 + 2 + $1 * 40 + 19)); }
# A new wtype loses its first keys (m4-toolkit.md); a Shift wakes it.
wtype -k Shift_L -s 400 -k Shift_L

# 1. Grid: Home › Downloads, a file selected.
click $(tile 2)
move 990 600
shot 1-grid
# 2. The right-click menu on it.
rclick $(tile 3)
shot 2-menu
key Escape
# 3. List: the switch, the same file selected.
click 961 28
click $(row 2)
move 990 600
shot 3-list
click 927 28
# 4. Move to Trash: Del on notes.txt (tile 5), the toast with Undo.
click $(tile 5)
key Delete
shot 4-trashed 0.8
[ -e "$h/Downloads/notes.txt" ] && echo "files-run: notes.txt wasn't moved" >&2
ls "$h/.local/share/Trash/files/notes.txt" "$h/.local/share/Trash/info/notes.txt.trashinfo"
# Undo, from the toast's button (centred above the bottom edge).
undo_x=695
click "$undo_x" 598
sleep 1
if [ -e "$h/Downloads/notes.txt" ] && [ ! -e "$h/.local/share/Trash/files/notes.txt" ]; then
  echo "files-run: Undo put notes.txt back"
else
  echo "files-run: Undo didn't put notes.txt back; trying Ctrl Z" >&2
  wtype -M ctrl -k z -m ctrl; sleep 1
  [ -e "$h/Downloads/notes.txt" ] && echo "files-run: Ctrl Z put it back" || echo "files-run: notes.txt is still in the Trash" >&2
fi
# 5. Rename (F2) on the selected file.
click $(tile 4)
key F2
shot 5-rename
key Escape
# 6. The drive: Devices › TRAVEL USB, with its bar.
click 70 308
move 990 600
shot 6-drive 1.5
# 7. Empty Pictures.
click 70 194
move 990 600
shot 7-empty
exec 3>&-
kill "$ui" 2>/dev/null || true
swaymsg exit >/dev/null 2>&1 || true
sudo umount "$drive" && sudo losetup -d "$loop" && sudo rmdir "$drive"
echo "== wx-files stderr"; cat "$run/files.err"
ls -l "$out"/27-files-*-"$mode".png
