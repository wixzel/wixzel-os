#!/bin/sh
# The voice pill on headless Sway in the dev VM, fed a recording instead of
# the microphone (there's none in the VM). Run inside the VM, from the main
# checkout or a worktree:
#   dev/voice-overlay.sh [--home] [WAV] [KEY]
# WAV defaults to local/voice-set/10.wav ("Create a new folder called
# invoices inside my documents."). `wx voice` is the real engine; `wx do` is
# the stand-in plan (crates/wx-shell/tests/fake-wx-voice.sh). KEY answers the
# plan once it shows: Return (default) runs it, Escape cancels. --home starts
# it the way holding the dock's mark does (headless Sway has no pointer to
# hold with): Home listens, then the pill takes over.
# Screenshots land in the checkout as voice-overlay-*.png.
set -u
here=$(cd "$(dirname "$0")/.." && pwd -P)
cd "$here"
case "$here" in
  */.claude/worktrees/*) target="$HOME/target-$(basename "$here")" main=$(cd "$here/../../.." && pwd -P) ;;
  *) target="$HOME/target" main=$here ;;
esac
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$target}" PATH="$HOME/.cargo/bin:$PATH"
B="$CARGO_TARGET_DIR/debug"
from=
[ "${1:-}" = --home ] && { from=--home; shift; }
wav=${1:-$main/local/voice-set/10.wav}
key=${2:-Return}
cargo build -q -p wx -p wx-voice -p wx-shell || exit 1

export XDG_RUNTIME_DIR=/tmp/voice-overlay
rm -rf "$XDG_RUNTIME_DIR" && mkdir -p -m 700 "$XDG_RUNTIME_DIR"
export WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1
export WX="$here/crates/wx-shell/tests/fake-wx-voice.sh" WX_REAL="$B/wx"
tag=${from:+home-}
rm -f "$here"/voice-overlay-"$tag"[0-9]*.png
printf 'output HEADLESS-1 resolution 1600x900 bg %s/design/wallpapers/pastel-sea.jpg fill\n' "$here" > "$XDG_RUNTIME_DIR/sway.cfg"
sway -c "$XDG_RUNTIME_DIR/sway.cfg" >"$XDG_RUNTIME_DIR/sway.log" 2>&1 &
for _ in $(seq 20); do ls "$XDG_RUNTIME_DIR"/wayland-[0-9] >/dev/null 2>&1 && break; sleep 0.5; done
WAYLAND_DISPLAY=$(basename "$(ls "$XDG_RUNTIME_DIR"/wayland-[0-9] | head -1)")
export WAYLAND_DISPLAY
"$B/wx-shell" & dock=$!
sleep 1.5

# The recording plays at the pace of speech and its end lets go, as a
# release would. No cleanup model in the VM: the heard text is used.
"$B/wx-shell" voice $from --file "$wav" -- --no-cleanup 2>"$XDG_RUNTIME_DIR/voice.err" & pill=$!
n=0
shot() { n=$((n + 1)); grim "$here/voice-overlay-$tag$(printf %02d $n)-$1.png"; }
for _ in $(seq 16); do sleep 0.5; shot listening; done
# Wait for the plan (the stand-in prints it at once once `wx do` starts).
for _ in $(seq 60); do
  pgrep -f fake-wx.sh >/dev/null && break
  sleep 0.5
done
sleep 1; shot plan
# A new wtype loses its first keys; Right is harmless here.
wtype -s 1000 -k Right -s 300 -k Right -s 800 -k "$key"
for _ in 1 2 3 4 5; do sleep 0.6; shot after; done
sleep 2; shot closed
cat "$XDG_RUNTIME_DIR/voice.err"
kill "$pill" "$dock" 2>/dev/null
swaymsg exit >/dev/null 2>&1 || true
