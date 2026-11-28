#!/bin/sh
# Regenerate the names test set (docs/milestones/m3-voice.md#test-data) in
# crates/voice/tests/data/names, spoken by a public text-to-speech voice from
# dev/voice-names.txt, and rewrite its SHA256SUMS.
#
# The set is stored in the repository and the tests check it against
# SHA256SUMS, because synthesis isn't reproducible: two runs on the same
# machine give slightly different audio, and x86-64 and arm64 differ more.
# Only regenerate when dev/voice-names.txt changes, then re-measure the WER
# numbers in docs/milestones/m3-voice.md on the new audio.
#
# Usage: dev/voice-names-set.sh [OUT]   (default: the stored set)
# Needs: espeak-ng, and dev/voice-models.sh tts-libritts (it fetches it).
set -eu

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
MODELS="${WX_VOICE_MODELS:-${XDG_DATA_HOME:-$HOME/.local/share}/wixzel/voice/models}"
OUT="${1:-$ROOT/crates/voice/tests/data/names}"
command -v espeak-ng >/dev/null || { echo "voice-names-set: install espeak-ng" >&2; exit 1; }
"$ROOT/dev/voice-models.sh" tts-libritts
cd "$ROOT"
rm -rf "$OUT.new"
cargo run -q -p wx-voice --example voice-names-set -- dev/voice-names.txt "$MODELS/tts-libritts" "$OUT.new"
cp "$OUT/README.md" "$OUT.new/" 2>/dev/null || true
(cd "$OUT.new" && find . -type f ! -name SHA256SUMS ! -name '.*' | sed 's|^\./||' | LC_ALL=C sort | xargs sha256sum > SHA256SUMS)
rm -rf "$OUT"
mv "$OUT.new" "$OUT"
echo "names set ready in $OUT; re-measure docs/milestones/m3-voice.md"
