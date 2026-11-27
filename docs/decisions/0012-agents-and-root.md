# 0012. Agents and root: approved, fenced steps, never unfenced root

- **Status:** Accepted
- **Date:** 2026-11-27

## Context
Some real tasks need root: installing nginx, writing `/etc`, loading a kernel module, editing a system service. Today people let agents run `sudo`, which gives an AI root on the machine. Root can read every secret, switch off the sandbox, `capd` and SELinux, rewrite the audit log, and install something that runs at every boot. One bad instruction with root breaks every other guarantee in the architecture (§4.15, threats T1, T2, T7).

The Full access level (architecture §4.4) is meant to behave like other OSs, where agents can be handed `sudo`. So it has to be decided whether Full access includes root.

## Decision
**An agent never holds unfenced root, at any level, Full access included.** Root work reaches the system through these routes, from safest to most powerful:

1. **Capabilities for common system changes** (M2): install a package, write a config file in an allowed path under `/etc`, enable or restart a service. The agent calls them through `os-mcp`. Each is `consequential`: you see the exact change, such as a diff, and approve it, and "Always for this project" is available for the same path or service. Only what was named is changed, it's logged, and it can be rolled back. Paths such as `/etc/sudoers`, `/etc/shadow` and Wixzel's own config are never writable this way.
2. **Claude suggests, you run it** (M2): for anything no capability covers, the agent shows the command and why, and you run it yourself, in your own terminal, outside every sandbox.
3. **One approved root command** (M4, with the approval panel): shown in full on the trusted surface, with a risk label from a deterministic parser. A snapshot is taken first. It runs in an SELinux domain that can't touch Wixzel's guardrails (policy, profiles, the audit log, `capd`, the model service's settings) or protected locations (`~/.ssh`, keyrings, browser profiles). It's logged, and it's approved every time, never "always".
4. **A time-limited root session** (M4): turned on only in Settings, never from a prompt, for a set time (for example 30 minutes), with a red indicator while it's on. The agent's `sudo` works without asking, in the same SELinux fence as route 3. A snapshot is taken when it starts, and every command is logged.

Full access removes the sandbox's walls but not this rule. Its warning says root is available only through routes 1–4.

## Alternatives considered
- **Never any root, even fenced** (routes 1 and 2 only): the strongest and simplest, but every sysadmin job beyond the capabilities falls back to the user typing commands, and people would leave the protected path to get work done.
- **Like other OSs: Full access may hand the agent real `sudo`** after a strong warning. Maximum freedom, but an agent with real root can switch off the guardrails and edit the log, so the activity log and every promise built on it would only hold while the agent behaves.

## Consequences
- Agents can still do real system work, with you seeing and approving each change.
- Root can still do serious damage inside its fence, for example wiping a disk or breaking the network. Snapshots make system changes reversible, not data lost outside them. That's why root is never "always" and never offered in a prompt.
- Routes 3 and 4 need the trusted approval panel, an SELinux domain for root commands, and system snapshots, so they come in M4. Until then, routes 1 and 2 cover root work.
- The fence for routes 3 and 4 is itself a guardrail and gets attack-suite tests: a fenced root command tries to edit policy, read `~/.ssh`, stop `capd`, rewrite the audit log, and switch SELinux to permissive, and each must fail.
- The system-change capabilities need a privileged provider path in `capd` (a provider that runs with just the rights for its one change). Designed in M2's design notes.
