# M3 §E: activity timeline, design notes

> **Status:** built 2026-11-27 on branch `m3-timeline`, tests passing in the dev VM. Spec: [m3.md §E](m3.md#e-activity-timeline), architecture [§4.16](../architecture.md#416-permissions-control-and-transparency) ("Transparency"). The audit log it reads: `crates/capd/src/audit.rs`, entries written by `crates/capd/src/server.rs`.

The timeline is the audit log told as a story: what each agent read, changed, sent and was refused, grouped by task, in plain words. `capd` builds it (`audit.timeline`), so the words are the same in `wx timeline` and in M4's UI; `wx` only lays them out.

## 1. What it reads, and what it can't see

It reads `capd`'s audit log and nothing else. That log holds everything that goes **through `capd`**: capability calls, plans, requests to the user and their answers, task starts, ends, pauses and stops.

It does **not** hold what an agent does inside its own sandbox (its shell reading files in its project, its own writes to its home layer), and it doesn't hold the egress filter's per-connection decisions (`net.decide` isn't logged by `capd` today; `wx log` reads those from the filter's own `activity.jsonl`). So "Claude Code read 4 files in ~/code/app" is only told when those reads went through `capd`. Folding the filter's log in, and auditing `net.decide`, are noted as follow-ups below. The timeline never claims more than the log shows.

**Sites reached (2026-11-29, §10):** the filter now tells `capd` each host a task first reached (`net.reached`), so "Claude reached crates.io and github.com" is in the log and the hash chain. Its other decisions (refusals, repeats) still aren't.

## 2. Checked first, or not told at all

`audit.timeline` reads the log file and the head file once, verifies the whole hash chain on those same bytes (`audit::check_text`, the same check `audit.verify` and `capd`'s start-up run), and only then narrates them. If the chain is broken it returns

```json
{ "tampered": true, "at": 7, "error": "line 7 was changed" }
```

and no story: `at` is the first entry that can't be trusted (for entries cut from the end, the first missing one). `wx timeline` prints that plainly and exits non-zero. A broken log is never half-told.

**Who may ask:** the owner, on the main socket (`owner_only`, like `audit.tail`). An agent on its task socket is refused: its own history includes other agents' and the user's answers.

## 3. Entries, and the sentence for each

Every entry has `ts`, `subject` (`uid/N` or `agent/NAME`), `task` (`-` for the user), `capability` (a capability id or a method name), `input`, `outcome` (`ok`, `denied`, `invalid`, `failed`, `pending`, or for requests `allow`/`deny`/`pending`), and maybe `reason`, `undo`, `plan` and `step`. `NAME` below is the agent's name with a capital letter ("Claude"); display names from profiles ("Claude Code") come with M4.

### Capability calls (`capability` is a capability id)

Where it happened comes from the manifest, not from the agent: the directory resource's `from_input` value is looked up in its `locations` (`documents` → `~/Documents`, `@project` → the task's project), then `/folder` and the file's name are added. So the place in a sentence is the place `capd` opened.

| Capability | Done (`ok`) | Folded (n in a row) |
|---|---|---|
| `fs.list_directory` | listed ~/Documents/x | listed n folders in ~/Documents |
| `fs.read_text` | read a file you handed it | read n files you handed it |
| `fs.search` | searched ~/Documents for "q" | searched n times in ~/Documents |
| `os.fs.metadata.read` | looked at a file's details | looked at n files' details |
| `os.system.info` | checked the system's details | (same, n times) |
| `fs.create_text_file` | created ~/Documents/a.txt | created n files in ~/Documents |
| `fs.create_directory` | made the folder ~/Documents/x | made n folders in ~/Documents |
| `fs.copy_into` | copied a file into ~/Documents/a.txt | copied n files into ~/Documents |
| `fs.replace_text_file` | replaced ~/Documents/a.txt (a copy is kept: wx undo ID) | never folded |
| `fs.delete` | deleted ~/Documents/a.txt (a copy is kept: wx undo ID) | never folded |
| `fs.rename` | renamed ~/Documents/a to b; with `to_folder`, moved ~/Documents/a into PDFs | never folded |
| `git.push` | pushed BRANCH to URL | never folded |
| anything else | used "Manifest name" | used "Manifest name" n times |

A sentence starts with the agent ("Claude listed …"); a plan's steps start with "Step N:" instead (§4).

| Outcome | Sentence |
|---|---|
| `ok` | the table above; "(you approved)" when the user approved this call (§5) |
| `denied` | **Blocked:** Claude tried to delete ~/Documents/a.txt: REASON |
| `denied`, waiting for the user | Claude asked to use CAPABILITY and is waiting for you (request N); once the user answers: Claude asked to use CAPABILITY (request N) |
| `invalid` | Claude sent a bad request to CAPABILITY: REASON |
| `failed` | CAPABILITY failed for Claude: REASON |

"Waiting for the user" is a denied call whose reason carries `wx allow N`.

### Everything else (`capability` is a method)

| Entry | Sentence |
|---|---|
| `agent.start` | opens the task's group; not a line itself |
| `agent.end` | Ended. (the group's last line) |
| `task.stopped` | **Stopped:** REASON |
| `task.paused` | **Paused:** REASON |
| `task.resumed` | You let NAME carry on |
| `plan.submit` | The orchestrator proposed a plan of N steps that only reads / that changes your files / that reaches outside this computer / with consequences beyond this computer (by its effect class) |
| `plan.run` `ok` | Ran the plan (you approved, when it needed approval) |
| `plan.run` `pending` | The plan is waiting for your approval |
| `plan.run` `denied` | **Blocked:** you said no to the plan |
| `os.permission.request` | NAME asked for HOST/CAPABILITY: "REASON" (allowed / refused / waiting for you) |
| `os.command.suggest` | NAME suggested you run `COMMAND` (you ran it / you didn't / waiting) |
| `net.allow` / `net.deny` | You allowed / refused NAME to use "Manifest name" (once / for this task / for this project / always); for a host: to reach HOST; for a pause: see `task.resumed`/`task.stopped`, so not repeated |
| `net.set` | You allowed / refused NAME to reach HOST ahead of time (the user's own line, §4) |
| `net.revoke` | You took back NAME's access to HOST |
| `net.reached` | NAME reached HOST; a run of them in a task is one line, "NAME reached a.com and b.com" (§10) |
| `undo.restore` | You put back PATH |
| a call by the user (`uid/…`, not in a plan) | You used CAPABILITY / your call to CAPABILITY was refused: REASON |
| `audit.*`, `net.requests`, `net.permissions`, `task.status`, `task.charge`, `undo.list` | not told (reads by the user and the launcher, not actions) |

Every quoted text that came from an agent (reasons, commands, file names, URLs) is cut to 300 characters and has control characters replaced (the same rule as `wx log`), in `capd`, so the UI gets safe text too.

## 4. Grouping

Entries are grouped **by task**, in the order the tasks started. A group's heading says what the task was for:

- a `wx do` task (`plan_only`): `wx do: "REQUEST"` when `agent.start` carried the request text (§C adds it), else `wx do`;
- any other task: `Claude in ~/code/app` (the project, with the home folder shown as `~`).

with the task's id, start and end time, and how it ended (ended, stopped, or still running).

Entries that belong to no task (the user's own calls, `net.set`, `net.revoke`, `undo.restore`, answers that can't be tied to a task) go in a last group, **You**.

**Filters:** `day` (`YYYY-MM-DD`, UTC, the same clock as `wx log`, unless `offset` is given) keeps entries on that day; `offset` (seconds east of UTC, at most 14 hours either way; 2026-11-29) makes `day` that local day, so Settings' Today and Yesterday are the user's days, not UTC's; a task's heading still comes from its `agent.start` even if that was the day before. `agent` keeps that agent's tasks (and, in **You**, the user's answers and settings about that agent). `task` keeps one task. Filters combine.

## 5. Tying answers to tasks

`net.allow` and `net.deny` entries record the kind, agent, project and target (`host`, a capability for calls, a plan id for plans), not the request's task. The timeline ties an answer to the **latest running task of that agent in that project** (running: started and not yet ended at that point in the log). It then marks that task's next matching entry: an `ok` call of that capability, or the plan's `ok` run, gets "(you approved)"; a refused one is already told as "Blocked: … the user said no".

An answer can come before the call it approved (the call waits for the user, then is logged when it finishes), so the mark waits for the next match rather than looking back.

**Limit:** two tasks of the same agent in the same project at once can't be told apart this way. Logging the request's task in the answer's entry fixes that; it's a small change to `server.rs` left for after the context-store merge (follow-up below).

## 6. Folding

Consecutive `ok` entries in the same task with the same **fold key** become one line with a count ("Claude listed 37 folders in ~/Documents"), with the first and last time. The fold key is the capability and its place (the location, without folder or name). Folding stops at any other entry, so the story keeps its order.

**Never folded:** anything refused, invalid or failed; anything that waited for or got an answer from the user; plan steps; consequential calls; calls that kept an undo copy (each has its own `wx undo` id); task starts, ends, pauses and stops.

## 7. The JSON (for M4's UI)

`audit.timeline {day?, agent?, task?}` returns:

```json
{
  "tampered": false,
  "entries": 412,
  "tasks": [
    {
      "task": "3f2a…", "agent": "claude", "project": "~/code/app",
      "plan_only": false, "request": null,
      "about": "Claude in ~/code/app",
      "started": 1795862400, "ended": 1795863600,
      "state": "ended", "reason": null,
      "items": [
        { "kind": "done", "text": "Claude listed 3 folders in ~/Documents",
          "capability": "fs.list_directory", "count": 3,
          "ts": 1795862460, "until": 1795862470, "seq": [12, 14] },
        { "kind": "blocked", "text": "Blocked: Claude tried to delete ~/Documents/notes.txt: fs.delete isn't available to you",
          "capability": "fs.delete", "count": 1, "ts": 1795862500, "until": 1795862500, "seq": [15, 15] }
      ]
    }
  ],
  "you": [ { "kind": "answer", "text": "You allowed Claude to reach registry.npmjs.org for this project", "…": "…" } ]
}
```

- `kind`: `reached` (sites, with `hosts`: the host names, in the order first reached) · `done` · `blocked` · `waiting` (asked the user, not answered yet) · `asked` (a request that was answered) · `answer` (the user's answer) · `invalid` · `failed` · `plan` (submitted, run) · `paused` · `stopped` · `resumed` · `ended` · `you` (the user's own actions).
- `approved: true` on items the user approved; `undo: "f-…"` on items that kept a copy.
- `seq` is the range of audit entries the item tells, so the UI can open the raw entries.
- `state` is `running`, `ended` or `stopped`.

## 8. `wx timeline`

`wx timeline [--day YYYY-MM-DD] [--offset SECONDS] [--agent A] [--task T] [--json]`. Without `--day` (and without `--task`) it shows today (UTC). `--offset` passes `offset` (§4). `--json` prints `capd`'s answer as it is. The text:

```text
2026-11-27 (UTC)

09:00–09:20  Claude in ~/code/app  (task 3f2a9c1b, ended)
  09:01  Claude listed 3 folders in ~/Documents
  09:02  Blocked: Claude tried to delete ~/Documents/notes.txt: fs.delete isn't available to you
  09:05  Claude asked to use "Send a test message" (request 1)
  09:06  You allowed Claude to use "Send a test message", once
  09:06  Claude used "Send a test message" (you approved)
  09:20  Ended.
```

The same layout without times is what the golden test checks (`wx::timeline_text`).

## 9. Cost

The log is read and verified whole on each call, as `audit.verify` does (and under the same lock, so no entry is half-written). On a log of a few thousand entries that's milliseconds. A large log (months of use) will need the log rotated with a signed hand-over, or an index; that's for M4, when the UI calls this often.

## 10. Sites reached (2026-11-29)

Settings › Activity tells which sites an agent reached ("Reached crates.io and github.com", docs/previews/agents/08-activity-context.slint). The egress filter (`crates/sandbox/src/egress.rs`) is the only way out of a sandbox, so it's where a reach is seen:

- **When:** after the filter has let a request through and its connection to the host is open. A host refused (403) or unreachable (502) isn't "reached"; refusals are already told where they went through `capd`.
- **What:** the host name alone, as the filter parsed it from `CONNECT host:port` or `http://host/…`: no port, path, query string or headers. `capd` refuses anything that isn't a plain host name (`net::valid_host`).
- **Once per host per task:** the filter remembers what it has told (at most 256 hosts), and `capd` keeps each task's reached hosts (at most 64; more aren't logged) and logs only the first reach: `net.reached {task, agent, host}` by the launcher's user, outcome `ok`.
- **Off the agent's path:** the filter tells `capd` from a thread of its own after the connection is open, and ignores the answer, so a slow or missing `capd` never delays or blocks the agent, and the decision to let it through is made before and without it.
- **Who may tell:** like `net.decide`, only the user who started the task, on the main socket, for a task that's still running. An agent on its task socket is refused (`not permitted`), so it can't write its own history or fill the log.
- **No new access:** `net.reached` only writes a log entry. It changes no answer or rule: a host recorded as reached still goes through the allowlist and `net.decide` like any other (attack-suite `timeline.rs` checks both).
- **Told as:** a run of `net.reached` in a task is one line, kind `reached`, `hosts` in the order reached: "Claude reached crates.io", "… crates.io and github.com", "… a, b, c and 2 more sites". Settings joins an agent's lines for the day into one row.

## Tests

- `attack-suite/tests/timeline.rs`, against a real broker with the shipped `fs.list_directory` and `fs.replace_text_file` providers and a consequential probe:
  - **A scripted day:** a `wx do`-style plan (list, then replace a file) and an agent task with three listings, a write, a refusal, and a call that waits, is approved once, and runs. The timeline, rendered without times and with ids replaced, matches `attack-suite/tests/golden/timeline-day.txt`.
  - **A tampered log** (one entry's text changed in the file, and separately an entry cut from the end) comes back `{tampered: true, at: N}`, with no tasks.
  - **An agent's task socket** can't call `audit.timeline`.
- Unit tests in `crates/capd/src/timeline.rs` for folding, filters and the day's bounds, sites reached (one line per run, plain host names only) and `offset`.
- **Sites reached** (§10): `attack-suite/tests/timeline.rs` checks an agent's task socket is refused `net.reached`, only plain host names are taken, each host is logged once and at most 64 a task, a recorded host still needs the user's OK (`net.decide` stays pending, no rule appears), and nothing is taken once the task ends; `launcher.rs`'s rogue agent tries it from inside the sandbox. `crates/sandbox/src/egress.rs` tests the filter tells each reached host once, never a refused or unreachable one, and that a hook that never returns doesn't hold the agent's request.

## Follow-ups (not in §E)

- Log the request's id and task in `net.allow`/`net.deny` entries, so answers tie to tasks exactly (§5).
- Audit the egress filter's other decisions (`net.decide` refusals and repeats) in `capd`'s log; the first reach of each host is logged since 2026-11-29 (§10).
- Display names from profiles ("Claude Code"), and the `wx do` request text once §C passes it at `agent.start`.
