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
mkdir -p "$state/manifests" "$HOME/Desktop" "$HOME/Documents" "$HOME/Downloads"

# Pin each shipped manifest template to the provider binary just built.
for template in providers/manifests/*.json; do
  exec_name=$(sed -n 's/.*"exec": "\([^"]*\)".*/\1/p' "$template")
  sha=$(sha256sum "$bin/$exec_name" | cut -d' ' -f1)
  sed -e "s|\"exec\": \"$exec_name\"|\"exec\": \"$bin/$exec_name\"|" \
      -e "s|\"sha256\": \"0\{64\}\"|\"sha256\": \"$sha\"|" \
      "$template" > "$state/manifests/$(basename "$template")"
done

# Dev policy: everything, except that new folders go on the Desktop only
# (so there's a refusal to see). Delete policy.json to get this default back.
if [ ! -f "$state/policy.json" ]; then
  me="uid/$(id -u)"
  cat > "$state/policy.json" <<POLICY
{
  "version": 0,
  "grants": [
    { "subject": "$me", "capability": "os.fs.metadata.read" },
    { "subject": "$me", "capability": "fs.create_directory",
      "constraints": { "/location": ["desktop"] } },
    { "subject": "$me", "capability": "fs.list_directory" },
    { "subject": "$me", "capability": "fs.search" },
    { "subject": "$me", "capability": "fs.read_text" },
    { "subject": "$me", "capability": "fs.create_text_file" },
    { "subject": "$me", "capability": "fs.rename" },
    { "subject": "$me", "capability": "fs.copy_into" },
    { "subject": "$me", "capability": "fs.delete" },
    { "subject": "$me", "capability": "fs.replace_text_file" },
    { "subject": "$me", "capability": "os.system.info" },
    { "subject": "$me", "capability": "reader.extract" },
    { "subject": "$me", "capability": "settings.read" },
    { "subject": "$me", "capability": "settings.sound.set" },
    { "subject": "$me", "capability": "settings.appearance.set" },
    { "subject": "$me", "capability": "settings.wifi.set" },
    { "subject": "$me", "capability": "settings.bluetooth.set" },
    { "subject": "$me", "capability": "settings.default_apps.set" },
    { "subject": "$me", "capability": "settings.voice.set" }
  ]
}
POLICY
fi

exec "$bin/capd" --manifests "$state/manifests" --policy "$state/policy.json" --state "$state"
