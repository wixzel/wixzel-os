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
  - **First catalogue (16, kept by Aqeel 2026-11-28):** Claude Code, Codex, Gemini CLI, OpenCode, GitHub Copilot CLI, Cursor CLI, Amp, Qwen Code, Kimi Code, Crush, Grok, Kiro, Devin, Antigravity, Pi, Ori (OpenRouter). Each needs an arm64 Linux build; any without one is left out and listed here as such after checking.
  - **Node:** several agents ship as npm packages. Node is allowed for agents (they're apps, not system services; vision principle 13 covers the system layer). It's fetched into the user's home on the first npm agent, pinned and hash-checked, and never on the image.
  - Each agent gets a profile in `profiles/` (hosts, MCP flag style, limits), with the sandbox's existing tests extended to every profile.
- **Done when:** every catalogue agent installs on the Pi by a first launch, starts sandboxed with os-mcp attached, and updates.

### M2. A default agent and a hotkey

- **Omarchy:** `omarchy default agent <name>` or a menu; **Super+Shift+Ctrl+A** opens it in a terminal; `omarchy agent prompt "…"` starts it with a task; one-letter terminal shortcuts (`a`, `c`, `cx`, `cy`). A fresh install asks once which to use.
- **Wixzel:**
  - Setup's agents step marks the first agent picked as the default; Settings > AI & agents changes it.
  - **Super+A** (Aqeel, 2026-11-28) opens the default agent in a new Terminal window in the last-used project folder (Home if none). If no default is set, it opens the picker.
  - Files: right-click a folder > "Open in Claude Code" (the default's name). Home: the default agent pinned in Home's apps.
  - `wx agent start [<id>] [--in <folder>] [--prompt "…"]`, used by all of the above. Agents that take no starting prompt get it on the clipboard, with a toast saying so.
- **Done when:** Super+A, the Files item and Home each start the default agent in the right folder on the Pi.

### How M1 and M2 are built (2026-11-28)

- **The catalogue is the profiles.** Each `profiles/<id>.json` gains `maker`, `about`, `aliases` (setup's ids, such as `claude-code` for `claude`), `prompt` (how a starting task is passed, with `{task}` for it: `["{task}"]`, `["-i", "{task}"]`; left out when the agent can't take one) and `install`. Words after the program in `command` (Kiro's `chat`, Ori's `code`) come before any others.
  - `{"kind": "script", "url": "https://…", "shell": "sh"|"bash", "bin": ".local/bin/claude", "paths": [...], "env": {...}}`: the vendor's own installer, downloaded over HTTPS to a temporary file and run as the user. `bin` is where it puts the program (in the home); `paths` is what `remove` deletes; `env` holds the installer's own documented switches (Ori's `ORI_TELEMETRY=0`).
  - `{"kind": "npm", "package": "@google/gemini-cli", "bin": "gemini"}`: installed with a Node that `wx` fetches once into `~/.local/share/wixzel/node/<version>` (a pinned version, its SHA-256 checked before it's unpacked), into `~/.local/share/wixzel/agents/<id>/<stamp>`. A small launcher puts that Node first on PATH. `current` points at the working copy and moves only after an install succeeds, so a failed update keeps the old one.
- **Commands:** `wx agent list | install ID | update [ID] | remove ID | default [ID] | start [ID] [--in DIR] [--prompt TEXT] | launch ID [-- ARGS]`.
  - `launch` is what the terminal runs: it finds the program (PATH, then where it was installed), installs it first if it's missing (the progress shows in that terminal), notes the folder as the last project, then runs `wx run ID DIR -- PROGRAM ARGS`.
  - `start` opens a new Terminal (foot) in the folder (`--in`, else the last project, else Home) running `launch`, with the task as the first argument where the agent takes one; otherwise the task goes on the clipboard and a notification says so.
  - The `wx install-wrappers` shims now run `wx agent launch`, so typing `gemini` installs Gemini CLI on first use too.
- **The default agent** is `~/.config/wixzel/default-agent` (one id). Without it, the first agent picked in setup (`~/.config/wixzel/agents.json`); without that, the only installed one. With none of those, `start` opens the Terminal on a numbered pick list (`wx agent pick`) until the picker screen is designed.
- **Updates:** a user timer, `wixzel-agent-update.timer`, runs `wx agent update` once a day (and 10 minutes after boot if a day was missed). Agents' own updaters are turned off through each profile's `env` where the agent has a switch.
- **Super+A** runs `wx agent start`.
- **The first catalogue (built 2026-11-28, from vendor docs and install scripts read that day; agents-catalogue research notes):**

  | id | Agent | Install | Task at start | os-mcp |
  |---|---|---|---|---|
  | claude | Claude Code (Anthropic) | script | `claude "task"` | yes (`--mcp-config`) |
  | codex | Codex (OpenAI) | script (sh) | `codex "task"` | yes (TOML) |
  | gemini | Gemini CLI (Google) | npm | `-i` | not yet |
  | opencode | OpenCode (Anomaly) | script | none (v2 unverified) | not yet |
  | copilot | GitHub Copilot CLI | script | `-i` | not yet |
  | cursor | Cursor CLI (`agent`) | script | positional | not yet |
  | amp | Amp | script | none (unverified) | not yet |
  | qwen | Qwen Code (Alibaba) | script | none (unverified) | not yet |
  | kimi | Kimi Code (Moonshot AI) | script | none (unverified) | not yet |
  | crush | Crush (Charm) | npm | none (unverified) | not yet |
  | grok | Grok Build (xAI) | script | none (unverified) | yes (TOML) |
  | kiro | Kiro (AWS, `kiro-cli chat`) | script | positional | not yet |
  | devin | Devin (Cognition) | script | positional | not yet |
  | antigravity | Antigravity (Google, `agy`) | script | `-i` | not yet |
  | pi | Pi (Earendil) | npm | positional | not yet |
  | ori | Ori Code (OpenRouter, `ori code`) | script | none (unverified) | not yet |

  All 16 have Linux arm64 builds, so none is left out. Node for the npm three is v26.13.1 (LTS), hash-checked. **Gaps:** os-mcp reaches only Claude Code, Codex and Grok Build, since `wx run` knows a flag and a TOML table; the others keep MCP servers in JSON settings files (`~/.gemini/settings.json` and the like), which needs a third kind in `wx run` (next). Most agents' network hosts aren't published, so their profiles list only the known ones, and the sandbox asks for the rest. Agents' own updaters are off where a switch exists (Claude Code, Copilot, Amp); Cursor, Devin and Antigravity document none.
- **Not in this step:** the picker screen, Settings > AI & agents choosing the default, Files' "Open in …" item and Home's pin (each needs a preview or the Settings page turned on); setup still uses its own two installers.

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

1. **AI that works on first boot, offline.** A small local model in the image (**Gemma 4 E2B, Aqeel 2026-11-28**; its speed, memory and size are measured on the Pi first, and if the Pi can't run it comfortably the alternatives come back to Aqeel) behind wx-model, and a **"Your AI" step in setup**: Use on this device, Add a cloud account (Claude, OpenAI, Gemini, OpenRouter, by signing in or a key), or both. Omarchy leaves local models to LM Studio or Ollama and its default dictation is cloud.
2. **Ask for anything, and it gets done.** Super+Space (and voice) runs through `wx do`: apps, settings, files, the web, other agents. Simple things happen at once; a plan is shown only for several steps; a tap only for what can't be undone. Omarchy's Super+Space is a menu.
3. **Voice that acts.** Hold a key: in a text field it types clean text (fillers out, names right, in every setup language); with nothing focused it's a request to `wx do`. Local by default.
4. **Agents that use the OS properly.** Every agent gets os-mcp: real actions (change a setting, open or arrange apps, files, notifications, the clipboard, the calendar) with undo, instead of editing config files (Omarchy's own skill says to be ready to roll back). A "Wixzel" skill in each agent's skills folder describes them.
5. **Free to run, nothing to fear.** Agents run in their no-questions modes, like Omarchy's, but inside the sandbox: keys, passwords and other projects aren't there for them, and there's no "give the agent root" switch. System changes go through `wx-sys` with one tap. The user doesn't see any of this unless something needs them.
6. **See what they did, and undo it.** Settings > Activity and the Agents popover show each agent's day in plain words (files changed, commands run, sites reached), from capd's timeline, with Undo per change.
7. **Everything without the terminal.** Picking, signing in, switching accounts, limits, stopping and history are all in setup, the dock and Settings. Nothing in Part 1 or 2 is terminal-only.
8. **Agents in the dock, live.** The Ask pill already shows what an agent is doing; add a count badge for agents waiting on you and a click-through to that agent's window. Each running agent shows as working, waiting on you, or done, and its session keeps running when its window is closed, so it can be opened again from the dock.
9. **What one agent learns, the others know** (Aqeel, 2026-11-28). Built on the context store (M3 §A, §B, [m3-context.md](m3-context.md); built and tested in the VM, never on the Pi). Today a fact an agent offers (`context_propose`) is readable only by that agent and the orchestrator. The change:
   - A fact an agent learns about a project (its stack, how to run its tests, decisions made, what's left to do) is readable by every agent the user lets into that project. Open Codex where Claude Code worked yesterday, and Codex starts knowing what Claude Code learned. Facts about the user themself (profile, people) still go only to the agents the user picks.
   - Facts keep their source: who offered them, from what, and whether the user entered them or an agent guessed. A guess from a web page or a file is never handed on as if the user said it (the memory-poisoning rule in architecture §4.7).
   - Each agent's day in Settings > Activity shows what it shared and what it read, and the user can delete or correct any fact, or stop one agent seeing another's. Settings > Context (designed, not built) lists them all.
   - Agents get the project's facts when they start (os-mcp resources, plus a short summary in the Wixzel skill from item 4), so nothing has to be pasted.
   - Neither Omarchy nor T3 Code has this (checked 2026-11-28): Omarchy shares one skill between agents, and T3 Code moves a conversation from one agent to another within a thread; neither keeps facts that every agent reads.
   - Needs a design change first: the readers rule for agent-offered facts in ADR-0013 (proposed), then a preview of the Activity and Context screens.

## Our own, not someone else's

Aqeel, 2026-11-28: **Wixzel builds its own agent system.** Third-party agent managers (T3 Code, Herdr and the like) aren't preinstalled or offered; what's good in them is built into Wixzel instead (item 8's live status and sessions that outlast their window; item 9's shared knowledge).

## Order of work

1. Part 1, M1 and M2 (the catalogue, installs, default agent, Super+A): no new screens beyond the picker, which reuses setup's agent cards.
2. Previews for M3 and M4 (the Agents popover, Settings > AI & agents), approved, then built.
3. M5, M6, M7 and the screen-text key.
4. Part 2, item 1 (local model and the "Your AI" step, preview first), then 2 and 3, then 4 to 9 (9 with 4, since both are what agents get through os-mcp).

Part 1 needs the round-2 fixes (m4-pi-issues.md) in the image first, so each step is tried on the Pi with the desktop working.

## Open questions for Aqeel

None right now (hotkey, catalogue and local model settled 2026-11-28).
