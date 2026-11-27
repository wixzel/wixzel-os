# Roadmap

> **Status:** v0.1 of this roadmap, 2026-11-27. Each phase ends in a milestone that ships something real, which people can see. Detailed specs live in [milestones/](milestones/); [M1](milestones/m1.md) and [M2](milestones/m2.md) are written, and each later spec is written when the previous milestone is done.

**How time is estimated:** Claude writes the code; Aqeel steers, reviews and tests for about 10–15 hours a week. The bottlenecks are decisions, real-hardware testing, integration debugging and security verification, not typing. The estimates are rough and will be revised after each milestone.

## Overview

| Phase | Milestone | Release | Rough time | Running total |
|---|---|---|---|---|
| 0 | M0 Foundations | | done | |
| 1 | M1 First demos | | 2–4 weeks | ~1 month |
| 2 | M2 Safe agents | | 3–5 weeks | ~2 months |
| 3 | M3 Context and permissions | | 3–4 weeks | ~3 months |
| 4 | M4 Developer preview | **v0.1** | 5–8 weeks | ~4–5 months |
| 5 | M5 Its own face | **v0.2** | 2–3 months | ~7 months |
| 6 | M6 Daily driver | **v1.0** | 2–3 months | ~9–11 months |
| 7 | Beyond v1.0 | v1.x | ongoing | |

The scope grew during design (Store, AI-built apps, natural-language terminal, Pi 5 support, context store), so these are longer than the first rough estimates.

## Every milestone, every time

- **The attack suite passes in CI.** Each new guardrail gets a test that tries to break it.
- **The docs are updated first:** architecture, ADRs and the next milestone spec.

**Demos and hands-on testing wait until after Phase 4** (Aqeel's call, 2026-11-27). Phases 1–4 are build work. Recordings, build-in-public content, trials with real agents and measurements on the Pi 5 and the Surface come once v0.1 boots on them. Each milestone lists what it hands on to that point. Automated tests still come first and run in CI on every push.

---

## Phase 0: M0 Foundations

**Goal:** a clear design and a working dev environment.

- [x] Vision, architecture, threat model, 10 ADRs, `CLAUDE.md`
- [x] Private repo `wixzel/wixzel-os`, Apache-2.0
- [x] Core thesis confirmed
- [x] 50 GB free on the Mac
- [x] Headless Fedora ARM64 VM in Lima (Rust, bubblewrap, SELinux enforcing)
- [x] Cargo workspace and CI skeleton

## Phase 1: M1 First demos

**Goal:** prove the thesis with something people can watch. Spec: [milestones/m1.md](milestones/m1.md).

- `capd` v0: JSON-RPC socket, manifests, hash pinning, schema validation, default-deny policy, one-shot provider sandboxes, hash-chained audit log, `wxctl`
- Two capabilities: `os.fs.metadata.read`, `fs.create_directory`
- A minimal `os-mcp` bridge, so a real MCP client can call them
- **The attack demo:** a malicious README leaks a test SSH key on stock Fedora and fails under the Wixzel sandbox
- **The voice prototype:** hotkey dictation with local speech-to-text, plus a model benchmark

**Decisions due:** first evidence for ADR-0009 (sandbox).
**Content:** the attack demo video; the voice clip; the origin-story post (Wixzel OS Almond 2018 → the real one).

## Phase 2: M2 Safe agents

**Goal:** real agents (Claude Code, Codex) do real work on the machine, safely and with almost no friction. Spec: [milestones/m2.md](milestones/m2.md).

- **Agent launcher** (`wx run claude ~/code/app`): systemd scope, bubblewrap view, seccomp, SELinux label, egress filter (ADR-0009)
- **Permission levels:** Strict / Balanced / Full access, with project trust and the Balanced developer defaults (architecture §4.4)
- **The agent's own dev container** for installing packages
- **Full `os-mcp`:** identity from kernel facts, filtered discovery, the initial tool set, agent-friendly refusals
- **The third-party MCP gateway:** MCP servers sandboxed behind `os-mcp`
- **The AI model service:** `llama.cpp`, load on demand and unload when idle, OpenAI- and Ollama-compatible APIs, per-agent access, routing policy, outbound secret scan
- **Orchestrator v0:** plans as data, schema-constrained tool calls, approvals in the terminal for now
- **Guardrails:** per-task limits, loop detection, snapshots before destructive writes, stop-all-agents (command-line for now)
- **Benchmarks:** ADR-0010 on the Pi 5 and the Surface (tokens per second, tool-calling accuracy, memory)

**Done when:** Claude Code works in auto-approve mode inside the sandbox on a real project with at most one prompt per session (shown with a scripted session in M2; the real-agent check comes after Phase 4); the extended attack suite passes; a voice or typed request runs through the orchestrator to an `os-mcp` tool (architecture §5.2).
**Decisions due:** ADR-0011 (agent identity); accept ADR-0009 once its VM tests pass. ADR-0010 waits for its Pi 5 and Surface benchmark, after Phase 4.
**Content:** "I let Claude Code run in auto-approve on my OS, and here's why that's safe."

## Phase 3: M3 Context and permissions

**Goal:** the OS knows the user, under the user's control, and every permission is visible and reversible.

- **Context store v0:** a few categories (profile, projects, contacts, preferences), each item with source, trust, sensitivity, readers and expiry; encrypted at rest
- **Context through `os-mcp`** as MCP resources, filtered by grants
- **Provenance labels and sinks** end to end (prompt-injection protection), with the quarantined local reader
- **Permissions engine:** just-in-time requests, remembered choices, expiry of unused permissions, the by-agent and by-resource views (as an API, ready for the UI)
- **Activity timeline** built from the audit log
- **Voice service v1 engine:** dictation, command and intent modes; context vocabulary; cleanup with the local model

**Done when:** "email Acme the invoice"-style tasks flag untrusted recipients; protected secrets can't be offered in a prompt; the timeline explains a day of agent activity in plain words.
**Content:** a prompt-injection demo where a malicious email can't redirect a task.

## Phase 4: M4 Developer preview → v0.1

**Goal:** a bootable Wixzel OS people can try in a VM, on a Surface Laptop 2 and on a Raspberry Pi 5. It looks and feels like Wixzel OS, though the compositor is still Hyprland.

**UI** (on Hyprland, layer-shell):
- Toolkit spike: Slint vs Flutter on the Pi 5 and the Surface; decide ADR-0006
- Design tokens (`design/tokens.json`), including motion
- Shell: launcher and intent bar, dock or bar, notifications, control centre, lock screen
- Approval panel and permission prompts (architecture §4.6, §4.16)
- Root work for agents: one approved, fenced root command at a time, and time-limited root sessions from Settings, with snapshots ([ADR-0012](decisions/0012-agents-and-root.md))
- Settings v0: Privacy & AI dashboard, default apps, updates
- AI-first setup at first boot, with voice check, AI mode, browser choice and agent tools
- Terminal: Wixzel UI on `alacritty_terminal`, with natural-language commands (§4.19)
- Voice UI: hotkey everywhere, mic indicator, modes panel
- System monitor, including per-agent usage
- Wixzel Store v0: Flatpak apps, agents, models

**System:**
- Bootable images: `x86-64` (Surface, with `linux-surface`), `arm64-generic` (VM), `arm64-rpi5`
- Signed images, background updates, rollback
- Default services trimmed as in §4.18 (no firewalld, tuned, PackageKit)
- Browser choice: Chromium, Firefox or Zen, with the default picked by the Pi 5 benchmark

**Done when:** v0.1 boots on all three targets; the Pi 5 budgets hold (idle ≤ 400 MB, 60 fps at 1080p, boot ≤ 20 s from SD); Aqeel uses it for a full working day on the Surface.
**Decisions due:** accept ADR-0005 (base) after the bootc and Pi boot validation; accept ADR-0006.
**Release:** v0.1 developer preview. The repo goes public around here, if Aqeel decides so.
**Content:** the first-boot walkthrough video; "Wixzel OS on a Raspberry Pi 5".

## Phase 5: M5 Its own face → v0.2

**Goal:** nobody can tell it's Linux.

- Own **Smithay compositor**: window frames, motion, blur, adaptive effects tiers, trusted surfaces drawn and protected by the compositor, always-on-top as a permissioned request
- Boot animation, login screen (`greetd`), branded recovery screen with rollback
- Portal backends: file picker, screenshots, screen sharing, global shortcuts
- Own polkit agent, so no Linux password dialogs
- Theming for third-party GTK and Qt apps from the tokens
- Files v0, sharing code with the file picker

**Done when:** the screenshot test passes (people who use Linux can't name the base); trusted surfaces can't be drawn over by any app; the Pi 5 still holds 60 fps.
**Release:** v0.2.
**Content:** the screenshot-test video; "I built my own compositor".

## Phase 6: M6 Daily driver → v1.0

**Goal:** Aqeel uses Wixzel OS every day, and others can too.

- **AI-built apps** (§4.17): the Wixzel app runtime and manifest, "make me an app", Claude Desktop integration and its installed apps, a compatibility page
- **Wixzel Store v1:** AI apps, MCP servers, providers, trust labels, permission re-prompts on update
- **Updates v1:** release channels, plain-language changelogs, firmware updates with approval
- **Own apps:** Screenshot and recording, polished Files, image viewer
- **Context v1:** more categories; search by meaning with a local embedding model
- **Accessibility:** screen reader support, reduce motion, voice as an accessibility input
- **Hardening:** the full attack suite, a security review of `capd` and the sandbox, fuzzing
- **Documentation:** a user manual, a developer guide for capabilities and MCP servers

**Done when:** Aqeel's daily OS for a month; all budgets hold on every target; a first group of outside users runs it.
**Release:** v1.0.
**Content:** the launch video; Show HN; a write-up of the security model.

## Phase 7: Beyond v1.0

In rough priority order, revisited after v1.0:

- Native on Apple Silicon through Asahi (the M2 Mac)
- **Hardware adaptation engine:** devices as capabilities, with the Pi 5 as the hardware lab (architecture §8)
- **Wixzel browser:** a Wixzel UI on a proven engine, with browsing as a capability that carries provenance
- **Dynamic software engine:** generated task environments (architecture §8)
- Wake word, if it can be made acceptable
- Notes, Calculator and other small apps
- Phones and tablets, if v1.0 users ask for them
- A capability-based kernel of our own, as a long-term research track

## Risks to the schedule

| Risk | Effect | Mitigation |
|---|---|---|
| Smithay compositor is harder than estimated | M5 slips | v0.1 already ships on Hyprland; M5 can take longer without blocking users |
| Pi 5 kernel support (RP1, 16 KB pages) | Pi image slips | The Pi image is a separate variant; the Surface and VM ship first |
| Sandbox friction breaks agents' tooling | M2 slips | Friction budget measured from M2; profiles adjusted per agent |
| Small local models are too weak at tool calls | Voice and intent tasks are unreliable | Schema-constrained output, small tool sets, optional cloud fallback |
| Disk or RAM limits on the Mac | Slower builds | Heavy builds on CI; the Surface as a second build machine |
| Aqeel's available time | Everything slips | Milestones are small and each one ships something on its own |
