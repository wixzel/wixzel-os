# Architecture decision records

Each record captures one important decision: its context, the choice made and its consequences. Records are never deleted. A changed decision gets a new record that supersedes the old one.

**Status values:** Proposed · Accepted · Superseded

| # | Decision | Status |
|---|---|---|
| [0001](0001-build-on-linux.md) | Build on the Linux kernel and an existing base distribution | Accepted |
| [0002](0002-terminology.md) | Meanings of capability, provider, grant, handle | Proposed |
| [0003](0003-rust-for-trusted-services.md) | Rust for trusted system services | Accepted |
| [0004](0004-mcp-at-the-agent-edge.md) | MCP as the protocol agents use to reach the OS | Accepted |
| [0005](0005-base-distribution.md) | Fedora Atomic as the base distribution | Proposed |
| [0006](0006-ui-toolkit.md) | UI toolkit for the shell and system surfaces: Slint | Accepted |
| [0007](0007-broker-ipc.md) | JSON-RPC over a Unix socket for broker IPC | Accepted |
| [0008](0008-licence.md) | Apache-2.0 licence for our own code | Accepted |
| [0009](0009-agent-sandbox.md) | Agent sandbox: bubblewrap and seccomp inside systemd scopes (optional per agent since 0022) | Proposed |
| [0010](0010-local-ai.md) | Local AI: llama.cpp engine, Gemma 4 E2B preinstalled | Proposed |
| [0011](0011-agent-identity.md) | Agent identity: each agent reaches `capd` through its own socket | Accepted |
| [0012](0012-agents-and-root.md) | Agents and root: approved, fenced steps, never unfenced root | Accepted |
| [0013](0013-context-store.md) | The context store lives in `capd`, encrypted with a key in a protected file | Accepted |
| [0014](0014-shell-processes-and-events.md) | One shell process, a separate approval panel, and an event stream from `capd` | Proposed |
| [0015](0015-shared-project-facts.md) | Facts an agent learns about a project are readable by the other agents working in it | Proposed |
| [0016](0016-frost-design-system.md) | Frost: the Wixzel OS design system (frosted frames, one glass bar, drawn icons) | Accepted |
| [0017](0017-frost-texture.md) | The Frost texture comes from Hyprland's cached wallpaper blur | Proposed |
| [0018](0018-drag-and-drop-and-clipboard.md) | Drag and drop and the clipboard work across the whole system | Accepted |
| [0019](0019-agent-made-apps-and-widgets.md) | Agents make installable apps and desktop widgets through os-mcp | Accepted |
| [0020](0020-everyday-settings-for-agents.md) | Agents change everyday settings through capd; protected settings stay in Settings | Proposed |
| [0021](0021-bootc-on-the-pi.md) | The Pi 5 image is a bootc image, booted by the Pi's own firmware | Proposed |
| [0022](0022-agents-run-with-the-users-rights.md) | Coding agents run with the user's rights by default; the sandbox is a per-agent choice | Accepted |
| [0023](0023-the-ask-bar-decides-before-it-plans.md) | The ask bar decides before it plans: direct commands, a decision model, then the LLM | Accepted |
| [0024](0024-deletes-go-to-the-trash.md) | Agents' and the ask bar's deletes go to the Trash (`fs.trash`) | Accepted |
| [0025](0025-the-ask-bar-offers-a-shown-command.md) | When no tool fits, the ask bar offers a command it shows first | Accepted |
| [0027](0027-our-own-installer.md) | Our own installer: a live USB that is Wixzel, with "Install" in the welcome setup | Accepted |
| [0028](0028-sandboxed-agents-ask-for-tools.md) | Sandboxed agents see the tools they may ask for, and ask at first use | Accepted |

## Template

```markdown
# NNNN. Title

- **Status:** Proposed
- **Date:** YYYY-MM-DD

## Context
What forces the decision.

## Decision
What we chose.

## Alternatives considered
What else we looked at, and why not.

## Consequences
What gets easier, what gets harder, what we must now do.
```
