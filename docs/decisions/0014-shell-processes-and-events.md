# 0014. One shell process, a separate approval panel, and an event stream from `capd`

- **Status:** Proposed
- **Date:** 2026-11-27

## Context
M4 draws the shell on Hyprland: bar, launcher and intent bar, notifications, control centre, lock screen, everyday prompts, the agent activity and mic indicators, and the approval panel ([M4 §B–§C](../milestones/m4.md)). Two questions need an answer before the first screen:

1. **How many processes.** Each process carries its own toolkit runtime (renderer, fonts, the Dart VM if Flutter wins ADR-0006). On the Pi 5 the whole idle system has 400 MB (architecture §4.14), so a process per surface is expensive. But the approval panel is the one trusted surface (§4.6): if it shares a process with the bar and the launcher, a crash or hang anywhere in the shell takes the panel with it, and a bug in a non-trusted surface's code runs in the panel's address space.
2. **How the UI learns what's happening.** Today `wx requests` polls `net.requests`. Prompts must appear within 100 ms of an agent asking (§4.14), and polling at that rate wastes CPU on an idle Pi.

## Decision
**Two processes for the shell, both Wixzel UI clients of the compositor:**
- **`wx-shell`** draws every ordinary surface: bar, launcher and intent bar, notifications (it is the freedesktop notification server), control centre, lock screen, everyday prompts, and the activity and mic indicators. One toolkit runtime, one font cache, one set of design tokens in memory.
- **`wx-approve`** draws only the approval panel for consequential actions, plans and root commands. It is small, starts with the session, and has no code from the rest of the shell beyond the shared widget library and tokens. If `wx-shell` crashes, approvals still work; if `wx-approve` crashes, nothing consequential can be approved until it restarts (fail closed), and `capd`'s requests wait as they do today.

Both run as user services (systemd, restart on failure). Neither runs in an agent sandbox, and no agent profile grants access to them.

**`capd` gains `events.subscribe`** on the main socket, owner only. The connection then receives one JSON-RPC notification per event, with no reply expected:
- `request.new` and `request.done` (a net, call, context, sink, folder or plan request, with the same detail `net.requests` gives, flags included);
- `task.started`, `task.ended` and `task.activity` (agent, task, capability, at most once a second per task);
- `permission.changed` (a revoke, restore or expiry);
- `capture.started` and `capture.stopped` (the voice service reports the mic through `capd`, so one stream drives the indicator).

Answers still go through the existing methods (`net.allow`, `net.deny`, `plan.approve`), so the UI holds no authority `wx requests` doesn't already have. A subscriber that falls behind is dropped after a bounded queue (256 events) and resubscribes with a fresh snapshot (`events.subscribe` returns the current pending requests and live tasks first), so a slow UI can't make `capd` hold memory without limit.

## Alternatives considered
- **One process for everything, the panel included.** Least memory, but the trusted surface shares fate and address space with every other surface.
- **A process per surface.** Strongest isolation, but five to eight toolkit runtimes; on Flutter that alone would exceed the Pi's idle budget.
- **Polling `capd`.** No new API, but either slow prompts or a busy idle loop.
- **D-Bus signals.** The desktop's usual bus, but `capd` speaks JSON-RPC on its own sockets (ADR-0007) and checks the owner by peer credentials; a second transport would need the same checks done twice.

## Consequences
- The shell's memory budget is one runtime plus a small panel, measured in M4 §L.
- `capd` gets a subscription path with a bounded queue, and its tests: the queue limit, owner-only access, and that no agent socket can subscribe.
- On Hyprland the separate panel process doesn't make the panel unfakeable (§4.6); the Smithay compositor in M5 draws and protects it.
