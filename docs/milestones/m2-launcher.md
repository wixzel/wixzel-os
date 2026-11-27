# M2 · the agent launcher: design notes

> **Status:** written 2026-11-27, before the code. It covers how M2 §A builds `wx run` from M1's `wx-sandbox` ([m1-attack.md](m1-attack.md)), with identity from [ADR-0011](../decisions/0011-agent-identity.md), the mechanism from [ADR-0009](../decisions/0009-agent-sandbox.md) and root from [ADR-0012](../decisions/0012-agents-and-root.md). Parent spec: [m2.md](m2.md#a-the-agent-launcher).

## Checked in the dev VM first (Fedora 44, bubblewrap 0.12, systemd 259, SELinux enforcing), 2026-11-27

| Question | Result |
|---|---|
| Can a user-level scope cap an agent without root? | Yes: `systemd-run --user --scope -p MemoryMax=…` works; the user's manager has `cpu`, `memory`, `io` and `pids`, and `cgroup.freeze` is writable by the user |
| Can the home be an overlay, so the agent's writes stay private? | Yes, unprivileged, with SELinux enforcing: writes, renames and new folders (`~/.npm`) land in a private upper layer; the real home is untouched; `~/.ssh` can still be covered on top |
| Are protected files labelled for an SELinux wall? | Yes: `~/.ssh` is `ssh_home_t`. `selinux-policy-devel` and `checkpolicy` are installed |
| Is there a seccomp builder in Rust? | `seccompiler` 0.5 (rust-vmm, used by Firecracker; Apache-2.0 or BSD-3), aarch64 and x86-64 |

## Pieces

| Crate | What changes |
|---|---|
| `crates/wx` (new) | The `wx` command: `run`, `stop`, `ps`, `trust`, `requests`, `allow`, `deny`, `permissions`, `revoke`, `reset`, `do`, `undo`, `log`. Runs as the user, outside every sandbox |
| `crates/sandbox` | Becomes the library that builds the view (mounts, environment, seccomp, the egress filter, the relays) for both `wx run` and M1's `wx-sandbox`, which stays for the attack demo |
| `crates/capd` | `agent.start`, task sockets, tasks in the policy, and network decisions for the egress filter |
| `profiles/` (new) | One profile per agent, shipped with the system |
| `selinux/` (new) | The `wixzel_agent` policy module |

## Launching: `wx run claude ~/code/app`

1. **Profile:** `wx` loads `profiles/claude.json` and the user's level for this agent and project.
2. **Trust:** if the project isn't trusted yet, `wx` asks in its own terminal before anything starts, then tells `capd`.
3. **Task:** `wx` calls `agent.start` on `capd`'s main socket and keeps that connection open for the task's life. `capd` mints the task ID, creates `$XDG_RUNTIME_DIR/wixzel/tasks/<task>/capd.sock` and answers with the task ID and the socket path.
4. **Scope:** `wx` runs `systemd-run --user --scope --unit=wx-agent-claude-<task> -p MemoryMax=… -p CPUQuota=… -p TasksMax=…` around the rest. `--scope` keeps `wx` as the parent, so `--die-with-parent` still holds.
5. **Egress filter and relays:** `wx` starts the egress filter on a socket of its own (as in M1) and the model relay's socket (§E). The egress filter asks `capd` for each new host's decision, so remembered choices, pending requests and the audit log all live in one place.
6. **Sandbox:** `wx` starts bubblewrap with the view below, the seccomp filter on a file descriptor (`--seccomp`), the SELinux label (`--exec-label`), and the relay as the first program, which then runs the agent.
7. **End:** when the agent exits, `wx` closes its `agent.start` connection. `capd` closes the task socket and expires the task's grants. The scope ends with its last process.

## The view

Mounts, in order (later ones cover earlier ones):

1. `/usr`, the library and binary links, `/etc` (read-only); `/opt` if it exists. With the dev container (§C), an overlay per agent and project over `/usr`, `/etc` and `/var` instead.
2. Private `/proc`, `/dev`, `/tmp`.
3. **The home as an overlay:** the real home as the lower layer, `~/.local/share/wixzel/agents/<agent>/home` as the upper. The agent sees your home and can write anywhere in it, but its writes stay in its own layer: its config (`~/.claude.json`, `~/.codex/`), caches (`~/.npm`, `~/.cargo/registry`) and everything else. This replaces M1's read-only home, and answers "the agent's own private home" in ADR-0009 without listing every path an agent might write.
4. **Protected locations covered** (M1's list, plus `~/.local/share/wixzel`, which holds every agent's layer). Covered after the overlay, so writes there go to an empty tmpfs.
5. The **project read-write at its real path**, so the agent's edits are real.
6. `/run/wx/capd.sock` (the task socket), `/run/wx/egress.sock`, `/run/wx/models.sock`, and the `wx-sandbox` relay binary.

**Why an overlay and not a read-only home:** agents and their tools write all over the home (config, caches, history), and many write by renaming a temporary file over the old one, which fails on a read-only home and on a bind-mounted file. The overlay lets them, while keeping your real dotfiles and caches unchanged. Private caches also matter for safety: an agent that shares your real `~/.cargo/registry` could plant a poisoned package for your own builds.

**A caveat to test:** overlayfs doesn't promise a consistent view when the lower layer changes while it's mounted. If you edit a file in your home (outside the project) while an agent runs, the agent may see the old or the new version. The project isn't affected, since it's bound directly. If this causes real problems, the fallback is M1's read-only home plus private folders named by the profile.

**Resetting:** `wx reset claude` deletes the agent's home layer, which logs it out and clears its caches. `wx reset claude ~/code/app` deletes only that project's dev container.

## Profiles

```json
{
  "name": "claude",
  "title": "Claude Code",
  "command": "claude",
  "level": "balanced",
  "hosts": ["api.anthropic.com", "statsig.anthropic.com", "sentry.io"],
  "mcp": { "kind": "flag", "args": ["--mcp-config", "{config}"] },
  "env": {},
  "limits": { "memory_mb": 4096, "cpu_percent": 200, "tasks": 512 }
}
```

- `hosts`: the agent's own service hosts, added to the level's host list. The exact list for each agent is checked against what it really contacts, when real agents are tested after Phase 4.
- `mcp`: how the agent learns about `os-mcp`. `flag` adds arguments (`{config}` becomes a file `wx` writes); `file` writes an entry into a config file inside the agent's home layer, for Codex's `~/.codex/config.toml`. `wx` writes it before launch, so the user never configures MCP.
- A profile can only narrow its level: it can't add protected locations, raise limits above the level's, or drop the seccomp filter.
- Profiles live in `/usr/share/wixzel/profiles` (in the dev VM, `profiles/` in the repo). A user's own agents (`wx run --agent NAME -- COMMAND`) get a Strict profile with no hosts.

## Wrapped commands

- `wx install-wrappers` (the image does it at build time) creates a small wrapper per profile in `~/.local/share/wixzel/bin` (in the image, `/usr/libexec/wixzel/bin`), put first on `PATH` by the login shell's profile.
- The wrapper finds the real program as the next match on `PATH` after its own folder, and runs `wx run <agent> -- <real program> "$@"` with the current folder as the project.
- Inside the sandbox, the wrapper folder isn't on `PATH`, so an agent that starts another copy of itself just runs it in the same sandbox.
- **The nudge:** `wx ps` and `wx` at start-up note known agent programs found on `PATH` that aren't behind a wrapper.

## Environment

As in M1: cleared, then the safe list, `HOME`, the proxy variables, `WX_AGENT` and `WX_TASK`, and the profile's `env`. `PATH` without the wrapper folder.

## Seccomp

Default allow, with these calls refused with `EPERM`:

- `mount`, `umount2`, `pivot_root`, `move_mount`, `fsopen`, `fsconfig`, `fsmount`, `open_tree`
- `init_module`, `finit_module`, `delete_module`, `kexec_load`, `kexec_file_load`
- `bpf`, `perf_event_open`, `userfaultfd`
- `add_key`, `request_key`, `keyctl`
- `unshare` and `clone` with `CLONE_NEWUSER`, `setns` (with `--disable-userns` as well)
- `reboot`, `swapon`, `swapoff`, `acct`, `settimeofday`, `clock_settime`, `iopl`, `ioperm`
- `ptrace` stays allowed: the PID namespace means only the agent's own processes can be traced, and debuggers keep working.

Built per architecture with `seccompiler`, written to a pipe, and passed to bubblewrap as `--seccomp FD`. Refused calls are counted in the activity log when the kernel reports them, a later addition.

## SELinux: the second wall

**A spike first.** The goal is a domain `wx_agent_t` that runs ordinary developer tools but can't read `ssh_home_t`, `gpg_secret_t`, `home_cert_t`, the keyring's type, browser profiles' types and Wixzel's own state, even if a mount mistake exposed them. Writing a confined domain that still lets compilers, package managers and language servers work is the hardest part of §A.

- **Approach:** build `wx_agent_t` from the reference policy's user-domain interfaces (as for a confined user), allow what developer tools need, and add an explicit deny-by-omission for the protected types. Test with the attack suite and the scripted developer session.
- **Time box:** two days. If a usable domain isn't working by then, M2 ships with the other walls, says so in the spec and the threat model, and the SELinux wall moves to M4 with the image (where the policy is shipped anyway).

## Network

- The egress filter from M1, with decisions from `capd`: the level's host list, the profile's `hosts`, and the user's remembered choices.
- A host with no decision creates a pending request (`wx requests`) and the connection waits up to 10 seconds. Allowed in time, it goes through; otherwise the agent gets `403` with "Ask the user to run `wx allow N`, or request access through os-mcp".
- `--resolve` stays a test option of `wx-sandbox`; `wx run` never takes it.

## Stopping

- `wx stop claude` writes `1` to the agent's `cgroup.freeze` (instant, everything in the scope stops), then stops the scope. `wx stop --all` does it for every `wx-agent-*` scope of the user at once, freezing first.
- `wx ps` lists the user's `wx-agent-*` scopes with their task, project, memory and CPU.

## Tests

Attack tests first (`attack-suite/tests/launcher.rs`), using stand-in agents like M1's:

- Everything in `agent_sandbox.rs`, run through `wx run`.
- Each seccomp rule: mount, a new user namespace, `bpf`, a kernel module, keyctl.
- Identity: the agent looks for `capd`'s main socket and other tasks' sockets and connects to each it finds; calls on its own socket are marked as its agent and task, whatever it claims; it can't call `agent.start`.
- Home: writes stay in the agent's layer; another agent's layer isn't visible; protected locations stay hidden under the overlay.
- Caps and stop: a memory-hungry agent is capped; `wx stop --all` freezes a busy agent within 100 ms.
- SELinux (if the spike lands): a protected file exposed by a deliberate mount mistake is still refused.
- Not attacks: the scripted developer session (install packages in the dev container, build, run tests, fetch an allowed host, commit) works.

Tests that need systemd, SELinux or the user's session run in the dev VM until CI can run them ([m2-ci.md](m2-ci.md)).

## Order

1. **Done 2026-11-27:** `crates/sandbox` as a library, with the overlay home and the extra protected location; `wx-sandbox` and its tests keep passing. The home layer can't sit on an overlay filesystem (the kernel refuses it), so CI's container mounts `/tmp` as tmpfs and the sandbox says so clearly instead of failing in bubblewrap.
2. **Done 2026-11-27:** `capd`: `agent.start` and task sockets, with their attack tests (`attack-suite/tests/tasks.rs`).
3. `wx run`: scope, profile, egress decisions through `capd`, and `wx stop`, `wx ps`. **Started 2026-11-27:** `crates/wx` runs an agent with its task socket, its home layer and a capped user scope; `wx ps` and `wx stop` (freeze, then `cgroup.kill`) work; attack tests in `attack-suite/tests/launcher.rs`. Then the same day: egress decisions through `capd` (`net.decide`, `net.requests`, `net.allow`, `net.deny`; remembered per agent in `capd`'s `net.json`; `wx requests`, `wx allow N [--once]`, `wx allow AGENT HOST`, `wx deny`), and the trust prompt (the list is `~/.local/share/wixzel/trusted`, which no sandbox can see; without a terminal `wx run` refuses unless given `--trust`). Still to do: levels (hosts come from the profile and the user's answers for now).
4. **Done 2026-11-27:** seccomp (`crates/sandbox/src/seccomp.rs`), on every sandbox, `wx-sandbox`'s too: the list above, plus `fspick` and `mount_setattr`, with `EPERM`; `clone3` with `ENOSYS` so libc falls back to `clone`, whose `CLONE_NEWUSER` is refused; bubblewrap's `--disable-userns` as well. Attack tests make each call for real (`syscall-probe`) and check a control run outside the sandbox isn't refused.
5. **Done 2026-11-27:** wrappers and automatic `os-mcp` config. `wx run` mounts `os-mcp` at `/run/wx/os-mcp` (it reaches `capd` through the task socket, as the agent); a `flag` profile gets `/run/wx/mcp.json` in its arguments, a `toml` profile gets `[mcp_servers.wixzel]` in its file in the agent's home layer, starting from the real file's settings. `wx install-wrappers [DIR]` writes POSIX `sh` wrappers. Tests in `launcher.rs` start `os-mcp` from inside the sandbox and list its tools. Not done yet: the nudge about agents found outside wrappers.
6. **Spike landed 2026-11-27, in the dev VM:** the SELinux wall. `selinux/wixzel_agent.{te,fc}`, loaded with `dev/selinux.sh` (sudo; it also relabels the home). `wx run` gives the agent `wx_agent_t` with bubblewrap's `--exec-label` whenever the kernel accepts that label, and warns when SELinux is on without the module. The domain may use every ordinary file type and none of the secret ones: `ssh_home_t`, `gpg_secret_t`, `home_cert_t`, the keyring's `gkeyringd_gnome_home_t`, `mozilla_home_t`, `chrome_sandbox_home_t`, plus two types of ours, `wx_secret_home_t` (the protected locations with no type of their own: `~/.aws`, `~/.kube`, `~/.config/gh`, `~/.netrc`, …) and `wx_state_home_t` (Wixzel's own folders). bubblewrap sets `no_new_privs`, so the policy grants `nnp_transition`. `wx` relabels each agent's layer as ordinary home content, since it sits in Wixzel's folder. Tests: an agent in a home where secrets are labelled but not hidden by any mount gets "Permission denied" for each, while ordinary files, its own home layer, a C build and a git commit still work.

   **What it isn't yet:** least privilege. It's "everything but secrets", by omission. All agents share one domain, so one agent's layer isn't walled from another's by SELinux (the mounts still hide them); per-agent MCS categories would fix that. It runs only where `dev/selinux.sh` was run; CI's container has no SELinux, so the test skips there until the KVM job. The image (M4) ships the module and labels homes at install.
