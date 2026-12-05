# Roadmap

> **Status:** v0.3 of this roadmap, 2026-12-04: phases 4.1–4.4 now come before M5, following the [vision](vision.md#your-own-ai-environment) (Aqeel's call). v0.2 was 2026-11-27 (evening): M1–M3 were built in one day, so the estimates below are revised from that; v0.1 of this file, written the same morning, estimated about three months for them. Each phase ends in a milestone that ships something real, which people can see. Detailed specs live in [milestones/](milestones/); each spec is written when the previous milestone is done ([M4](milestones/m4.md) is written).

**How time is estimated:** Claude writes the code; Aqeel steers, reviews and tests for about 10–15 hours a week. The bottlenecks are decisions, real-hardware testing, integration debugging and security verification, not typing.

**What M1–M3 showed (2026-11-27).** The roadmap put M1–M3 at 8–13 weeks. They were built between 06:28 and 19:12 the same day: 44 commits, about 32,000 lines of Rust (7,800 of them attack-suite tests), 341 tests passing in the dev VM, with parallel sessions on separate branches. It went that fast because the work was almost pure code, tests came first so verification didn't wait on anyone, and demos and hardware tests were deferred. What that day didn't include is exactly what the old estimates were built around:
- nothing has run on real hardware (no Pi 5, no Surface, no real mic), so no budget is measured yet;
- model quality, voice accuracy and the friction budget were proved with stand-ins and synthetic data, not real models, voices or agents;
- Aqeel hasn't reviewed most of the code line by line; the attack suite and mutation checks carry part of that load, not all of it;
- CI went red at the end of the day: the voice tests assumed x86-64 and arm64 synthesize the same audio.

So the new estimates split each phase into its **code** part, which now takes days, and its **hardware and hands-on** part, which takes as long as flashing, booting, measuring and living with it takes. Phases bound to hardware compress far less. The estimates are rough and are revised after each milestone.

## Overview

| Phase | Milestone | Release | First estimate | Actual or revised | Running total from 2026-11-27 |
|---|---|---|---|---|---|
| 0 | M0 Foundations | | done | done (morning of 2026-11-27) | |
| 1 | M1 First demos | | 2–4 weeks | **built in hours**, 2026-11-27 | |
| 2 | M2 Safe agents | | 3–5 weeks | **built in hours**, 2026-11-27 | |
| 3 | M3 Context and permissions | | 3–4 weeks | **built in hours**, 2026-11-27 | day 1 |
| 4 | M4 Developer preview | **v0.1** | 5–8 weeks | 2–5 weeks: code in days, the rest set by hardware bring-up | ~1 month |
| 4.1 | M4.1 Control | v0.1 update | | not estimated | |
| 4.2 | M4.2 Make it yours | v0.1 update | | not estimated | |
| 4.3 | M4.3 Routines | v0.1 update | | not estimated | |
| 4.4 | M4.4 Share | v0.1 update | | not estimated | |
| 5 | M5 Its own face | **v0.2** | 2–3 months | 3–6 weeks: compositor work needs real GPUs and the Pi | ~2 months |
| 6 | M6 Daily driver | **v1.0** | 2–3 months | 1–2 months, at least one of them the "daily OS for a month" check | ~3–4 months |
| 7 | Beyond v1.0 | v1.x | ongoing | ongoing | |

The scope grew during design (Store, AI-built apps, natural-language terminal, Pi 5 support, context store), and it's still all in. The revised totals assume the Surface and a Pi 5 are on hand when M4's images boot in the VM; without the Pi, the Pi image and its budgets slip on their own while the rest ships (see risks).

## Every milestone, every time

- **The attack suite passes in CI.** Each new guardrail gets a test that tries to break it.
- **The docs are updated first:** architecture, ADRs and the next milestone spec.

**Demos and hands-on testing wait until after Phase 4** (Aqeel's call, 2026-11-27). Phases 1–4 are build work. Recordings, build-in-public content, trials with real agents and measurements on the Pi 5 and the Surface come once v0.1 boots on them. Each milestone lists what it hands on to that point. Automated tests still come first and run in CI on every push.

---

## Phase 0: M0 Foundations

**Goal:** a clear design and a working dev environment.

- [x] Vision, architecture, threat model, 10 ADRs, `CLAUDE.md`
- [x] Repo `wixzel/wixzel-os`, Apache-2.0 (private at first; public since 2026-11-30)
- [x] Core thesis confirmed
- [x] 50 GB free on the Mac
- [x] Headless Fedora ARM64 VM in Lima (Rust, bubblewrap, SELinux enforcing)
- [x] Cargo workspace and CI skeleton

## Phase 1: M1 First demos

**Goal:** prove the thesis with something people can watch. Spec: [milestones/m1.md](milestones/m1.md).

**Built 2026-11-27.** The demos themselves (the attack video, the voice clip) wait until after Phase 4.

- `capd` v0: JSON-RPC socket, manifests, hash pinning, schema validation, default-deny policy, one-shot provider sandboxes, hash-chained audit log, `wxctl`
- Two capabilities: `os.fs.metadata.read`, `fs.create_directory`
- A minimal `os-mcp` bridge, so a real MCP client can call them
- **The attack demo:** a malicious README leaks a test SSH key on stock Fedora and fails under the Wixzel sandbox
- **The voice prototype:** hotkey dictation with local speech-to-text, plus a model benchmark

**Decisions due:** first evidence for ADR-0009 (sandbox).
**Content:** the attack demo video; the voice clip; the origin-story post (Wixzel OS Almond 2018 → the real one).

## Phase 2: M2 Safe agents

**Goal:** real agents (Claude Code, Codex) do real work on the machine, safely and with almost no friction. Spec: [milestones/m2.md](milestones/m2.md).

**Built 2026-11-27,** proved with scripted sessions in the dev VM. The real-agent check and the ADR-0010 benchmarks on the Pi 5 and the Surface come after Phase 4.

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

**Goal:** the OS knows the user, under the user's control, and every permission is visible and reversible. Spec: [milestones/m3.md](milestones/m3.md).

**Built 2026-11-27,** ADR-0013 accepted. Left open: the voice tests fail in CI because x86-64 and arm64 synthesize different audio, so the names vocabulary's WER gain is confirmed in the VM only; fixed in M4 §K.

- **Context store v0:** a few categories (profile, projects, contacts, preferences), each item with source, trust, sensitivity, readers and expiry; encrypted at rest
- **Context through `os-mcp`** as MCP resources, filtered by grants
- **Provenance labels and sinks** end to end (prompt-injection protection), with the quarantined local reader
- **Permissions engine:** just-in-time requests, remembered choices, expiry of unused permissions, the by-agent and by-resource views (as an API, ready for the UI)
- **Activity timeline** built from the audit log
- **Voice service v1 engine:** dictation, command and intent modes; context vocabulary; cleanup with the local model

**Done when:** "email Acme the invoice"-style tasks flag untrusted recipients; protected secrets can't be offered in a prompt; the timeline explains a day of agent activity in plain words.
**Content:** a prompt-injection demo where a malicious email can't redirect a task.

## Phase 4: M4 Developer preview → v0.1

**Goal:** a bootable Wixzel OS people can try in a VM, on a Surface Laptop 2 and on a Raspberry Pi 5. It looks and feels like Wixzel OS, though the compositor is still Hyprland. Spec: [milestones/m4.md](milestones/m4.md).

**Two tracks:** a code track (the UI, the images, updates, built and tested in the VM and CI) that runs in parallel sessions and takes days, and a hardware track (the toolkit's frame timing, booting the Surface and the Pi 5, the budgets, the browser benchmark, a full working day) that runs on Aqeel's time with the devices. The toolkit is Slint (ADR-0006, accepted); a VM check and the Pi measurements confirm it fits.

**UI** (on Hyprland, layer-shell):
- Toolkit: Slint (ADR-0006, accepted 2026-11-27); feasibility check in the VM, frame timing on the Pi 5 and the Surface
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

**Make the sandbox's tools work** (added 2026-12-04, from reading the code):
- A sandboxed agent can ask for and receive OS tools ([m4-grants.md](milestones/m4-grants.md), [ADR-0028](decisions/0028-sandboxed-agents-ask-for-tools.md); built, answered with `wx allow` until the panel exists).
- The approval panel (listed above) answers those requests on screen. No request ever times out into a yes.
- The agent guide stops promising tools that don't exist (opening apps, notifications, clipboard), or they get built.

**Done when:** v0.1 boots on all three targets; the Pi 5 budgets hold (idle ≤ 400 MB, 60 fps at 1080p, boot ≤ 20 s from SD); Aqeel uses it for a full working day on the Surface.
**Decisions due:** accept ADR-0005 (base) after the bootc and Pi boot validation. (ADR-0006 accepted early: Slint.)
**Release:** v0.1 developer preview. The repo goes public around here, if Aqeel decides so. The checks an image must pass first, and what the release needs besides it, are in [m4-release.md](milestones/m4-release.md) (proposed 2026-11-29).
**Content:** the first-boot walkthrough video; "Wixzel OS on a Raspberry Pi 5".

## Phases 4.1–4.4: your own AI environment

These come before the compositor (Aqeel, 2026-12-04). Each gets a spec in [milestones/](milestones/) when the one before is done. They keep [ADR-0022](decisions/0022-agents-run-with-the-users-rights.md): an agent's sandbox is the user's choice and starts off, so every limit below applies to sandboxed agents and Wixzel's own AI.

**The cost of this order:** the desktop stays on Hyprland longer, and the approval panel stays best-effort until M5 (architecture §4.6).

### Phase 4.1: M4.1 Control

**Goal:** you can choose to restrict any agent, and see what that does.

- A sandbox people can leave on: git over SSH, `gh` sign-in, localhost and Docker work inside it (what ADR-0022 names as in the way)
- One screen: each agent, whether it's sandboxed, what it may reach, with revoke and expiry
- Activity log that shows what was blocked, in plain words
- Secrets inside a shared project (such as `.env`) hidden or flagged
- Spending and loop limits set on screen
- New attack tests: approval-token reuse, approval flooding, disabling monitoring, poisoned agent memory or config, DNS egress, agent-written files that later run with more authority

**Done when:** every permission of a sandboxed agent can be seen and revoked on screen, and anyone can rerun the attack demo.

### Phase 4.2: M4.2 Make it yours

**Goal:** users shape their AI environment by choosing and by asking.

- Agent-made apps and widgets ([ADR-0019](decisions/0019-agent-made-apps-and-widgets.md)), moved up from M6
- Adding a third-party MCP server without writing manifests by hand
- An Ask bar that observes and replans, asks a question back and uses context
- Skills: save a plan that worked and run it again
- A "no AI" choice at first boot

**Done when:** someone asks for an app, approves its access and uses it; the app can reach nothing else.

### Phase 4.3: M4.3 Routines

**Goal:** it works without being asked each time.

- Tasks started by a schedule or an event, each with its own grants, spending cap and log; routines are always governed
- A tasks view: running, scheduled, needs you, done
- An ADR and a threat-model update first: nobody is watching an unattended task

**Done when:** a morning routine runs unattended, stops at its limits, and leaves anything consequential waiting for you.

### Phase 4.4: M4.4 Share

**Goal:** setups travel.

- Export agents, tools, skills, routines and look to one file, with no secrets
- Importing it requests every permission again; imported content is untrusted

**Done when:** a second machine gets the same setup and inherits no access, shown by an attack test with a hostile setup file.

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

- **AI-built apps** (§4.17), beyond what M4.2 delivers: Claude Desktop integration and its installed apps, a compatibility page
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
- Phones and tablets, if v1.0 users ask for them, including approving and following agents from a phone
- Computer use for agents, and agents delegating to agents; both need threat-model work first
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
| Code outruns review | Bugs and weak guardrails ship unnoticed, because code now arrives far faster than anyone reads it | Tests first; an attack test for every guardrail; mutation checks that the tests can fail; CI green before a milestone counts as done; review agents on each branch; Aqeel reviews the trusted paths (`capd`, the sandbox, the approval panel) by hand |
| No Pi 5 or Surface on hand when images are ready | M4's hardware track waits | The code track doesn't depend on it; the VM image ships first, and the toolkit has a provisional pick |
| A provisional choice reversed by hardware (toolkit, Pi image format, default browser) | Rework of the code built on it | Design tokens keep a toolkit switch to widgets; the Pi image is its own variant; the browser is a Flatpak swap |
