# M3 §A and §B: context store v0, design notes

> **Status:** built 2026-11-27, tests passing in the dev VM. Spec: [m3.md §A](m3.md#a-context-store-v0) and [§B](m3.md#b-context-through-os-mcp), architecture [§4.7](../architecture.md#47-user-context-store), [ADR-0013](../decisions/0013-context-store.md) (proposed).

What the OS knows about the user, kept by `capd` (`crates/capd/src/context.rs`), encrypted at rest, and handed to each agent only as far as the user allows.

## An item

```json
{ "id": "ctx_3f9a…", "category": "people",
  "value": { "name": "Acme billing", "email": "billing@acme.com" },
  "source": { "kind": "user" },
  "trust": "user_entered", "sensitivity": "normal",
  "readers": ["orchestrator"], "expires_unix": null,
  "created": 1795000000, "read_by": { "orchestrator": 1795000400 } }
```

- **Categories (v0):** `profile`, `projects`, `people`, `notes`. Anything else is refused.
- **`source`:** `{kind: "user"}`, `{kind: "agent", agent}`, or `{kind: "extracted", agent, from}` (§C's reader).
- **`trust`:** `user_entered` > `agent_inferred` > `untrusted_content`. Set by `capd` from who wrote it, never from the request.
- **`readers`:** agent names, or `"*"` for every agent with the category's grant. A `sensitive` item can't have `"*"`. At most 32.
- **Sizes:** `value` is any JSON object, at most 16 KiB serialized; at most 4,096 items.
- `read_by` records, per agent, the last time it read the item, for Settings → Context ("who read it").

## Who may read

An agent reads an item only if **all** of these hold:
1. its policy has a grant for the category's pseudo-capability `context:<category>` (e.g. `{"subject": "agent/claude", "capability": "context:projects"}`), so "Projects readable" (architecture §4.4) is an ordinary grant, with expiry and task scoping for free;
2. the item names it in `readers`, or has `"*"` and isn't `sensitive`;
3. the item hasn't expired.

**Or, for a project fact ([ADR-0015](../decisions/0015-shared-project-facts.md), proposed, built 2026-11-28):** instead of rule 2, the item is in `projects`, was offered by another agent from a task in the reading task's project (`capd` stores the proposing task's `project`), its trust isn't `untrusted_content`, it's `normal`, and the user hasn't walled the reader off from its author (`context.wall {reader, source, walled}` and `context.walls` on the main socket; `wx context wall|unwall|walls`). Rules 1 and 3 still hold.

An item that fails any of these doesn't exist as far as that agent can tell: not listed, not counted, and `context.read` of its id gets the same "no such item" as a made-up id. The user, on the main socket, sees everything.

The orchestrator is an agent like any other (`orchestrator`), with no standing grants until the user gives it some.

## Methods

**Main socket (the user, through `wx context`):**
| Method | Does |
|---|---|
| `context.add {category, value, sensitivity?, readers?, expires_unix?}` | New item, `user_entered`; returns `{id}` |
| `context.update {id, value?, sensitivity?, readers?, expires_unix?}` | Changes the user's view of an item. Changing `value` of an agent's item makes it `user_entered`: the user has now vouched for it |
| `context.delete {id}` | Gone from the store and its file. For Settings' Undo toast, `capd` keeps the item in memory only (never on disk) for 10 minutes, at most 32 of them, and forgets them when it stops (2026-11-29) |
| `context.restore {id}` | Puts back an item deleted in the last 10 minutes exactly as it was: source, trust, readers, who read it. Agents are refused, like every method here (attack-suite `context.rs`); `wx context restore ID` |
| `context.all {category?}` | Every item, with `read_by` |

**Task sockets (agents, and `os-mcp` on their behalf):**
| Method | Does |
|---|---|
| `context.list {category?}` | The items this agent may read, each with `trust`, `sensitivity`, `source`, `value` |
| `context.read {id}` | One item, or `NOT_FOUND` |
| `context.propose {category, value}` | A fact the agent offers. Needs the category's grant. `trust` is `agent_inferred` (`untrusted_content` once §C marks the task tainted), `sensitivity` normal, `readers` the agent itself and `orchestrator`. Counts against the task's action limit |

Agents can't call `context.add`, `update`, `delete` or `all`; the user's methods refuse any task socket.

## Audit

Every method is logged under the caller and task, with the item's id and category but **never its value**: the audit log isn't encrypted, so values stay out of it. `context.list` logs the ids it returned. A refused call is logged as denied, like any other.

## On disk

- Store: `<state>/context` (`~/.local/state/wixzel/context`). Key: `~/.config/wixzel/context.key` (`capd --context-key`; by default next to the policy file). Both are protected locations no agent sees.
- File: `WXCTX1` (6 bytes) · key id (first 8 bytes of the key's SHA-256) · nonce (24 bytes) · XChaCha20-Poly1305 ciphertext of `{"version": 0, "items": [...]}`, with the header as associated data. A fresh random nonce on every write.
- Written to `context.tmp`, `fsync`ed, renamed over, mode 0600.
- The key: 32 bytes from `/dev/urandom`, created with `O_EXCL` and mode 0600 if missing. A key file of the wrong size, or readable by others, is refused (`capd` won't start).
- **A file that doesn't decrypt** (tampered, truncated, or another key) is renamed to `context.bad-<time>`, `capd` says so on stderr and in the audit log, and starts with an empty store. It's never half-read.
- Expired items are dropped when the file loads and before every read.

## Through `os-mcp`

- `initialize` adds `resources: {}` to the server's capabilities.
- `resources/list` → `context.list`: one resource per item, URI `context://<id>`, name from the value (`name` or `title` field, else the category), `mimeType: application/json`, and `annotations` carrying `trust` and `category`.
- `resources/read {uri}` → `context.read`: the item as JSON text. A URI that isn't `context://<id>` gets the same error as an unknown item.
- One tool, `context_propose`, listed for every agent (not on the user's own bridge); `capd` refuses a proposal into a category the agent has no grant for, with a reason that says to ask the user.
- Each resource's `_meta` carries `wixzel/trust`, `wixzel/category` and `wixzel/sensitivity`, so a client that shows resources can show where each came from.

## Tests

**`attack-suite/tests/context.rs`**, against `capd`:
- the user's add, update, delete and `all`; values survive a `capd` restart; the file on disk contains no value in plain text;
- an agent reads only items it's a reader of in a category it's granted; can't list or count the others; gets the same error for an unreadable id as for a made-up one; can't see a `sensitive` `"*"` item (refused at add);
- an agent can't call the user's methods, can't propose `user_entered` or set `readers`/`trust`/`sensitivity`, can't propose into an ungranted or unknown category, and can't exceed the value size;
- a tampered store file is kept aside and not read; a wrong-size key stops `capd`;
- an expired item is gone for everyone;
- the audit log holds ids and never values.

**`os-mcp` tests:** `resources/list` and `resources/read` through the bridge show exactly what `capd` allows; forged and foreign URIs get "not found".
