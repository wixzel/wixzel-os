# 0003. Rust for trusted system services

- **Status:** Accepted
- **Date:** 2026-11-27

## Context
The broker, system MCP server and context store are long-running, security-critical services. They do low-level Linux work: Unix sockets, peer credentials, passing file descriptors, seccomp, spawning sandboxed processes. Memory-safety bugs are the leading cause of serious security flaws in system software. There was no prior language preference.

## Decision
Write trusted system services in Rust. Capability providers and agents may be written in any language, because they are separate processes that speak a protocol.

## Alternatives considered
- **Python:** faster to prototype but weaker for a long-lived trusted service, and the broker would likely be rewritten later.
- **Go:** memory-safe, but its threaded runtime makes some low-level process and namespace operations awkward.
- **C/C++:** not memory-safe.

## Consequences
- Rust also suits a Smithay-based compositor later.
- First builds are slow on the 8 GB development machine; incremental builds are fine.
- Keeping providers language-agnostic keeps the interface honest.
