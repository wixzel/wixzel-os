# 0007. JSON-RPC over a Unix socket for broker IPC

- **Status:** Accepted
- **Date:** 2026-11-27

## Context
`capd` needs a protocol for its clients (`os-mcp`, the orchestrator, the shell, Settings) and for talking to providers. It must be fast enough for the ≤ 1 ms per-call budget on a Raspberry Pi 5, let the broker identify callers from kernel facts, and support passing file descriptors (handles).

## Decision
JSON-RPC 2.0 over a Unix domain socket. Callers are identified with `SO_PEERCRED` and their cgroup, never by what they claim. Handles are passed as file descriptors with `SCM_RIGHTS`, referenced from the JSON message. The socket is never exposed over TCP.

## Alternatives considered
- **Varlink:** systemd's IPC, with typed interfaces and good tooling. But it's a second protocol next to MCP, and fd passing is less established.
- **D-Bus:** ubiquitous, but heavyweight. Its own policy model would overlap with ours.
- **Binder:** the closest design precedent (capability-style handles), but it needs a kernel driver and Android-specific tooling on the desktop.
- **A binary format** (Cap'n Proto, protobuf): faster to parse, but harder to debug. JSON parsing is well within budget at our message sizes.

## Consequences
- The same message shapes as MCP (also JSON-RPC), so `os-mcp` mostly translates instead of converting between protocols.
- Easy to inspect and test with ordinary tools.
- If profiling on the Pi 5 shows JSON costs too much, a binary encoding can be added behind the same socket without changing the model.
