# 0009. Agent sandbox: bubblewrap and seccomp inside systemd scopes

- **Status:** Proposed. Amended by [ADR-0022](0022-agents-run-with-the-users-rights.md) (2026-11-30): coding agents run outside the sandbox unless the user turns it on for them.
- **Date:** 2026-11-27

## Context
Every agent and capability provider needs an OS-enforced sandbox (architecture §4.4, §4.15). It must:
- give each agent a reliable identity
- hide protected locations completely
- cap CPU and memory
- route network traffic through a filter
- start fast enough for the Raspberry Pi 5 budgets

It must also leave agents feeling free enough to run in their auto-approve modes.

## Decision (proposed)
- **Identity and resources:** each agent runs in its own **systemd scope** (`wx-agent-<agent>-<task>`). The scope's cgroup is the agent's identity for `os-mcp` and `capd`, and carries its CPU and memory caps. *(ADR-0011, proposed, moves identity to a per-task `capd` socket; the scope keeps the caps.)*
- **Filesystem:** **bubblewrap** builds a mount namespace per agent: `/usr` read-only, the project read-write, the rest of home read-only in the Balanced level, protected locations not mounted at all, and a private home for the agent's own config.
- **Processes and IPC:** separate PID and IPC namespaces, so other processes, their `/proc` entries and sockets such as `ssh-agent`'s are invisible.
- **System calls:** a **seccomp** filter blocks mounting, module loading, `ptrace` of other processes, `bpf`, and similar calls. **`no-new-privileges`** stops `sudo` and setuid programs from raising rights.
- **Second wall:** an **SELinux** domain for agents that can't read protected file types (for example `ssh_home_t`), even if the sandbox setup exposed them.
- **Network:** a network namespace whose only way out is an egress filter that applies the agent's host permissions and logs traffic.
- **Packages:** an agent installs packages freely inside its own dev container, never on the host system.
- **Providers:** the same mechanisms, tighter: a fresh one-shot sandbox per call, only the handles that call needs, and no network unless the capability declares it.

## Alternatives considered
- **systemd transient units alone** (`ProtectHome=`, `BindPaths=` and similar): good for services, but less flexible than bubblewrap for building per-agent views at launch.
- **Containers for everything** (Podman): heavier to start and more than agents need. Used only for the dev container.
- **Landlock alone:** a promising, unprivileged file-access control. Could be added as a further layer later, but it doesn't replace namespaces.
- **VMs per agent:** strongest isolation, but too heavy for the Pi 5 and too slow to start.

## Consequences
- bubblewrap is small, audited and already used by Flatpak, and starts in milliseconds.
- Developer tooling inside the sandbox needs care. Profiles must make toolchains and caches work, or agents break.
- A Linux kernel bug could break isolation. SELinux is the backstop, and image updates fix the kernel.
- To validate: start Claude Code under this sandbox in the Lima VM, run the attack suite against it, and measure start-up time on the Pi 5.
