# 0022. Coding agents run with the user's rights by default; the sandbox is a per-agent choice

- **Status:** Accepted (Aqeel, 2026-11-30)
- **Date:** 2026-11-30
- **Amends:** [ADR-0009](0009-agent-sandbox.md) (the sandbox stays, but agents aren't put in it unless the user turns it on), [vision](../vision.md), [threat model](../threat-model.md)

## Context
On the Pi (2026-11-30) Aqeel found that Claude Code typed in a Terminal had run outside the sandbox, because the wrappers were never on PATH (R2.45). Fixing that raised what the sandbox costs someone at work on their own projects: writes outside the project land in a private copy, `git push` over SSH and `gh` can't sign in, localhost isn't shared with the agent, there's no Docker or Podman socket, and new hosts wait for an answer. His call: "no one wants to be limited … we should be like Omarchy", with the sandbox optional and off by default.

## Decision
1. **Coding agents** (Claude Code, Codex, Gemini CLI and the rest of the catalogue) run as the user, the way Omarchy and a plain Linux machine run them: the real home folder, any network, the user's keys, Docker, localhost. They keep their no-questions switches (`free` in the profile), as before.
2. **The sandbox is a switch per agent, off by default:** `wx agent sandbox ID on|off`, and "Run sandboxed" in Settings > Agents. On, the agent runs through `wx run` exactly as before (ADR-0009, levels, egress filter, Wixzel's tools through `os-mcp`). The choice is stored in `~/.config/wixzel/sandboxed` (one id a line), a protected location an agent in the sandbox can't change.
3. **Wixzel's own AI stays governed.** The ask bar and voice still plan as data, show the plan, ask before consequential steps, and keep undo and the activity log (§4.15). They act through `capd`, not with the user's rights, so nothing here changes for them.
4. **Every running agent shows in the dock and the Agents popover, sandboxed or not.** Agents started by Wixzel (Super+A, Home, the picker, or typed in a Terminal through the wrappers) run as sessions. An agent started any other way (by full path, from another shell) is found by its process and listed too, with Open and Stop.

## Consequences
- An agent outside the sandbox can read the user's SSH keys and browser data, reach any host, and change anything the user can. A prompt injection against it has the user's full rights. This is the same exposure as on Omarchy, macOS or Windows today; the vision's "the system decides what each agent may touch" now holds for agents only when the user turns the sandbox on, and for Wixzel's own AI always.
- Agents outside the sandbox don't get Wixzel's tools (`os-mcp`), which need the task socket `wx run` makes. Giving them the tools without the sandbox is open.
- The attack suite's sandbox tests stay: they test the sandbox, which still exists. They no longer describe what a default agent can do.
- `os-mcp`, `capd`, levels, trust and remembered answers are unchanged.
