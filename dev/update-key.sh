#!/bin/sh
# Makes the Ed25519 key pair that signs the Pi's updates (ADR-0026), on the
# Mac. The public half goes into image/update-keys/NAME.pub (commit it);
# the private half is written to PRIVATE, for you to put in the
# WX_UPDATE_KEY Actions secret and an offline backup, then delete:
#   gh secret set WX_UPDATE_KEY --repo wixzel/wixzel-os < PRIVATE
# Nothing is uploaded by this script. Needs OpenSSL 3 (Homebrew's openssl@3
# on macOS: the system's LibreSSL may lack Ed25519).
# Usage: dev/update-key.sh NAME PRIVATE
set -eu
name=$1
priv=$2
here=$(cd "$(dirname "$0")/.." && pwd)
ossl=openssl
for o in /opt/homebrew/opt/openssl@3/bin/openssl /usr/local/opt/openssl@3/bin/openssl; do
  [ -x "$o" ] && ossl=$o && break
done
[ -e "$priv" ] && { echo "$priv exists; not overwriting it" >&2; exit 1; }
case $name in *[!a-z0-9-]*|'') echo "NAME: lower-case letters, digits and dashes" >&2; exit 1 ;; esac
(umask 077 && "$ossl" genpkey -algorithm ed25519 -out "$priv")
pub=$("$ossl" pkey -in "$priv" -pubout -outform DER | tail -c 32 | od -An -v -tx1 | tr -d ' \n')
printf '# %s, made %s\n%s\n' "$name" "$(date -u +%Y-%m-%d)" "$pub" > "$here/image/update-keys/$name.pub"
echo "public key: image/update-keys/$name.pub ($pub)"
echo "private key: $priv (mode 600). Put it in the secret, back it up offline, then delete it here."
