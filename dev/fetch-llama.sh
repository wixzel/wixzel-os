#!/bin/sh
# Download the pinned llama.cpp release (the model service's local engine)
# and the very small test model into .cache/llama, each checked against a
# pinned SHA-256. A no-op once both are there. Offline, it says what it
# couldn't fetch and fails. Design notes: docs/milestones/m2-model-service.md.
set -eu

VERSION=b12810
BASE="https://github.com/ggml-org/llama.cpp/releases/download/$VERSION"
DIR="$(cd "$(dirname "$0")/.." && pwd)/.cache/llama"

case "$(uname -m)" in
  aarch64 | arm64)
    NAME="llama-$VERSION-bin-ubuntu-arm64.tar.gz"
    SHA=993d6b073e097bc987d2a34dbc49bab47f79eb2470339c15e34aba3f28aa44d9 ;;
  x86_64)
    NAME="llama-$VERSION-bin-ubuntu-x64.tar.gz"
    SHA=63b94be37dcc34cb4933554d4f998e9649841b23da7ffc71d1f66d63762464d7 ;;
  *) echo "no pinned llama.cpp build for $(uname -m)" >&2; exit 1 ;;
esac

# Karpathy's tinyllamas stories260K (MIT), 1.2 MB: the test model.
MODEL=stories260K.gguf
MODEL_URL="https://huggingface.co/ggml-org/models-moved/resolve/499bc8821c6b12b4e53c5bffcb21ec206f212d81/tinyllamas/$MODEL"
MODEL_SHA=270cba1bd5109f42d03350f60406024560464db173c0e387d91f0426d3bd256d

# fetch URL FILE SHA
fetch() {
  if [ -f "$2" ] && echo "$3  $2" | sha256sum -c --status; then
    return 0
  fi
  if ! curl -fsSL --retry 3 -o "$2.part" "$1"; then
    rm -f "$2.part"
    echo "fetch-llama: couldn't download $1 (offline?)" >&2
    exit 1
  fi
  if ! echo "$3  $2.part" | sha256sum -c --status; then
    rm -f "$2.part"
    echo "fetch-llama: $(basename "$2"): SHA-256 mismatch, refusing it" >&2
    exit 1
  fi
  mv "$2.part" "$2"
  echo "fetched $(basename "$2")"
}

mkdir -p "$DIR"
fetch "$BASE/$NAME" "$DIR/$NAME" "$SHA"
fetch "$MODEL_URL" "$DIR/$MODEL" "$MODEL_SHA"
if [ ! -x "$DIR/llama-$VERSION/llama" ] || [ ! -f "$DIR/llama-$VERSION/.from-$SHA" ]; then
  rm -rf "$DIR/llama-$VERSION"
  tar -xzf "$DIR/$NAME" -C "$DIR"
  touch "$DIR/llama-$VERSION/.from-$SHA"
fi
ln -sfn "llama-$VERSION" "$DIR/engine"
