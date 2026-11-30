#!/bin/sh
# Signs a bundle's manifest.json with the Ed25519 private key in KEY (PEM),
# as manifest.json.sig (hex), after checking the key's public half is one
# the image trusts (image/update-keys), so CI can't publish a bundle no
# image would install. Needs OpenSSL 3.
# Usage: image/rpi5/sign-bundle.sh BUNDLE KEY
set -eu
b=$1
key=$2
src=$(cd "$(dirname "$0")/../.." && pwd)
pub=$(openssl pkey -in "$key" -pubout -outform DER | tail -c 32 | od -An -v -tx1 | tr -d ' \n')
if ! cat "$src"/image/update-keys/*.pub 2>/dev/null | grep -qx "$pub"; then
  echo "sign-bundle: the key's public half ($pub) isn't in image/update-keys" >&2
  exit 1
fi
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
openssl pkeyutl -sign -inkey "$key" -rawin -in "$b/manifest.json" -out "$tmp/sig"
openssl pkey -in "$key" -pubout -out "$tmp/pub.pem"
openssl pkeyutl -verify -pubin -inkey "$tmp/pub.pem" -rawin -in "$b/manifest.json" -sigfile "$tmp/sig" >/dev/null
od -An -v -tx1 "$tmp/sig" | tr -d ' \n' > "$b/manifest.json.sig"
echo "sign-bundle: signed with $pub"
