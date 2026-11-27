#!/bin/sh
# Build local/voice-names/: the names test set (docs/milestones/m3-voice.md),
# spoken by a public text-to-speech voice from dev/voice-names.txt.
# Needs: espeak-ng, and dev/voice-models.sh tts-libritts (it fetches it).
set -eu

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
MODELS="${WX_VOICE_MODELS:-${XDG_DATA_HOME:-$HOME/.local/share}/wixzel/voice/models}"
OUT="${1:-$ROOT/local/voice-names}"
command -v espeak-ng >/dev/null || { echo "voice-names-set: install espeak-ng" >&2; exit 1; }
"$ROOT/dev/voice-models.sh" tts-libritts
cd "$ROOT"
cargo run -q -p wx-voice --example voice-names-set -- dev/voice-names.txt "$MODELS/tts-libritts" "$OUT"
echo "names set ready in $OUT"
