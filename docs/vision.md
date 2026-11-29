# Vision

> **Name:** Wixzel OS.
> **Status:** draft v0.1, 2026-11-27. Supersedes the vision sections of [original-brief.md](original-brief.md) where they differ.

## In one sentence

A Linux-based desktop operating system where you speak or type what you want, AI agents can safely act on it, and your data belongs to you, because the system, not the AI, decides what each agent may touch.

## Why this exists

I learned programming in 3rd standard because I wanted to build an operating system. This project is that goal, approached seriously.

An OS also needs a reason for other people to choose it. Ours is a set of problems no shipping operating system solves well:

1. **Desktop apps run with all of your rights.** On Linux, Windows and most of macOS, any program you start can read your whole home folder, your SSH keys and your browser data. Phones fixed this with per-app sandboxes; desktops never did.
2. **AI agents have no trust model.** No OS distinguishes "me" from "an agent doing a task for me, which should have less authority than me and must not be steered by the content it reads". Prompt injection is unsolved at the system level.
3. **Permissions nobody understands.** Users approve prompts without reading them, so permission dialogs protect little.
4. **Data is trapped inside apps.** The OS knows file names, not meaning. Every app keeps its own private store.

### What already exists, and what doesn't

As of late 2026 (verify the current state before relying on any of this), the industry has standardised how agents *call* tools: the Model Context Protocol (MCP), Windows' built-in MCP support, Android AppFunctions and Apple App Intents. That is plumbing, and we reuse it.

What none of them do is **enforce** what an agent may do. MCP servers run with the user's full rights, and their "read-only" labels are self-declared hints. An agent that can read private data, read untrusted content and send things out can be tricked into leaking that data, and nothing in the OS stops it.

**Omarchy already ships the convenience layer** (checked 2026-11-27 against omarchy.org/manual). It has one-command launchers for over 20 coding agents (Claude Code, Codex, Gemini/Antigravity, OpenCode…), a default-agent hotkey, a top-bar panel showing every subscription's usage limits, multiple accounts per provider, crash diagnosis handed to an agent, an agent skill for customising the system, LM Studio and Ollama installers, and push-to-talk dictation (Superwhisper by default, which is cloud; Voxtype for local). Preinstalled AI tools, a local-model installer and dictation are therefore **not** differentiators on their own.

What Omarchy does not do is constrain agents. Its launchers start agents in their auto-approve modes with the user's full rights, and its security model is disk encryption, a firewall and fast updates. There's no per-agent sandbox, permission profile, system MCP server, provenance-tracked context store or trusted approval surface. That gap is ours.

**Changed 2026-11-30 ([ADR-0022](decisions/0022-agents-run-with-the-users-rights.md)):** coding agents now run as Omarchy runs them, with the user's full rights, because the sandbox got in the way of everyday work. The sandbox is a switch per agent, off by default. Wixzel's own AI (the ask bar and voice) stays governed: it plans, asks and can be undone.

**Our thesis** (confirmed 2026-11-27)**:** an OS whose system layer starts every agent and tool with zero authority, hands out only what each task needs, tracks where data came from, and asks the user on a surface no AI can fake, can make AI agents safe to use on a personal computer.

## Who it's for

1. **Me first.** I build the OS I want to use every day.
2. **Then people who want a well-designed computer that AI agents can safely act on**, starting with developers and power users who already give Claude Code, Codex and similar tools access to their machines. They come for the experience, not to show off a terminal.
3. **Not yet:** mainstream Windows/macOS switchers, phones and tablets. These may come later; they are not design targets now.

## What it feels like

**Talking to it.** I hold a key and speak, in any app. In an email, my rambling turns into clean sentences, with filler words gone and names spelled right. In the terminal, *"list the five biggest files in this folder"* becomes a command I can check and run. With nothing focused, what I say goes to the intent shell as a task. Speech is processed on my machine by default and never stored unless I choose to.

**A coding session.** I open a project and start Claude Code. The first time, the system asks once whether I trust it with this project. From then on it runs freely in auto-approve mode: it edits, runs tests and installs packages without asking me. My SSH keys and passwords simply don't exist for it. When it wants to `git push`, a system panel asks once, and I can say "always for this project". Settings shows exactly what it can access and what it did today, and I can change any of it.

**An everyday task.** I type in the intent bar: *"Make an invoice for Acme from last week's hours and email it."* The AI proposes a plan; I approve it once on the system panel; each step runs sandboxed; the invoice is saved in my own records. If a malicious email in my inbox had told the AI to also send my invoices to someone else, that recipient came from untrusted content, so the system blocks it or flags it clearly.

**Without AI.** Everything above also works as ordinary apps and commands. AI makes the OS better; it is never required.

## Core features (v1 horizon)

- **Guardrails wherever AI touches the system:** sandboxing, approvals, prompt-injection defences, leak prevention, undo, spending and loop limits, a stop-all-agents control, and an activity timeline. All enforced by the system, never left to the AI ([architecture §4.15](architecture.md#415-ai-guardrails)).
- **Runs well on modest hardware:** a Raspberry Pi 5 is a supported target, as are PCs and laptops.
- **Its own face:** a fully custom interface inspired by Wixzel UI, from boot animation and login to the desktop, dialogs and recovery screen. Nobody should be able to tell it's built on Linux from the UI alone.
- **Voice as a primary input:** a system voice service with push-to-talk anywhere. It offers dictation into any app with AI cleanup, spoken commands and intents, local speech recognition by default, and a personal vocabulary drawn from user context. AI is moving people from keyboard and command line to voice, and this OS is designed for that from the start.
- **Plain English in the terminal:** type or say *"show the five biggest files here"* and the terminal proposes the command, explains it and labels its risk. Safe commands run on Enter, risky ones need a clear confirm, all powered by the local model.
- **AI-first setup:** first boot offers local AI, cloud AI or both, with the hardware checked and a model recommended.
- **A small local model preinstalled** for private, offline system tasks; larger models optional.
- **One model interface:** local or cloud chosen per task or per agent ("finance context → local only").
- **A system MCP server running by default:** every AI tool on the machine reaches the OS's capabilities through it.
- **Permissions that feel free and stay in my control:** agents ask at the moment they need something, granting takes one click, and every permission is visible in one place, revocable instantly and expires when unused.
- **AI-built apps are first-class:** apps made by Claude or by Wixzel OS itself install like any other app, sandboxed, with their permissions shown in plain words.
- **User context:** a store of what the OS knows about me, with source, sensitivity and expiry on every item, fully visible and deletable.
- **Intent shell:** type or say a goal; the system plans and runs it with approval.
- **Agent tools offered at first boot** (Claude Code, Codex, Gemini CLI, Ollama), each run as a governed, sandboxed agent.
- **Traditional apps keep working** (Flatpak; Android apps through Waydroid).

## Principles

1. **The system enforces; the AI only requests.** No AI grants itself anything.
2. **Zero ambient authority.** Agents and capability providers start with nothing and receive only what a task needs.
3. **Plans are data.** Agents propose plans the system can inspect; consequential actions need approval on a trusted surface.
4. **The user owns the data.** Data outlives the interfaces and agents that created it, and the user can always see and delete it.
5. **Track provenance.** Everything records where it came from; untrusted content never gets the trust of what the user entered.
6. **Local first, cloud by choice.**
7. **Voice first, keyboard always.** Every task can start by voice, and everything can still be done by keyboard. Voice can start a task but cannot approve a consequential action on its own.
8. **Useful without AI.**
9. **Compatibility.** Traditional apps keep working, without automatically getting access to context.
10. **Reuse before rebuild.** Reuse the kernel, drivers and plumbing; own the layers that define the experience.
11. **Honest claims.** Distinguish what is proven, proposed and hoped for; expose only device features that can be verified.
12. **One design, everywhere.** Every screen the system draws comes from one design language and one set of design tokens. We hide the base's look, never its licences.
13. **Fast and light.** Rust for system services, `sh` for glue, no Python or Node in the system layer. Speed and memory are measured against budgets every phase, on the **Raspberry Pi 5** as the performance floor: idle RAM ≤ 400 MB with no AI model loaded, 60 fps animations at 1080p, ≤ 1 ms of broker overhead per call ([architecture §4.14](architecture.md#414-hardware-targets-and-performance)).
14. **Designed for people, respectful of the command line.** Every everyday task has a well-designed graphical way to do it, and UI/UX comes first. The terminal is a full, well-made app for those who prefer it, and nothing important is CLI-only.
15. **Secure and free at once.** The system protects what matters so that everything else can be easy. Ask at the moment of need, make granting effortless, keep every permission visible and reversible.

## What it is not (for now)

- **Not a new kernel.** We use Linux, as Android does. A capability-based kernel of our own stays a possible late step, once the system layer works and could serve as its spec.
- **Not a "hacker" distro.** It isn't built around terminal screenshots, ricing or Linux credibility. The terminal is there and good; it just isn't the identity.
- **Not a themed Linux desktop.** Wallpapers and icon packs on GNOME or KDE don't count; we own every screen the system draws.
- **Not a chatbot added to Linux.** The AI is an untrusted client of the system, not its foundation.
- **Not a phone OS.**
- **No automatic kernel drivers or firmware changes,** ever generated or applied without review.

## How we'll know it works

- **I use it as my daily OS** (target: v1.0, the end of phase 6 in the [roadmap](roadmap.md)).
- **The screenshot test passes:** people who use Linux, shown screenshots of boot, login, desktop, Settings and an approval prompt, can't name the base.
- **The attack suite passes:** prompt-injection and exfiltration scenarios that succeed against a stock Linux + MCP setup fail here.
- **Approvals stay rare:** after a project is trusted, a typical session needs at most one prompt, so people still read them.
- **Later:** 100 weekly users of the first public release.

## Lessons from those who tried

| Project | Lesson for us |
|---|---|
| **Android** | A new OS on the Linux kernel is a real OS. Its per-app UID and Binder IPC are the closest precedent for our security model. |
| **Fuchsia** | Capability-based design works technically; compatibility decides adoption. |
| **WinFS** | A universal structured data store at the core of an OS failed. Start the context store small. |
| **BeOS** | A queryable filesystem users loved did not save the OS. Experience alone is not enough. |
| **SerenityOS** | One person's passion can produce a full OS and a community. It also takes years. |
| **Omarchy** | Curating an existing base with a strong point of view can reach users in months. It also already owns "the AI-tooling distro": agent launchers, usage panel, local-model installers, dictation. We must match that convenience and differ on safety and context. |
