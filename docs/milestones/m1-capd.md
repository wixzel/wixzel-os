# M1 · `capd` v0: design notes

> **Status:** written 2026-11-27, before the code. It covers how M1's `capd` v0 implements architecture §4.2 and ADR-0007, and lists what v0 deliberately leaves out. Parent spec: [m1.md](m1.md).

## Measured (2026-11-27, Lima VM on an M2 Mac, release build)

| | p50 | p99 | Budget |
|---|---|---|---|
| Round trip (`capd.hello`) | 48 µs | 458 µs | |
| Refused call: validated, decided and audited | 201 µs | 734 µs | ≤ 1 ms broker overhead |
| Full call, including a fresh sandboxed provider | ~5 ms average | | not budgeted yet |

Binaries: `capd` 727 KB, `wxctl` 465 KB. Tests: 83, including 24 attacks and 6 MCP sessions, all passing. Not yet measured on the Pi 5.

## Pieces

| Crate | What it is |
|---|---|
| `crates/wx-ipc` | Message transport shared by everything: one JSON message per `SOCK_SEQPACKET` packet, handles passed alongside with `SCM_RIGHTS` |
| `crates/capd` | The broker: registry, schema validation, policy, sandboxed execution, audit log. Also the client library |
| `crates/wxctl` | Command-line client: list, call, audit, verify, bench |
| `crates/os-mcp` | The MCP bridge: MCP over stdio for agents, `capd` calls behind it |
| `providers/` | Providers for the first two capabilities, their manifest templates, and the provider helper library |
| `attack-suite/` | Tests that try to break the broker's guardrails, and the `probe` provider they use |

All of it is Rust without `unsafe`, using `rustix` for the system calls. The only other dependencies are `serde`, `serde_json` and `sha2`. There's no async runtime: one thread per connection, which keeps the broker small and fast enough for the Pi 5.

## Transport

- A Unix socket of type `SOCK_SEQPACKET`, so each packet is exactly one JSON-RPC 2.0 message and handles arrive with the message they belong to. The limits are 64 KiB and 8 handles per message.
- Default path: `$XDG_RUNTIME_DIR/wixzel/capd.sock`, mode `0600`. The system service moves to `/run/wixzel/` later.
- **Caller identity** comes from the socket a connection arrives on ([ADR-0011](../decisions/0011-agent-identity.md), which replaced the cgroup rule in M2):
  - The main socket → `uid/<uid>` from `SO_PEERCRED`: the user's own unsandboxed processes.
  - A task's socket, `tasks/<task>/capd.sock` next to the main socket (folder `0700`, socket `0600`) → subject `agent/<agent>`, task `<task>`. `agent.start`, answered only on the main socket, creates it; only that socket is mounted in the agent's sandbox, so nothing the agent sends changes who it is.
  - The task ends when the connection that started it closes: its socket is removed and its agent's open connections stop working. Starts and ends are audited.

## Methods

| Method | Params | Result |
|---|---|---|
| `capd.hello` | — | broker version, caller's subject and task |
| `net.decide` | `task`, `host`, `wait_ms`? | `allow`, `deny`, or `pending` with a request number. The launcher's egress filter asks; only the task's owner, never an agent |
| `net.requests`, `net.allow`, `net.deny` | `id`, `scope`? (`once`, `task`, `project` (default), `always`) | the user answers waiting requests of every kind (hosts, consequential calls, asks, suggestions). Owner only; answers are audited |
| `net.set`, `net.permissions`, `net.revoke` | `kind`? (`net` (default) or `call`), `agent`, `host` (a capability for `call`), `project`?, `allowed`? | answers ahead of time, the list, and forgetting one. Owner only; changes are audited. Answers unused for 30 days expire |
| `os.permission.request` | `kind` (`net` or `call`), `target`, `reason`, `wait_ms`? | an agent asks the user ahead of time; `allow`, `deny` or `pending` with a number. Agents only ([m2-os-mcp.md](m2-os-mcp.md)) |
| `os.command.suggest` | `command`, `reason`, `wait_ms`? | an agent suggests a command the user runs; nothing runs, never remembered. Agents only |
| `agent.start` | `agent` (1–32 of `a-z`, `0-9`, `-`, starting with a letter), `project`? | task ID and its socket path. Main socket only; agents get `NOT_PERMITTED` |
| `capabilities.list` | — | only the capabilities the caller holds a grant for |
| `capabilities.call` | `capability`, `input` (+ handles) | `output` and `provenance` |
| `audit.tail` | `limit` | recent audit entries; only for the broker's own uid |
| `audit.verify` | — | whether the hash chain is intact |

A capability that doesn't exist and one the caller has no grant for give the **same** error (`-32001 not permitted`), so calls can't be used to discover what's installed. Once the caller may see a capability, refusals say why ("`/location` must be one of desktop, documents"), so agents ask for access instead of flailing.

## Manifests and pinning

Manifest v0 is the format in architecture §4.2. `capd` refuses a manifest, logs why, and keeps loading the others, when:

- it has an unknown field or a schema keyword outside the supported subset (below),
- its declared `effect_class` is lower than the one derived from its `resources`,
- its effect class is above `local_write` (approvals arrive with the approval panel, so v0 can't run anything consequential),
- `confirmation` isn't `never`, or
- the provider's SHA-256 doesn't match the pin.

A verified provider is copied into `capd`'s own store (`<state>/providers/<sha256>`), and that copy is what runs. Swapping the original file afterwards changes nothing.

**Schema subset:** `type`, `properties`, `required`, `items`, `enum`, `minLength`, `maxLength`, `minimum`, `maximum`, `maxItems`, `additionalProperties: false`, `title`, `description`, plus two extensions:

- `x-handle: "file:read"`: the value is a handle reference `{"$handle": n}`, not a path.
- `x-filename: true`: a single file name, with no `/`, NUL, `.` or `..`.

Objects are always closed: unknown properties are rejected.

**Resources (v0):**

| Kind | Access | Where the handle comes from | Derived effect class |
|---|---|---|---|
| `file` | `read` | The caller opens the file and passes the descriptor, so `capd` never reads anything the caller couldn't | `read` |
| `directory` | `read` / `write` | `capd` resolves a named location (`desktop` → `~/Desktop`) in the caller's home and opens it; in M2, `@project` is an agent task's project | `read` / `local_write` |
| `system` | `read` | Nothing is passed. The provider's sandbox also gets a read-only `/sys`, for battery and hardware state | `read` |
| `ssh_agent` (M2) | `read` | Nothing is passed. The provider's sandbox shares the network and gets the user's SSH agent and `~/.ssh/known_hosts`; the manifest must have `confirmation: "always"` ([m2-os-mcp.md](m2-os-mcp.md)) | `consequential` |

**Output trust.** A manifest may declare `"output_trust": "untrusted"` when its output carries content from outside the user, such as a file's text. `capd` adds it to the result's provenance, and `os-mcp` passes the provenance on in the tool result's `_meta`. Nothing acts on the label yet; the quarantined reader and sinks arrive in M3 (architecture §4.5).

**MCP tools (M2).** A manifest with `"protocol": "mcp"` names one tool (`mcp_tool`) of a third-party MCP server and the server's `args`; `capd` runs the server per call and speaks MCP to it instead of passing JSON on stdin. Such a manifest must declare `output_trust: "untrusted"`, no resources, and the fixed output `{"text", "is_error"}` ([m2-os-mcp.md](m2-os-mcp.md)).

## Capabilities (v0)

Locations are `desktop`, `documents` and `downloads`. Where a capability takes an optional `folder`, it's one folder name inside the location, opened without following symlinks, so a symlink on the Desktop can't lead anywhere else.

| Capability | Class | What it does | Limits |
|---|---|---|---|
| `os.fs.metadata.read` | read | Kind, size and modification time of a file handle | |
| `fs.create_directory` | local_write | Make one folder in a location | Never replaces |
| `fs.list_directory` | read | What's in a location, or in one folder inside it, and the same as plain lines (`summary`) | 500 entries; `summary` up to 16,000 characters, so it fits a new text file |
| `fs.search` | read | Files and folders whose name contains some text, anywhere in a location, and the same as plain lines (`summary`) | 5 levels deep, 200 matches, 20,000 entries scanned, never through symlinks |
| `fs.read_text` | read | The text of a file handle. Output is labelled untrusted | 32 KiB; refuses binary files |
| `fs.create_text_file` | local_write | Write a new text file in a location | 16,384 characters; never replaces |
| `fs.rename` | local_write | Rename something inside a location or folder, or (with `to_folder`, 2026-11-29) move it into one folder in the same location | Never replaces; never leaves the location; symlinks aren't followed |
| `fs.copy_into` | local_write | Copy a file handle into a location | 512 MiB; never replaces; a partial copy is removed |
| `os.system.info` | read | OS name, CPU count, memory, disk, uptime, load, battery, and all of it as plain text (`summary`) | |

Deleting, moving to the trash and overwriting are left out on purpose: they need the undo snapshots from the guardrails (architecture §4.15) first.

Outputs are capped well under the 64 KiB message limit, and say when they're `truncated`.

## Execution

Each call runs its provider in a **fresh one-shot bubblewrap sandbox**:

- all namespaces unshared, including the network,
- `/usr` read-only, private `/tmp`, `/proc` and `/dev`, no home folder,
- an empty environment, no Linux privileges (`--cap-drop ALL`), `no-new-privileges`,
- killed if `capd` dies.

The provider's standard input and output are one end of a socketpair. `capd` sends the input and the handles over it, and the provider replies with `{"ok": …}` or `{"error": {"code", "message"}}`. A provider that runs past `limits.timeout_ms` is killed. The output is checked against `output_schema` before the caller sees it.

## Policy (v0: a static file)

```json
{
  "version": 0,
  "grants": [
    { "subject": "uid/1000", "capability": "os.fs.metadata.read" },
    { "subject": "agent/claude", "capability": "fs.create_directory", "task": "*",
      "constraints": { "/location": ["desktop"] }, "expires_unix": 1798675200 }
  ]
}
```

Default deny. A call is allowed when some grant matches the subject, the capability and the task (`*` or exact), hasn't expired, and every constraint (a JSON pointer into the input → allowed values) holds.

## Audit log

- JSON lines in `<state>/audit/audit.jsonl`, mode `0600`, one entry per call, whatever the outcome:
  - `seq`, `ts`, `pid`, `uid`, `subject`, `task`, `capability`, `input`, `outcome`
  - `outcome` is `ok`, `denied`, `invalid` or `failed`; a `reason` is added when it isn't `ok`
- Each entry stores the previous entry's hash (`prev`) and its own: `hash` is the SHA-256 of the entry's JSON without `hash`. A head file (`audit.head`) records the last `seq` and `hash`. That detects:
  - an edited line,
  - a deleted line,
  - a removed tail.
- `capd` refuses to start on a log that fails verification.
- This is **tamper-evident against agents**, who can't write the file at all. Anyone with `capd`'s own rights could rewrite both files. Anchoring the head outside the machine is later work.
- Written without `fsync` per entry, to spare SD cards (§4.14).

## `os-mcp` bridge (v0)

The minimal bridge from architecture §4.3: a command an MCP client starts over standard MCP stdio, which turns MCP into `capd` calls and enforces nothing itself.

- **Runs as the agent.** The client starts it, so it inherits the agent's rights, sandbox and cgroup. `capd` identifies the bridge's connection as the agent, from kernel facts.
- **Methods:** `initialize`, `ping`, `tools/list`, `tools/call`. Protocol versions `2025-11-25`, `2025-06-18`, `2025-03-26` and `2024-11-05`, answering with the client's version when it's one of these.
- **Tools are capabilities**, filtered by `capd` (only granted ones are listed). Tool names replace `.` with `_` (`fs.create_directory` → `fs_create_directory`), because some clients only accept `[A-Za-z0-9_-]`.
- **Handles become paths for the model.** A `file:read` handle appears as a string path in the tool's schema. The bridge opens the path with the agent's own rights and passes the descriptor, so an agent can never use `capd` to read a file it couldn't open itself.
- **Schemas:** `x-filename` becomes `pattern: "^[^/]+$"`, other `x-` keywords are removed, and objects are marked `additionalProperties: false`. `capd` still validates the original schema.
- **Refusals are tool results** (`isError: true`) in plain words, such as "Not permitted: /location must be one of: desktop", so the agent can explain or ask instead of retrying. Only malformed MCP requests get JSON-RPC errors.
- **Not in v0:** MCP resources (context arrives in M3), the third-party MCP gateway (M2), and change notifications for the tool list.

## What v0 leaves out, honestly

| Missing | Why it's OK for now | When |
|---|---|---|
| A seccomp filter on providers | Namespaces, no privileges and `no-new-privileges` still apply | M2, with the agent sandbox |
| Memory limits on providers | Providers are ours and short-lived | M2, with cgroups |
| Agent scopes | `agent.start` and task sockets are done and tested; `wx run` doesn't use them yet | M2 launcher, step 3 |
| `project` location | Needs the task's project from the launcher | M2 |
| `capd` as its own system user | v0 runs as the logged-in user in the dev VM, which is also why it can open that user's Desktop. How a system-user broker opens user folders is open question 12 in the architecture | Before v0.1 |
| A race-free peer identity (pidfd) | No longer needed for identity: subjects come from the socket, not the pid. The pid is only logged | Not planned |
| Provenance labels beyond "from this caller" | No untrusted inputs reach v0 capabilities yet | M3 |
