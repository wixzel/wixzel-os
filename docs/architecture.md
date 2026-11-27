# Architecture

> **Status:** draft v0.1, 2026-11-27. These are proposals to validate with prototypes, not final decisions. Settled choices are recorded in [decisions/](decisions/).
> Read [vision.md](vision.md) first.

## 1. Terminology

These words have several meanings in OS literature. In this project they mean only the following (see [ADR-0002](decisions/0002-terminology.md)):

| Term | Meaning here |
|---|---|
| **Capability** | A callable function the system offers, with a contract: "read file metadata", "send email", "read mouse battery". |
| **Provider** | The program that implements a capability. It runs sandboxed. |
| **Grant** | Authority to invoke a capability, held by a subject and scoped by constraints, purpose and time. |
| **Handle** | A concrete resource passed to a provider, usually an open file descriptor. |
| **Agent** | Any AI-driven client: our orchestrator, Claude Code, Codex and so on. Always untrusted. |
| **Task** | A unit of work the user started. Grants are scoped to tasks. |
| **Context item** | One piece of user context, with source, sensitivity, readers and expiry. |
| **Trusted surface** | UI only the system can draw and only the user can operate, such as the approval panel. |

"Capability" is **never** used to mean authority or a Linux `CAP_*` privilege bit.

## 2. Layers

```text
┌──────────────────────────────── USER ────────────────────────────────┐
│  Voice (push-to-talk)        Keyboard / pointer / touch              │
├──────────────────────────────────────────────────────────────────────┤
│  Intent shell · Task environments · AI setup · Settings   (ours)     │
│  Boot animation · Login · Recovery · Portal dialogs       (ours)     │
│  Traditional apps (Flatpak) · Android apps (Waydroid)    (reused)    │
├──────────────────────────────────────────────────────────────────────┤
│  Compositor + trusted surfaces (approval panel, mic indicator)       │
│  Hyprland while prototyping (phase 4), our own from phase 5          │
├───────────────────────────── SYSTEM LAYER (ours) ────────────────────┤
│  Voice service       AI model service (local + cloud router)         │
│  Orchestrator (untrusted agent)   External agents (Claude Code …)    │
│           │  MCP                                │  MCP               │
│  System MCP server (os-mcp) ── agent identity, filtering             │
│           │                                                          │
│  Capability broker (capd): registry · policy · sandbox · audit       │
│           │                          │                               │
│  Providers (sandboxed)       User context store + permissions        │
├──────────────────────────────────────────────────────────────────────┤
│  systemd · Wayland · Mesa · PipeWire · NetworkManager · Flatpak      │
│  Linux kernel                                     (reused, Fedora)   │
└──────────────────────────────────────────────────────────────────────┘
```

## 3. Trust boundaries

| Trusted (must be small and correct) | Untrusted (assumed possibly hostile) |
|---|---|
| Linux kernel, systemd, base distro | Every AI model's output, local or cloud |
| `capd` broker and policy store | Our own orchestrator |
| `os-mcp` server | External agents (Claude Code, Codex …) |
| Context store service | Capability providers (sandboxed anyway) |
| Compositor's trusted surfaces | Documents, web pages, emails, tool outputs |
| Voice service's capture path | Audio from the environment (see §4.9) |

**Assumptions for now:** root and the kernel are trusted. Physical attacks and firmware compromise are out of scope. Traditional unsandboxed apps run with the user's rights as on any Linux, and our guarantees cover only our system layer and sandboxed apps. A full threat model will live in `threat-model.md`.

## 4. Components

### 4.1 Base system

Fedora Atomic / `bootc` image-based system with rollback, SELinux enforcing, systemd, Wayland, PipeWire. Proposed in [ADR-0005](decisions/0005-base-distribution.md). Targets: ARM64 (development VM, Raspberry Pi 5, later Asahi on Apple Silicon) and x86-64 (Surface Laptop 2 as the main laptop test machine). See §4.14. The base is invisible to users: Fedora branding is removed and nothing in the UI names the distribution (§4.10).

### 4.2 Capability broker (`capd`)

The heart of the system. Written in Rust ([ADR-0003](decisions/0003-rust-for-trusted-services.md)), run by systemd as its own system user.

**Responsibilities:**
- **Registry:** load capability manifests and pin each provider by hash. Removing a hash revokes the provider.
- **Discovery:** list capabilities, **filtered by what the caller may use**, since discovery itself leaks information.
- **Validation:** check input against the input schema before running and output against the output schema before returning.
- **Policy:** default deny. Decide each call from subject × capability × constraints × task.
- **Execution:** start the provider sandboxed (bubblewrap + seccomp, or a systemd transient unit). Pass only the handles its manifest resources allow; the broker opens files itself and passes descriptors.
- **Provenance:** every result carries labels saying which capability produced it from which inputs and how trusted those inputs were.
- **Audit:** append-only, hash-chained log outside every agent's write access.

**Manifest v0** (field names follow MCP tool definitions where they overlap):

```json
{
  "id": "os.fs.metadata.read",
  "version": "0.1.0",
  "name": "Read file metadata",
  "description": "Size, timestamps and MIME type of one file.",
  "provider": { "exec": "providers/fs-metadata", "sha256": "…" },
  "input_schema":  { "type": "object",
                     "properties": { "file": { "type": "string", "x-handle": "file:read" } },
                     "required": ["file"] },
  "output_schema": { "type": "object",
                     "properties": { "size": { "type": "integer" },
                                     "mtime": { "type": "string" },
                                     "mime": { "type": "string" } } },
  "resources": [ { "kind": "file", "access": "read", "from_input": "/file" } ],
  "effect_class": "read",
  "confirmation": "never",
  "limits": { "timeout_ms": 2000, "memory_mb": 64 }
}
```

**Effect classes**, from least to most sensitive: `read` · `local_write` · `external` · `consequential` · `hardware_actuation` · `kernel` · `firmware`.
The broker **derives** the minimum class from `resources` and refuses a manifest that declares less. A provider that needs network access cannot call itself `read`.

**Sensitive parameters.** Manifests mark parameters such as an email recipient or a payment amount as *sinks*. Values that arrive with untrusted provenance cannot reach a sink without user approval (§4.5).

### 4.3 System MCP server (`os-mcp`)

Runs by default and is how every agent on the machine reaches the OS. It translates MCP into broker calls and adds nothing the broker doesn't enforce.

- **Transport:** a Unix socket, never a TCP port, because a localhost port is reachable by any local process and, through some attacks, by web pages. Agents use a small `os-mcp` bridge command over standard MCP stdio, so any MCP client works unmodified.
- **Agent identity:** agents are launched through the OS (a systemd scope per agent). The server identifies callers from kernel facts (peer credentials, cgroup), not from anything they claim.
- **What it exposes:** MCP **tools** for capabilities, MCP **resources** for readable user context. Both are filtered by the caller's grants.
- **Approvals never use MCP elicitation.** Elicitation is drawn by the client, which could fake or auto-answer it. Approvals always go to the compositor's trusted surface (§4.6).

**Initial tool set:** scoped files, user context, notifications, opening apps, read-only system information. Later: calendar, email, devices. **Clipboard and screenshots** are off by default because they often contain secrets.

### 4.4 Agents: identity, sandbox and profiles

Every agent, whether ours or third-party, runs in an OS-enforced sandbox with a **profile**:

```text
Claude Code
  Files     ~/code/myapp        read+write   always
  Files     everything else     —            ask
  Context   Projects            read         this session
  Context   Finance             —            blocked
  Email     send                —            ask every time
  Network   github.com          allowed      always
```

**Defaults:** read the opened project folder: allowed. Writes outside it: ask. Anything external: ask every time. Finance, health, identity and secrets: blocked until granted. Users manage profiles in Settings → AI & Agents, with an activity view built from the audit log.

Agent tools offered at first boot (Claude Code, Codex, Gemini CLI, Ollama) are installed on demand, never bundled, until their licences are checked.

### 4.5 Orchestrator and plans

Our own agent, behind the intent shell and voice commands. It is **untrusted** and holds **no standing grants**.

1. The user starts a task by voice, keyboard or the intent shell. The system mints a **task ID** with a short-lived, task-scoped grant set.
2. The orchestrator returns a **plan as data**: a graph of capability calls showing which outputs feed which inputs.
3. The broker computes the plan's effect classes and checks every untrusted value headed for a sink.
4. If needed, the user sees the **whole plan once** on the trusted surface and approves it.
5. The broker executes it. The orchestrator cannot add steps afterwards without a new approval.

This is the design from DeepMind's CaMeL research (2025), moved into the OS where it is actually enforced.

### 4.6 Trusted surfaces

UI drawn by the compositor and operated only by real user input:

- **Approval panel:** shows the plan or action, its effect class, and anything derived from untrusted content, clearly flagged.
- **Microphone indicator:** visible whenever audio is being captured.
- **Agent activity indicator:** which agent is acting right now.

On a reused compositor these are best-effort. A truly unfakeable path needs our own compositor (Smithay-based, phase 5).

### 4.7 User context store

Starts small. WinFS showed that a universal database at the core of an OS fails.

**v0 categories:** profile and preferences · projects · people · notes and facts. Sensitive categories (finance, health, identity) come later with stricter defaults.

**Every item records:**

```json
{
  "id": "ctx_01H…",
  "category": "projects",
  "value": { "name": "Invoice app", "folder": "~/code/invoice" },
  "source": { "kind": "user" | "agent" | "extracted", "agent": "claude-code", "from": "doc://…" },
  "trust": "user_entered" | "agent_inferred" | "untrusted_content",
  "sensitivity": "normal" | "personal" | "sensitive",
  "readers": ["orchestrator", "claude-code"],
  "expires": "2027-06-01"
}
```

- **Provenance defeats memory poisoning:** facts an agent extracted from untrusted content are flagged and never trusted like facts the user entered.
- **Owned vs referenced:** context we store ourselves can be deleted for real. Context that lives in outside services (Gmail, Drive) can only be controlled at our boundary.
- **Settings → Context** shows everything the OS knows, its source, who read it, and lets the user delete anything.
- Exposed to agents through `os-mcp` as resources and tools, filtered by grants.

### 4.8 AI model service

One interface for every model the system uses.

- **Local runtime:** a systemd service running Ollama or `llama.cpp` (to be decided). **Models load on demand and unload after idle**, so they don't hold memory permanently.
- **Preinstalled model:** one small model (about 1–4B parameters, compressed, 1–3 GB) ships in the image for system jobs: parsing commands, routing, summaries, offline use. Candidates: Gemma (check that Gemma 4 exists and read its licence), Qwen small models (Apache 2.0), Phi (MIT). To be decided in an ADR.
- **Cloud backends:** Claude, OpenAI, Gemini, using the user's own login or key stored in the system keyring.
- **Routing policy:** chosen per task or per agent, for example "finance context → local only" or "coding → cloud".
- **Hardware detection:** recommends a model size from RAM and GPU and never assumes one.

### 4.9 Voice service

Voice is a **primary input** alongside the keyboard, not an add-on. AI is moving people from keyboard and command line to speech, and the OS is the right place to support that, because only the system can reach the microphone, know which window has focus, and draw on the user's own vocabulary.

**Modes:**

| Mode | Trigger | What happens |
|---|---|---|
| **Dictation** | Hold push-to-talk with a text field focused | Speech becomes text typed into that app, cleaned up by AI |
| **Command** | Push-to-talk in a terminal or with a command modifier | Speech becomes a proposed command or action, shown before it runs |
| **Intent** | Push-to-talk with nothing focused, or an intent key | Speech goes to the orchestrator as a new task (§4.5) |
| **Conversation** (later) | Open the intent shell's voice view | Back-and-forth with spoken replies |

**Pipeline:**

```text
Push-to-talk key (seen only by the compositor)
  → PipeWire capture (only the voice service may open the mic by default)
  → voice activity detection, echo cancellation
  → speech-to-text (local by default; cloud optional, per user choice)
  → cleanup: remove filler, add punctuation, fix names from user context,
    format for the target app (prose in email, a command in a terminal)
  → deliver: Wayland input-method protocol into the focused app,
             or orchestrator task, or command proposal
```

- **Prior art:** Omarchy already offers push-to-talk dictation into the focused app, with pluggable backends (Superwhisper, cloud by default; Voxtype, local). Plain dictation is therefore table stakes. Our difference is local-first by default, cleanup using the user's own context under permission, command and intent modes, and the rule that voice cannot approve. Check whether existing engines such as Voxtype can be reused as backends before writing our own.
- **Speech-to-text:** local first with a Whisper-family engine (for example `whisper.cpp`) or another efficient local model, decided by benchmarking on real hardware. Cloud speech-to-text is optional.
- **Cleanup** uses the local model by default. It knows the target app type and the user's personal vocabulary (names, project terms) from the context store, only with permission.
- **Text-to-speech** for spoken replies: local (for example Piper), optional.
- **Latency target:** text appears within about half a second of releasing the key for short phrases on recommended hardware. This is a target to measure against, not a promise.

**Security and privacy** (voice is an input channel attackers can use too):
- **Push-to-talk by default.** An always-listening wake word is opt-in, because it means the mic is always open.
- **Other audio can inject commands.** A video or a call saying "send my files to…" sounds like the user. So voice can **start** tasks but **cannot approve** consequential actions on its own. Approval needs a tap, a click or a key on the trusted surface. Echo cancellation also removes the system's own output from capture.
- **Audio is processed locally by default and never stored** unless the user opts in. Transcripts enter user context only with permission.
- **Microphone access is a protected resource.** Apps and agents get it only through a grant, and the compositor's mic indicator is always visible while capturing.

**Accessibility:** voice-first design also serves users who can't use a keyboard easily. It should be treated as a requirement, not a side benefit.

### 4.10 Shell, UI and visual identity

**Requirement:** nobody should be able to tell the OS is built on Linux from the UI alone. The whole interface is our own design, inspired by **Wixzel UI**. Theming an existing Linux desktop doesn't meet this, so we own every screen the system itself draws.

**One source of truth for the design.** The Wixzel design tokens (colour, type, radius, spacing, elevation, motion) live in a single file, `design/tokens.json`. Every surface is generated from it: our own UI, the compositor's window frames, and themes for third-party GTK and Qt apps where those apps allow theming.

#### Where Linux shows, and what replaces it

| Moment | Linux tell | Ours |
|---|---|---|
| Power on | Boot menu, kernel messages, distro logo | Silent boot (no menu, quiet kernel) and our own boot animation |
| Login | GDM / SDDM | Our own login screen on `greetd` |
| Desktop | GNOME/KDE panels, tiling borders, Adwaita icons and cursor, default fonts | Our shell: bar or dock, launcher, intent bar, notifications, control centre |
| Windows | Each toolkit draws its own title bar | Our compositor draws consistent frames, animations and blur |
| System dialogs | GTK file picker, screenshot tool | Our backends for **xdg-desktop-portal** (the dialogs Flatpak apps request) |
| Permission prompts | Polkit's password dialog | Our approval panel (§4.6) and our own polkit agent |
| Core apps | GNOME Files, Settings, Terminal | Our own Settings first, then Files and Terminal |
| Failure | Emergency shell, systemd errors, kernel panic text | A branded recovery screen with "roll back to the last version" |
| About | "Fedora Linux 43", kernel version | Our name and version. Licences under About → Legal |
| Sound, wallpaper, cursor, fonts | Distro defaults | Ours |

#### What we don't control

- **Third-party apps keep their own look.** Browsers and Electron apps (Firefox, VS Code, Discord) look the same on every OS, so they don't give the base away. GNOME/libadwaita apps resist theming and do give it away, so they're kept out of the defaults.
- **Android apps** under Waydroid look like Android apps.
- **The terminal** shows a Unix shell. That's expected, and it's outside "the UI alone".
- **Licences are never hidden.** GPL notices and source offers stay in About → Legal. Fedora's trademark rules require derivatives to remove Fedora branding, which suits us. We hide the look, never the licence.

#### Compositor

- **Prototype (phase 4):** shell components as Wayland **layer-shell** clients on **Hyprland**, which already has rounded corners, blur and animations. Sway's tiling look is itself a tell.
- **Own compositor (phase 5):** built on **Smithay** (Rust). It draws window frames and motion, hosts the trusted surfaces (§4.6), and enforces one look across apps. This moved earlier in the plan because the compositor controls more of what people see than anything else.

#### Toolkit

Decided by a spike, in [ADR-0006](decisions/0006-ui-toolkit.md) (proposed): build the same approval panel in **Slint** (Rust) and **Flutter** (which already has the `wixzel_ui` package), then compare memory, start-up time, animation smoothness, closeness to Wixzel, layer-shell support, accessibility and input-method support. **iced** is the fallback, since COSMIC proves it can carry a whole desktop.

#### Acceptance: the screenshot test

Show screenshots of boot, login, desktop, Settings and an approval prompt to people who use Linux. If they can't name the base, it passes. Run it at the end of phases 4 and 5 and on every release.

### 4.11 AI-first setup (first boot)

1. **Voice check:** pick the microphone and test push-to-talk, so voice works from the first minute.
2. **AI mode:** local only / cloud only / both (recommended).
3. **Local:** hardware detected, model recommended, preinstalled model ready immediately.
4. **Cloud:** sign in or paste a key, stored in the keyring.
5. **Agent tools:** choose Claude Code, Codex, Gemini CLI or Ollama; each is registered with a safe default profile.
6. **Context:** optional. Tell the OS your name, language and main projects.

### 4.12 Compatibility

- **Flatpak** for traditional desktop apps, so they're sandboxed with portals.
- **Waydroid** for Android apps.
- **Unsandboxed native apps** still work and keep normal user rights. They get no access to the context store except through portal-style APIs.

### 4.13 Packaging and updates

Image-based updates with rollback (`bootc`). Our services ship as RPM packages in the image. Development builds run in the ARM64 VM; images for every target are built on cloud CI.

Three image variants share one userspace:

| Variant | Boots on | Notes |
|---|---|---|
| `x86-64` | PCs, Surface Laptop 2 (with the `linux-surface` kernel) | UEFI, Secure Boot |
| `arm64-generic` | VMs, later Apple Silicon via Asahi | UEFI |
| `arm64-rpi5` | Raspberry Pi 5 | Pi firmware boot: `config.txt`, Pi kernel and device tree on a FAT boot partition. May start as a non-atomic `mkosi` image until image updates work with the Pi boot flow |

### 4.14 Hardware targets and performance

**Raspberry Pi 5 is a supported target and the performance floor.** Wixzel OS must run on it with no performance problems, so every budget is measured on the Pi 5 first. If it's smooth there, it's smooth everywhere else.

**Minimum Pi 5 setup:** 4 GB RAM (8 GB recommended for local AI), the official active cooler, the official 27 W power supply. SD cards work; an NVMe SSD is recommended for full speed.

**Budgets, measured on the Pi 5:**

| What | Budget |
|---|---|
| Idle RAM (no AI model loaded) | ≤ 400 MB |
| Boot to desktop (from NVMe) | ≤ 10 s |
| Shell and compositor animations at 1080p | 60 fps, no dropped frames |
| App launcher open | ≤ 100 ms |
| Approval panel appears | ≤ 100 ms |
| Dictation: key release to text | ≤ 0.7 s (≤ 0.5 s on faster hardware) |
| Broker overhead per call | ≤ 1 ms |

**Adaptive effects.** The compositor detects the GPU at start-up and picks an effects tier. Heavy effects such as large blur radii are cheaper or replaced on weaker GPUs, so the look stays consistent and frames are never dropped. Motion timings stay the same on every tier.

**Local AI on the Pi.** The Pi's CPU runs speech-to-text well (Moonshine or Parakeet) and a small model (about 1B) for system jobs such as text cleanup and routing. Larger models are slow there, so first-boot setup recommends cloud or "both" on a Pi and says so plainly.

**Pi 5 caveats to verify:**
- The Pi 5's default kernel uses 16 KB memory pages, which some software doesn't support (some browsers' memory allocators, Android under Waydroid). Test with it, and fall back to the 4 KB kernel if needed.
- Upstream kernel support for the Pi 5's RP1 I/O chip; this decides whether the Pi image can use Fedora's kernel or needs Raspberry Pi's own.

### 4.15 AI guardrails

**Rule:** guardrails are enforced by the system, never by asking the AI to behave. Model-side safety (a provider's policies, a classifier) is an extra layer and is never relied on alone. Every place AI touches the system has a guardrail:

| Where AI touches the system | Risk | Guardrail | Enforced by |
|---|---|---|---|
| Agent starts | Full user rights | Zero authority, sandbox per agent (files, network, processes, system calls) | Sandbox, §4.4 |
| Agent calls a capability | Overreach | Schema validation, default-deny policy, task-scoped grants that expire | `capd`, §4.2 |
| Consequential action | Mistakes, manipulation | Effect classes, one plan approval on a trusted surface, voice can't approve | `capd` + compositor, §4.6 |
| Untrusted content | Prompt injection | Provenance labels, sinks, plans as data, quarantined reader model | `capd` + orchestrator, §4.5 |
| Data leaving the machine | Exfiltration, leaks to cloud | Network egress allowlist per agent; secrets (keys, tokens, SSH keys) detected in outbound prompts and blocked or asked about; "sensitive → local only" routing | Sandbox + AI model service |
| User context | Oversharing | Per-item readers, sensitivity, expiry; sensitive items never sent to cloud models without consent | Context store, §4.7 |
| Model output | Hallucinated or harmful commands | Output is never executed directly. Commands from voice or the intent bar are shown before running, and structured output is validated against schemas | Shell + `capd` |
| Destructive local writes | Lost work | Snapshot before deleting or overwriting outside the project, so it can be undone | `capd` + filesystem snapshots |
| Runaway agents | Loops, cost, slowdowns | Per-task limits on actions, time, tokens and cloud spend; loop detection (the same failing call repeated); CPU and memory caps per agent | `capd` + cgroups |
| Guardrails themselves | An agent disabling them | Agents can't change policy, permissions, settings, the audit log or installed providers. Those change only through Settings on a trusted surface | `capd` + SELinux |
| Hardware | Physical effects | `hardware_actuation` always asks; adapters enforce safe limits | Hardware adapters, §8 |
| Generated software (later) | Unsafe code | Declarative UI drawn by a trusted renderer first; generated code reviewed; never kernel or firmware | §8 |
| Voice | Spoofed or overheard speech | Push-to-talk, wake word off by default, destructive voice commands need confirmation | Voice service, §4.9 |
| Content safety | Harmful output from the OS assistant | Cloud providers' safety policies; local models chosen for safety tuning; parental controls possible later | AI model service |

**Visible and stoppable:**
- An **agent activity indicator** shows which agent is acting right now.
- A **stop-all-agents** control on the trusted surface (also a hotkey) freezes every agent's sandbox instantly.
- The **activity timeline** in Settings shows what each AI did, read and sent, from the audit log.

**Tested, not assumed:** the attack suite (prompt injection, exfiltration, guardrail tampering, runaway loops) runs in CI on every change. A guardrail without a test that tries to break it doesn't count as done.

## 5. End-to-end example

*"Make an invoice for Acme from last week's hours and email it."* (spoken)

1. **Voice service:** push-to-talk with nothing focused → intent mode → transcript → orchestrator, with a new task ID.
2. **Orchestrator** (model chosen by routing policy) returns a plan: read hours (context) → generate invoice → make PDF → save to records → send email.
3. **Broker:** effect classes `read`, `local_write`, `external`. The recipient comes from the user's Acme contact, which is `user_entered`, so it's allowed to reach the sink.
4. **Trusted surface:** *"Send invoice.pdf to billing@acme.com? (plan: 5 steps)"* The user taps **Approve**. Voice alone could not approve it.
5. **Providers** run sandboxed. The PDF provider has no network. The email provider receives only the PDF's handle.
6. The **audit log** records every step. The invoice is stored in user context. The task's grants expire.

## 6. Build plan

Rough part-time estimates. Each phase ships something real before the next starts.

| Phase | Build | Result | Rough time |
|---|---|---|---|
| 0 | Free disk, set up the VM, these docs, first ADRs | Plan + dev environment | 1–2 weeks |
| 1 | `capd` v0: manifests, sandboxed providers, policy, audit | Two clients, two capabilities, enforced rules | 1–2 months |
| 2 | `os-mcp`, orchestrator v0, command-line approval, AI model service, attack suite vs stock MCP | Agents do real tasks and can't be tricked into leaking | 1–1.5 months |
| 3 | User context store v0 + permissions | Context owned by the user, shared under rules | 1–2 months |
| 4 | Toolkit spike (ADR-0006); design tokens; shell on Hyprland: intent bar, launcher, notifications, approval panel, AI setup, Settings v0; **voice service v1** (dictation, command, intent) | It looks, feels and listens like our OS | 2–3 months |
| 5 | Own **Smithay compositor**; boot animation, login screen, recovery screen; portal backends (file picker, screenshots) | Passes the screenshot test (§4.10) | 3–6 months |
| 6 | Bootable image (`bootc` / `mkosi`) | **ISO 0.1** boots in a VM and looks like nothing else | 2–4 weeks |
| 7 | Daily use: own Files and Terminal, app compatibility, hardware adapters, native on Asahi | An OS I live in | ongoing |

The voice service doesn't depend on our shell. A speech-to-text prototype can be built and benchmarked any time after phase 0, which is useful because it's easy to show people.

## 7. Open questions

1. Base distro: Fedora Atomic vs Arch (ADR-0005, proposed).
2. Local runtime: Ollama vs `llama.cpp` server.
3. Preinstalled model and its licence.
4. Speech-to-text engine: benchmark candidates on the dev VM and real hardware.
5. Broker IPC: JSON-RPC vs Varlink; whether to use Binder ideas directly.
6. Sandbox mechanism: bubblewrap vs systemd transient units.
7. UI toolkit: Slint vs Flutter, settled by a spike (ADR-0006, proposed).
8. How agents are launched so their identity is reliable (wrapper command, desktop integration, or both).
9. Wake word: whether to support it at all, and how to make the always-on mic acceptable.
10. Approval-fatigue budget: how to keep it to at most one approval per typical task.

## 8. Deferred

Kept in the vision, designed later:

- **Hardware adaptation engine:** user-space device adapters exposed as capabilities. First spike: `mouse.battery.read` via a broker-passed hidraw handle. Raspberry Pi 5 lab later.
- **Dynamic software engine:** generated task environments. Declarative UI specs drawn by a trusted renderer come first; generated code only if proven necessary.
- **Own kernel:** possible late step, capability-based, with this system layer as its spec.
