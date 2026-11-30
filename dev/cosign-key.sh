#!/bin/sh
# Makes the cosign key pair that signs the bootc images (x86-64 and
# arm64-generic; ADR-0026), on the Mac, with Homebrew's cosign. The public
# half goes to image/bootc/usr/share/wixzel/update/cosign.pub (commit it);
# the private half, encrypted with the password cosign asks for, is
# written to DIR/cosign.key. Then, yourself:
#   gh secret set COSIGN_PRIVATE_KEY --repo wixzel/wixzel-os < DIR/cosign.key
#   gh secret set COSIGN_PASSWORD --repo wixzel/wixzel-os   (type the password)
# keep an offline copy of DIR/cosign.key and the password, and delete it here.
# Nothing is uploaded by this script.
# Usage: dev/cosign-key.sh DIR
set -eu
dir=$1
here=$(cd "$(dirname "$0")/.." && pwd)
command -v cosign >/dev/null || { echo "needs cosign: brew install cosign" >&2; exit 1; }
[ -e "$dir/cosign.key" ] && { echo "$dir/cosign.key exists; not overwriting it" >&2; exit 1; }
mkdir -p "$dir"
(cd "$dir" && umask 077 && cosign generate-key-pair)
mkdir -p "$here/image/bootc/usr/share/wixzel/update"
install -m644 "$dir/cosign.pub" "$here/image/bootc/usr/share/wixzel/update/cosign.pub"
rm -f "$dir/cosign.pub"
echo "public key: image/bootc/usr/share/wixzel/update/cosign.pub"
echo "private key: $dir/cosign.key (encrypted). Set the two secrets, back it up offline, then delete it here."
