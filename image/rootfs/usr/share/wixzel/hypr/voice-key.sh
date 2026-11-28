#!/bin/sh
# Hold-to-talk (docs/milestones/m4-agents.md, Part 2 item 3), bound in
# desktop.lua: pressed, it listens; let go (`wx-shell voice --send`), it
# sends. Over a window, the words are typed into it, cleaned up
# (dictation); with no window in front, they're a request for `wx do`.
# Whether the window has a text field isn't known from here: any window
# in front gets typing.
if hyprctl activewindow -j 2>/dev/null | grep -q '"address"'; then
  exec wx-shell voice --type
fi
exec wx-shell voice
