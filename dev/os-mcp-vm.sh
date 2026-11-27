#!/bin/sh
# Start os-mcp inside the wixzel-dev VM, speaking MCP on this script's stdio.
# Lets an MCP client on the Mac (such as Claude Code) use the VM's capd:
#   claude mcp add wixzel -- /path/to/wixzel-os/dev/os-mcp-vm.sh
# capd must be running in the VM (dev/capd-dev.sh), and os-mcp built there.
exec limactl shell --workdir /work/wixzel-os wixzel-dev -- sh -c 'exec "${CARGO_TARGET_DIR:-$HOME/target}/debug/os-mcp"'
