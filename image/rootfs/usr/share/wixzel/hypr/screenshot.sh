#!/bin/sh
# Take a screenshot (desktop.lua: Print, Super+Shift+S). screen: the whole
# screen; area: one dragged out with slurp (Esc cancels). Saves it to
# Pictures/Screenshots, copies it, and tells the shell's notification service.
set -u
pics=$(xdg-user-dir PICTURES 2>/dev/null)
[ -n "$pics" ] && [ "$pics" != "$HOME" ] || pics="$HOME/Pictures"
dir="$pics/Screenshots"
mkdir -p "$dir" || exit 1
file="$dir/Screenshot $(date '+%Y-%m-%d at %H.%M.%S').png"
case "${1:-screen}" in
  area)
    geo=$(slurp) || exit 0
    grim -g "$geo" "$file" || exit 1 ;;
  *)
    grim "$file" || exit 1 ;;
esac
wl-copy --type image/png < "$file" 2>/dev/null
gdbus call --session --dest org.freedesktop.Notifications \
  --object-path /org/freedesktop/Notifications \
  --method org.freedesktop.Notifications.Notify \
  "Screenshots" 0 "" "Screenshot saved" "In Pictures/Screenshots, and copied." "[]" "{}" 4000 >/dev/null 2>&1
exit 0
