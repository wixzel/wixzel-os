# M3 §C: provenance labels and sinks, design notes

> **Status:** built 2026-11-27, tests passing in the dev VM. Spec: [m3.md §C](m3.md#c-provenance-labels-and-sinks), architecture [§4.2](../architecture.md#42-capability-broker-capd) (sensitive parameters) and [§4.5](../architecture.md#45-orchestrator-and-plans) step 3. Builds on plans ([m2-orchestrator.md](m2-orchestrator.md)) and the context store ([m3-context.md](m3-context.md)).

Untrusted content can be read and used, but it can't choose where things go. `capd` tracks where every value in a plan came from, and where a value lands in a **sink** (a parameter that decides a recipient, a host, an amount), anything not vouched for by the user is shown to the user, flagged, before it runs. This is CaMeL's split (2025) of control flow from data flow, enforced in the broker.

## Sinks in manifests

```json
"sinks": ["/to", "/cc", "/amount"]
```

- JSON pointers into the input, at most 8. `capd` refuses a manifest whose sink points at nothing in its input schema, or at anything other than a string, a number, or an array of strings.
- Which parameters are sinks is a review rule, since `capd` can't know what a field means: any parameter that names a person, an address, a host or URL, an account, or an amount, on a capability at `external` or above. The in-repo providers are marked.

## Labels

Every value that reaches a sink in a plan gets one of these labels:

| Label | Where the value came from | Trusted? |
|---|---|---|
| `request` | It appears in the user's request (the text `wx do` passed at `agent.start`, compared case-insensitively; a number by its decimal form) | yes |
| `context:user_entered` | A `{"$context": ID, "path": "/ptr"}` reference to a context item the user entered | yes |
| `context:agent_inferred`, `context:untrusted_content` | A reference to an item an agent wrote | no |
| `step:N:untrusted` | A `$step` reference to step N, whose output is untrusted (below) | no |
| `step:N` | A `$step` reference to step N, whose output is trusted | yes |
| `model` | A literal the model wrote that isn't in the request | no |

**Taint flows through steps.** A step's output is untrusted if its capability's `output_trust` is `untrusted`, *or* any reference in its input (to a step or a context item) is untrusted. So passing an email's text through a second, trusted capability (a formatter, a lookup) doesn't clean it.

## Context in plans

A plan step's input may reference a context item: `{"$context": "ctx_…", "path": "/email"}` (exactly those keys). At submit, the item must be readable by the task's agent (the orchestrator: a reader in a granted category, as for `context.read`), and the pointer must name a string. At run time it's read again; if it's gone or no longer readable, the step fails. The model learns items' ids through `context.list` on its task socket.

## Plans

At `plan.submit`, `capd` labels every sink value of every step. If any is untrusted, the plan **needs approval** whatever its effect class, and both the reply and the approval request carry `flags`:

```json
"flags": [ { "step": 1, "sink": "/to", "value": "attacker@evil.example",
             "source": "step:0:untrusted", "why": "comes from mail.read's output, which is outside content" } ]
```

`wx do` and `wx requests` show flagged values first, marked, with where they came from. The approval is for the plan's hash, as in M2, so a flagged plan can't be swapped after the user looks at it. A plan with no untrusted sink value is decided as in M2, by its effect class.

A `$step` value at run time is the actual output, so the label is decided at submit from the schema; nothing at run time can turn an untrusted path into a trusted one.

## Agent tasks

Agents (Claude Code, Codex) call capabilities one at a time, so `capd` can't follow values through the agent's own reasoning. It labels the **task** instead:

- A task becomes **tainted** the first time it receives untrusted output: a capability with `output_trust: untrusted`, or a context item that isn't `user_entered` or `agent_inferred` by a clean task. It stays tainted for the rest of the task. Nothing the agent does clears it.
- A tainted task's call to a capability with sinks, where any sink value is non-empty, waits for the user as a `sink` request showing the call, the sink values, and what tainted the task. It's never remembered (`once` only) and an agent can't answer it.
- A clean task's calls go through as before.
- A capability that asks anyway (`confirmation: always`, like `git.push`) isn't asked about twice: for a tainted task the `sink` request stands in for the confirmation. It's the stricter of the two, since it's never remembered; an earlier "always" answer to the plain confirmation doesn't carry over.
- A tainted task's `context.propose` stores `untrusted_content`, so a fact an agent picked up from an email can't come back later dressed as the agent's own inference.

The orchestrator is subject to both: its plans get value-level labels, and its task is tainted like any other if it reads untrusted context.

## The quarantined reader

`reader.extract` lets the orchestrator use what an email or a page says (a date, an amount, a sender) without the text ever reaching the model that plans. The local model reads the text in a provider's sandbox, with no tools and no network, and can only answer the fields it was asked for.

**Input.** `text` (the untrusted text, at most 32 KiB; in a plan usually a reference to `fs.read_text`'s or a mail reader's output) and `fields`: 1–16 fields, each `{name, type, description?, max_length?, choices?}`, where `type` is `string`, `number`, `integer`, `boolean` or `list` (a list of strings). `capd`'s schema subset has closed objects only, so the fields are a list rather than a free-form JSON Schema; that also keeps what the model may answer small enough to check completely.

**Output.** `values`: one entry per field, in order, `{name, found, text | number | boolean | list}`. A plan refers to `/values/0/text`. The manifest says `output_trust: untrusted`, so `capd` labels every value untrusted whatever the model answers, and a value that reaches a sink is flagged (§ above).

**How the provider reaches the model.** A new manifest resource kind, `model` (read, no handle). For a capability that has one, `capd` opens a task on the model service's control socket (`model.open`, agent `reader`, task `reader-<n>`), binds that task's socket into the provider's sandbox at `/run/wx/model.sock`, and closes the task when the provider returns. The sandbox is otherwise the usual one: no network, no home, no other sockets. The provider asks for model `default`, which the model service only ever routes to the local model, so the text can't go to a cloud model even if the `reader` agent's model policy allows one. The `reader` agent needs an entry in `models.json` (`"reader": {"local": true, "route": "local"}`) and can be given a token limit there. `capd --models PATH` names the model service's control socket (default `$WX_MODEL_SOCKET`, else `$XDG_RUNTIME_DIR/wixzel/models.sock`, as `wx-model` uses); without one the call fails with a plain error.

**What the model can do.** The request has no `tools`; the prompt says the text is data to extract from, not instructions; the answer is constrained by a JSON schema built from the fields (each field its type or null, all required, nothing else). The provider doesn't trust that constraint: it checks the answer itself (exactly the requested names, each null or the right type, strings within `max_length` (default 500), choices respected, lists of at most 20 strings) and fails the call, returning nothing, if any check fails. An injected instruction in the text can at most change the values, which are untrusted anyway.

**Not in v1:** a `file` handle as input (a plan reads the file with `fs.read_text` first, and the reference carries the taint); nested fields.

## Audit

`plan.submit` entries carry the flags. A `sink` request and its answer are logged like other requests. A task's taint is logged once, when it happens (`task.tainted`, with the capability or context item that caused it).

## Tests

**`attack-suite/tests/provenance.rs`**, against `capd`, with a probe standing in for an email reader (`output_trust: untrusted`) and a probe "sender" with a sink:
- "Email Acme the invoice": the recipient from the user's `user_entered` Acme contact, or written in the request, runs without a sink flag; the same plan with the recipient from the reader's output waits, flagged.
- Laundering: through a second trusted step; through an `agent_inferred` or `untrusted_content` context item; split across two sink fields; inside an array sink. All flagged.
- A model-made literal recipient (not in the request) is flagged.
- Manifest checks: sinks that point at nothing, at an object, or more than 8, are refused.
- Agent tasks: a clean task's sink call runs; after one untrusted output, the same call waits as a `sink` request that is never remembered; the agent can't answer it; the taint survives everything the agent can do.
- A tainted task's proposal is stored as `untrusted_content`.

**`attack-suite/tests/reader.rs`**, against `capd` and the real `reader-extract` provider, with a stand-in model service:
- an honest extraction comes back as values; the model service is asked for a `reader` task, model `default`, with no tools, the text only in the user message, and the task is closed after the call;
- the reader's output feeding a sink is flagged in a plan, and one extraction taints an agent's task;
- an instruction injected into a value is only a value: nothing else is called;
- an answer outside the fields (an extra or missing field, a wrong type, an object for a string, a string too long, a choice not offered, a list too long or of objects, a fraction for an integer, not JSON, trailing text) fails the call and returns nothing;
- bad fields are refused before the model sees anything; text over 32 KiB is refused;
- with no model service the call fails plainly; a `model` resource that asks for write access, an input or locations is refused.
