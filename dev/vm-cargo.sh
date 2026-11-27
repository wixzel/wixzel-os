#!/bin/sh
# Run cargo inside the wixzel-dev VM, in this repository.
# Example: dev/vm-cargo.sh test --workspace
# Build output stays on the VM's own disk ($HOME/target), not the shared folder.
# It first fetches the sherpa-onnx library crates/voice links (a no-op once it's there).
exec limactl shell --workdir /work/wixzel-os wixzel-dev -- \
  sh -c 'export CARGO_TARGET_DIR="$HOME/target" PATH="$HOME/.cargo/bin:$PATH"; dev/fetch-sherpa-onnx.sh && exec cargo "$@"' cargo "$@"
