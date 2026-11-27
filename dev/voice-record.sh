#!/bin/sh
# Record the voice benchmark set on the Mac: one 16 kHz mono WAV per line of
# dev/voice-prompts.txt, saved with the line as its transcript in
# local/voice-set/ (ignored by git; the VM sees it through the shared folder).
# Usage: dev/voice-record.sh [FIRST]   (start at prompt FIRST, default 1)
# Uses the built-in microphone (not Bluetooth buds, which lower the quality);
# set WX_MIC=":Name" to pick another
# (list them: ffmpeg -f avfoundation -list_devices true -i "").
set -eu

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="$ROOT/local/voice-set"
MIC="${WX_MIC:-:MacBook Air Microphone}"
FIRST="${1:-1}"
command -v ffmpeg >/dev/null || { echo "needs ffmpeg (brew install ffmpeg)" >&2; exit 1; }
mkdir -p "$OUT"
FIFO="$OUT/.stop"
trap 'rm -f "$FIFO"' EXIT

n=0
total=$(grep -c . "$ROOT/dev/voice-prompts.txt")
while IFS= read -r line <&3; do
  [ -n "$line" ] || continue
  n=$((n + 1))
  [ "$n" -ge "$FIRST" ] || continue
  id=$(printf '%02d' "$n")
  while :; do
    printf '\n[%s/%s] Read this aloud, naturally:\n\n    %s\n\n' "$n" "$total" "$line"
    printf 'Enter to start recording (s to skip, q to quit): '
    read -r answer
    case "$answer" in s) break ;; q) exit 0 ;; esac
    # ffmpeg stops when it reads "q" on stdin, so it gets a pipe we write to.
    # (Signals don't work here: sh starts background jobs ignoring SIGINT.)
    rm -f "$FIFO"
    mkfifo "$FIFO"
    ffmpeg -loglevel error -y -f avfoundation -i "$MIC" \
      -ar 16000 -ac 1 -c:a pcm_s16le "$OUT/$id.wav" <"$FIFO" &
    pid=$!
    exec 4>"$FIFO"
    printf 'Recording... Enter to stop. '
    read -r _
    printf q >&4
    exec 4>&-
    wait "$pid" 2>/dev/null || true
    rm -f "$FIFO"
    printf 'Saved %s.wav. Enter to keep it, r to redo: ' "$id"
    read -r answer
    if [ "$answer" != r ]; then
      printf '%s\n' "$line" >"$OUT/$id.txt"
      break
    fi
  done
done 3<"$ROOT/dev/voice-prompts.txt"
echo
echo "Done. In the VM: target/release/wx-voice-bench --set local/voice-set"
