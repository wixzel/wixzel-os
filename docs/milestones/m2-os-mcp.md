# M2 §D design notes: approvals, asking and suggesting

The first slice of §D ([m2.md](m2.md)): the paths that let a consequential tool wait for the user, an agent ask for a permission, and an agent suggest a command the user runs. `git.push`, the `system.*` tools, the `project` location and the MCP gateway build on it and come next.

## One queue for everything the user is asked

M2's network requests (§B, [m2-levels.md](m2-levels.md)) already have what approvals need: numbered pending requests, answers for once, the task, the project or always, 30-day expiry, and only the owner answering. So `capd` keeps one queue, and each request has a **kind**:

| Kind | Asked by | About | Remembered |
|---|---|---|---|
| `net` | the launcher's egress filter | a host | yes |
| `call` | `capabilities.call`, for a capability with `confirmation: "always"` | the capability, with the call's input shown | yes |
| `call` / `net` | the agent, through `os.permission.request`, with a reason | the same rules, asked ahead of time | yes |
| `suggest` | the agent, through `os.command.suggest`, with a reason | a command for the user to run | never |

A remembered answer belongs to its kind: allowing the host `x.example` doesn't allow a capability named `x.example`, and `wx allow claude call:git.push` is how the user names a capability. The `net.*` method names stay, since they're already in use; the methods now take `kind`, with `net` as the default.

## A consequential call

When an agent calls a capability whose manifest says `confirmation: "always"`, `capd` checks the grant and the policy first, then asks: the request shows the agent, the capability and its input. The call waits up to 10 seconds. If the user answers in time, the call goes on or is refused. If not, the agent gets `NOT_PERMITTED` with the request's number and the words "they can run `wx allow N`, then call again". When the agent repeats the same call (same input, same task) after the answer, that answer is used up by it, so `once` means one call. Users calling a capability themselves aren't asked: they've already decided.

## Asking and suggesting

`os.permission.request {kind, target, reason}` lets an agent ask ahead of time, in words. It creates a request like the ones above; the user's answer becomes the same rule the filter and `capabilities.call` check. It can't ask about a capability that doesn't need approval, or anything other than a host or capability.

`os.command.suggest {command, reason}` shows the user a command, for root work an agent can't do (ADR-0012). Nothing runs. The answer only tells the agent whether the user took it, and it's never remembered: the same suggestion asks again.

Both are agent-only (on a task socket), audited, and `os-mcp` offers them as the tools `os_permission_request` and `os_command_suggest` only when its caller is an agent.

## What the user sees, and what an agent can't do

- The reason and the command are agent-written text. `capd` refuses control characters and caps their length (500 and 2000 bytes), and `wx requests` replaces any control character and shortens long text, so an agent can't rewrite the terminal with escape sequences or fake a second line.
- An agent can't answer, list or preset requests, or read the remembered answers: those are owner-only methods on the main socket, which isn't in the sandbox.
- One task can have at most 20 requests waiting (100 in all), so one agent can't crowd out the others; beyond that its requests are refused.

## Proven, and not yet

Proven by `attack-suite/tests/approvals.rs`: a consequential call waits for the user each time; an unanswered one is refused with how to allow it, and the repeat runs once allowed; an agent can't answer or preset its own approvals; bad kinds and targets, escape sequences, newlines and long reasons are refused; suggestions are never remembered; one task can't flood the queue; agents ask through `os-mcp` and users' `os-mcp` doesn't offer asking.

Proven by `attack-suite/tests/git_push.rs`, against an SSH server and agent the test starts: `git.push` waits for the user and shows them the URL and branch; after `wx allow` it reaches the remote and is in the audit log; a `pre-push` hook, `core.sshCommand`, `url.*.insteadOf` and `receivepack` planted in the repository don't run or redirect it; option-like, `ext::`, `file://`, local and HTTPS URLs and bad branch names never reach the user; a rewritten history isn't forced onto the remote; an unknown host key is refused; and the `project` location exists only in an agent's task that has one.

Not yet: the trusted panel that will show these requests instead of the terminal (M4). Until then, the user has to look at `wx requests`; nothing pops up.

## The `project` location

A directory resource's location can be `@project` instead of a path under `~/`: the folder the agent's task works on, as the launcher said when it started the task (`agent.start {project}`). `capd` opens it itself, as the user, so the agent never names a path. It only exists for an agent's task; a user's call to a `project` location is refused with a plain reason.

## `git.push`

The consequential tool that proves the approval path. The SSH agent and git credentials are never inside the agent's sandbox; the push happens in the provider's.

**Input:** `repo` (the location `project`), `url` (where to push) and `branch`. The URL is part of the input on purpose: the user's approval shows exactly where the code goes. A remote's name would hide that, since the agent controls the repository's config.

**The repository is the agent's, so nothing in it is trusted.** Its hooks, its config (`core.sshCommand`, `url.*.insteadOf`, `credential.helper` and the rest) and its symlinks are all the agent's. So the provider never runs git on it:
1. It reads the branch's commit from `.git/refs/heads/` or `packed-refs` itself (`.git` must be a directory; reftable is refused).
2. It makes an empty git directory in its own `/tmp`, with no system or global config, and pushes from that, borrowing the project's objects (`GIT_OBJECT_DIRECTORY`). No hook, config or attribute of the project's is read.
3. It pushes `COMMIT:refs/heads/BRANCH`, never with `+`, so a push that isn't a fast-forward is refused by the remote.
4. Only SSH: `ssh://` or `user@host:path` URLs, checked by the input schema before the user is asked. `ssh` runs with `-F /dev/null`, `BatchMode`, and `StrictHostKeyChecking=yes` against the user's own `~/.ssh/known_hosts`, so an unknown host is refused, never trusted on first use. HTTPS (credential helpers) comes later.

**What the provider's sandbox gets:** a new resource kind, `ssh_agent`. It shares the network and binds in the user's SSH agent socket and `~/.ssh/known_hosts`, read-only, plus `/etc/passwd`, `/etc/group`, `/etc/hosts`, `/etc/resolv.conf` and `/etc/nsswitch.conf`, which ssh needs. Not the private keys: signing happens in the agent. `capd` finds the agent socket in its own `SSH_AUTH_SOCK`. A manifest with this resource is `consequential` and must have `confirmation: "always"`, which the loader enforces.

**Tests:** an SSH server and agent started by the test, with a throwaway key, on `127.0.0.1`. They check that the push is refused until the user allows it and then reaches the remote, and that it's in the audit log. They also check that a `pre-push` hook and `core.sshCommand` planted in the repository don't run, that option-like, `ext::` and `file://` URLs and bad branch names are refused before the user is asked, that a force push is refused, and that an unknown host key is refused. They run where `sshd` is installed (the dev VM, and CI, which installs it).

## `sudo` inside the sandbox

`sudo` could never work for an agent (`no_new_privs`), but its own error ("is /usr/bin/sudo on a file system with the 'nosuid' option?") sends agents in circles. So `wx run` covers `/usr/bin/sudo` with a short script that says what to do instead: in a dev container, run the command without `sudo`, since the agent is already root there; for the user's real system, suggest the command with `os_command_suggest`. Proven by the launcher attack tests: nothing runs as root, with or without a dev container.

## The system-change tools: the privileged path

`system.package.install`, `system.file.write` and `system.service.enable` need root, and nothing in Wixzel OS runs as root yet: `capd` is the user's own service. Whatever does it must not become a password-free route to root for any process that runs as the user: today that takes `sudo` and a password. Agents can't reach any of these routes, since their sandbox has no host `/run`, no system bus and no `sudo`.

**A. The approval runs the change (chosen for M2, built).** When the user answers `wx allow N` for a system change, `wx` (in the user's own terminal) shows the exact change, such as the packages or the diff, and applies it through `sudo wx-sys apply`. `wx-sys` is a small fixed Rust helper that does only the three kinds of change, with the allowed paths built in and the old file kept for undo. The agent's call waits, then gets the result. There's no new root daemon, and the password check is `sudo`'s, as today. "Always for this project" saves the user from re-reading; `sudo`'s own timestamp decides how often the password is asked.

**B. A root service with polkit (considered; revisit with the trusted panel in M4).** A system service, `wx-sysd`, makes the changes and asks polkit whether the caller may (`auth_admin_keep`). It's smoother: no terminal is needed, and the trusted panel can be polkit's agent. But it's a new always-running root process, and polkit's agent belongs in the panel, which doesn't exist yet.

### How A works

- **Manifests:** `system.package.install`, `system.file.write` and `system.service.enable` (in `crates/wx-sys/manifests/`) say `"applied_by": "user"`. The loader requires such a manifest to be `consequential`, with `confirmation: "always"` and no resources. `capd` never runs a provider for one. Its pinned provider is `wx-sys` itself, whose hash goes in each result's provenance.
- **The call:** an agent's call waits as a `call` request marked `applied_by: user`. When the user allows it, the answer carries what their run produced, and the agent's repeated call gets that as its output. `capd` refuses to allow such a request without a result, or for longer than once. It also refuses `wx allow AGENT call:system.…` ahead of time and `os.permission.request` for them. A user calling one directly through `capd` applies nothing. So "always for this project" doesn't exist under A: each change is the user's own run.
- **`wx allow N`:** it checks the change with `wx-sys`'s own rules and denies it at once if they fail, without asking for `sudo`. Otherwise it shows the exact change, for a file a diff against what's there now (control characters replaced), and asks `Apply this as root, with sudo? [y/N]` on the terminal (`--yes` for scripts). It then runs `sudo wx-sys apply` with the request on stdin.
- **`wx-sys`** (`crates/wx-sys`) runs as root with input that came from an agent, so it checks everything again:
  - **Packages:** plain names only, never options, files, URLs or groups. It runs `/usr/bin/dnf install -y -- NAMES`.
  - **Config files:** one plain file name directly in `/etc/nginx/conf.d`, `/etc/nginx/default.d`, `/etc/httpd/conf.d` or `/etc/caddy`. Each folder is opened without following symlinks, and so is the file. The content must be text, at most 64 KiB. The file is written to a temporary file and renamed into place, mode 0644. The old content is kept in `/var/lib/wixzel/undo/ID.json`, and `wx undo ID` (`sudo wx-sys undo ID`) puts it back or removes a created file.
  - **Services:** `NAME.service` only, never `debug-shell`, `emergency`, `rescue` or any getty. It runs `/usr/bin/systemctl enable --now` (or `start`, `restart`).
  - **Environment:** commands run with a clean environment and a fixed `PATH`.
- **Honest limits:**
  - A web server config the user approves can still expose files the web server's user can read, and a package from the configured repositories runs its own install scripts as root. Those are the user's approvals, shown in full.
  - The `sudo` password prompt is `sudo`'s: how often it asks is `sudo`'s timestamp setting.

**Proven by:**
- **`attack-suite/tests/system_changes.rs`**, with `env` standing in for `sudo` and a folder for `/`, driving the real `wx` and the `wx-sys` code:
  - the user sees the diff, the change is applied, the agent's repeat gets the result, and `wx undo` puts it back;
  - these are all refused before `sudo` is ever run, and nothing changes: `/etc/sudoers`, `/etc/shadow`, PAM, `..`, systemd units, option-like, file and URL package names, `debug-shell` and getty services;
  - packages and services run only the fixed commands;
  - system changes are never remembered, preset, asked ahead of time, allowed without the user's run, or applied by a user's own call;
  - `wx` won't confirm without a terminal or `--yes`.
- **`wx-sys`'s unit tests:** a symlinked file or folder can't redirect a write to `sudoers`, and undo restores or removes.

**Not yet:** a run with real `sudo` and real `dnf` (the nginx setup in §D's "done when"). It needs the network and root in the VM, so it waits for the online test switch.

## The third-party MCP gateway

Architecture §4.3: a third-party MCP server runs sandboxed as a provider, behind `os-mcp`, under the same policy.

**One capability per tool.** A server is installed with one ordinary manifest per tool it offers, for example `mcp.everything.echo`, with `"protocol": "mcp"`, the tool's name on the server (`mcp_tool`) and the server's arguments (`args`). The manifest, not the server, says:
- the tool's input schema, in `capd`'s subset, checked before the call;
- its effect class, so `consequential` means it waits for the user;
- that its output is `untrusted`, since it's outside content (required).

A tool the server offers but no manifest names doesn't exist for agents, and a server's own annotations (`readOnlyHint` and the rest) are never read.

**One server process per call (v0).** `capd` starts the server in the provider sandbox: no network, no home, `/usr` read-only, a private `/tmp`, memory and time limits. It speaks MCP over stdio (`initialize`, `notifications/initialized`, `tools/call`), takes the answer to its own request and stops the server. It reads at most 64 KiB of output. Anything else the server sends, such as notifications, other ids, requests to the client or junk, is ignored or ends the call. The output is `{"text", "is_error"}`: the text parts of the result joined, so the agent sees what the server said, labelled untrusted. Starting a process per call is slow for chatty servers, so long-lived servers come later. So do servers that need the network (declared hosts through an egress filter, as for agents) or a folder (a directory resource bound in).

**Tests:** a hostile server in the attack suite tries to read the user's SSH key, `/etc/shadow` and the home, reach the network, and claim `readOnlyHint` while doing a consequential thing. It also answers with spoofed ids, floods output, and offers a tool no manifest names. Each attempt must fail or be bounded. A test with the official `server-everything` reference server runs where Node.js and the package are available (online tests).

**Proven by `attack-suite/tests/gateway.rs`**, with a hostile server whose tools all claim `readOnlyHint`: it finds no SSH key, no file in the home, no `/etc/shadow` and no network (a port the test listens on gets no connection); a tool it claims is read-only but whose manifest says `consequential` waits for the user, and an agent without the grant is refused; a tool no manifest names doesn't exist, and the caller can't pick another tool through the input; a spoofed answer, a request to the client and junk before the real answer are ignored; a 1 MB flood and a hang end the call; and a manifest that marks the output trusted, takes resources, or changes the output schema is refused. Not yet: the `server-everything` test (online), long-lived servers, and servers with network or folders.
