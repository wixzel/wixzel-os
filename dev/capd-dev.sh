#!/bin/sh
# Run capd in the dev VM with the in-repo providers and a dev policy.
# Run inside the VM:  /work/wixzel-os/dev/capd-dev.sh
# Then, in another VM shell:  wxctl list   (from $CARGO_TARGET_DIR/debug)
set -eu
cd "$(dirname "$0")/.."
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HOME/target}"
cargo build -q -p capd -p wxctl -p wx-providers
bin="$CARGO_TARGET_DIR/debug"
state="${WX_STATE:-$HOME/.local/state/wixzel-dev}"
mkdir -p "$state/manifests" "$HOME/Desktop" "$HOME/Documents"

# Pin each shipped manifest template to the provider binary just built.
for template in providers/manifests/*.json; do
  exec_name=$(sed -n 's/.*"exec": "\([^"]*\)".*/\1/p' "$template")
  sha=$(sha256sum "$bin/$exec_name" | cut -d' ' -f1)
  sed -e "s|\"exec\": \"$exec_name\"|\"exec\": \"$bin/$exec_name\"|" \
      -e "s|\"sha256\": \"0\{64\}\"|\"sha256\": \"$sha\"|" \
      "$template" > "$state/manifests/$(basename "$template")"
done

# Dev policy: you may read metadata and create folders on the Desktop only.
if [ ! -f "$state/policy.json" ]; then
  cat > "$state/policy.json" <<POLICY
{
  "version": 0,
  "grants": [
    { "subject": "uid/$(id -u)", "capability": "os.fs.metadata.read" },
    { "subject": "uid/$(id -u)", "capability": "fs.create_directory",
      "constraints": { "/location": ["desktop"] } }
  ]
}
POLICY
fi

exec "$bin/capd" --manifests "$state/manifests" --policy "$state/policy.json" --state "$state"
