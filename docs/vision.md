# Vision

> **Status:** v0.3, 2026-12-04: new one-sentence vision, "Your own AI environment", and an update to what exists elsewhere. v0.2 (2026-11-30) was rewritten for the public repository. v0.1 (2026-11-27) is in the git history. The thesis and the principles are unchanged.
>
> This is where Wixzel OS is going, not what it does today. What works now is in the [README](../README.md) and the [roadmap](roadmap.md).

## In one sentence

Wixzel OS lets you set up your own AI environment, with security enforced by the system.

How far the enforcement reaches today is your choice: Wixzel's own AI is always governed, and each coding agent's sandbox is a switch that starts off ([ADR-0022](decisions/0022-agents-run-with-the-users-rights.md)).

## What that means

**Beautifully designed.** Every screen the system draws, from boot and login to the desktop, Settings and the approval panel, comes from one design language. It doesn't look like GNOME, KDE or a themed Linux desktop, and the everyday things have a well-made graphical way to do them.

**AI-native.** AI agents are part of the system, not apps bolted on. The system starts them, gives each one only what its task needs, keeps track of where data came from, and asks you on a surface no AI can fake. The AI asks; the system decides.

**Built on Linux.** We reuse the kernel, drivers and plumbing, and own the layers that shape the experience.

## Why

I learned programming in 3rd standard because I wanted to build an operating system. This project is that goal, approached seriously.

An OS also needs a reason for other people to choose it. Ours is a set of problems no desktop operating system handles well today:

1. **Desktop apps run with all of your rights.** On Linux, Windows and most of macOS, any program you start can read your whole home folder, your SSH keys and your browser data. Phones fixed this with per-app sandboxes. Desktops never did.
2. **AI agents have no trust model.** No OS tells apart "me" and "an agent doing a task for me", which should have less authority than me and must not be steered by what it reads. Prompt injection is unsolved at the system level.
3. **Permissions nobody understands.** People approve prompts without reading them, so the prompts protect little.
4. **Data is trapped inside apps.** The OS knows file names, not meaning. Every app keeps its own store.
5. **Linux desktops don't feel designed.** They're capable, but most people never get past how they look and feel.

### What exists, and what doesn't

As of late 2026, the industry has agreed on how agents *call* tools: the Model Context Protocol (MCP), Windows' built-in MCP support, Android AppFunctions and Apple App Intents. That's plumbing, and we reuse it.

A tool protocol doesn't **enforce** what an agent may do: MCP servers run with the user's full rights, and their "read-only" labels are hints the server sets about itself. An agent that can read private data, read untrusted content and send things out can be tricked into leaking that data, and the protocol doesn't stop it.

Enforcement is arriving elsewhere (checked 2026-12-04). Microsoft says its Execution Containers, which enforce file and network limits, are [generally available on Windows 11](https://blogs.windows.com/windowsexperience/2026/10/07/building-windows-for-hybrid-intelligence/); agents have to adopt them. NVIDIA OpenShell and Docker Sandboxes sandbox agents too. So sandboxing alone doesn't set us apart.

Linux distributions that bundle AI tools, such as Omarchy, already make agents convenient: launchers for coding agents, usage panels, local-model installers and dictation. So preinstalled AI tools aren't what sets us apart. They start agents with the user's full rights, with no per-agent sandbox, permission profile, system MCP server, provenance-tracked context or trusted approval surface. That's where we differ.

**One trade-off ([ADR-0022](decisions/0022-agents-run-with-the-users-rights.md), 2026-11-30):** coding agents you start yourself run with your rights by default, as they do elsewhere, because the sandbox got in the way of everyday work. The sandbox is a switch per agent. Wixzel's own AI, the Ask bar and voice, stays governed: it plans, asks, and can be undone.

**Our thesis:** an OS whose system layer starts every agent and tool with zero authority, hands out only what each task needs, tracks where data came from, and asks the user on a surface no AI can fake, can make AI agents safe to use on a personal computer.

## Who it's for

1. **Me first.** I build the OS I want to use every day.
2. **Then people who want a well-designed computer that AI agents can act on safely**, starting with developers and power users who already let Claude Code, Codex and similar tools work on their machines. They come for the experience, not to show off a terminal.
3. **Not yet:** people switching from Windows or macOS, phones and tablets. They may come later, but they aren't design targets now.

## Your own AI environment

You choose the agents, local or cloud models, tools and MCP servers, memory, skills, routines, apps and look. You also choose how tightly the system holds each of them.

- **Wixzel's own AI is always governed:** it plans, asks and can be undone.
- **A coding agent is governed when you turn its sandbox on.** Then it starts with no access beyond its profile, asks when it needs more, and can't loosen its own limits.
- **A coding agent with the sandbox off runs as you.** It can reach what you can, including Wixzel's own settings and policy, so nothing here limits it. The system says which agents are which.
- **No AI at all is a valid setup.**
- **A shared setup requests, never grants.** An environment imported from a file asks for each permission again.

This is the direction, not a description of today. The [roadmap](roadmap.md) says in what order the rest comes.

## What it should feel like

These are goals. Some parts are built and some aren't; the [roadmap](roadmap.md) says which.

**Talking to it.** Hold a key and speak, in any app. In an email, rambling turns into clean sentences, with filler words gone and names spelled right. In the terminal, *"list the five biggest files in this folder"* becomes a command you can check and run. With nothing focused, what you say becomes a task. Speech is processed on your machine by default and never stored unless you choose to.

**A coding session.** Open a project and start Claude Code. It edits, runs tests and installs packages without stopping to ask. When it wants to `git push`, a system panel asks once, and you can say "always for this project". Settings shows what it can reach and what it did today, and you can change any of it.

**An everyday task.** Type in the Ask bar: *"Make an invoice for Acme from last week's hours and email it."* The system proposes a plan, you approve it once on the system panel, and each step runs in a sandbox. If a malicious email had told the AI to also send your invoices to someone else, that recipient came from untrusted content, so the system blocks it or flags it clearly.

**Without AI.** All of this also works as ordinary apps and commands. AI makes the OS better; it's never required.

## Where it's going (the v1 horizon)

- **Guardrails wherever AI touches the system:** sandboxing, approvals, prompt-injection defences, leak prevention, undo, spending and loop limits, a stop-all-agents control, and an activity timeline. All enforced by the system, never left to the AI ([architecture §4.15](architecture.md#415-ai-guardrails)).
- **Its own face:** a fully custom interface, from the boot animation and login to the desktop, dialogs and recovery screen. Nobody should be able to tell it's built on Linux from the UI alone.
- **Runs well on modest hardware:** PCs, laptops and the Raspberry Pi 5, which is the performance floor.
- **Voice as a main way in:** push-to-talk anywhere, for dictation with cleanup, spoken commands and tasks. Speech recognition is local by default, with a personal vocabulary.
- **Plain English in the terminal:** say or type what you want, and the terminal proposes the command, explains it and labels its risk.
- **Setup that starts with AI:** the first boot offers local AI, cloud AI or both, checks the hardware and recommends a model.
- **A small local model preinstalled** for private, offline system tasks, with larger ones optional.
- **One model interface:** local or cloud, chosen per task or per agent ("finance → local only").
- **A system MCP server, on by default:** every AI tool on the machine reaches the OS's capabilities through it.
- **Permissions that feel free and stay in your control:** agents ask at the moment they need something, granting takes one click, and every permission is visible in one place, revocable at once, and expires when unused.
- **AI-built apps are first-class:** apps made by an AI install like any other app, sandboxed, with their permissions in plain words.
- **User context:** what the OS knows about you, each item with its source, sensitivity and expiry, all visible and deletable.
- **Skills and routines:** save a task that worked and run it again, by hand, on a schedule or on an event, each with its own permissions and spending limit.
- **Portable setups:** save your AI environment as a file and bring it to another machine, without carrying any access with it.
- **Agent tools offered at first boot** (Claude Code, Codex, Gemini CLI, Ollama).
- **Traditional apps keep working:** Flatpak, and Android apps through Waydroid.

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

## What it isn't (for now)

- **Not a new kernel.** We use Linux, as Android does. A capability-based kernel of our own stays a possible late step, once the system layer works and could serve as its spec.
- **Not a "hacker" distro.** It isn't built around terminal screenshots, ricing or Linux credibility. The terminal is there and good; it just isn't the identity.
- **Not a themed Linux desktop.** Wallpapers and icon packs on GNOME or KDE don't count; we own every screen the system draws.
- **Not a chatbot added to Linux.** The AI is an untrusted client of the system, not its foundation.
- **Not a phone OS.**
- **No automatic kernel driver or firmware changes,** generated or applied without review.

## How we'll know it works

- **I use it as my daily OS** by v1.0, the end of phase 6 in the [roadmap](roadmap.md).
- **The screenshot test passes:** people who use Linux, shown boot, login, the desktop, Settings and an approval prompt, can't name the base.
- **The attack suite passes:** prompt-injection and exfiltration attacks that succeed against a stock Linux and MCP setup fail here.
- **Approvals stay rare:** once a project is trusted, a typical session needs at most one prompt, so people still read them.
- **Later:** 100 weekly users of the first public release.

## Lessons from those who tried

| Project | Lesson for us |
|---|---|
| **Android** | A new OS on the Linux kernel is a real OS. Its per-app UID and Binder IPC are the closest precedent for our security model. |
| **Fuchsia** | Capability-based design works technically; compatibility decides adoption. |
| **WinFS** | A universal structured data store at the core of an OS failed. Start the context store small. |
| **BeOS** | A queryable filesystem users loved did not save the OS. Experience alone is not enough. |
| **SerenityOS** | One person's passion can produce a full OS and a community. It also takes years. |
| **Omarchy** | Curating an existing base with a strong point of view can reach users in months. It already makes AI tools convenient; we must match that and differ on safety, context and design. |
