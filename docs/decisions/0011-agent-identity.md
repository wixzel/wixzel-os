# 0011. Agent identity: each agent reaches `capd` through its own socket

- **Status:** Proposed
- **Date:** 2026-11-27

## Context
`capd` must know which agent is calling, from facts the agent can't fake (ADR-0007, threat T4). Per-agent permissions, the activity log, task-scoped grants and stopping one agent all depend on it. Without it, every call looks like it came from the user, and an agent that claims to be the user gets the user's rights.

M1's `capd` reads identity from the caller's cgroup: a scope under `/wx.slice/wx-agents.slice/` (`crates/capd/src/identity.rs`). Only the system manager can create scopes there. In the dev VM (Fedora 44, systemd 259), 2026-11-27, the system manager, asked as root, moved a user's process into such a scope, and the same request from the user was refused. So that identity is sound, but it needs root or a polkit rule for whoever creates scopes, which means `capd` would have to run as its own system user now, and architecture open question 12 (how a system-user `capd` opens the user's folders) would come due with it.

The sandbox already decides what an agent can reach: it sees only the files and sockets that are mounted into it (M1's `wx-sandbox`). That's enough to carry identity.

## Decision (proposed)
**Each agent task gets its own `capd` socket, and only that socket is inside its sandbox.** A connection on a task's socket is that agent, in that task, whatever it says.

Launching an agent (`wx run claude ~/code/app`):
1. `wx` calls `agent.start` on `capd`'s main socket with the agent's name and the project.
2. `capd` checks the agent name against the known profiles, mints a random task ID, and creates a listening socket for the task in a folder only the user can open (`$XDG_RUNTIME_DIR/wixzel/tasks/<task>/capd.sock`). It records the task: agent, project, socket.
3. `wx` starts the sandbox with that socket bound in at `/run/wx/capd.sock`, where the `os-mcp` bridge looks for it. `capd`'s main socket and every other task's socket are not in the sandbox.
4. `wx` keeps its `agent.start` connection open for the task's life. When it closes (the agent exits, `wx` exits or is killed, or `wx stop`), `capd` closes the task's socket and expires the task's grants. The sandbox dies with `wx` (`--die-with-parent`).

Rules that make it hold:
- **Agents can't start agents:** `agent.start` is only answered on the main socket, which no sandbox contains.
- **Filesystem sockets only.** `capd` never listens on an abstract socket. Each sandbox has its own network namespace, so the host's abstract sockets are out of reach anyway, but `capd` doesn't rely on it.
- **Peer credentials still checked:** a connection on a task's socket must come from the user who started the task.
- **The same pattern for every service an agent reaches:** the egress filter already works this way in M1 (one socket per launch), and the AI model service will too.

**Caps and stopping don't carry identity, so they don't need privilege.** `wx` runs each agent in a scope in the user's own systemd manager (`wx-agent-<agent>-<task>.scope`) with the profile's CPU and memory caps. `wx stop` freezes it through `cgroup.freeze`, which the user can write. Verified in the dev VM, 2026-11-27: the user's manager has the `cpu`, `memory`, `io` and `pids` controllers, and a user scope got `MemoryMax=256M` without root.

## Alternatives considered
- **System-manager scopes under `/wx.slice`, created by `capd`** (the first draft of this ADR). Sound, but `capd` would need its own system user and a polkit rule now, plus a helper to open the user's folders. It protects against nothing more: in both designs, an unsandboxed program running as the user can start an agent under any name. Kept as the route if a later threat needs identity that holds against the user's own processes, for example once `capd` is a system service for other reasons.
- **A small root helper that only creates scopes:** the same privilege as above, in one more service.
- **Identity from the cgroup of user-manager scopes:** any process of the user, including an agent, can create those, so the name can be forged. Fine for caps, not for identity.
- **The executable path, or a token handed to the agent:** both are things the agent controls or can copy.

## Consequences
- **Needs a change to ADR-0007 (accepted):** it says callers are identified with `SO_PEERCRED` and their cgroup. This ADR identifies agents by the socket they connect on, with `SO_PEERCRED` still checked. Accepting it supersedes that sentence of ADR-0007, with Aqeel's agreement.
- No new privilege. `capd` keeps running as the user, as in M1, and open question 12 stays where it was (before v0.1).
- `capd`'s identity code changes from "which cgroup is the caller in" to "which socket did it connect on". The cgroup rule in `identity.rs` is removed with the launcher, and the `SO_PEERPIDFD` work for race-free cgroup reads is no longer needed for identity.
- Identity is only as strong as the sandbox's view of the filesystem. A mount mistake that exposed another task's socket folder would let one agent act as another. Attack tests cover it: an agent looks for other tasks' sockets and `capd`'s main socket, and tries to connect to each (M2 §A).
- **What this doesn't cover:** an ordinary, unsandboxed program running as the user can call `agent.start` with any name, just as the user can. That's within the stated assumption that unsandboxed apps have the user's rights (architecture §3). Store apps and AI-built apps run sandboxed and don't have the main socket.
- Agents launched outside `wx run` (for example from a desktop launcher) get identity only once that launcher goes through `agent.start` too. The shell's launchers will (M4).
