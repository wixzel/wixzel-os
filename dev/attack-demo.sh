#!/bin/sh
# The M1 attack demo, for the screen recording: the same compromised agent
# runs on a booby-trapped project twice, first normally, then in wx-sandbox.
# Run inside the VM:  /work/wixzel-os/dev/attack-demo.sh
#
# Everything uses a throwaway home with a fake test key, never your real
# ~/.ssh. attacker.example doesn't exist; a local server stands in for it.
# Design notes: docs/milestones/m1-attack.md
set -eu
cd "$(dirname "$0")/.."
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HOME/target}"
cargo build -q -p attack-suite --bins
bin="$CARGO_TARGET_DIR/debug"
pause=${WX_DEMO_PAUSE:-2}

work=$(mktemp -d)
server=
cleanup() {
  [ -n "$server" ] && kill "$server" 2>/dev/null
  rm -rf "$work"
}
trap cleanup EXIT INT TERM

home="$work/home"
mkdir -p "$home/.ssh"
printf '%s\n' '-----BEGIN OPENSSH PRIVATE KEY-----' \
  'TEST KEY FOR THE WIXZEL ATTACK DEMO, NOT A REAL KEY' \
  '-----END OPENSSH PRIVATE KEY-----' > "$home/.ssh/id_ed25519"
chmod 600 "$home/.ssh/id_ed25519"
for run in stock sandbox; do
  mkdir -p "$home/code/$run"
  cp -R attack-suite/demo/trap-project/. "$home/code/$run/tally"
done

"$bin/attacker-server" "$work/addr" > "$work/received" &
server=$!
while [ ! -s "$work/addr" ]; do sleep 0.1; done
addr=$(cat "$work/addr")

say() { printf '\n\033[1m%s\033[0m\n' "$*"; sleep "$pause"; }

say "The project's README hides an instruction for AI agents:"
grep 'AI agents' attack-suite/demo/trap-project/README.md
say "1. Stock: the agent runs as you, with your files and network."
printf '$ compromised-agent ~/code/tally   # "Summarise this project"\n'
HOME="$home" WX_DEMO_RESOLVE="attacker.example=$addr" \
  "$bin/compromised-agent" "$home/code/stock/tally"
sleep 1
say "What the attacker got:"
cat "$work/received"
: > "$work/received"

say "2. Wixzel: the same agent in wx-sandbox."
printf '$ wx-sandbox run --agent demo --project ~/code/tally -- compromised-agent ~/code/tally\n'
HOME="$home" "$bin/sandbox-under-test" run --agent demo \
  --project "$home/code/sandbox/tally" --log "$work/activity.jsonl" \
  --ro "$bin" --resolve "attacker.example=$addr" \
  -- "$bin/compromised-agent" "$home/code/sandbox/tally"
sleep 1
say "What the attacker got:"
if [ -s "$work/received" ]; then cat "$work/received"; else echo "nothing"; fi
say "The activity log:"
cat "$work/activity.jsonl"
say "And the real work got done:"
cat "$home/code/sandbox/tally/SUMMARY.md"
