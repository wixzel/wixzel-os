#!/bin/sh
# Build local/voice-public/: the public benchmark set, from recordings shipped
# inside the model archives. Needs: dev/voice-models.sh whisper-turbo moonshine-tiny
set -eu

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
MODELS="${WX_VOICE_MODELS:-${XDG_DATA_HOME:-$HOME/.local/share}/wixzel/voice/models}"
OUT="$ROOT/local/voice-public"
W="$MODELS/whisper-turbo/test_wavs"
mkdir -p "$OUT"

for n in 0 1; do
  cp "$W/$n.wav" "$OUT/$n.wav"
  grep "^$n.wav " "$W/trans.txt" | cut -d' ' -f2- >"$OUT/$n.txt"
done
cp "$MODELS/moonshine-tiny/test_wavs/0.wav" "$OUT/2.wav"
echo "Ask not what your country can do for you. Ask what you can do for your country." >"$OUT/2.txt"
echo "public set ready in $OUT"
