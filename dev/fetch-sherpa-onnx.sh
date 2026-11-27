#!/bin/sh
# Download the prebuilt sherpa-onnx static library that crates/voice links,
# checked against a pinned SHA-256. The sherpa-onnx-sys build script would
# otherwise download it itself without any check; .cargo/config.toml points it
# at this folder instead, and the build fails if the archive isn't here.
set -eu

VERSION=2.0.1
BASE="https://github.com/k2-fsa/sherpa-onnx/releases/download/v$VERSION"
DIR="$(cd "$(dirname "$0")/.." && pwd)/.cache/sherpa-onnx"

case "$(uname -m)" in
  aarch64 | arm64)
    NAME="sherpa-onnx-v$VERSION-linux-aarch64-static-lib.tar.bz2"
    SHA=b6c6090e40fd18d6812f04fe21260602cd1223d7b5e83ad39dab87ad7c1c031d ;;
  x86_64)
    NAME="sherpa-onnx-v$VERSION-linux-x64-static-lib.tar.bz2"
    SHA=55cfadf65ba50d0afc1a802b7a337942819e51c94a5b5a384def1978f7c70871 ;;
  *) echo "no pinned sherpa-onnx build for $(uname -m)" >&2; exit 1 ;;
esac

mkdir -p "$DIR"
if [ -f "$DIR/$NAME" ] && echo "$SHA  $DIR/$NAME" | sha256sum -c --status; then
  exit 0
fi
curl -fsSL --retry 3 -o "$DIR/$NAME.part" "$BASE/$NAME"
if ! echo "$SHA  $DIR/$NAME.part" | sha256sum -c --status; then
  rm -f "$DIR/$NAME.part"
  echo "$NAME: SHA-256 mismatch, refusing it" >&2
  exit 1
fi
mv "$DIR/$NAME.part" "$DIR/$NAME"
echo "fetched $NAME"
