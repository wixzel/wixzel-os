# M4: sandboxed agents ask for OS tools

> **Status:** steps 1–7 built, 2026-12-04, on [ADR-0028](../decisions/0028-sandboxed-agents-ask-for-tools.md) (accepted). Step 8, the on-screen panel, isn't. Not yet tried with a real agent or on hardware. Roadmap: [phase 4](../roadmap.md#phase-4-m4-developer-preview--v01).

## Goal
A sandboxed agent asked to "turn the volume down" asks the user once, then does it.

This is for agents with the sandbox on. The sandbox is off by default ([ADR-0022](../decisions/0022-agents-run-with-the-users-rights.md)), and this plan doesn't change that.

## What's askable
| Tools | Permission target | Asks |
|---|---|---|
| `settings.read` and the six `settings.*.set` | the tool | once, then remembered as answered |
| `fs.*` tools with a `location` | tool and folder | the same, per folder |
| `fs.read_text`, `os.fs.metadata.read`, `os.system.info`, `reader.extract` | the tool | the same |
| `git.push`, `system.*` | no `tool` permission; listed, and their own approval is the question | as now |
| Third-party MCP gateway tools | none | not askable yet |

`fs.read_text` and `os.fs.metadata.read` take a file the caller already opened, so they reach nothing the sandbox hides.

Protected settings (permissions, keys, accounts, updates, policy) have no capability, so there's nothing to ask for.

## Steps
Tests come first in each step.

1. **Manifest field.** `agent_request` (default false) in `crates/capd/src/manifest.rs`; set it on every tool in the table except the gateway's.
2. **Deciding a call** (`crates/capd/src/server.rs`, `call_inner`): allowed by the policy, or by a remembered `tool` answer for this agent, task, project and target. Otherwise, for an askable tool called by a sandboxed agent: validate the input, then raise the request. Reuse `net.decide`, as `confirm` does.
3. **One pending request per target.** Today a different detail makes a second request; for `tool`, the stated reason mustn't.
4. **Discovery** (`list`): add askable tools for agents. `os-mcp` builds its tools from this list, so check it needs no other change.
5. **Asking ahead:** `os.permission.request` accepts kind `tool` with a target.
6. **Answering and seeing:** `wx requests` words the request plainly ("Claude Code wants to list files in Documents"); `permissions.revoke` and `restore` accept `tool`; `wx permissions` shows it.
7. **Guide** (`crates/wx/guide/wixzel.md`): say that a first call may ask, and remove the tools that don't exist.
8. **Approval panel:** the on-screen prompt, with the panel work in [m4.md](m4.md) §C. Steps 1–7 work without it, through `wx allow`.

## Attack tests
In `attack-suite/tests/`, each must fail to get through:
- calling an askable tool without an answer runs no provider;
- an answer for Documents doesn't allow Downloads, and one agent's or project's answer doesn't allow another's;
- the agent can't answer its own request;
- a not-askable capability and an unknown one give the same refusal;
- revoking stops the running task's next call, including an answer given but not yet used (a bug found while building: this applied to `call` answers too);
- many calls with different reasons make one request, and a flood stops at the cap;
- a "no" for a project isn't asked again;
- the image's policy still grants agents nothing (the existing test stays).

## Done when
The tests above pass in CI, and in the VM a sandboxed agent changes the volume after one `wx allow`. A real agent on hardware is a separate check and isn't claimed by this.

## Open questions
1. Should reading everyday settings be allowed without asking? Proposed: no, keep one rule.
2. Should "always" be offered for tools that delete or overwrite? Built as proposed: no, at most "for this project".
