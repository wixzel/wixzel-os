# 0013. The context store lives in `capd`, encrypted with a key in a protected file

- **Status:** Accepted (2026-11-27)
- **Date:** 2026-11-27

## Context
M3 adds the user context store (architecture §4.7, [M3 §A](../milestones/m3.md#a-context-store-v0)): what the OS knows about the user, with each item's source, trust, sensitivity, readers and expiry. Two questions need an answer before code:

1. **Where it runs.** Every read must be checked against the item's readers, the agent's grants and its trust. Those checks are policy, and policy lives in `capd` (CLAUDE.md: enforcement lives in `capd` and the sandbox). Trust labels also feed provenance (M3 §C), which `capd` computes when it checks a plan.
2. **What "encrypted at rest" means** on a machine where `capd` runs as the user (ADR-0011) and the Pi 5 has no TPM.

## Decision
**The store is a module of `capd`** (`crates/capd/src/context.rs`), not a separate service. Agents reach it only through `capd`'s methods (and `os-mcp`'s resources on top), on their task sockets; the user reaches it on the main socket through `wx context`.

**Storage:** one file, `~/.local/state/wixzel/context`, holding the whole store as JSON, sealed with **XChaCha20-Poly1305** (the RustCrypto `chacha20poly1305` crate, pure Rust) under a random 32-byte key with a fresh nonce on every write. The key is in `~/.config/wixzel/context.key` (next to the policy file; `capd --context-key` overrides it), created on first use from the OS's random source with mode 0600. Both folders are protected locations: hidden from every agent's sandbox (`crates/sandbox/src/protected.rs`) and, with the SELinux module, typed `wx_state_home_t`. Writes are atomic (write to a temporary file, `fsync`, rename). A file that fails to decrypt is refused as a whole and kept aside, never half-read.

v0 sizes: at most 4,096 items, 16 KiB per value, the whole file read into memory (well under a megabyte in normal use).

**What this protects, honestly:**
- A copy of the store file on its own (a backup, a sync tool, a file an agent somehow exfiltrated) is unreadable, and changes to it are detected.
- Agents can't open either file: the sandbox hides both and SELinux refuses them.

**What it doesn't:**
- Anyone with the user's whole home (a stolen disk with no full-disk encryption, or malware running as the user outside every sandbox) has the key too. Full-disk encryption covers the stolen disk; nothing at this layer covers malware running as the user, which is outside our threat model's boundary for the store (threat T6 covers it for the OS as a whole).
- The key should move into a hardware- or login-bound store: `systemd-creds` with the TPM where there is one, or the keyring unlocked at login. That's M5 work; the file format keeps a key-id so the change needs no migration.

## Alternatives considered
- **A separate `wx-context` service.** Smaller blast radius for a parsing bug in the store, but every read would need a second hop and a second policy check that must agree with `capd`'s. Revisit if the store grows (search, embeddings).
- **SQLite with SQLCipher.** Real queries, but a C dependency and far more than v0 needs. Revisit with search.
- **Plain JSON, relying on full-disk encryption.** Simpler, but the roadmap and §4.7 promise encryption at rest, and an unencrypted file is one stray backup away from leaking.
- **`systemd-creds --user` now.** Available on Fedora 44, but on machines without a TPM the host key sits on the same disk, so it adds a dependency for little gain in v0.

## Consequences
- `capd` gains one dependency, `chacha20poly1305`. The key, nonces and item ids are read from `/dev/urandom` directly, so no `getrandom` crate.
- The store's checks are written and attack-tested once, in `capd`, next to the rest of policy.
- Losing `context.key` loses the store. `wx context export` (plain JSON, to a file the user names) is the backup until M5.
- Sensitive categories (finance, health, identity) can't use this store until the key is bound to login or hardware.
