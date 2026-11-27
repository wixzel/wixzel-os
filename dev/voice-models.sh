#!/bin/sh
# Download speech models for crates/voice, each checked against a pinned
# SHA-256, into $WX_VOICE_MODELS (default ~/.local/share/wixzel/voice/models).
# Usage: dev/voice-models.sh [MODEL...]   (no arguments: all of them)
# Models: vad parakeet-0.6b parakeet-110m moonshine-base moonshine-tiny whisper-turbo
# Also: tts-libritts, the public voice that speaks the names test set
# (dev/voice-names-set.sh); not fetched by default.
set -eu

RELEASES="https://github.com/k2-fsa/sherpa-onnx/releases/download"
DIR="${WX_VOICE_MODELS:-${XDG_DATA_HOME:-$HOME/.local/share}/wixzel/voice/models}"

# name  file  sha256  folder inside the archive  [release, default asr-models]
model() {
  case "$1" in
    vad) echo "silero_vad.onnx 9e2449e1087496d8d4caba907f23e0bd3f78d91fa552479bb9c23ac09cbb1fd6 -" ;;
    parakeet-0.6b) echo "sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8.tar.bz2 6fc4426b54aa549a0019b8a75b8dea59164e71790a37ac56a045ad57f915f714 sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8" ;;
    parakeet-110m) echo "sherpa-onnx-nemo-parakeet_tdt_transducer_110m-en-36000-int8.tar.bz2 f628312e9fdf8686374cb01a69425c41732529d540860311f16f37cbc32cfe9b sherpa-onnx-nemo-parakeet_tdt_transducer_110m-en-36000-int8" ;;
    moonshine-base) echo "sherpa-onnx-moonshine-base-en-quantized-2026-02-27.tar.bz2 43232c1d13013d37317163baec3135bd771a186a4356f28c889bab453bb0e891 sherpa-onnx-moonshine-base-en-quantized-2026-02-27" ;;
    moonshine-tiny) echo "sherpa-onnx-moonshine-tiny-en-quantized-2026-02-27.tar.bz2 9ec31b342d8fa3240c3b81b8f82e1cf7e3ac467c93ca5a999b741d5887164f8d sherpa-onnx-moonshine-tiny-en-quantized-2026-02-27" ;;
    # GitHub publishes no digest for this older asset: the hash was taken on
    # first download (trust on first use).
    whisper-turbo) echo "sherpa-onnx-whisper-turbo.tar.bz2 b11acbbcd660b44a8e0df33724feb5aaa709cf65668f2823d59f656312544f22 sherpa-onnx-whisper-turbo" ;;
    tts-libritts) echo "vits-piper-en_US-libritts_r-medium-int8.tar.bz2 7e4552e239988f4896872822b56e99e0e9e00958164e3f6bdf5ee14391fbe829 vits-piper-en_US-libritts_r-medium-int8 tts-models" ;;
    *) return 1 ;;
  esac
}

fetch() {
  spec=$(model "$1") || { echo "unknown model: $1" >&2; exit 1; }
  set -- "$1" $spec
  name=$1 file=$2 sha=$3 folder=$4 release=${5:-asr-models}
  if [ -e "$DIR/$name" ]; then
    echo "$name: already there"
    return
  fi
  mkdir -p "$DIR"
  tmp="$DIR/.$name.part"
  rm -rf "$tmp"
  echo "$name: downloading $file"
  curl -fSL --retry 3 --progress-bar -o "$tmp" "$RELEASES/$release/$file"
  if ! echo "$sha  $tmp" | sha256sum -c --status; then
    rm -f "$tmp"
    echo "$name: SHA-256 mismatch, refusing it" >&2
    exit 1
  fi
  if [ "$folder" = - ]; then
    mv "$tmp" "$DIR/$name"
  else
    mkdir -p "$DIR/.$name.x"
    tar -xjf "$tmp" -C "$DIR/.$name.x"
    rm -f "$tmp"
    mv "$DIR/.$name.x/$folder" "$DIR/$name"
    rm -rf "$DIR/.$name.x"
  fi
  echo "$name: ready in $DIR/$name"
}

if [ $# -eq 0 ]; then
  set -- vad parakeet-0.6b parakeet-110m moonshine-base moonshine-tiny whisper-turbo
fi
for m in "$@"; do fetch "$m"; done
