#!/bin/sh
# The welcome setup end to end on headless Sway, in the dev VM: the real
# wx-welcome and wx-welcome-helper, the helper working on a test folder
# (commands logged, not run) and a stand-in nmcli with three networks.
# Run inside the VM, from the main checkout or a worktree:
#   dev/welcome-run.sh [light|dark]   go through all six screens, taking a
#                                     screenshot of each (welcome-run-*.png)
#   dev/welcome-run.sh wired          the VM's real nmcli (on a cable): the
#                                     Wi-Fi screen must be passed over
# Keys are typed with wtype; clicks go through one virtual pointer that
# lasts the whole run (crates/wx-welcome/examples/vpointer.rs).
set -eu
here=$(cd "$(dirname "$0")/.." && pwd -P)
cd "$here"
case "$here" in
  */.claude/worktrees/*) target="$HOME/target-$(basename "$here")" ;;
  *) target="$HOME/target" ;;
esac
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$target}" PATH="$HOME/.cargo/bin:$PATH"
mode=${1:-light}
run=/tmp/welcome-run
B="$CARGO_TARGET_DIR/debug"
cargo build -q -p wx-welcome --bins --examples

rm -rf "$run" && mkdir -p -m 700 "$run"
export XDG_RUNTIME_DIR="$run" TMPDIR="$run"
# The stand-in for /: users, skel and one installer, as on the image.
root="$run/root"
mkdir -p "$root/etc/skel/.config/hypr" "$root/usr/libexec/wixzel/agent-install"
printf 'root:x:0:0:root:/root:/bin/bash\nwx-welcome:x:980:980::/var/lib/wx-welcome:/usr/sbin/nologin\n' > "$root/etc/passwd"
printf -- '-- skel\n' > "$root/etc/skel/.config/hypr/hyprland.lua"
cp crates/wx-welcome/installers/claude-code "$root/usr/libexec/wixzel/agent-install/"

export WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1
printf 'output HEADLESS-1 resolution 1280x800\nseat * hide_cursor 0\n' > "$run/sway.cfg"
sway -c "$run/sway.cfg" >"$run/sway.log" 2>&1 &
for _ in $(seq 20); do ls "$run"/wayland-[0-9] >/dev/null 2>&1 && break; sleep 0.5; done
WAYLAND_DISPLAY=$(basename "$(ls "$run"/wayland-[0-9] | head -1)")
export WAYLAND_DISPLAY
SWAYSOCK=$(ls "$run"/sway-ipc.* | head -1)
export SWAYSOCK

theme=light
[ "$mode" = dark ] && theme=dark
nm="$here/crates/wx-welcome/tests/fake-nmcli.sh"
[ "$mode" = wired ] && nm=$(command -v nmcli)
RUST_BACKTRACE=1 WX_THEME=$theme WX_WELCOME_ROOT="$root" WX_NMCLI="$nm" "$B/wx-welcome" >"$run/welcome.out" 2>"$run/welcome.err" &
ui=$!
sleep 2
mkfifo "$run/pointer"
"$B/examples/vpointer" 1280 800 < "$run/pointer" &
exec 3>"$run/pointer"
sleep 0.5

shot() { sleep "${2:-1}"; grim "$here/welcome-run-$1.png"; }
key() { wtype -s 300 -k "$1"; }
type_() { wtype -s 300 "$1"; }
click() { printf "at %s %s\nclick\n" "$1" "$2" >&3; sleep 0.6; }
# A new wtype loses its first key; Right is harmless on every screen.
key Right

if [ "$mode" = wired ]; then
  key Return; shot wired-1-language 1.5
  key Return; shot wired-2-after-language 1.5
  key Escape; shot wired-3-back 1.5
  exec 3>&-
  kill "$ui" 2>/dev/null || true
  swaymsg exit >/dev/null 2>&1 || true
  exit 0
fi

shot 0-hello 1.5
key Return
shot 1a-language
click 820 289     # Keyboard: UK
click 430 307     # Language: English (UK)
shot 1b-language-picked
key Return
shot 2a-wifi 2
click 640 215     # Home-5G
click 560 270     # its password field
type_ nope; key Return
shot 2b-wifi-wrong 2.5
click 560 270
wtype -s 300 -k End -k BackSpace -k BackSpace -k BackSpace -k BackSpace; type_ letmein; key Return
shot 2c-wifi-joined 3
key Return
shot 3a-account
click 640 245     # Your name
type_ "Aqeel Shamz"
click 640 405     # Password
type_ pw
shot 3b-account-filled
key Return
shot 4a-agents 1.5
click 640 345     # Codex
shot 4b-agents-picked
key Return
shot 5-ready 1.5
key Return
sleep 2
exec 3>&-
if kill -0 "$ui" 2>/dev/null; then echo "welcome-run: wx-welcome didn't exit after Ready" >&2; kill "$ui"; fi
swaymsg exit >/dev/null 2>&1 || true
echo "== wx-welcome stdout"; cat "$run/welcome.out"
echo "== wx-welcome stderr"; cat "$run/welcome.err"
echo "== helper commands"; cat "$root/commands.log"
echo "== agents.json"; cat "$root/home/aqeel/.config/wixzel/agents.json"
echo "== hyprland.lua"; cat "$root/home/aqeel/.config/hypr/hyprland.lua"
echo "== autologin"; cat "$root/run/systemd/system/getty@tty1.service.d/wixzel-welcome.conf"
ls -l "$root/var/lib/wixzel/welcome-done"
