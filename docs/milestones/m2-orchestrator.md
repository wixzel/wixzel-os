# M2 §F: orchestrator v0, design notes

> **Status:** built 2026-11-27, tests passing in the dev VM; `wx do` run end to end with a small real model (Qwen2.5 0.5B) from the ask bar on 2026-11-28 (m4-toolkit.md, Stage 1 results); not yet with Gemma 4 E2B. Spec: [m2.md §F](m2.md#f-orchestrator-v0), architecture [§4.5](../architecture.md#45-orchestrator-and-plans) and [§5.2](../architecture.md#52-a-small-everyday-task-voice-to-an-os-mcp-tool).

The orchestrator is our own agent, and it's **untrusted**: it holds no standing grants. It turns a typed request into a **plan as data**. `capd` checks the plan, asks the user once when it needs to, and runs it. The orchestrator can't add or change steps after that. Everything that decides lives in `capd`; the orchestrator and the model can only propose.

## Pieces

| Piece | What it does |
|---|---|
| `capd` (`crates/capd/src/plan.rs`, new) | Plan-only tasks, `plan.submit`, `plan.run`: checks, effect classes, approval, execution, audit |
| `crates/orchestrator` (new, binary `wx-orchestrator`) | Runs inside the sandbox. Gets tools, asks the model for a plan constrained to a JSON schema, submits it, runs it, reports in plain words |
| `wx do "…"` | Starts the orchestrator in a sandbox for one request, and asks the user in the terminal when a plan needs approval |

## Plan-only tasks

`wx do` starts the task with `agent.start {agent: "orchestrator", plan_only: true}` on the main socket, which no agent can reach. On a plan-only task's socket:

- `capabilities.call` is refused: the task acts only through plans.
- `capabilities.list` lists what the **user** may use, since a plan acts for the user who typed the request, within the user's own grants. The orchestrator itself has none.
- `plan.submit` and `plan.run` work (and count as actions for §G's limits); on any other task, and on the main socket, they're refused.

## A plan

```json
{ "steps": [
  { "capability": "fs.create_directory", "input": { "location": "desktop", "name": "Aqeel" } },
  { "capability": "fs.write_text_file",
    "input": { "location": "desktop", "folder": { "$step": 0, "path": "/name" }, "name": "notes.txt", "text": "…" } }
] }
```

- 1 to 16 steps. Each names a capability and its input.
- **Data flow:** a value `{"$step": N, "path": "/json/pointer"}` (exactly those two keys) is filled at run time from step N's output. N must be an earlier step, so a plan has no cycles, and the pointer must name a string in that step's output schema. In v0 such a value may stand only where the input schema takes a string, and the filled-in input is checked against the schema again before the step runs.

## `plan.submit {steps}`

`capd` refuses the plan, and nothing is stored, when:
- the shape is wrong, or there are more than 16 steps;
- a capability doesn't exist or the user may not use it (refused the same way as an unknown one);
- a step's input fails its schema (with `$step` values standing in as strings), or a `$step` points forward, at itself, out of range, or at something that isn't a string in the output schema;
- a step takes file handles, or is a system change the user applies themself (`applied_by: user`): neither can go in a plan in v0.

Otherwise it stores the plan with the task and answers `{plan, steps, effect_class, needs_approval}`. `plan` is the SHA-256 of the plan's canonical JSON, so the same plan always has the same id and a changed plan has a different one. The effect class is the highest of its steps'. A task keeps at most 8 plans.

## `plan.run {plan}`

- The plan must be one this task submitted, not yet run. A plan runs once.
- **Approval:** a plan with any step above `local_write` (or a capability with `confirmation: "always"`) waits for the user as a `plan` request in `wx requests` and in `wx do`'s terminal, showing every step. The request's subject is the plan's hash, so an approval is for exactly that plan. It's never remembered (answered `once` only), and an agent can't answer it. Unanswered after the wait, `plan.run` is refused with the request's number, and the orchestrator asks again. A plan at or below `local_write` runs without a prompt (architecture §5.2: small, reversible, and §G keeps a copy of anything destroyed outside the project).
- **Execution:** `capd` runs the steps in order through the same path as a call (schema, policy, handles, sandbox, output check, snapshots), as the user, with the approval standing in for each step's confirmation. It stops at the first step that fails. The result lists each step's output or error. Outputs keep their provenance (`output_trust`).
- **Audit:** `plan.submit` (with the steps), the answer to the request, `plan.run`, then each step as an ordinary call entry with `plan` and `step` added, all under the task's ID. `agent.start` and `agent.end` close the chain.

The orchestrator never gets a second chance to slip a step in: after approval it can only name the plan's hash, and `capd` runs the stored copy.

## The orchestrator

1. Reads the request from its arguments. Connects to `capd` on the task socket and to the model service on `/run/wx/models.sock` (both bound in by `wx`).
2. **A few relevant tools:** lists capabilities and keeps up to 6, ranked by how many of the request's words appear in their id, name and description (v0; embeddings later). It describes them with `os-mcp`'s own conversion (`os_mcp::tool_name`, `os_mcp::mcp_schema`), so the model sees what agents see.
3. **Asks the model** through the OpenAI API (`POST /v1/chat/completions`, HTTP over the Unix socket), with `response_format: {type: "json_schema"}` built from the tools: each step is one of the offered capabilities with that capability's input schema. `llama.cpp` constrains the output to the schema. Every string field that isn't a fixed choice (`enum`) also takes a `$step` value, so the model can pass one step's output into a later step. Without this, a request like "write my system info into a file" got a made-up stand-in for the data (Pi check, 2026-11-29). The system prompt explains `$step` values, lists each tool's output with the string fields a later step may use, and sets plain rules: a folder inside a location goes in its own field, a new text file's name ends in `.txt` unless the user named another, and a file's text is never invented when a tool can supply it. Unverified: how well Gemma 4 E2B and Qwen3 4B follow this on the Pi.
4. **Checks the answer** before sending anything: JSON, the plan shape, and only offered capabilities. Anything else and it says "the model's answer wasn't a usable plan; nothing was run", and exits. `capd` checks again regardless.
5. `plan.submit`, then `plan.run`, asking again while the user hasn't answered (up to 5 minutes).
6. **Reports** each step in plain words from the results, without asking the model again: `Done: fs.create_directory`, or what failed and why.

## `wx do "…"`

`wx do` runs `wx run`'s path with a plan-only task, the orchestrator binary bound in (found next to `wx` or in `/usr/libexec/wixzel`, like `os-mcp`), an empty working folder of its own as the project (`~/.cache/wixzel/orchestrator`; the home layers under `~/.local/share/wixzel` are refused as a project), and no network beyond the model service. While it runs, a thread watches `capd`'s requests for this task's `plan` request and asks the user in the terminal: the steps, the effect class, `Run this plan? [y/N]`. The answer goes to `capd` on the main socket. Voice and the approval panel take this over in M3 and M4. The model service answers the orchestrator only if its config has an `orchestrator` agent entry (§E: an agent with no entry has no model access).

### `wx do --events` (the ask bar's interface, M4)

The ask bar (`wx-shell ask`) runs `wx do --events "…"` and is the trusted surface that approves. With `--events`:

- **Events** are JSON lines on stdout, each starting `{"event":`. Any other line on stdout is the orchestrator's answer text, passed through as it prints it.
  - `{"event":"plan","id":N,"agent":"…","effect_class":"local_write","steps":[{"capability":"…","input":{…}}],"flags":[{"step":0,"sink":"…","value":…,"why":"…"}]}` when `capd` holds this task's plan for approval. Values are as `capd` sent them; the shell shows them as text, never as markup.
  - `{"event":"answered","id":N,"allowed":true}` once the answer has gone to `capd`.
- **The answer** comes on stdin, one line per plan: `allow N` or `deny N`. Anything else, or stdin closing, denies. `/dev/tty` isn't used.
- **The end** is the exit code (0 done, anything else failed), with the reason on stderr.
- **No per-step progress:** `capd` runs an approved plan as one call, so there is none to report. The ask bar shows the plan's steps while it runs and the answer when it ends; it doesn't tick steps off.
- Read-only plans need no approval (`needs_approval: false`), so they send no `plan` event and simply run.
- **A request outlives the bar (2026-11-29, after the Pi check):** the bar doesn't run `wx do` itself. It starts `wx-shell request-run -- "…"`, a small process with no window that runs `wx do --events` in its own process group and keeps the request's state in `$XDG_RUNTIME_DIR/wixzel/request.json`: the request, its phase (planning, waiting for Run, running, done, failed, stopped), the plan's steps and effect, the answer or the reason it failed, and when it started and ended. Run, Cancel and Stop are written to `request.ctl`, which it reads every 200 ms (Run and Cancel go on to `wx do` as `allow N` / `deny N`; Stop ends `wx do`'s process group, and the sandbox dies with it). So closing the bar, by Esc or a click outside, leaves the request running; Super+Space or the dock shows it again, and a finished one is shown once. One request at a time: asking while one runs shows that one.
- **The dock** lists the request as a **Wixzel** row in the Agents popover (working, waiting on you while a plan waits for Run, done) with how long it has run (or took, once done) and Stop; clicking it opens the bar, which shows the time running and Stop too, and "Done in 18 s" at the end. The pill counts it like an agent session. **Not tried on the Pi yet.**

## Tests

**`attack-suite/tests/plans.rs`**, against `capd` (where the enforcement is), with a task started `plan_only`:
- a plan runs end to end, and the audit log shows the chain: start, submit, run, each step with the plan's hash, end;
- a consequential plan waits; after the user's yes it runs once; a second `plan.run` is refused; an agent can't answer its own plan's request;
- a plan changed after approval is a different plan and waits again; a step the plan didn't contain, sent as `capabilities.call`, is refused;
- malformed plans and out-of-schema steps are refused at submit and nothing runs: bad shapes, unknown and ungranted capabilities, bad inputs, forward and self references, too many steps;
- `plan.*` on an ordinary agent task and on the main socket is refused.

**`crates/orchestrator` tests**, with a scripted stand-in for the model (a Unix socket answering OpenAI requests) and a test broker:
- a request becomes a plan, runs through `capd`, and is reported;
- the model's junk (not JSON, the wrong shape, a capability it wasn't offered) is refused and never submitted;
- the schema sent to the model offers only the chosen tools.

**Not proven here:** a real model's plans (needs Gemma 4 E2B; ADR-0010's benchmark), `wx do` in a terminal with a person answering, voice. Untrusted outputs flowing into sinks (architecture §4.5 step 3) come with provenance tracking in M3.
