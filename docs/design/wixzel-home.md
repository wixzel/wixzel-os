# Wixzel Home

What the Wixzel button in the dock opens. Aqeel chose direction C, "Wixzel Home", on 2026-11-28, from four directions: A an app launcher, B the ask bar alone, C an AI-first panel, and D a full-screen overview (`ui/home/previews/directions-*.png`).

Status: **designed, preview only.** It runs in `slint-viewer` with fake data. Nothing is wired to the dock, `wx do`, the timeline or the agents yet, and it hasn't been run on the Pi 5.

## What's in it

From top to bottom. The one-drawer layout (R2.35, 2026-11-30) replaced the Pinned row, the "All apps" button and For you:

1. **The ask field.** It has the Wixzel mark, a mic button and a Super hint, and it takes focus as soon as Home opens. One field covers everything: typing searches apps, files and settings, and anything else goes to AI.
2. **Recent** (one row of up to eight): apps installed lately, with a blue dot, then the ones opened most and last. Pins live in the dock, not here. **Not wired yet:** wx-shell doesn't fill this row, so it's hidden.
3. **All apps**, every app A to Z on the same eight-column grid, right in Home: no button to reach it. It grows to four rows, then scrolls. **Get more** beside it (only when there's something to get) swaps the lower half for assistant apps and models; Esc or the back arrow returns.
4. **Agents at work** and **Make something**, side by side. Each agent row shows what it's doing now and its progress, with **Stop**; **Review** replaces it when an agent is waiting for you, and **Undo** when it's done. **Timeline** opens the activity timeline. Make has **New app** and **New widget** (ADR-0015).
5. **Footer**: your avatar and name for your account, then Settings, Lock and Power.

There are no "AI" labels and no sparkle icons anywhere in Home (Aqeel, 2026-11-28). Ask and Make rows stand apart by their ink tiles and plain verbs, and apps an agent made look like any other app.

## States

| State | What shows |
|---|---|
| Agents at work | The full panel above |
| Empty | "No agents running. Ask for something and one starts."; never blank boxes |
| Typing | One mixed list grouped as Apps, Files, Settings, then, with no header, "Ask: …" and "Make a … widget" in ink tiles. Those two rows are always last, so typing an app's name and pressing Enter opens it at once. ↑/↓ choose, and Enter does what the selected row says |
| Voice listening | The field turns ink-dark with the live words and a waveform, the mic goes red, and three spoken examples show below. Let go of the button or pause to send; Esc cancels |
| Get more | Assistant apps and models, inside Home |
| Quick menu | Right-click: Settings · Lock · Sleep, Restart, Shut down |

## Interactions

| Input | Result |
|---|---|
| Click the Wixzel button | Opens Home, with the field focused |
| Press and hold it | Opens Home already listening; release to send. Home closes and the voice pill shows the rest: thinking, the plan, done (m4-toolkit.md, "The voice overlay") |
| Right-click it | The quick menu |
| Super | Toggles Home |
| Super+Space | The small ask bar only (`wx-shell ask`, unchanged) |
| Esc | Clears the text first, then leaves Get more, then closes |
| Click outside | Closes |

## Motion

Home opens the way the Agents popover does (Aqeel, 2026-11-29, R2.38): it fades in while it slides 6 px up, over `Motion.enter` (270 ms) with `cubic-bezier(0.2, 0, 0, 1)`, and closing runs it back. Its bottom edge sits at `Desktop.popover-bottom`, where every popover the dock opens ends (R2.41). While Home is open, the mark is inked.

Only opacity and position animate: no blur, no layout animation, and one shadow on the panel. That should keep it cheap to composite on the Pi 5, but this is unmeasured until it runs there.

## Why it isn't a Start menu

Pinned apps over suggestions, with your account and power at the bottom, is the same skeleton as Windows 11 Start; we know that. What makes it Wixzel:

- The ask field is the biggest thing and does everything.
- The live agents section with Stop, Undo and Review.
- Make something.
- Wixzel's tonal planes, without borders or acrylic.

If it still reads as Start, the next move is to drop the footer into the field row.

## Component API (`ui/home/home.slint`)

```slint
import { WixzelHome, HomeMode, QuickMenu, HomeApp, HomeSuggestion, HomeAgent, HomeResult } from "../home/home.slint";

WixzelHome {
    open: bool;                 // animate in/out
    mode: HomeMode;             // home | typing | listening | apps (in-out)
    query: string;              // in-out
    transcript: string;  level: float;   // voice
    selected: int;              // highlighted result (in-out)
    origin-x: length;           // the mark's x inside the panel, for the grow-from-mark motion
    pinned: [HomeApp];  apps: [HomeApp];
    suggestions: [HomeSuggestion];  agents: [HomeAgent];  results: [HomeResult];
    user-name, user-initial, user-detail: string;

    dismiss(); edited(string); submit(string); pick-result(int); mic();
    launch(int); launch-app(int); all-apps();
    open-suggestion(int); stop-agent(int); undo-agent(int); open-agent(int); open-timeline();
    new-app(); new-widget(); account(); settings(); lock(); power();
    focus-field();              // public function: call on open
}
QuickMenu { open: bool; settings(); lock(); sleep(); restart(); shut-down(); }
```

The structs are in `ui/home/parts.slint`. `HomeResult.kind` is `app`, `file`, `setting`, `ask` or `make`. `HomeAgent.state` is 0 working, 1 waiting for you, or 2 done; a `progress` of -1 means the length is unknown.

The host (`wx-shell`) owns all the data:
- results from its app index, file search and settings index (`crates/wx-settings/src/search.rs`, the one Settings' search uses), plus the Ask and Make rows;
- agents from `wx ps` and the event stream;
- suggestions from the timeline and recent files.

Home only draws and reports.

## Try it

```sh
slint-viewer --auto-reload ui/home/home-preview.slint     # dir 0–3, state 0–6, dark, demo
dev/render-home-previews.sh                               # re-render the PNGs
```

## Open

- Real sources for "For you" (the context store, M3) and the agents list.
- Measure memory and frame time on the Pi 5.
