#!/bin/sh
# The ask bar with the whole chain behind it, in the dev VM: capd, the model
# service with a small real model, `wx do --events` and wx-shell on headless
# Sway. Run inside the VM, from the main checkout or a worktree:
#   dev/ask-chain.sh up                          build, fetch, start capd and the model service
#   dev/ask-chain.sh ask "request" [SHOTS] [KEY] type the request in the bar, take SHOTS
#                                                screenshots 4 s apart (default 8), then
#                                                once capd holds the plan, press KEY
#                                                (Return runs, Escape cancels)
#   dev/ask-chain.sh down                        stop capd and the model service
# Everything lives in a throwaway state under /tmp/ask-chain. For the test,
# fs.create_text_file there is set to always ask, so a harmless plan reaches
# the confirm step; the repo's manifests are unchanged. Screenshots land in
# the checkout as ask-chain-*.png.
set -u
here=$(cd "$(dirname "$0")/.." && pwd -P)
cd "$here"
case "$here" in
  */.claude/worktrees/*) target="$HOME/target-$(basename "$here")" ;;
  *) target="$HOME/target" ;;
esac
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$target}" PATH="$HOME/.cargo/bin:$PATH"
export DBUS_SESSION_BUS_ADDRESS="unix:path=/run/user/$(id -u)/bus" XDG_RUNTIME_DIR=/tmp/ask-chain
B="$CARGO_TARGET_DIR/debug" S="$XDG_RUNTIME_DIR/state"

# Qwen2.5 0.5B Instruct, Q4_K_M (Apache-2.0), 491 MB: small enough for the
# VM's memory, an ADR-0010 candidate. Not the default model (Gemma 4 E2B).
MODEL="$here/.cache/models/qwen2.5-0.5b-instruct-q4_k_m.gguf"
MODEL_URL="https://huggingface.co/Qwen/Qwen2.5-0.5B-Instruct-GGUF/resolve/9217f5db79a29953eb74d5343926648285ec7e67/qwen2.5-0.5b-instruct-q4_k_m.gguf"
MODEL_SHA=74a4da8c9fdbcd15bd1f6d01d621410d31c6fc00986f5eb687824e7b93d7a9db

down() {
  pkill -u "$(id -u)" -x capd || true
  pkill -u "$(id -u)" -f "wx-model serve" || true
  sleep 0.5
  rm -rf "$XDG_RUNTIME_DIR/wixzel"
}

wait_for() { for _ in $(seq 120); do [ -S "$1" ] && return 0; sleep 0.5; done; echo "ask-chain: no $1" >&2; exit 1; }

up() {
  dev/fetch-llama.sh >/dev/null
  if ! { [ -f "$MODEL" ] && echo "$MODEL_SHA  $MODEL" | sha256sum -c --status; }; then
    mkdir -p "$(dirname "$MODEL")"
    curl -fsSL --retry 3 -o "$MODEL.part" "$MODEL_URL"
    echo "$MODEL_SHA  $MODEL.part" | sha256sum -c --status || { rm -f "$MODEL.part"; echo "ask-chain: model SHA-256 mismatch" >&2; exit 1; }
    mv "$MODEL.part" "$MODEL"
  fi
  cargo build -q -p capd -p wxctl -p wx-providers -p wx -p orchestrator -p wx-model -p wx-shell -p os-mcp || exit 1
  mkdir -p -m 700 "$XDG_RUNTIME_DIR"
  # The user systemd bus, for the agent's caps (systemd-run --user).
  ln -sfn "/run/user/$(id -u)/bus" "$XDG_RUNTIME_DIR/bus"
  ln -sfn "/run/user/$(id -u)/systemd" "$XDG_RUNTIME_DIR/systemd"
  down
  # capd-dev.sh writes the pinned manifests and dev policy; then capd is
  # restarted on them with the one test change.
  WX_STATE="$S" dev/capd-dev.sh >/dev/null 2>&1 &
  wait_for "$XDG_RUNTIME_DIR/wixzel/capd.sock"
  down
  sed -i 's/"confirmation": "never"/"confirmation": "always"/' "$S/manifests/fs.create_text_file.json"
  "$B/capd" --manifests "$S/manifests" --policy "$S/policy.json" --state "$S" >"$XDG_RUNTIME_DIR/capd.log" 2>&1 &
  wait_for "$XDG_RUNTIME_DIR/wixzel/capd.sock"
  cat > "$XDG_RUNTIME_DIR/models.json" <<J
{ "engine": "$here/.cache/llama/engine/llama", "idle_seconds": 300, "min_available_mb": 256, "default": "qwen",
  "models": { "qwen": { "file": "$MODEL", "sha256": "$MODEL_SHA", "context": 6144 } },
  "backends": {}, "agents": { "orchestrator": { "local": true } }, "log": "$XDG_RUNTIME_DIR/activity.jsonl" }
J
  "$B/wx-model" serve --config "$XDG_RUNTIME_DIR/models.json" >"$XDG_RUNTIME_DIR/model.log" 2>&1 &
  wait_for "$XDG_RUNTIME_DIR/wixzel/models.sock"
  echo "ask-chain: capd and the model service are up (logs in $XDG_RUNTIME_DIR)"
}

ask() {
  export WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1
  rm -f "$here"/ask-chain-*.png
  printf 'output HEADLESS-1 resolution 1600x900 bg %s/design/wallpapers/pastel-sea.jpg fill\n' "$here" > "$XDG_RUNTIME_DIR/sway.cfg"
  sway -c "$XDG_RUNTIME_DIR/sway.cfg" >"$XDG_RUNTIME_DIR/sway.log" 2>&1 &
  for _ in $(seq 20); do ls "$XDG_RUNTIME_DIR"/wayland-[0-9] >/dev/null 2>&1 && break; sleep 0.5; done
  WAYLAND_DISPLAY=$(basename "$(ls "$XDG_RUNTIME_DIR"/wayland-[0-9] | head -1)")
  export WAYLAND_DISPLAY
  "$B/wx-shell" & dock=$!
  sleep 1.5
  "$B/wx-shell" ask 2>"$XDG_RUNTIME_DIR/ask.err" & bar=$!
  sleep 1.5
  audit="$S/audit/audit.jsonl"
  seen=$(grep -c . "$audit" 2>/dev/null || echo 0)
  wtype -s 500 "$1" -s 400 -k Return &
  for t in $(seq 1 "${2:-8}"); do sleep 4; grim "$here/ask-chain-$t.png"; done
  if [ -n "${3:-}" ]; then
    # Wait (up to 3 minutes: a cold model loads first) until capd holds the
    # plan for approval, so the key answers the confirm step.
    for _ in $(seq 180); do
      tail -n +"$((seen + 1))" "$audit" 2>/dev/null | grep '"capability":"plan.run"' | grep -q '"outcome":"pending"' && break
      sleep 1
    done
    sleep 1
    grim "$here/ask-chain-confirm.png"
    # A new wtype loses its first keys; Right is harmless in the bar.
    wtype -s 1000 -k Right -s 300 -k Right -s 1000 -k "$3"
    for t in a b c; do sleep 4; grim "$here/ask-chain-after-$t.png"; done
  fi
  cat "$XDG_RUNTIME_DIR/ask.err"
  kill "$bar" "$dock" 2>/dev/null
  swaymsg exit >/dev/null 2>&1 || true
}

case "${1:-}" in
  up) up ;;
  down) down ;;
  ask) shift; ask "$@" ;;
  *) sed -n '2,14p' "$0" | sed 's/^# \{0,1\}//'; exit 2 ;;
esac
