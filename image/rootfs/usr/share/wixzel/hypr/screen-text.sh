#!/bin/sh
# Text on the screen to the clipboard (desktop.lua: Super+Shift+T;
# m4-agents.md, "Also from Omarchy"). Drag out an area with slurp (Esc
# cancels); Tesseract reads it on this device, nothing leaves it; the text
# goes on the clipboard and the shell's notification service says so.
set -u
say() {
  gdbus call --session --dest org.freedesktop.Notifications \
    --object-path /org/freedesktop/Notifications \
    --method org.freedesktop.Notifications.Notify \
    "Screen text" 0 "" "$1" "$2" "[]" "{}" 4000 >/dev/null 2>&1
}
geo=$(slurp) || exit 0
dir=$(mktemp -d) || exit 1
trap 'rm -rf "$dir"' EXIT
grim -g "$geo" "$dir/area.png" || exit 1
text=$(tesseract "$dir/area.png" - 2>/dev/null | sed -e 's/[[:space:]]*$//' -e '/./,$!d')
if [ -z "$(printf %s "$text" | tr -d '[:space:]')" ]; then
  say "No text found" "Try a bigger area, or one with clearer text."
  exit 0
fi
printf %s "$text" | wl-copy
say "Text copied" "$(printf %s "$text" | head -c 120)"
exit 0
