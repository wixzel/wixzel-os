# 0025. When no tool fits, the ask bar offers a command it shows first

- **Status:** Accepted 2026-11-30 (Aqeel: "yes build it"). Built the same day, with the tests written and not yet run (CI builds), and not tried on the Pi.
- **Date:** 2026-11-30
- **Builds on:** [architecture §4.19](../architecture.md) (natural-language commands in the terminal), [ADR-0023](0023-the-ask-bar-decides-before-it-plans.md)

## Context
The ask bar only acts through capabilities. When none fits, it plans the nearest one or fails, and a request like "show the five biggest files in Downloads" or "kill whatever is using port 3000" can't be done at all. Aqeel asked for the shell as a way out. Running model-written commands unseen would break the core rule (model output is never executed without validation, §4.15) and threat T13: a 2B model's mistake, or an instruction planted in a file name, becomes `rm -rf ~` with nothing in between. §4.19 already designs the safe form for the Terminal: the command is shown, a deterministic parser labels its risk, and the user runs it.

## Decision
When the orchestrator finds no plan that can run (no capability fits, or the model says so), it may propose **one shell command, or a short list of them**, instead of failing. The ask bar **shows** it. Nothing runs until the user says so.

- **What's shown:** the command exactly as it will run, a one-line explanation, and the label from §4.19's deterministic check, made by parsing the command (a real shell parser), never by the model: *Safe* (read-only), *Changes files*, or *Risky*.
- **Run:** in a Wixzel Terminal window, typed in and run there with the user's own rights, so the output and any prompt (a `sudo` password) are where the user expects them. *Risky* needs a second, explicit confirm, and voice alone can never confirm it. Proposed commands never auto-run from the ask bar, not even safe ones.
- **The plan still comes first:** a capability that fits always wins over a command; the command is the fallback, and it's marked as one.
- **Flagged sources:** a command drawn from untrusted content (a file's text, a web page) says where it came from, as in §4.19.

## Alternatives
- *Run commands directly, unshown.* Refused: it removes the one check between a model's output and the user's files.
- *Run them inside the ask bar.* Output, prompts and long-running commands fit a terminal better, and the terminal is already the user's tool.
- *Only more capabilities.* Still the first answer (ADR-0024 began it), but there will always be requests no tool covers.

## Consequences
- The ask bar can help with anything the shell can do, and nothing happens behind the user's back.
- Built (2026-11-30):
  - **The risk check:** `crates/cmd-risk`, to be shared with §4.19's terminal. It's our own reader of `sh` syntax, not a general shell parser. It's conservative by design. Anything it can't read or doesn't know is Risky. Tools that can both read and change are judged by allow-list. A change aimed at devices, the system, login files, `~/.config`, `~/.local` or keys is Risky. Its attack test, `attack-suite/tests/command_risk.rs`, has about 145 disguised commands that must come out Risky.
  - **The orchestrator's proposal:** `{"steps": []}` means no tool fits. A second call, held to a `{command, explanation}` schema, proposes the command, and the orchestrator refuses anything but one plain line. Tested in `attack-suite/tests/orchestrator.rs`.
  - **The card and the hand-off:** the `command` event, the card, and the hand-off to foot, which gets the command as `WX_COMMAND` and runs it as `sh -c`. Risky takes two presses at least 0.4 s apart, and Return doesn't run it. The voice pill never offers Run.
- Not done: a short list of commands (only one is offered so far), and the "from untrusted content" flag. The ask bar's request is the user's own words, but attached text (ADR-0018) can be untrusted, and the card doesn't say where a command came from yet. Also not done: §4.19's in-terminal typed requests.
- Honest limits: the label is only as good as the checker's lists. When it's wrong, it leans towards Risky, and the user still reads the command and presses Run. `git` inside a repository whose own config was planted can run commands the label doesn't see. Commands run with the user's rights, outside the agent sandbox, because the user is the one running them.
- Budgets: the parser runs in milliseconds; the proposal costs one model call, like a plan.
