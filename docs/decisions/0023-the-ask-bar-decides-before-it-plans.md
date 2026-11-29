# 0023. The ask bar decides before it plans: direct commands, a decision model, then the LLM

- **Status:** Accepted (Aqeel, 2026-11-30: "Do the best possible thing", after agreeing the three tiers)
- **Date:** 2026-11-30
- **Amends:** [architecture §4.5](../architecture.md) (how the orchestrator gets to a plan; what a plan is and how `capd` runs it don't change)

## Context
On the Pi (2026-11-30) the ask bar took 2 min 3 s with Gemma 4 E2B to answer "delete best folder from desktop", planned only a listing, and called it done (R2.49). With Claude Haiku through OpenRouter it failed outright: Anthropic refused the plan's JSON schema as too large (R2.56). Earlier, Qwen3 took 7 minutes to make a folder (R2.30).

Every request today goes the same way: up to six tools are described in a long prompt, and an LLM writes a whole plan against a schema covering every tool and every way steps can feed each other. Most requests don't need that. Many are one action with nothing to fill in ("dark mode", "system info", "mute"). Many more are one action whose inputs are a short list of known values (light or dark, Desktop or Downloads, on or off).

Aqeel pointed out that a decision model fits those: TypeSafe's Jev on OpenRouter, and Laya, an open model that answers the same API locally. They don't write text. They pick one of the options given, score on a scale, or answer yes or no, each with a probability, in a few milliseconds, for a fraction of a cent.

## Decision
The orchestrator tries three ways in order and takes the first that gives a confident answer. Whichever way is used, the result is the same: a plan as data that `capd` checks, approves when it must, runs and can undo. The decision model and the LLM only propose, as before.

1. **Direct (no model).** A fixed table of commands, matched against the whole request after it's lowercased and stripped of punctuation and polite filler ("please", "can you", "turn on"). Each entry is one capability with its input fixed in the table: "dark mode", "switch to light mode", "mute", "wifi off", "system info", "what's on my desktop". Only a whole-request match counts, so "make a note about dark mode" doesn't switch the theme. Answers in milliseconds, works offline, costs nothing.
2. **Decide (a decision model).** Used when one is set up. Questions, in order:
   - *Which action?* A choice between each single-step capability the orchestrator may offer, plus "several steps" and "none of these".
   - *Its inputs:* each enum field is a choice between its values, each boolean field a yes or no. Optional fields are asked as a choice with "leave it" as one option.
   - It's offered only capabilities whose inputs are all enums and booleans, apart from optional numbers, which it never fills (so `settings.appearance.set` is offered without its brightness; `fs.list_directory`, with its free-text folder, isn't). Any answer below the confidence threshold (0.7 for now; the eval sets it), "several steps", "none of these", or every input answered "leave it" ("brightness 60") goes to 3.
3. **Plan (the LLM).** As today, for everything else. With a cloud model, a schema the provider refuses is sent again once as plain JSON (`json_object`); the orchestrator and `capd` check the plan either way (R2.56).

**Which decision model.** The model service (`wx-model`) answers `POST /v1/decisions` in Jev's shape (`model`, `state`, `questions` → `answers`) for the orchestrator only. It sends the question to:
- `decide` in `models.json` when set: a backend from `backends` (for its key, and who may use it), a model, and optionally the full URL, which must be at the backend's own host. The agent must be allowed that backend. That can be a local server that answers Jev's API, such as Laya's at `http://127.0.0.1`.
- Otherwise Jev (`typesafe/jev-1.14`) on OpenRouter, only when the orchestrator's own model is already an OpenRouter one with a key, so a request goes nowhere it wasn't already going.
- Otherwise nothing: step 2 is skipped.

The secret scan, the task's spend limit and the activity log cover these calls as they cover completions.

**Measured, not assumed.** An ask-bar eval (`crates/orchestrator/eval/ask.json`) lists requests with the tier and plan each should get. CI checks the direct table against it on every build, and the table against the shipped manifests. `wx-orchestrator --eval FILE` proposes every request against a live `capd` and model service, never submitting or running a plan, and reports per tier how many were right and how long they took, so the threshold, the table and model choices are set from numbers.

**Built 2026-11-30, not yet run on the Pi:** the direct table, the decision questions, `/v1/decisions` (Jev through OpenRouter, or `decide`), the plain-JSON retry, plain-word refusals, and results that name each step and show what a listing or system-information step found (R2.49). The eval hasn't been run against Jev or Laya; the 0.7 threshold is a guess until it is.

## Consequences
- The common requests stop depending on the LLM's size, speed and schema support. Only multi-step requests and requests needing new text pay the LLM's cost.
- **Laya isn't run by Wixzel yet.** It ships as a Python package and through Unsloth's server, and the system layer doesn't run Python (vision principle 13). Until it runs from Rust (its ONNX export, through ONNX Runtime) and is measured on the Pi 5's CPU, a local decision model is something the user points `decide` at; nothing installs it. Jev's own speed and accuracy on our requests are unmeasured too, until the eval runs.
- Jev is closed and runs at TypeSafe; it's used only where the user's ask-bar model already sends requests to OpenRouter.
- The direct table is code: adding a phrase is a change with a test, which keeps it predictable and keeps any model out of the simplest commands.
- What a decision model can't fill (a new folder's name, a volume number, file text) still needs the LLM. Choosing an existing file or folder from a listing (list first, then choose) is the next step and isn't built: deleting "the best folder" also needs a capability that deletes folders, which `fs.delete` doesn't (R2.49).
