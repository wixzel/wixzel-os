# M3 §D: permissions engine, design notes

> **Status:** built 2026-11-27, tests passing in the dev VM. Spec: [m3.md §D](m3.md#d-permissions-engine), architecture [§4.16](../architecture.md#416-permissions-control-and-transparency). Builds on M2's remembered answers (`crates/capd/src/net.rs`) and policy grants (`policy.rs`).

M2 already asks at the moment of need and remembers answers (once, task, project, always, don't), dropping answers unused for 30 days. M3 makes every permission visible in one place, revocable at once, and expiring with a way back, as an API the M4 Settings screens will draw.

## What counts as a permission

| Kind | Where it lives | Target | Granted by |
|---|---|---|---|
| `grant` | the policy file | a capability, or `context:<category>` | the user's policy (`wx` and Settings write it) |
| `net` | `capd`'s remembered answers | a host | an answer to a request |
| `call` | remembered answers | a capability that asks | an answer |
| `context` | remembered answers (new) | a context category | an answer to an agent's request (below) |
| `project` | `~/.config/wixzel/trusted` | a folder | `wx trust`; listed read-only here, changed with `wx trust`/`untrust` |

## The views

`permissions.list {by: "agent" | "resource", agent?, resource?}`, main socket, owner only. Each entry:

```json
{ "kind": "net", "agent": "claude", "target": "registry.npmjs.org", "where": "~/code/app",
  "allowed": true, "source": "answer", "granted": 1795000000, "last_used": 1795080000,
  "expires": 1797672000 }
```

- `by: "agent"` groups by agent; `by: "resource"` groups by target ("who can reach registry.npmjs.org?", "who can read projects?"). `agent` or `resource` filters.
- `last_used` comes from calls: a grant is used when a call or a context read passes because of it; a remembered answer when it decides a request. Grant use is kept in `<state>/usage.json`, written at most once a minute, so a busy agent doesn't rewrite the file on every call.
- `expires`: when an unused remembered answer will lapse (`last_used` + 30 days), or a grant's own `expires_unix`.

## Revoke

`permissions.revoke {kind, agent, target, where?}`, owner only, takes effect on the next check, including for tasks already running:
- remembered answers: removed, as `net.revoke` does today (it stays, for `wx revoke`);
- grants: added to a revoked list in `<state>/revoked.json` that the policy consults before any grant matches. The policy file itself isn't rewritten by `capd` (the user may keep it in their own form); Settings in M4 edits the file and clears the entry.

## Expiry with a way back

- A remembered answer unused for 30 days moves to an **expired** list in the same file, with the time it lapsed, instead of being dropped. Expired answers decide nothing.
- `permissions.expired` lists them for 14 days, then they're gone, each with when it lapsed (`expired`) and when it was last used (`last_used`, which Settings shows). `permissions.restore {kind, agent, target, where?}` puts one back with `last_used` set to now.
- Policy grants don't expire for being unused in v0: they're the user's deliberate configuration, with their own `expires_unix`. Answers to prompts are what pile up unnoticed.

## Context categories, just in time

An agent that needs a category it has no grant for asks: `os.permission.request {kind: "context", target: "people", reason}`. The answer is remembered like any other (once, task, project, always). Reading then works if the policy grants the category **or** a remembered answer allows it for this agent, task and project.

## Secrets are never offered in a prompt

- **Sensitive categories** (`finance`, `health`, `identity`, `credentials`): a `context` request for one is refused at once, with no request for the user to click through. The error says it can only be granted deliberately (a policy grant, Settings in M4). These categories don't exist in v0's store anyway; the rule is in place before they do.
- **Protected locations** (`crates/sandbox/src/protected.rs`): hidden from every sandbox, and no request kind takes a path, so no prompt can offer one. A request whose target or reason names one (`~/.ssh`, `.aws`, …) is refused outright and logged, so a manipulated agent can't put "let me read ~/.ssh" in front of the user. Folder requests arrive with M4's live mounts; they'll be refused for protected locations the same way.

## Why, flagged

Every request's `detail` carries `tainted_by` when the asking task has read untrusted content (§C), and `wx requests` shows it: "Claude Code wants registry.npmjs.org · because: … (this task read untrusted content: fs.read_text's output)".

## `wx`

`wx permissions [--agent A | --resource R]` shows the merged view; `wx permissions revoke KIND AGENT TARGET [--project DIR]`; `wx permissions expired`; `wx permissions restore KIND AGENT TARGET [--project DIR]`. `--json` after a listing (`wx permissions --json`, `wx permissions expired --json`) prints `capd`'s answer as it is, for Settings › Permissions (M4), which turns things off and back on with the same `revoke` and `restore` (and `wx untrust` for a folder). The M2 commands (`wx revoke`, `wx allow AGENT HOST`) keep working.

## Tests

**`attack-suite/tests/permissions.rs`**, against `capd`:
- the views list policy grants, remembered answers and trusted projects, grouped by agent and by resource, with `last_used` moving when a call uses a grant;
- revoking a grant or a remembered answer stops a running task's very next call;
- an answer unused for 30 days lapses into the expired list, decides nothing, and comes back with `restore`, across a `capd` restart; after 14 more days it's gone;
- a `context` request for a normal category asks and, once allowed, lets the agent read; for a sensitive category it's refused and no request appears; a request naming `~/.ssh` is refused and no request appears;
- a tainted task's request carries `tainted_by`;
- agents can't call any `permissions.*` method or read the stores.
