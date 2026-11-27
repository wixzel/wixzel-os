# 0001. Build on the Linux kernel and an existing base distribution

- **Status:** Accepted
- **Date:** 2026-11-27

## Context
The goal is a laptop/desktop OS people actually use. Writing a kernel, drivers and a package ecosystem first would consume years before reaching the parts that make this OS different. Android, ChromeOS and SteamOS show that an OS with its own identity can be built on the Linux kernel.

## Decision
Use the Linux kernel and an existing base distribution's packages, drivers and plumbing. Our work is the system layer (broker, system MCP server, context store, AI model service, voice service) and the shell/GUI.

## Alternatives considered
- **Own kernel first:** stalls on hardware support. Deferred, possibly as a late step.
- **AOSP:** needs an x86-64 build machine with ~64 GB RAM and ~400 GB disk; no Google Play without certification; poor desktop app support. Better suited to phones.
- **Linux From Scratch:** excellent for learning, impractical to maintain as a product.

## Consequences
- Hardware support, security patches and app compatibility come from upstream.
- Our guarantees cover our system layer and sandboxed apps only. Unsandboxed native apps keep normal Linux user rights.
- A capability-based kernel of our own remains possible later, with this system layer as its spec.
