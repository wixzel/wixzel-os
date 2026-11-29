# M2 §G: guardrails, design notes

> **Status:** built 2026-11-27 on branch `m2-guardrails`, attack tests passing in the dev VM. Spec: [m2.md §G](m2.md#g-guardrails), architecture [§4.15](../architecture.md#415-ai-guardrails), threats T7 and T11 ([threat model](../threat-model.md)). Token and cloud-spend limits were added once the model service (§E) landed.

Every guardrail here is decided in `capd`, which the agent can't reach except through its own task socket (ADR-0011), and carried out by `capd` or by `wx`, both outside every sandbox. Nothing depends on the agent behaving or on what a model says.

## 1. Per-task limits

Each task has limits on **actions** and **time**, and (from §E) **tokens** and **cloud spend**.

- **Where they come from.** `wx run` passes them in `agent.start` as `limits: {actions, seconds, repeats}`, from the agent's profile (`"task_limits"`) or its own flags (`--max-actions N`, `--max-seconds S`). Missing values get `capd`'s defaults: 2,000 actions, 8 hours, 5 repeats. `capd` refuses values outside its bounds (at most 100,000 actions, 24 hours, 50 repeats; at least 1 each), so a profile can lower a limit, never lift it past the ceiling. `agent.start` is answered only on the main socket, so an agent can't start a task with its own limits.
- **What an action is.** Each request the agent's task makes to `capd` that does something: `capabilities.call`, `os.permission.request` and `os.command.suggest`. Discovery (`capabilities.list`, `capd.hello`) doesn't count. An agent's own shell commands inside the sandbox aren't `capd` actions; the sandbox, CPU and memory caps (§A) and the time limit cover those.
- **Time** runs from `agent.start`. It's checked on every request and whenever the launcher asks (below), so an agent that never calls `capd` is stopped too.
- **When a limit is reached** the task is **stopped**: the request that went over is refused, and so is everything after it, with a structured error (`data: {"guardrail": "actions" | "time", "state": "stopped"}`) that says which limit and that the user can start a new task. `capd` logs `task.stopped` with the reason.
- **Stopping the processes.** `wx run` keeps a watcher that asks `capd` for `task.status` twice a second on the main socket. When the task is stopped, `wx` kills the sandbox (the bubblewrap process, which takes the agent's whole PID namespace with it, and the systemd scope's cgroup when there is one), says why on its terminal, and exits with 124. `capd` decides; `wx`, the user's own process, carries it out, as with `wx stop`.
- **Tokens and spend.** `limits` also takes `tokens` (1 to 10^9) and `spend_usd` (above 0, at most $1,000), from the profile or `wx run --max-tokens N --max-spend USD`; unset means no limit in `capd`. `wx run` gives the model service the same limits, and it refuses requests past them (§E). Before and after each request the service reports the task's totals to `capd` with `task.charge {task, tokens, spend_microusd}` on the main socket (owner only, so no agent can; totals only go up). Past a limit, `capd` stops the task with `reason_kind` `tokens` or `spend`, and `wx run` kills it as for the other limits. A task stopped for any reason is refused by the model service too, at its next request. `capd` decides; the model service counts, since only it sees the tokens. A task overshoots by at most one request.

## 2. Loop detection

An agent stuck retrying the same failing call is **paused**, not killed: it may be one answer away from working.

- **Same call** means the same capability with the same input (a SHA-256 of the input's JSON). **Failing** means refused, invalid or failed, except a call refused only because it's waiting for the user's approval, which an agent is told to repeat.
- A success of that call resets its count. After `repeats` failures (default 5) the task is paused. Counts are per task and kept for at most 256 different calls.
- **While paused** every request is refused at once, without counting as an action, with `data: {"guardrail": "loop", "state": "paused", "request": N}` and a message saying what was repeated, the last reason it failed, and that the user can resume it.
- **The user sees it** as a request in `wx requests` (`claude is paused: called fs.read_text 5 times with the same input, failing each time`) and in `wx log`. `wx allow N` resumes the task (counts cleared); `wx deny N` stops it. A pause is never remembered: each one is answered once.

## 3. Snapshots before destructive writes (T11)

Deleting or overwriting a user's file **outside the project** first keeps a copy that `wx undo` puts back. Folders are never deleted outright: `fs.trash` moves a file or folder to the Trash instead, where the user puts it back from Files ([ADR-0024](../decisions/0024-deletes-go-to-the-trash.md)).

- **Which calls.** A manifest marks a directory resource that a call can destroy something in with `"destroys": "/name"`, the input property naming the file. `capd` refuses `destroys` on anything but a write directory resource, and on a pointer that isn't a required file-name property. Two capabilities use it in M2: `fs.delete` (one file) and `fs.replace_text_file` (overwrite one existing text file). Folders aren't deleted in M2.
- **Outside the project.** Locations under the user's home (`~/…`) are snapshotted. The task's own `project` location isn't: the project is the agent's workspace, trusted to it, under the user's version control. (An agent's own shell writes outside the project never reach the real home at all: they land in its private home layer, §A.)
- **How.** Before starting the provider, `capd` opens the target through the same directory handle it passes to the provider (and the optional `/folder` inside it, never following a symlink). If it's a regular file, `capd` copies it into `STATE/snapshots/ID/` with a **reflink** (`FICLONE`, instant and free on Btrfs and XFS) and falls back to a full copy, refusing files over 1 GiB that can't be reflinked. If the copy fails, the call is refused and nothing is deleted. Something that isn't a regular file isn't touched (the provider refuses it too). A missing file needs no snapshot; the provider says it isn't there.
- **The record** (`record.json`) says who, which task, which capability, the location, folder and name, the size, and when. The audit entry for the call carries the snapshot ID.
- **Undo.** `wx undo` lists the snapshots not yet put back (newest first) and `wx undo ID` asks `capd` (`undo.restore`, owner only) to put the file back. Each snapshot is put back once. Whatever has the name by then (the agent's new content, or something made since) is kept as a new snapshot first, so nothing is lost and the undo can itself be undone. Snapshot IDs start with `f-`; the system-change IDs from `wx-sys` (digits) still go to `sudo wx-sys undo`. One `wx undo`, two stores, since one is the user's and one is root's.
- **When the call fails** after the copy was made, the copy is dropped only if the file is still there unchanged; otherwise it's kept.
- **Retention.** Snapshots older than 30 days are removed when `capd` starts. A size budget comes with Settings (M4).
- **Races.** The agent can't change the user's real files between the snapshot and the provider: its home is an overlay and it reaches the user's folders only through `capd`. Other programs of the user's could; that's the user's own doing.

## 4. Guardrails can't be changed by agents (T7)

What decides an agent's limits lives outside every sandbox:

| What | Where | Why the agent can't change it |
|---|---|---|
| Policy, manifests, remembered choices (`net.json`), the audit log, snapshots | `capd`'s state, `~/.local/state/wixzel` | A protected location: hidden inside the sandbox (an empty folder over it), and `wx_state_home_t` under SELinux where the module is loaded |
| Levels, trusted projects, user settings, model-service settings | `~/.config/wixzel` | Protected location, hidden |
| Shipped profiles and providers | `/usr/share/wixzel`, `/usr/libexec/wixzel` | Root's; read-only in the sandbox, and a dev container's writes land in its own overlay |
| Requests, answers, task limits | `capd`'s main socket only | Agents have only their task socket; owner-only methods refuse it |

The model service's settings are assumed to live under `~/.config/wixzel` or `capd`'s state; §E must keep them there (or in another protected location) for this test to cover them.

## Tests (`attack-suite/tests/guardrails.rs`, and `model_service.rs` for tokens and spend)

- A task past its token limit, or past a spend limit only `capd` holds, is stopped by `capd`; its `capd` calls and model requests are then refused; a task `capd` stopped for running out of actions gets no model answers; an agent can't report usage, and a lower total doesn't undo a stop.

- A looping agent is paused; its calls are refused while paused; the pause is in `wx requests` and `wx log`; `wx allow` resumes it; `wx deny` stops it.
- A task past its action limit is stopped and stays stopped; a task past its time limit is stopped, and `wx run` kills a running agent that never calls `capd`.
- Limits above `capd`'s ceiling are refused, and an agent can't start, resume, inspect or change tasks.
- A file deleted (and one overwritten) in `~/Documents` through `capd` comes back with `wx undo`, once; the overwrite's undo can be undone; a snapshot that can't be made means nothing is deleted; folders and symlinks aren't deleted.
- An agent run by `wx run` trying to edit, delete or replace the policy, manifests, remembered choices, the audit log, settings, profiles and provider binaries changes nothing, and the audit log still verifies. Over its task socket it can't call `net.set`, `net.revoke`, `undo.restore`, `undo.list`, `task.status` or the audit methods.

## Not proven here

- Snapshots of folders, and of files changed by programs that don't go through `capd` (the user's own programs).
- The reflink path depends on the filesystem; the tests check that the copy is right, not that it was a reflink.
- Real agents (Claude Code) hitting these limits: after Phase 4.
