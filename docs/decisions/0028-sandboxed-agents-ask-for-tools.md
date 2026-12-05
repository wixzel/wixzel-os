# 0028. Sandboxed agents see the tools they may ask for, and ask at first use

- **Status:** Accepted (Aqeel, 2026-12-04)
- **Date:** 2026-12-04
- **Plan:** [m4-grants.md](../milestones/m4-grants.md)

## Context
A sandboxed agent reaches the OS through `os-mcp`. On the stock image it gets no file or settings tools:
- `capd` lists a capability only to a subject the policy file grants it to, and the stock policy grants only the user.
- `os.permission.request` with kind `call` accepts only capabilities with `confirmation: "always"`. The file and settings tools are `never`.
- Nothing else adds a grant.

So [ADR-0020](0020-everyday-settings-for-agents.md) §5 ("an agent asks once") doesn't happen. This comes from reading the code; it wasn't reproduced on a running system.

Unsandboxed agents ([ADR-0022](0022-agents-run-with-the-users-rights.md), the default) don't use `os-mcp` at all. This decision changes nothing for them.

## Decision
1. **A manifest says whether an agent may ask for it:** `"agent_request": true`. The default is false, so nothing becomes askable by being installed.
2. **A sandboxed agent sees askable tools** in `tools/list` before it holds them. Seeing a tool gives no access.
3. **The first call asks.** `capd` raises a request of a new kind, `tool`, and refuses the call with the request's number, as consequential calls already do. The user answers once, for this task, for this project, always, or no.
4. **The answer is a remembered answer,** in the same store as hosts and context categories. So it expires unused, shows in the permission views and can be revoked.
5. **A permission names the folder.** For a tool that works in named folders, the target is the tool and the folder (`fs.list_directory@documents`). Allowing Documents doesn't allow Downloads.
6. **Tools that already ask every time** (`git.push`, system changes) need no separate `tool` permission: their own approval is the question.
7. **The policy file is unchanged** and still grants agents nothing.

## Alternatives considered
- **Keep ungranted tools hidden, and list askable names in `os_permission_request`.** Less is visible, but the agent must know to ask, then needs the tool list to refresh. `os-mcp` sends no change notifications today, and we haven't checked which agents would honour them.
- **Grant the tools to agents in the stock policy.** No prompts, but "adding something gives it no access" would be false.
- **Have `capd` write grants into the policy file.** The user's file would change under them, and expiry and revoke already work for remembered answers.

## Consequences
- This changes M2's filtered discovery ([m2.md](../milestones/m2.md) §D): an agent can learn that an askable tool exists. Unknown and not-askable capabilities still look the same.
- A manipulated agent can put prompts in front of the user. Requests are capped, repeats join one request, and a "no" is remembered.
- A granted read of Documents can leave the machine through any host the agent may reach. The prompt must name the folder, and this limit must be said plainly.
- Until the approval panel exists, the answer is given in a terminal (`wx allow`).
