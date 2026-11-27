# 0006. UI toolkit for the shell and system surfaces

- **Status:** Accepted (Aqeel, 2026-11-27): Slint, without the comparison spike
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
**Slint**, decided by Aqeel on 2026-11-27 without building the Flutter side of the spike. What tipped it:
- **Memory.** The Pi 5's whole idle system has 400 MB (§4.14), and the shell runs at least two processes (ADR-0014) plus Settings, the Store, the terminal and the monitor. Each Flutter process carries its own Dart VM and engine; Slint's runtime is small.
- **One language.** The shell, the approval panel and the terminal call our Rust crates (`capd`'s client, `alacritty_terminal`) directly, with no bindings and no exception to vision principle 13. The trusted panel stays in the same language and review process as `capd`.
- **Licence.** An open-source Wixzel OS can ship Slint under GPLv3 (ADR-0008's fallback) or, if Slint confirms it, the royalty-free licence. See [m4-toolkit.md](../milestones/m4-toolkit.md).

What we give up: the existing `wixzel_ui` Flutter package, Flutter's animation polish and its larger ecosystem. The Wixzel widgets are rebuilt in Slint from `design/tokens.json`.

**The spike becomes a feasibility check of Slint alone**, against the same criteria:
- **Stage 1, in the VM:** the approval panel in Slint as a layer-shell surface, reading the tokens. Measured: resident memory, launch to first frame, fidelity against the Wixzel reference, layer-shell support, the AT-SPI tree, input-method support.
- **Stage 2, on hardware:** frame times during open and close animations at 1080p on the Pi 5 and the Surface; must hold 60 fps on the Pi 5.

If either stage finds a blocker that can't be worked around (no workable layer-shell path, no screen-reader access, or the Pi missing 60 fps or the memory budget), that is a new ADR that supersedes this one, with **iced** as the first alternative and Flutter second.

## Consequences
- The design tokens stay toolkit-independent, so a later switch rebuilds widgets but not the design.
- Slint has no built-in layer-shell support: the shell needs a custom window backend through Slint's platform API, or a maintained community crate. This is the first thing stage 1 proves.
- Slint's licence terms bind us: attribution in About → Legal (M4 §E), and the M6 renderer for AI-built apps must not expose Slint's APIs. Aqeel may still ask Slint whether an OS shell counts as a Desktop Application under the royalty-free licence; until then we plan on GPLv3 for the shell binaries.
- The system UI has no non-Rust runtime, so principle 13 needs no exception.
- The compositor (phase 5) is Rust/Smithay either way and draws window frames itself, not with this toolkit.
