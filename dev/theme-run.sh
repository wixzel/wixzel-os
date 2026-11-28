#!/bin/sh
# Light and dark, live, in the dev VM (m4-toolkit.md, "Light and dark"):
# the dock, `wx-shell desktop` and foot terminals on headless Sway, with
# the image's per-user files under a throwaway HOME; then
# `wx-shell theme dark` and `wx-shell theme light` while they run.
# Screenshots land in the checkout as theme-run-*.png. Then Hyprland's own
# config check, as nobody, on the image's loader with each choice, and on
# a whole new-user config.
# Run inside the VM, from the main checkout or a worktree, after
# `cargo build -p wx-shell`.
set -eu
here=$(cd "$(dirname "$0")/.." && pwd -P)
cd "$here"
case "$here" in
  */.claude/worktrees/*) target="$HOME/target-$(basename "$here")" ;;
  *) target="$HOME/target" ;;
esac
B="${CARGO_TARGET_DIR:-$target}/debug"
run=/tmp/theme-run
rm -rf "$run" && mkdir -p -m 700 "$run"
export XDG_RUNTIME_DIR="$run" HOME="$run/home"
unset XDG_CONFIG_HOME WX_THEME
cfg="$HOME/.config"

# The image's skel, with the theme files from the checkout.
mkdir -p "$cfg/foot" "$cfg/wixzel" "$HOME/Desktop"
printf 'include=%s/design/generated/foot.ini\ninclude=~/.config/wixzel/foot-theme.ini\n' "$here" > "$cfg/foot/foot.ini"
printf 'initial-color-theme=light\n' > "$cfg/wixzel/foot-theme.ini"
foot --check-config
echo "notes" > "$HOME/Desktop/Notes.txt"
# The terminal's font, as the image installs it.
mkdir -p "$HOME/.local/share/fonts"
cp design/fonts/JetBrainsMono-Regular.ttf "$HOME/.local/share/fonts/"
fc-cache "$HOME/.local/share/fonts" >/dev/null 2>&1 || true

export WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1
printf 'output HEADLESS-1 resolution 1280x800 bg %s/design/wallpapers/pastel-sea.jpg fill\n' "$here" > "$run/sway.cfg"
sway -c "$run/sway.cfg" >"$run/sway.log" 2>&1 &
for _ in $(seq 20); do ls "$run"/wayland-[0-9] >/dev/null 2>&1 && break; sleep 0.5; done
WAYLAND_DISPLAY=$(basename "$(ls "$run"/wayland-[0-9] | head -1)")
SWAYSOCK=$(ls "$run"/sway-ipc.* | head -1)
export WAYLAND_DISPLAY SWAYSOCK
stop() { swaymsg exit >/dev/null 2>&1 || true; }
trap stop EXIT

"$B/wx-shell" desktop >"$run/desktop.log" 2>&1 &
"$B/wx-shell" >"$run/dock.log" 2>&1 &
# The desktop draws its files and widgets once it has read them.
sleep 6
shot() { grim "$here/theme-run-$1.png"; echo "theme-run: theme-run-$1.png"; }
alive() {
  pgrep -u "$(id -u)" -fx "$B/wx-shell desktop" >/dev/null || { echo "theme-run: the desktop died" >&2; cat "$run/desktop.log"; exit 1; }
  pgrep -u "$(id -u)" -fx "$B/wx-shell" >/dev/null || { echo "theme-run: the dock died" >&2; cat "$run/dock.log"; exit 1; }
}

[ "$("$B/wx-shell" theme)" = light ] || { echo "theme-run: not light by default" >&2; exit 1; }
# The desktop and dock alone, both ways.
shot 1-desktop-light
"$B/wx-shell" theme dark
sleep 1.5
shot 2-desktop-dark
"$B/wx-shell" theme light
sleep 1.5
alive
# Two terminals, half the screen each, one with a line of colour.
foot sh -c 'printf "\033[31mred \033[32mgreen \033[34mblue\033[0m  wixzel theme test\n"; exec sleep 600' >"$run/foot.log" 2>&1 &
sleep 2
foot sh -c 'exec sleep 600' >/dev/null 2>&1 &
sleep 2
shot 3-terminals-light
"$B/wx-shell" theme dark
sleep 1.5
shot 4-terminals-dark
# A terminal opened after the switch starts dark, from foot-theme.ini.
foot sh -c 'printf "opened after the switch\n"; exec sleep 600' >/dev/null 2>&1 &
sleep 2
shot 5-dark-new-terminal
"$B/wx-shell" theme light
sleep 1.5
shot 6-light-again

echo "--- files"
cat "$cfg/wixzel/theme" "$cfg/wixzel/foot-theme.ini" "$cfg/gtk-3.0/settings.ini" "$cfg/gtk-4.0/settings.ini"
alive
stop

echo "--- Hyprland --verify-config (as nobody), the image's loader"
h=/tmp/theme-run-hypr
sudo rm -rf "$h"
sudo -u nobody sh -s "$here" "$h" <<'HY'
set -eu
here=$1 h=$2
mkdir -p "$h/run" "$h/home/.config/wixzel" && chmod 700 "$h/run"
hl() { env -i HOME="$h/home" XDG_RUNTIME_DIR="$h/run" /usr/lib/wixzel/hyprland/bin/Hyprland --verify-config -c "$1" 2>&1 | grep -A3 'parsing result' | tail -n +2 | tr -s '\n' ' '; }
# Each choice loads; to show which theme file ran, the other one is missing.
mkdir -p "$h/gen"
sed "s|/usr/share/wixzel/theme/|$h/gen/|" "$here/image/rpi5/rootfs/usr/share/wixzel/hypr/theme.lua" > "$h/theme.lua"
for choice in none light dark " dark " bogus; do
  for only in light dark; do
    rm -f "$h/gen/"*; cp "$here/design/generated/hyprland-theme-$only.lua" "$h/gen/"
    rm -f "$h/home/.config/wixzel/theme"
    [ "$choice" = none ] || printf '%s\n' "$choice" > "$h/home/.config/wixzel/theme"
    echo "choice=[$choice], only $only present: $(hl "$h/theme.lua")"
  done
done
HY

echo "--- Hyprland --verify-config (as nobody), the whole new-user config"
# Put together as image/rpi5/mkosi.postinst.chroot does (its branding block
# aside), with the dark choice stored.
sudo -u nobody sh -s "$here" "$h" <<'HY'
set -eu
here=$1 h=$2
ex=/usr/lib/wixzel/hyprland/share/hypr/hyprland.lua
{ sed -e 's/^local terminal *= *"kitty"/local terminal    = "foot"/' "$ex"
  cat "$here/image/rpi5/rootfs/usr/share/wixzel/hypr/desktop.lua"
  sed "s|/usr/share/wixzel/theme/|$here/design/generated/|" "$here/image/rpi5/rootfs/usr/share/wixzel/hypr/theme.lua"
} > "$h/hyprland.lua"
for choice in light dark; do
  echo "$choice" > "$h/home/.config/wixzel/theme"
  printf 'choice=%s: ' "$choice"
  env -i HOME="$h/home" XDG_RUNTIME_DIR="$h/run" \
    /usr/lib/wixzel/hyprland/bin/Hyprland --verify-config -c "$h/hyprland.lua" 2>&1 | grep -A2 'parsing result' | tail -n +2 | tr -s '\n' ' '
  echo
done
HY
