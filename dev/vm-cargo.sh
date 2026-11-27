#!/bin/sh
# Run cargo inside the wixzel-dev VM, in this checkout.
# Example: dev/vm-cargo.sh test --workspace
# The VM mounts the main checkout at /work/wixzel-os, so a git worktree works
# when it sits inside it (for example .claude/worktrees/NAME).
# Build output stays on the VM's own disk: $HOME/target for the main checkout,
# $HOME/target-NAME for a worktree, so parallel checkouts don't share builds.
# It first fetches the sherpa-onnx library crates/voice links and the model
# service's llama.cpp engine and test model (no-ops once they're there).
set -eu
here=$(cd "$(dirname "$0")/.." && pwd -P)
main=$(cd "$(git -C "$here" rev-parse --git-common-dir)/.." && pwd -P)
case "$here" in
  "$main") rel= target='$HOME/target' ;;
  "$main"/*) rel=${here#"$main"} target="\$HOME/target-$(basename "$here")" ;;
  *) echo "vm-cargo: $here is outside $main, which is all the VM mounts" >&2; exit 1 ;;
esac
exec limactl shell --workdir "/work/wixzel-os$rel" wixzel-dev -- \
  sh -c "export CARGO_TARGET_DIR=\"$target\" PATH=\"\$HOME/.cargo/bin:\$PATH\"; dev/fetch-sherpa-onnx.sh && dev/fetch-llama.sh && exec cargo \"\$@\"" cargo "$@"
