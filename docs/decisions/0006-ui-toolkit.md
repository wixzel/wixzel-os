# 0006. UI toolkit for the shell and system surfaces

- **Status:** Proposed (pending the spike below)
- **Date:** 2026-11-27

## Context
The whole interface is our own design, inspired by Wixzel UI, and nobody should be able to tell it's built on Linux from the UI alone ([architecture §4.10](../architecture.md#410-shell-ui-and-visual-identity)). The toolkit draws the shell, Settings, the login and recovery screens, portal dialogs and the trusted approval panel.

It also has to meet the speed and memory budgets (vision principle 13) and run as Wayland layer-shell clients on Hyprland until our own compositor exists (phase 5).

## Candidates
- **Slint (Rust):** declarative UI language, small runtime, GPU rendering, same language as our system services. The Wixzel design would have to be rebuilt in it.
- **Flutter:** the `wixzel_ui` package already exists, so it gets closest to the Wixzel look fastest, with strong animation. Heavier per process (Dart runtime plus renderer), and the Linux embedder goes through GTK.
- **iced (Rust), fallback:** Elm-style and MIT-licensed. COSMIC proves it can carry a whole desktop, but it gives less control over polished motion.

## Spike
Build the same approval panel (§4.6) in Slint and in Flutter, both reading `design/tokens.json`, and measure on the **Raspberry Pi 5** (the performance floor, architecture §4.14) and the Surface Laptop 2. The VM is only for development, since its GPU doesn't reflect real smoothness:

| Criterion | How we measure |
|---|---|
| Memory | RSS (resident memory) at idle with the panel shown |
| Start-up | Time from launch to first frame |
| Smoothness | Frame times during open/close animations at 1080p; must hold 60 fps on the Pi 5 |
| Fidelity | Side-by-side with the Wixzel reference designs |
| Layer-shell | Runs as a layer-shell surface on Hyprland (check plugin/crate maturity) |
| Accessibility | Screen reader (AT-SPI) support |
| Text input | Input-method support (needed for voice dictation, §4.9) |
| Licence | Fits shipping inside an OS (check Slint's licence terms for this use) |

## Decision
To be made after the spike. Leaning: **Slint** if it reaches Wixzel fidelity within the memory budget; **Flutter** if fidelity and speed of building matter more than the memory difference.

## Consequences
- Whichever wins, the design tokens stay toolkit-independent, so a later switch rebuilds widgets but not the design.
- Choosing Flutter adds a non-Rust runtime to the system UI. That's an exception to principle 13 and must be stated where the principle is.
- The compositor (phase 5) is Rust/Smithay either way and draws window frames itself, not with this toolkit.
