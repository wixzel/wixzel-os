# 0002. Meanings of capability, provider, grant, handle

- **Status:** Proposed
- **Date:** 2026-11-27

## Context
"Capability" has three common meanings: a callable function (the original brief), an unforgeable token of authority (security literature), and a Linux privilege bit (`CAP_*`, also used in Android's `init.rc`). Mixing them causes design bugs, especially since our security model is capability-based in the security sense.

## Decision
- **Capability:** a callable function the system offers, with a contract.
- **Provider:** the sandboxed program implementing a capability.
- **Grant:** authority to invoke a capability, scoped by constraints, purpose (task) and time.
- **Handle:** a concrete resource passed to a provider, usually a file descriptor.

"Capability" never means authority. Linux privilege bits are always written `CAP_*` or "Linux capabilities".

## Consequences
Code, APIs and docs follow these names. See the glossary in [architecture.md](../architecture.md#1-terminology).
