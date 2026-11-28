# Agents: match Omarchy, then beat it

> **Status:** plan, 2026-11-28. Aqeel's call (2026-11-28): agents are Wixzel's main thing; **first match Omarchy's seven agent features, then go past them.** Nothing here is built yet unless it says so. Every new screen gets a preview Aqeel approves before it's built.
> **Source for Omarchy:** omarchy.org/manual/ai/, its dictation and security pages, read 2026-11-28. Their manual changes often; recheck before relying on a detail.

## What we already have

| Piece | State |
|---|---|
| `wx run <agent>` (sandboxed launch, `--mcp-config` to os-mcp), `wx ps`, `wx stop`, `wx timeline`, `wx undo`, `wx install-wrappers` | Built (M2, M3), tested in the VM. Never run on the Pi. |
| Agent profiles | `profiles/claude.json`, `profiles/codex.json` only. |
| Installers in setup | Claude Code (Anthropic's native installer, no Node), OpenCode. Run once, at the end of setup, as the user. |
| `wx do` (the ask bar's plan and run), os-mcp, wx-model, wx-voice | Built and tested in the VM; never run on the Pi. **The image has no local model**, so on the Pi `wx do` has only cloud models, and nowhere friendly to give it a key. |
| Dock | The Ask pill becomes "Claude Code · editing 3 files" while an agent runs through `wx` (built; not seen on the Pi). |
| Home | Lists running agents from `wx timeline` (built). |
| Settings | AI & agents, Permissions and Activity are layouts only, turned off. |

## Part 1: match Omarchy

Seven features, in the order they'll be built. Each lands in the Pi image and is checked there.

### M1. Many agents, installed on first launch

- **Omarchy:** 24 agent CLIs (`claude`, `codex`, `opencode`, `agy`, `amp`, `copilot`, `crush`, `cursor-agent`, `devin`, `grok`, `kimi`, `kiro-cli`, `qwen`, …). Each installs the first time it's run (mise lazy install) and updates itself through `omarchy update`.
- **Wixzel:** an agent catalogue in `wx`: one entry per agent with its name, maker, one line about it, how to install it, how to update it, its sandbox profile and its network hosts.
  - `wx agent list | install <id> | update [<id>] | remove <id>`. Installs go to the user's home (`~/.local/share/wixzel/agents/<id>`), never system-wide, so no password is asked.
  - First launch installs: typing `claude` in the terminal, picking it in Home, or the hotkey (M2) installs it if needed, with progress, then starts it. The same `wx install-wrappers` shims make each command go through `wx run`.
  - Updates run in the background once a day; a failed update keeps the version that works. Agents' own self-updaters are turned off or pointed at our copy (Omarchy notes `claude update` installs a second, untracked copy).
  - **First catalogue (16):** Claude Code, Codex, Gemini CLI, OpenCode, GitHub Copilot CLI, Cursor CLI, Amp, Qwen Code, Kimi Code, Crush, Grok, Kiro, Devin, Antigravity, Pi, Ori (OpenRouter). Each needs an arm64 Linux build; any without one is left out and listed here as such after checking.
  - **Node:** several agents ship as npm packages. Node is allowed for agents (they're apps, not system services; vision principle 13 covers the system layer). It's fetched into the user's home on the first npm agent, pinned and hash-checked, and never on the image.
  - Each agent gets a profile in `profiles/` (hosts, MCP flag style, limits), with the sandbox's existing tests extended to every profile.
- **Done when:** every catalogue agent installs on the Pi by a first launch, starts sandboxed with os-mcp attached, and updates.

### M2. A default agent and a hotkey

- **Omarchy:** `omarchy default agent <name>` or a menu; **Super+Shift+Ctrl+A** opens it in a terminal; `omarchy agent prompt "…"` starts it with a task; one-letter terminal shortcuts (`a`, `c`, `cx`, `cy`). A fresh install asks once which to use.
- **Wixzel:**
  - Setup's agents step marks the first agent picked as the default; Settings > AI & agents changes it.
  - **Super+A** opens the default agent in a new Terminal window in the last-used project folder (Home if none). If no default is set, it opens the picker.
  - Files: right-click a folder > "Open in Claude Code" (the default's name). Home: the default agent pinned in Home's apps.
  - `wx agent start [<id>] [--in <folder>] [--prompt "…"]`, used by all of the above. Agents that take no starting prompt get it on the clipboard, with a toast saying so.
- **Done when:** Super+A, the Files item and Home each start the default agent in the right folder on the Pi.

### M3. Usage and limits

- **Omarchy:** a panel in the top bar with each subscription's plan and meters for the 5-hour and weekly limits, time to reset, prepaid balances, a rotating usage line, and local models.
- **Wixzel:** an **Agents** popover from the dock's Ask pill (click), and the same in Settings > AI & agents:
  - One card per signed-in agent: plan, a meter per limit with time to reset, or the balance.
  - "Running now" (from `wx ps`) with Stop.
  - Refreshed every 15 minutes, and when an agent ends.
- **Risk to check first:** limits come from each provider's own usage endpoint or the CLI's local files; some aren't documented and may change. Per agent, write down where the number comes from; an agent whose limits can't be read shows sessions and tokens only.
- **Needs a preview** (the popover, the Settings card) before it's built.

### M4. More than one account

- **Omarchy:** several accounts for Claude, Codex and Grok; switch from the panel or a command; auto-switch near a limit (notify at 95%, a click switches to the one with the most room); copy logins to another machine over SSH.
- **Wixzel:** accounts per agent in the Agents popover and Settings: Add account (signs in through a private browser window so the wrong one isn't picked up), Use, Rename, Remove, and **Switch automatically near the limit** (a notification with Switch, as Omarchy). Done by giving each account its own config folder (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `GROK_HOME`) and starting new sessions with the active one; running sessions keep theirs. Copying logins to another machine waits until Wixzel runs on two machines.
- **Needs a preview.**

### M5. Crash help

- **Omarchy:** watches systemd-coredump; a crash notification hands it to the default agent with a diagnose skill; mute per program; a toggle.
- **Wixzel:** the shell's notification service gets a "*App* quit unexpectedly" notification with **Ask Claude Code** (the default agent's name). It starts the agent in a new Terminal with the core dump's summary (`coredumpctl info`) and a diagnose skill, read-only (the agent can read the dump and logs, not change the system). Mute per app from the notification; a switch in Settings.
- **Done when:** a test crash on the Pi shows the notification and the agent gets the dump.

### M6. Our look in the agents

- **Omarchy:** switching theme updates Claude Code, OpenCode, Pi and Hermes.
- **Wixzel:** `wx-shell theme --apply` (already run on every light/dark change) also writes each installed agent's theme setting: light or dark, and where an agent takes colours, Wixzel's palette. Terminal (foot) already follows.

### M7. Desktop AI apps and local models in one place

- **Omarchy:** an Install > AI menu (ChatGPT, Claude desktop, Perplexity, Hermes, OpenClaw, T3 Code) and LM Studio or Ollama for local models, shown in the panel.
- **Wixzel:** an **AI** section in Home's All apps ("Get more"), installing desktop AI apps as Flatpaks or their own packages, and Ollama for extra local models (models it serves appear in wx-model's list and the Agents popover). Waits on how Wixzel installs apps (the Store, M4 §F); until then, the few with an arm64 Linux build get a one-click install from Home.

### Also from Omarchy, small

- Screen text to the clipboard: **Super+Shift+T**, pick an area, Tesseract (local) puts the text on the clipboard with a toast. With R2.7's screenshot keys.

## Part 2: beat Omarchy

After Part 1. Each is something Omarchy doesn't do at all.

1. **AI that works on first boot, offline.** A small local model in the image (Gemma 4 E2B proposed, 2026-11-27; measured on the Pi for speed and RAM before it's final) behind wx-model, and a **"Your AI" step in setup**: Use on this device, Add a cloud account (Claude, OpenAI, Gemini, OpenRouter, by signing in or a key), or both. Omarchy leaves local models to LM Studio or Ollama and its default dictation is cloud.
2. **Ask for anything, and it gets done.** Super+Space (and voice) runs through `wx do`: apps, settings, files, the web, other agents. Simple things happen at once; a plan is shown only for several steps; a tap only for what can't be undone. Omarchy's Super+Space is a menu.
3. **Voice that acts.** Hold a key: in a text field it types clean text (fillers out, names right, in every setup language); with nothing focused it's a request to `wx do`. Local by default.
4. **Agents that use the OS properly.** Every agent gets os-mcp: real actions (change a setting, open or arrange apps, files, notifications, the clipboard, the calendar) with undo, instead of editing config files (Omarchy's own skill says to be ready to roll back). A "Wixzel" skill in each agent's skills folder describes them.
5. **Free to run, nothing to fear.** Agents run in their no-questions modes, like Omarchy's, but inside the sandbox: keys, passwords and other projects aren't there for them, and there's no "give the agent root" switch. System changes go through `wx-sys` with one tap. The user doesn't see any of this unless something needs them.
6. **See what they did, and undo it.** Settings > Activity and the Agents popover show each agent's day in plain words (files changed, commands run, sites reached), from capd's timeline, with Undo per change.
7. **Everything without the terminal.** Picking, signing in, switching accounts, limits, stopping and history are all in setup, the dock and Settings. Nothing in Part 1 or 2 is terminal-only.
8. **Agents in the dock, live.** The Ask pill already shows what an agent is doing; add a count badge for agents waiting on you and a click-through to that agent's window.

## Order of work

1. Part 1, M1 and M2 (the catalogue, installs, default agent, Super+A): no new screens beyond the picker, which reuses setup's agent cards.
2. Previews for M3 and M4 (the Agents popover, Settings > AI & agents), approved, then built.
3. M5, M6, M7 and the screen-text key.
4. Part 2, item 1 (local model and the "Your AI" step, preview first), then 2 and 3, then 4 to 8.

Part 1 needs the round-2 fixes (m4-pi-issues.md) in the image first, so each step is tried on the Pi with the desktop working.

## Open questions for Aqeel

- The hotkey for the default agent: **Super+A** proposed (Omarchy uses Super+Shift+Ctrl+A).
- The first catalogue (16 above): add or drop any?
- The local model: Gemma 4 E2B as proposed, once measured on the Pi?
