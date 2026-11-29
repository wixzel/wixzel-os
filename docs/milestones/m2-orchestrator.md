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

- 1 to 16 steps. Each names a capability and its input, and may say `for_each` (below).
- **Data flow:** a value `{"$step": N, "path": "/json/pointer"}` (exactly those two keys) is filled at run time from step N's output. N must be an earlier step, so a plan has no cycles, and the pointer must name a string in that step's output schema. In v0 such a value may stand only where the input schema takes a string, and the filled-in input is checked against the schema again before the step runs.

### Mixing text with outputs, and repeating a step (2026-11-29)

The Pi check of m4-agents.md Part 2 item 2 found two requests plans couldn't express: "create a text file with system info **and a title line**" (the model's words around a step's output) and "move **every** PDF on my Desktop into a folder called PDFs" (one action per item a step found). Two more value forms and one step key cover them:

```json
{ "steps": [
  { "capability": "os.system.info", "input": {} },
  { "capability": "fs.create_text_file",
    "input": { "location": "desktop", "folder": "sample", "name": "system-info.txt",
               "text": { "$concat": ["System information\n\n", { "$step": 0, "path": "/summary" }] } } }
] }
```

```json
{ "steps": [
  { "capability": "fs.list_directory", "input": { "location": "desktop" } },
  { "capability": "fs.create_directory", "input": { "location": "desktop", "name": "PDFs" } },
  { "capability": "fs.rename",
    "for_each": { "$step": 0, "path": "/entries",
                  "where": [{ "path": "/kind", "equals": "file" }, { "path": "/name", "ends_with": ".pdf" }] },
    "input": { "location": "desktop", "from": { "$item": "/name" }, "to": { "$item": "/name" }, "to_folder": "PDFs" } }
] }
```

- `fs.rename` gains an optional `to_folder` (one folder inside the same location, never through a symlink) so it can move things, which the second request needs (m1-capd.md).
- **`{"$concat": [part, …]}`** (exactly that key) is one string: its parts joined in order. A part is a literal string, a `$step` value, a `$context` value (m3-provenance.md) or an `$item` value; never another `$concat`, so there's no nesting to blow up. 1 to 16 parts. At run time the joined string is at most 32 KiB, and the filled-in input is checked against the schema as before.
- **`"for_each": {"$step": N, "path": "/pointer", "where": [...]}`** on a step makes it repeat once for each element of the array at `path` in earlier step N's output (the same backward-only rule as `$step`; the pointer must name an array in N's output schema). `where` (optional, up to 4 conditions, all must hold) keeps only the elements whose string at `path` `equals`, `ends_with` or `contains` a literal text of up to 100 characters, ignoring case; each condition's path must name a string in the element's schema.
- **`{"$item": "/pointer"}`** (exactly that key) stands for a string in the element being acted on (`""` when the element is itself a string). It's allowed only in a `for_each` step's input, and the pointer must name a string in the element's schema.
- **Where they may stand:** like `$step`, only where the input schema takes a string, and never in a fixed choice (`enum`): `capd` looks up each such value's place in the input schema at submit. Any other object whose key starts with `$` is refused, so a misspelt or invented form never passes as data.
- **Limits:** a step repeats at most **50** times, and a plan makes at most **100** calls in all (each repetition is a call). Both are checked at run time, before the step starts: when the filtered list is longer than 50, or the calls so far plus the list would pass 100, the step fails as a whole (nothing of it runs) and the plan stops there, saying why. Nothing is cut short silently. A list of zero elements runs the step zero times, which succeeds.
- **What a repeated step returns** to later steps is `{"items": [output, …]}`, one output per repetition in order, so a later step can name `/items/0/to` or repeat over `/items`.
- **Each repetition** is checked and run as an ordinary call (schema, policy and its constraints, sinks, sandbox, output check, snapshots), so a value built by `$concat` or taken by `$item` can't name a path the plain value couldn't: a file name that comes out as `..` or holds a `/` fails the schema, and a grant's constraints are checked on every repetition's filled-in input.
- **Approval:** the effect class is the capability's, however many times it repeats, and the rule is unchanged: above `local_write` (or a flag, or `confirmation: "always"`) the plan waits for the user. The request shows each step with its `for_each` and `capd`'s own plain words for it, `repeats`, such as "Repeats for each item in step 1's /entries where /kind is "file" and /name ends with ".pdf" (at most 50 times)". The hash covers `for_each`, so a plan whose list, conditions or repeated step changed is a different plan and waits again.
- **Provenance:** an `$item` value comes from the `for_each` step's output and carries its trust; a `$concat` part is judged like the value it is (a literal part at a sink is the model's words unless it's in the request). A repeated step's output is untrusted when its `for_each` source is.
- **Audit:** each repetition is its own call entry with `plan`, `step` and `repeat` (0-based).
- **The reply** of `plan.run` keeps each step's `ok`, `error` and, for a repeated step, `repeats`; when the outputs would pass 48 KiB in all they're left out of the reply (`outputs_dropped: true`) so it still fits a message. Later steps still get them.

## `plan.submit {steps}`

`capd` refuses the plan, and nothing is stored, when:
- the shape is wrong, or there are more than 16 steps;
- a capability doesn't exist or the user may not use it (refused the same way as an unknown one);
- a step's input fails its schema (with `$step`, `$item` and `$concat` values standing in as strings), or a `$step` or `for_each` points forward, at itself, out of range, or at something that isn't a string (an array, for `for_each`) in the output schema;
- a `$concat`, `$item` or `for_each` is malformed (a nested `$concat`, more than 16 parts, more than 4 conditions, `$item` outside a `for_each` step, an unknown `$` form), or stands where the input schema doesn't take a free string;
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
3. **Asks the model** through the OpenAI API (`POST /v1/chat/completions`, HTTP over the Unix socket), with `response_format: {type: "json_schema"}` built from the tools: each step is one of the offered capabilities with that capability's input schema. `llama.cpp` constrains the output to the schema. Every string field that isn't a fixed choice (`enum`) also takes a `$step` value, so the model can pass one step's output into a later step. Without this, a request like "write my system info into a file" got a made-up stand-in for the data (Pi check, 2026-11-29). The system prompt explains `$step` values, lists each tool's output with the string fields a later step may use, and sets plain rules: a folder inside a location goes in its own field, a new text file's name ends in `.txt` unless the user named another, and a file's text is never invented when a tool can supply it. Unverified: how well Gemma 4 E2B and Qwen3 4B follow this on the Pi. **Since 2026-11-29** the schema also offers `$concat` and `$item` wherever it offers `$step`, and an optional `for_each` on every step; the prompt lists each tool's lists with their elements' text fields, and has an example of each ("save the system info under a title", "move every PDF on the Desktop into PDFs"). `capd` checks all of it again; the prompt only teaches.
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
  - `{"event":"command","command":"…","explanation":"…"}` when no plan can run and the model offers a shell command instead (ADR-0025, 2026-11-30). `wx do` passes `--events` on to the orchestrator for this. The orchestrator only prints it; it reaches nothing. `request-run` keeps it only if it's one line of plain text of at most 1000 characters, and only if no plan was shown. The request then ends in the `command` phase. The bar labels the command itself (`wx_cmd_risk::check`, never the orchestrator's word) and runs it only on Run in Terminal: in a foot window, from home, as `sh -c "$WX_COMMAND"`. A Risky command needs a second press at least 0.4 s after the first, and Return doesn't run it. The voice pill never runs one; it says to open the bar. Without `--events`, `wx do` prints the command as text and runs nothing. **Not tried on the Pi yet.**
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
- `plan.*` on an ordinary agent task and on the main socket is refused;
- `$concat`, `$item` and `for_each` (2026-11-29): pointing forward or at itself, `$item` outside a repeated step, nesting, too many parts or conditions, unknown `$` forms and values in a fixed choice are refused at submit; a built file name that escapes (`..`, a `/`) and a built value outside a grant's constraints are refused at run time with nothing run; more than 50 repetitions, or more than 100 calls in a plan, stop the step before it starts; a repeated consequential step waits for the user, whose request shows that it repeats and over what, and a changed `for_each` is a different plan; `$item` and `$concat` from untrusted output reaching a sink are flagged (`provenance.rs`).

**`providers/tests/files.rs`**, with the real providers: the two requests above as plans, end to end (a titled system-info file in a folder on the Desktop; every PDF on the Desktop moved into `PDFs`, nothing else moved).

**`crates/orchestrator` tests**, with a scripted stand-in for the model (a Unix socket answering OpenAI requests) and a test broker:
- a request becomes a plan, runs through `capd`, and is reported;
- the model's junk (not JSON, the wrong shape, a capability it wasn't offered) is refused and never submitted;
- the schema sent to the model offers only the chosen tools.

**Not proven here:** a real model's plans (needs Gemma 4 E2B; ADR-0010's benchmark), `wx do` in a terminal with a person answering, voice. Untrusted outputs flowing into sinks (architecture §4.5 step 3) come with provenance tracking in M3.
