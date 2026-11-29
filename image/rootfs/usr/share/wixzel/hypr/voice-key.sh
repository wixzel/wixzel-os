#!/bin/sh
# Talk with Super+V (docs/milestones/m4-agents.md, Part 2 item 3; Settings
# → Voice, m4-settings.md "Sound and Voice, in detail"), bound in
# desktop.lua:
#   voice-key.sh           the key went down: listen (or, while a voice is
#                          listening, send it: `wx-shell voice` does that)
#   voice-key.sh release   the key came up
# Press and hold: letting go sends. Press once (let go within HOLD_MS): it
# keeps listening, and the next press sends.
# Over a window, the words are typed into it, cleaned up (dictation); with
# no window in front, they're a request for `wx do`. Settings' "When a text
# box is focused: Do it" (focused=do in ~/.config/wixzel/voice/settings)
# makes them a request over a window too. Whether the window has a text
# field isn't known from here: any window in front counts.
HOLD_MS=400
run="${XDG_RUNTIME_DIR:-/tmp}/wixzel"
down="$run/voice-key-down"
settings="${XDG_CONFIG_HOME:-$HOME/.config}/wixzel/voice/settings"

now_ms() { date +%s%3N; }

if [ "$1" = release ]; then
  [ -f "$down" ] || exit 0
  start=$(cat "$down")
  rm -f "$down"
  end=$(now_ms)
  case "$start$end" in
    *[!0-9]*) ;; # no clock in milliseconds: treat it as held
    *) [ $((end - start)) -lt "$HOLD_MS" ] && exit 0 ;;
  esac
  exec wx-shell voice --send
fi

rm -f "$down"
# A press that starts listening (none is yet) is timed for its release; a
# press that sends isn't.
if [ ! -S "$run/voice.sock" ]; then
  mkdir -p "$run" && now_ms >"$down"
fi
focused=$(sed -n 's/^[[:space:]]*focused[[:space:]]*=//p' "$settings" 2>/dev/null | tail -n 1 | tr -d ' \t\r')
if [ "$focused" != do ] && hyprctl activewindow -j 2>/dev/null | grep -q '"address"'; then
  exec wx-shell voice --type
fi
exec wx-shell voice
