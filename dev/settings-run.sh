#!/bin/sh
# Settings on headless Sway, in the dev VM: the real wx-settings with a
# stand-in nmcli (crates/wx-settings/tests/fake-nmcli.sh) and the monitor
# Aqeel's Pi reported (no EDID, tests/msi-no-edid.json). Without Hyprland
# nothing is applied; the saved files land in a test config folder.
# Run inside the VM, from the main checkout or a worktree:
#   dev/settings-run.sh [light|dark]   a screenshot of every page, then the
#                                      clicks below (settings-run-*.png)
set -eu
here=$(cd "$(dirname "$0")/.." && pwd -P)
cd "$here"
case "$here" in
  */.claude/worktrees/*) target="$HOME/target-$(basename "$here")" ;;
  *) target="$HOME/target" ;;
esac
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$target}" PATH="$HOME/.cargo/bin:$PATH"
mode=${1:-light}
run=/tmp/settings-run
B="$CARGO_TARGET_DIR/debug"
cargo build -q -p wx-settings -p wx-welcome --bins --examples

rm -rf "$run" && mkdir -p -m 700 "$run/config"
export XDG_RUNTIME_DIR="$run" TMPDIR="$run" XDG_CONFIG_HOME="$run/config"
export WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1
printf 'output HEADLESS-1 resolution 1280x800\nseat * hide_cursor 0\ndefault_border none\n' > "$run/sway.cfg"
sway -c "$run/sway.cfg" >"$run/sway.log" 2>&1 &
for _ in $(seq 20); do ls "$run"/wayland-[0-9] >/dev/null 2>&1 && break; sleep 0.5; done
WAYLAND_DISPLAY=$(basename "$(ls "$run"/wayland-[0-9] | head -1)")
export WAYLAND_DISPLAY
SWAYSOCK=$(ls "$run"/sway-ipc.* | head -1)
export SWAYSOCK
export WX_THEME="$mode" WX_NMCLI="$here/crates/wx-settings/tests/fake-nmcli.sh" \
  WX_MONITORS_JSON="$run/monitors.json"
# A copy, so the run can play a monitor that takes a size it wasn't offered.
cp "$here/crates/wx-settings/tests/msi-no-edid.json" "$run/monitors.json"

mkfifo "$run/pointer"
"$B/examples/vpointer" 1280 800 < "$run/pointer" &
exec 3>"$run/pointer"
shot() { sleep "${2:-1.2}"; grim "$here/settings-run-$mode-$1.png"; }
click() { printf "at %s %s\nclick\n" "$1" "$2" >&3; sleep 0.6; }
key() { wtype -s 300 -k "$1"; }
type_() { wtype -s 300 "$1"; }
start() { RUST_BACKTRACE=1 "$B/wx-settings" "$1" >>"$run/settings.out" 2>>"$run/settings.err" & app=$!; }
stop() { kill "$app" 2>/dev/null || true; wait "$app" 2>/dev/null || true; }

# Every page.
i=0
for p in wifi bluetooth display sound appearance voice agents permissions activity context apps updates about; do
  start "$p"; shot "$(printf %02d $i)-$p" 2; stop
  i=$((i + 1))
done

# Display: a size the monitor didn't offer asks to be kept. The monitor
# file is changed before the pick, as if the monitor took 2560 x 1440 (at
# 1280 x 800 the list is pushed to the top; 2560 x 1440 is its third row).
start display; sleep 2
click "${RES_X:-990}" "${RES_Y:-293}"; shot 20-display-sizes 0.8
sed -i 's/"width":1024,"height":768/"width":2560,"height":1440/' "$run/monitors.json"
click "${PICK_X:-975}" "${PICK_Y:-94}"; shot 21-display-keep 1
cat "$XDG_CONFIG_HOME/wixzel/display" > "$here/settings-run-$mode-display.txt" 2>/dev/null || true
stop

# Wi-Fi: a network asks for its password, the eye shows it, a wrong one fails.
start wifi; sleep 3
click "${NET_X:-600}" "${NET_Y:-337}"; shot 30-wifi-password 0.8
type_ "nope"; shot 31-wifi-typed 0.5
key Return; shot 32-wifi-wrong 2.5
stop

exec 3>&-
swaymsg exit >/dev/null 2>&1 || true
echo "screenshots: $here/settings-run-$mode-*.png; log: $run/settings.err"
