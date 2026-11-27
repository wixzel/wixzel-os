# M2 · levels, trust and remembered answers: design notes

> **Status:** written 2026-11-27, before the code; built the same day (`crates/capd/src/net.rs`, `crates/wx`), with tests in `attack-suite/tests/launcher.rs`. Parent spec: [m2.md §B](m2.md#b-permission-levels-project-trust-and-profiles).

## Levels

| Level | Network | Who gets it |
|---|---|---|
| **Strict** | the profile's own service hosts, plus what the user allowed | agents with no profile (`wx run --agent NAME -- COMMAND`) |
| **Balanced** | Strict, plus the developer host list | agents with a profile (default) |
| **Full access** | any host; every connection still logged | only when the user sets it; `wx` says so at every start |

- The level is per agent, optionally per project: `wx level AGENT [PROJECT] strict|balanced|full`. Stored in `~/.config/wixzel/levels`, a protected location.
- The developer host list ships in `profiles/levels/balanced.hosts` (`/usr/share/wixzel/profiles/levels/` on the image). A user's own `~/.config/wixzel/balanced.hosts` replaces it.
- Levels apply to hosts now. Folders and capabilities follow when `os-mcp` asks for them (§D).

## Remembered answers

`wx allow N` takes a scope:

| Scope | Lasts | Stored |
|---|---|---|
| `--once` | the waiting connection | nowhere |
| `--task` | this run of the agent | `capd`'s memory |
| `--project` (default) | this agent in this project | `capd`'s `net.json` |
| `--always` | this agent everywhere | `capd`'s `net.json` |

The most specific answer wins: task, then project, then agent. Answers unused for 30 days expire. `wx permissions [AGENT]` lists them; `wx revoke AGENT HOST [--project DIR]` removes one. Agents can't reach any of this: it's all on `capd`'s main socket.

## Trust

`wx trust PROJECT [--agent NAME]` and `wx untrust` set trust ahead of time; the first `wx run` in an untrusted project asks in the terminal. The list moves to `~/.config/wixzel/trusted`, with Wixzel's other settings.
