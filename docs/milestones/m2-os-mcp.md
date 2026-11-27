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

Not yet: a capability that actually needs approval (`git.push`, §D), the `project` location, and the trusted panel that will show these requests instead of the terminal (M4). Until then, the user has to look at `wx requests`; nothing pops up.
