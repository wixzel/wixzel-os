#!/bin/sh
# Run cargo inside the wixzel-dev VM, in this repository.
# Example: dev/vm-cargo.sh test --workspace
# Build output stays on the VM's own disk ($HOME/target), not the shared folder.
exec limactl shell --workdir /work/wixzel-os wixzel-dev -- \
  sh -c 'export CARGO_TARGET_DIR="$HOME/target" PATH="$HOME/.cargo/bin:$PATH"; exec cargo "$@"' cargo "$@"
