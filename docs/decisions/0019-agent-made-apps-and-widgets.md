# 0019. Agents make installable apps and desktop widgets through os-mcp

- **Status:** Accepted (Aqeel, 2026-11-28)
- **Date:** 2026-11-28
- **Idea:** Aqeel

## Context
One of Wixzel OS's pillars is AI-built apps. Aqeel's concept is that any agent connected through os-mcp can create:
- **apps**: real desktop apps, installable on Wixzel OS, with a launcher entry, an icon and a window;
- **widgets**: small live panels that sit on the desktop.

Users reach this from the desktop context menu, **New → App** and **New → Widget**, as well as from the ask bar ("make me a pomodoro timer") and from any agent.

What exists elsewhere (checked 2026-11-28):
- **Claude apps.** In January 2026 Anthropic launched interactive apps inside Claude, built on **MCP Apps**, an open extension to MCP. A server declares a UI resource (HTML), and the host renders it in a sandboxed frame that talks back to the server's tools ([TechCrunch](https://www.techcrunch.com/2026/01/26/anthropic-launches-interactive-claude-apps-including-slack-and-other-workplace-tools/), [The New Stack](https://thenewstack.io/anthropic-extends-mcp-with-an-app-framework/?p=22813846)).
- **Claude-powered artifacts.** Earlier, Claude-powered artifacts let a generated app call Claude, with each user's own subscription paying for it ([Anthropic](https://claude.com/blog/claude-powered-artifacts)).
- **A full-stack app builder.** A leaked one was reported in April 2026 but is unconfirmed ([Dataconomy](https://dataconomy.com/2026/04/14/leaked-screenshots-reveal-anthropics-secret-full-stack-app-builder/)).

Omarchy 4.6-rc1 adds `agent make`, but it produces scripts and terminal tools, not desktop apps or widgets.

## Decision

### 1. Two kinds of thing, one package format
A **Wixzel bundle** is a folder (or `.wxapp` archive) containing a `wixzel.json` manifest, the UI files, an icon and an optional data folder. The manifest says:
- `kind`: `app` or `widget`;
- name, icon, version and author (which agent, for which user request);
- the UI entry point;
- the **capabilities** it uses (the same capability ids `capd` already knows: weather, calendar, files in a folder, network to listed hosts, AI model calls).

### 2. Native first: Slint, interpreted
The UI is `.slint` markup, run by the Slint interpreter inside one host process:
- `wx-apps` for app windows;
- `wx-shell` for widgets, since widgets live on the desktop layer the shell already draws.

The benefits:
- **No compiler** on the machine and **no build step**: an agent writes the files and the result runs at once.
- It looks like Wixzel for free, because the bundle imports the system `tokens.slint` and components (buttons, cards, lists, the context menu).
- It is light enough for the Pi: no browser engine per widget.

Logic is small and declarative: properties, timers, and callbacks bound to os-mcp/`capd` capabilities by the host. Agent code is never run as native code.

### 3. Web apps for the rich cases: MCP Apps compatible
Apps that need more than Slint can express ship an HTML/JS UI that follows the **MCP Apps** UI-resource format. A Wixzel web-app host shows it in a sandboxed webview whose only bridge is the manifest's capabilities. That means:
- an app an agent makes for Wixzel can also run inside Claude and other MCP Apps hosts;
- an existing MCP App can be installed on Wixzel as a desktop app.

Widgets stay Slint-only to keep the desktop light.

### 4. New os-mcp tools
- `app.create` / `widget.create`: from a description, or from files the agent wrote. The result is a draft bundle and a live preview.
- `app.update` / `widget.update`: change an existing one ("make the timer blue").
- `app.install`, `app.uninstall`, `app.list`; `widget.place` (position and size on the desktop), `widget.remove`, `widget.list`.
- `app.export` / `app.import`: share a `.wxapp`.

Installing an app adds it to the launcher and search. Widgets appear on the desktop at once, and the user can drag and resize them.

### 5. No friction
- **New → App** and **New → Widget** open a card with one field, "Describe it". A preview appears while the agent builds, and **Add** installs it.
- There are no extra confirm screens. The capabilities an app asks for are shown on the card in plain words ("uses your calendar") and granted with that same Add.
- Changing one later is one sentence: right-click a widget → "Change with AI…".
- Undo comes from the timeline: every create, update and install is a timeline entry, so a bad change rolls back.

### 6. Where it runs
- Bundles live in `~/.local/share/wixzel/apps/<id>/`.
- Each app or widget runs under the capabilities its manifest lists, through `capd`, like any provider. It can't read files or reach hosts it didn't declare.
- That is invisible plumbing: it is what keeps a weather widget from reading your documents, and the user never has to manage it.

## Alternatives considered
- **Agents write Rust and compile it.** Native speed, but it needs a toolchain on every machine, takes minutes per change, and agent code would run as native code.
- **HTML for everything** (Electron or Tauri-style). Familiar to agents, but a browser engine per widget costs hundreds of MB on the Pi, and it doesn't look Wixzel without restyling.
- **Only MCP Apps inside a chat.** Interoperable, but they're not desktop apps, with no launcher entry or window of their own; Aqeel wants real installable apps.

## Consequences
- The component library becomes a public API for agents, so it needs stable names and docs that agents can read (os-mcp exposes them as an MCP resource).
- One new host process, `wx-apps`. Widgets add work to `wx-shell`.
- A webview dependency for web apps, chosen later (WebKitGTK is the obvious candidate and is heavy; Servo is a lighter future option). Not needed for v0.
- MCP Apps compatibility has to track that spec.

## Open questions
1. Which model writes the bundles: the user's chosen agent (Claude Code and others) through os-mcp, the local model for small widgets, or both? Proposed: both. The local model handles simple widgets and the chosen agent handles apps.
2. A shared gallery or store for apps people make? Later; Store is already on the app list.
3. Should a widget be able to grow into an app ("open full")? Probably yes.
