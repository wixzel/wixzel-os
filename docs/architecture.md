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

**Assumptions for now:** root and the kernel are trusted. Physical attacks and firmware compromise are out of scope. Traditional unsandboxed apps run with the user's rights as on any Linux, and our guarantees cover only our system layer and sandboxed apps. The threat model is in [threat-model.md](threat-model.md).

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
- **Agent identity:** agents are launched through the OS, and each agent task reaches `capd` through its own socket, the only one inside its sandbox, so the socket a call arrives on says which agent made it. Peer credentials are checked too; nothing the agent claims counts ([ADR-0011](decisions/0011-agent-identity.md)).
- **What it exposes:** MCP **tools** for capabilities, MCP **resources** for readable user context. Both are filtered by the caller's grants.
- **Approvals never use MCP elicitation.** Elicitation is drawn by the client, which could fake or auto-answer it. Approvals always go to the compositor's trusted surface (§4.6).

**Gateway for third-party MCP servers.** Today agents connect to MCP servers (GitHub, Slack, databases …) directly, and those servers run with the user's full rights. On Wixzel OS, third-party MCP servers are installed behind `os-mcp`: each runs sandboxed as a provider, its tools are offered only to agents allowed to use them, and every call goes through `capd` with the same effect classes, provenance, approvals and audit as our own capabilities. Their self-declared annotations ("read-only") are recorded but never trusted.

**Where `os-mcp` sits in the guardrails.** `os-mcp` is the front door where agents ask; `capd` is where the system decides; the sandbox makes sure agents can't go around both with their own built-in tools (§4.15).

**Initial tool set:** scoped files, user context, notifications, opening apps, read-only system information. Later: calendar, email, devices. **Clipboard and screenshots** are off by default because they often contain secrets.

### 4.4 Agents: identity, sandbox and profiles

**Goal: security and freedom at the same time.** Agents should feel *less* restricted than on other OSs. The system protects what matters, so agents can safely run in their auto-approve modes. Everything else is a permission the user can grant easily and see and revoke at any time (§4.16).

**Sandbox** (mechanism in [ADR-0009](decisions/0009-agent-sandbox.md), proposed): each agent runs in its own systemd scope (CPU and memory caps) with its own `capd` socket (identity, ADR-0011), a bubblewrap filesystem view, its own process namespace, a seccomp filter, `no-new-privileges`, an SELinux label, and network traffic through an egress filter. The `os-mcp` socket is its only way to reach OS capabilities. When the task ends, the scope is stopped and its grants expire.

**Signing in to an account** (agents plan M4, 2026-11-29) is the one exception, and only for a sign-in run (`wx agent account ID sign-in NAME`, with no `os-mcp`): the run gets a socket to `wx run` and an `xdg-open` that uses it. `wx run` opens a page only if it's https on a host in the agent's own profile, at most four per run, in a private Chromium window with a throwaway profile, and joins the page's redirect back (`localhost:PORT`, port 1024 or higher, only while that port is free on the machine) to the agent's own listener inside. Ordinary runs have no way to open a browser (attack test `an_ordinary_run_has_no_way_to_open_a_browser`).

**Permission levels,** chosen per agent and per project:

| Level | For | What it means |
|---|---|---|
| **Strict** | Sensitive work | Project folder only. Every new folder, host or capability is asked about |
| **Balanced** (default) | Everyday use | The developer defaults below; anything beyond them is asked about once and remembered |
| **Full access** | When you want no limits | Behaves like other OSs, except that an agent never holds unfenced root ([ADR-0012](decisions/0012-agents-and-root.md)). A visible indicator shows it's on, and the audit log still records everything |

**Balanced developer defaults:**

| | Default |
|---|---|
| Project folder | Read and write, after a one-time "Trust Claude Code with ~/code/app?" |
| Rest of the home folder | Readable, except protected locations |
| Protected locations | Never visible: `~/.ssh`, keyrings, password managers, browser profiles, cloud credentials (`~/.aws`, `~/.config/gcloud`, …), other apps' private data. The `ssh-agent` socket isn't passed in |
| Toolchains, compilers, package caches | Available as normal |
| Installing packages | Freely, inside the agent's own dev container (`sudo dnf install` works there without touching the system) |
| Network | Model APIs and a visible, editable list of common developer hosts (package registries, GitHub, docs sites). New hosts are asked about once |
| Consequential actions (`git push`, send, delete outside the project) | One approval on the trusted panel, with "Always for this project" available |
| Context | Projects readable; finance, health and identity blocked until granted |

**Agent-friendly refusals.** When an agent hits something outside its permissions, it gets a clear, structured error ("not permitted, request it via os-mcp") instead of a silent failure, so it asks instead of flailing.

**Friction budget:** after a project is trusted, a typical session should need at most one prompt. It's measured in testing like the speed budgets.

Agent tools offered at first boot (Claude Code, Codex, Gemini CLI, Ollama) are installed on demand, never bundled, until their licences are checked.

### 4.5 Orchestrator and plans

Our own agent, behind the intent shell and voice commands. It is **untrusted** and holds **no standing grants**.

1. The user starts a task by voice, keyboard or the intent shell. The system mints a **task ID** with a short-lived, task-scoped grant set.
2. The orchestrator returns a **plan as data**: a graph of capability calls showing which outputs feed which inputs.
3. The broker computes the plan's effect classes and checks every untrusted value headed for a sink.
4. If needed, the user sees the **whole plan once** on the trusted surface and approves it.
5. The broker executes it. The orchestrator cannot add steps afterwards without a new approval.

This is the design from DeepMind's CaMeL research (2025), moved into the OS where it is actually enforced.

**How the orchestrator gets to a plan** ([ADR-0023](decisions/0023-the-ask-bar-decides-before-it-plans.md)): first a fixed table of direct commands (no model), then a decision model that picks the action and its listed inputs (Jev on OpenRouter, or a local server answering its API), and only then the LLM, for multi-step requests and inputs no list covers. Each way ends in the same plan as data for the broker.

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

One interface, a Rust service, for every model the system uses, local or cloud. Decisions in [ADR-0010](decisions/0010-local-ai.md) (proposed).

**Local engine: `llama.cpp` server**, managed by the model service.
- **Load on demand, unload when idle** (a few minutes) or immediately under memory pressure. On the Pi 5, one model is loaded at a time.
- **Common APIs:** OpenAI-compatible and Ollama-compatible, so tools that expect Ollama at `localhost:11434` work unchanged.
- **Per-agent access:** inside each agent's sandbox, `localhost:11434` leads to the model service, which identifies the agent and applies its permissions and limits. Nothing listens on a real network port.
- Ollama itself is available in the Store for those who want it.

**Models by hardware** (recommended at first boot, never assumed):

| Device | Default local model | Notes |
|---|---|---|
| Raspberry Pi 5 (8 GB) | Gemma 4 E2B, quantised | Fine for system jobs; slow for long chats |
| Surface Laptop 2 | Gemma 4 E2B, or E4B with 16 GB | |
| 16 GB+ or a capable GPU | Gemma 4 E4B, larger from the Store | The 26B MoE needs much more memory |

**Preinstalled: Gemma 4 E2B** (Apache-2.0, released April 2026), quantised, in the image, so local AI works offline from first boot. Candidates to benchmark against it: Qwen small models (Apache-2.0) and Phi mini (MIT). More models come from the Wixzel Store, verified by hash, with licences shown. A small separate embedding model powers search by meaning.

**What local models do:** small, private, fast jobs.
- Turning intent-bar and voice requests into plans.
- Cleaning up dictation with the user's vocabulary.
- **The quarantined reader** (§4.5): reading untrusted emails and web pages locally and returning only labelled values, so untrusted content never needs to reach the cloud.
- Summaries (notifications, documents, the activity timeline).
- Explaining commands, errors and settings.
- Search by meaning across the user's files.
- The offline assistant.

Heavy work (coding agents, long reasoning) goes to cloud models by default.

**Cloud backends:** Claude, OpenAI, Gemini, using the user's own login or key stored in the system keyring.

**Routing policy:**

| Rule | Example |
|---|---|
| Sensitive context → local only | Finance, health, identity and secrets never reach a cloud model |
| Offline → local | Automatic |
| Untrusted content → local reader | Emails and web pages |
| Heavy tasks → cloud, if allowed | Coding, long documents |
| User override | "Always local" per agent or per task, in Settings |

**Voice:** Gemma 4's small models accept audio input natively. Benchmark one-model speech-to-text-plus-cleanup against a dedicated speech model (Parakeet, Moonshine) followed by Gemma cleanup; the dedicated model is expected to stay faster for instant dictation.

**Guardrails:** models come only from verified sources and are checked by hash, since a tampered model could carry hidden behaviour. Model output is never trusted or executed directly (§4.15). Each loaded model has memory and CPU caps, so it never makes the system stutter.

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

**Requirement:** nobody should be able to tell the OS is built on Linux from the UI alone. The whole interface is our own design, inspired by **Wixzel UI**. Theming an existing Linux desktop doesn't meet this, so we own every screen the system itself draws. The look is **Frost** ([ADR-0016](decisions/0016-frost-design-system.md)): frosted window frames made from a blurred wallpaper texture, one glass bar with Ask, and drawn colour icons.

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

**Slint** (Rust), in [ADR-0006](decisions/0006-ui-toolkit.md) (accepted): a small runtime for the Pi's memory budget, and the same language as the rest of the system layer. It was chosen over Flutter (which has the `wixzel_ui` package) without building both; a feasibility check in M4 §A tests layer-shell support, accessibility, input methods, memory and 60 fps on the Pi 5. **iced** is the fallback, since COSMIC proves it can carry a whole desktop.

#### Acceptance: the screenshot test

Show screenshots of boot, login, desktop, Settings and an approval prompt to people who use Linux. If they can't name the base, it passes. Run it at the end of phases 4 and 5 and on every release.

### 4.11 AI-first setup (first boot)

1. **Voice check:** pick the microphone and test push-to-talk, so voice works from the first minute.
2. **AI mode:** local only / cloud only / both (recommended).
3. **Local:** hardware detected, model recommended, preinstalled model ready immediately.
4. **Cloud:** sign in or paste a key, stored in the keyring.
5. **Agent tools:** choose Claude Code, Codex, Gemini CLI or Ollama; each is registered with a safe default profile.
6. **Browser:** choose Chromium, Firefox or Zen (§4.18).
7. **Context:** optional. Tell the OS your name, language and main projects.

### 4.12 Compatibility

- **Flatpak** for traditional desktop apps, so they're sandboxed with portals, installed through the Wixzel Store (§4.13).
- **Waydroid** for Android apps.
- **Unsandboxed native apps** still work and keep normal user rights. They get no access to the context store except through portal-style APIs.

### 4.13 Software, packages and updates

The model is the same as on macOS or a phone: **the system can't break, apps are independent of it, and updates happen quietly.** There are four layers.

**1. System: the OS image.**
- The whole OS is one image, built by our CI and signed (sigstore/cosign). Devices verify the signature before installing.
- Image-based updates with rollback (`bootc`). Our services ship as RPM packages inside the image.
- Updates download in the background, fetching only the layers that changed, and respect metered networks and battery.
- They apply on the next restart, or at a time the user picks ("Update tonight"). Nothing changes while the user is working.
- **Automatic rollback:** if the new image fails its boot health checks, the device returns to the previous one by itself. **Manual rollback** is one click in Settings.
- Channels: Stable, Beta, Dev. Changelogs are in plain words, not package lists.
- Rebasing onto each new Fedora release is just another Wixzel update. Users never see `dnf` or Fedora.
- **Firmware** (laptop UEFI, the Pi's bootloader EEPROM) updates through `fwupd` or the Pi's own tool, always with an approval (effect class `firmware`).

**2. Apps: the Wixzel Store.**
- Our own UI (GNOME Software would give the base away).
- One store for everything:
  - regular apps
  - AI-built apps (§4.17)
  - agents
  - MCP servers (§4.3)
  - local AI models (§4.8)
  - capability providers
- Regular apps are **Flatpaks** (Flathub plus a Wixzel remote): sandboxed, portal-based, updated in the background, independent of the base.
- **Until the Wixzel Store exists (v0, Aqeel 2026-11-29):** every image has Flatpak with Flathub, added system-wide on the first boot with a network (`wixzel-flathub.timer`, which tries each minute and never shows as failed while offline). The first Store window, `wx-store` (docs/milestones/m4-store.md, approved 2026-11-29), browses and searches Flathub, shows each app's page and installs, updates and removes apps for the user with no password. Apps can still be installed with `flatpak install flathub <app>` in the terminal, or by asking an agent. Installed apps show up in Home and the dock like any other, because the shell's app index reads Flatpak's exports.
- Permissions are shown at install in plain words. If an update asks for more, the user is asked again.
- Trust labels: verified developer, unverified, made by AI on this device.

**3. Developer and command-line tools.**
- Per-project **dev containers** (Distrobox/Toolbx) where `dnf`, `apt` and `sudo` work normally without touching the system.
- **Homebrew** for command-line tools in the home folder, as Bluefin and Bazzite do on image-based Fedora.
- **`mise`** for language runtimes.
- The **`wx`** command for terminal users: `wx install`, `wx update`, `wx rollback`, `wx apps`.
- Layering packages into the system image is possible but discouraged, kept for rare cases such as a special driver.

**4. Agents and software.**
- Inside its dev container, an agent installs packages freely.
- Installing an app on the system is `consequential`: one approval.
- Agents, MCP servers and providers are pinned by hash. A new version that asks for more permissions is asked about again.
- Local models are downloaded, verified and updated by the AI model service.

**Pi 5 and SD cards:** two images (current and previous) fit easily in 128 GB, and updates are written once in the background to limit SD wear. Until the Pi image is bootc ([ADR-0021](decisions/0021-bootc-on-the-pi.md)), the Pi gets signed package updates instead ([ADR-0026](decisions/0026-signed-updates-for-the-pi.md), interim): our packages, verified against a key in the image, installed on the next restart, with the previous set kept to go back to.

**Builds:** development builds run in the ARM64 VM; images for every target are built on cloud CI.

Three image variants share one userspace:

| Variant | Boots on | Notes |
|---|---|---|
| `x86-64` | PCs, Surface Laptop 2 (with the `linux-surface` kernel) | UEFI, Secure Boot |
| `arm64-generic` | VMs, later Apple Silicon via Asahi | UEFI |
| `arm64-rpi5` | Raspberry Pi 5 | Pi firmware boot: `config.txt`, Pi kernel and device tree on a FAT boot partition. May start as a non-atomic `mkosi` image until image updates work with the Pi boot flow |

### 4.14 Hardware targets and performance

**Raspberry Pi 5 is a supported target and the performance floor.** Wixzel OS must run on it with no performance problems, so every budget is measured on the Pi 5 first. If it's smooth there, it's smooth everywhere else.

**Minimum Pi 5 setup:** 4 GB RAM (8 GB recommended for local AI), the official active cooler, the official 27 W power supply. SD cards work; an NVMe SSD is recommended for full speed.

**SD cards are a first-class case,** because most Pi owners use one. They are slow at random reads and wear out with writes, so the system keeps writes low: logs are kept mostly in memory with small persistent limits, swap is compressed RAM (zram) and never the card, caches and model files are written once and read many times, and the audit log batches its writes. Apps and models load from a compact, compressed image to cut read time.

**Budgets, measured on the Pi 5:**

| What | Budget |
|---|---|
| Idle RAM (no AI model loaded) | ≤ 400 MB |
| Boot to desktop | ≤ 10 s from NVMe, ≤ 20 s from a good (A2-rated) SD card |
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
| Guardrails themselves | An agent disabling them | Agents can't change policy, permissions and grants, agents, AI models and keys, accounts, updates, the audit log, Context or installed providers. Those change only through Settings on a trusted surface. Everyday settings (sound, appearance, Wi-Fi, Bluetooth, default apps, voice) are ordinary granted capabilities, with no Wi-Fi password through an agent ([ADR-0020](decisions/0020-everyday-settings-for-agents.md), proposed) | `capd` + SELinux |
| Root | An agent with root switches everything off | Agents never hold unfenced root: system changes through approved capabilities; root commands approved one at a time or in a time-limited session, fenced by SELinux away from the guardrails and secrets ([ADR-0012](decisions/0012-agents-and-root.md)) | `capd` + SELinux |
| Hardware | Physical effects | `hardware_actuation` always asks; adapters enforce safe limits | Hardware adapters, §8 |
| AI-built apps (Claude's installed apps, Wixzel apps) | Untrusted code | Sandboxed, permissions from a manifest shown at install, access only through portals and capabilities, memory cap per app | App runtime, §4.17 |
| Third-party MCP servers | Full user rights, unreviewed tools | Run sandboxed behind the `os-mcp` gateway, under the same policy | `os-mcp` + `capd`, §4.3 |
| Generated software (later) | Unsafe code | Declarative UI drawn by a trusted renderer first; generated code reviewed; never kernel or firmware | §8 |
| Voice | Spoofed or overheard speech | Push-to-talk, wake word off by default, destructive voice commands need confirmation | Voice service, §4.9 |
| Content safety | Harmful output from the OS assistant | Cloud providers' safety policies; local models chosen for safety tuning; parental controls possible later | AI model service |

**Visible and stoppable:**
- An **agent activity indicator** shows which agent is acting right now.
- A **stop-all-agents** control on the trusted surface (also a hotkey) freezes every agent's sandbox instantly.
- The **activity timeline** in Settings shows what each AI did, read and sent, from the audit log.

**Tested, not assumed:** the attack suite (prompt injection, exfiltration, guardrail tampering, runaway loops) runs in CI on every change. A guardrail without a test that tries to break it doesn't count as done.

### 4.16 Permissions: control and transparency

The balance comes from three things together: **ask at the moment of need, make granting effortless, keep every permission visible and reversible.**

**Asking.** When an agent needs something beyond its permissions, a prompt appears then, never as a batch upfront:

```text
┌───────────────────────────────────────────────────┐
│  Claude Code wants to connect to registry.npmjs.org│
│  To install packages for ~/code/app                │
│                                                    │
│  [Allow once]  [Allow for this project]  [Always]  │
│                                     [Don't allow]  │
└───────────────────────────────────────────────────┘
```

- Who, what and why, in plain words. The "why" is the agent's stated reason; if it came from untrusted content, it's flagged.
- Choices: once, for this task, for this project, always for this agent, or don't allow. Choices are remembered, and a whole plan is asked about once.
- **Everyday access** (a folder, a host) uses a small, non-blocking prompt. **Consequential actions** use the dimmed trusted approval panel (§4.6).

**Control.** Settings → Privacy & AI shows every permission:

- **By agent:** each folder, host, capability and context category, with when it was granted and when it was last used.
- **By resource:** "Who can access Documents?"
- One-click revoke, effective immediately. Any default can be made stricter or freer.
- **Unused permissions expire** (default 30 days), with a notice and one-click restore.

**Transparency.**

- A live indicator shows which agent is acting now. Tapping it shows what it's doing.
- The activity timeline shows what each AI read, changed, sent and was refused, in plain language, built from the audit log.
- Refusals are visible ("Blocked: Claude Code tried to read ~/.ssh"), so the protection is seen working.

**Secrets are never offered in a prompt.** A prompt can be triggered by a manipulated agent and is easy to click through. Access to protected locations can still be granted, but only in Settings, deliberately and with a clear warning.

### 4.17 AI-built apps

AI-built apps are first-class: they install, appear in the launcher and behave like any other app. Their code is untrusted, whoever generated it.

**Vendor platforms (for example Claude's installed artifact apps).** As of late 2026, "Install as app" exists in Claude Desktop for Mac and Windows only (beta since 24 Nov 2026), and Claude Desktop for Linux is an official beta packaged for Ubuntu and Debian. Wixzel OS's side:

- Run Claude Desktop sandboxed as an agent, in a Debian container (Distrobox) until a Fedora or Flatpak package exists ([ADR-0005](decisions/0005-base-distribution.md)).
- Full XDG desktop integration: installed apps (most likely `.desktop` entries and icons) are first-class in our launcher.
- Map vendor permission levels onto our grants: global shortcuts through the GlobalShortcuts portal; always-on-top through a permissioned request to our compositor, since Wayland has no standard protocol for it.
- Test every Claude Desktop release and publish the results on a compatibility page.

"100% compatible" depends partly on vendors shipping Linux support. What we control is being the best Linux target the day they do.

**Wixzel apps.** "Make me an app that tracks my invoices" → the OS builds and installs it.

- An app is a web bundle (HTML/JS) plus a manifest listing what it needs (files, notifications, AI, network).
- It runs in one shared, lightweight web runtime, sandboxed, with its own icon and window. The shared runtime keeps memory within the Pi 5 budget, and each app has its own memory cap.
- Its AI calls go through the AI model service (local or cloud), under all the guardrails.
- Its permissions are shown once at install in plain words, then managed like any other (§4.16).
- This brings part of the dynamic software engine (§8) forward as the AI-first core.

### 4.18 Default apps and services

**Rules for defaults:**
1. Everything visible by default is built by Wixzel in the Wixzel design, or a third-party app that doesn't look like Linux.
2. No GNOME or KDE apps (§4.10).
3. Nothing heavy runs unless it's used; everything fits the Pi 5 budget (§4.14).
4. No Python in system services (vision principle 13).
5. AI agents are offered, never bundled, until their licences are checked.

**Built by Wixzel** (Rust + Slint, Wixzel design):

| App | What it is | When |
|---|---|---|
| Shell | Launcher and intent bar, dock or bar, notifications, control centre, lock screen | v0.1 |
| Login, boot animation, recovery screen | Our own, so Linux never shows | v1.0 (phase 5) |
| Settings | Includes Privacy & AI (§4.16), updates and rollback, default apps, devices | v0.1 |
| Wixzel Store | Apps, AI apps, agents, MCP servers, models (§4.13) | v0.1 |
| Voice | Hotkey dictation everywhere, plus a small panel for modes and vocabulary (§4.9) | v0.1 |
| Terminal | Wixzel UI around `alacritty_terminal`, the terminal core Zed also uses, with natural-language commands (§4.19) | v0.1 |
| System monitor | CPU, memory, battery, and what each AI agent is using | v0.1 |
| Files | File manager, sharing code with the system file picker | v1.0 |
| Screenshot and screen recording | Also the portal backend for apps that request them | v1.0 |
| Image viewer, Notes, Calculator | Small and consistent | after v1.0 |

**Third-party, preinstalled (Flatpak):**
- **One browser** (see below).
- **mpv** for video and music. It's very light, decodes well on the Pi's GPU, and has almost no UI of its own, so a Wixzel control bar fits on top.

PDFs and images open in the browser until Wixzel's own viewers exist.

**Browser: the user chooses at first boot.** One setup screen offers **Chromium** (fastest, works with every site), **Firefox** (private by design, independent engine) and **Zen** (calm, modern design, built on Firefox), with "Recommended for this device" from benchmarks.
- The image ships one of them so setup works offline; the default is picked by a benchmark on the Pi 5 (from the SD card). The benchmark measures start-up, memory with five tabs, scrolling, 1080p hardware video decoding, and compatibility with the Pi 5's 16 KB page kernel.
- If the user picks another, it downloads during setup and the bundled one is removed unless they keep it. Offline, the bundled browser is used and the choice is offered again later.
- The choice becomes the system default for links and files. Settings → Default apps changes it any time, and all three stay in the Store.
- To check: Zen's ARM64 Linux builds (offered on x86 only until a good one exists), and each project's trademark rules for the choice screen. We ship official Flathub builds unmodified.
- Later: bookmark and password import, and possibly a Wixzel browser on a proven engine, where browsing becomes a capability with provenance (pages marked untrusted for agents).

**Offered at first boot, installed only if chosen:** AI agents (Claude Code, Claude Desktop, Codex, Gemini CLI), code editors (VS Code, Zed), Android apps (Waydroid), LibreOffice.

**Not included:** GNOME/KDE apps, games, demo content, telemetry, anything that runs in the background without a reason.

**Services that are always running:**

| Service | Job | Notes |
|---|---|---|
| systemd, journald | Boot, services, logs | Logs mostly in memory (SD-friendly) |
| Compositor | Windows, animations, trusted surfaces | Hyprland now, Smithay later |
| Shell | Bar, launcher, notifications | |
| PipeWire + WirePlumber | Audio, microphone, screen sharing | |
| NetworkManager with `iwd` | Networking | `iwd` is lighter than `wpa_supplicant` |
| `capd` | Capability broker | |
| Voice service | Waits for the hotkey | Speech model memory-mapped and loaded as the key goes down |
| `systemd-oomd`, zram | Low-memory protection, compressed swap | |
| nftables | Firewall | Static rules; not firewalld (Python) |

**Started on demand** (socket- or bus-activated, so nothing is spent until used): `os-mcp`, the context store, the AI model service, xdg-desktop-portal with Wixzel backends, updates (`bootc` and Flatpak, on a schedule), `fwupd`, BlueZ (only with Bluetooth hardware), CUPS (only when printing), UPower and power-profiles-daemon on laptops (not `tuned`, which is Python).

**Off by default, switchable in Settings:** SSH server, remote desktop, network discovery (Avahi), location services, the voice wake word.

**Removed from the Fedora base:** `firewalld`, `tuned`, `abrt`, PackageKit, GNOME Software.

### 4.19 Natural-language commands in the terminal

In the Wixzel Terminal, the user can type or say what they want in plain English, and the terminal turns it into a command, powered by the local model (§4.8).

**Typed.** If the input is a valid command, it runs as usual. If it reads as English, or starts with `?`, it's treated as a request:

```text
~/code/app ❯ show the five biggest files in this folder
  du -ah . | sort -rh | head -n 5
  Lists every file with its size, sorts largest first, shows the top five.   [safe]
  ⏎ run   ⇥ edit   esc cancel
```

**Spoken.** Holding the voice hotkey while the terminal is focused switches the voice service to command mode (§4.9); the transcript becomes a request in the same way.

**How it works:**
1. The request goes to the local model with context: current folder, shell, OS, installed tools, recent commands and the last error. Never secrets or environment values.
2. The model proposes a command, or a short plan of several commands, with a one-line explanation.
3. A **deterministic risk check** parses the command (a reader of `sh` syntax, never the model) and labels it. It's [`crates/cmd-risk`](../crates/cmd-risk) (`wx_cmd_risk`), built 2026-11-30 for the ask bar (ADR-0025). It reads quotes, escapes, separators, substitutions, redirections and globs as `sh -c` would, then works conservatively. A command it doesn't know is Risky, as is anything it can't read. Tools that can both read and change (`git`, `curl`, `sed`, `systemctl`, `nmcli`…) are judged by allow-list. Changes that touch devices, the system, login files, `~/.config`, `~/.local` or keys are Risky. Its attack test is `attack-suite/tests/command_risk.rs`. The labels:

| Label | Examples | What happens |
|---|---|---|
| **Safe** (read-only) | `ls`, `du`, `find`, `grep`, `git status`, `cat` on ordinary files | Shown; runs on Enter. Optional setting: run safe commands automatically |
| **Changes files** | `mv`, `cp` over existing files, `sed -i`, `git commit` | Shown with what changes; runs on Enter |
| **Risky** | `rm -r`, `chmod -R`, `dd`, `sudo`, `git push --force`, piping a download into a shell, uploads | Highlighted with a plain warning; needs an explicit confirm. Destructive file operations are snapshotted first so they can be undone |

4. A multi-command plan is shown together, confirmed once, and runs step by step, stopping at the first error.

**When a command fails,** the terminal offers "Explain" and "Fix", using the same model.

**Guardrails:**
- Model output is never executed without being shown (§4.15). Only the deterministic "safe" class can auto-run, and only if the user turns that on.
- Commands run with the user's own terminal rights, because the user confirms them. The terminal is the user's tool, not an agent.
- If a request draws on untrusted content ("run the install command from this README"), the proposed command is flagged with where it came from.
- Local by default. Hard requests can go to a cloud model only if the user allows it, with the outbound secret scan applied.

**Speed:** the model is preloaded as soon as the input looks like English, and suggestions stream in. Budget: first suggestion within 1 s on the Surface, within 2 s on the Pi 5 (to be confirmed by the ADR-0010 benchmark).

**Elsewhere:** the same feature is available in any terminal as `wx do "show the five biggest files"`, and in the intent bar for tasks beyond the shell.

**In the ask bar (ADR-0025, built 2026-11-30, not yet tried on the Pi):** the bar offers a command only when no capability fits. The plan model answers `{"steps": []}` or a plan that can't run, and a second model call proposes one command. The bar shows the command, what it does and the label above. It runs nothing by itself, not even a Safe command. Run in Terminal opens a foot window from home that shows the command and runs it as `sh -c` with the user's rights. Risky takes a second, separate press, and voice can't run a command at all. The Terminal's own typed requests above are still to build.

## 5. End-to-end examples

### 5.1 A consequential task: sending an invoice

*"Make an invoice for Acme from last week's hours and email it."* (spoken)

1. **Voice service:** push-to-talk with nothing focused → intent mode → transcript → orchestrator, with a new task ID.
2. **Orchestrator** (model chosen by routing policy) returns a plan: read hours (context) → generate invoice → make PDF → save to records → send email.
3. **Broker:** effect classes `read`, `local_write`, `external`. The recipient comes from the user's Acme contact, which is `user_entered`, so it's allowed to reach the sink.
4. **Trusted surface:** *"Send invoice.pdf to billing@acme.com? (plan: 5 steps)"* The user taps **Approve**. Voice alone could not approve it.
5. **Providers** run sandboxed. The PDF provider has no network. The email provider receives only the PDF's handle.
6. The **audit log** records every step. The invoice is stored in user context. The task's grants expire.


### 5.2 A small everyday task: voice to an `os-mcp` tool

*"Create a folder in my name on the desktop."* (spoken)

The local model never connects to `os-mcp` itself. The **orchestrator** runs the conversation with the model and is the MCP client, so the model only proposes tool calls and the system decides.

```text
1. Hotkey + speech → voice service (intent mode) → transcript, provenance: user_entered
2. Orchestrator + local model (Gemma 4 E2B)
     gets the request + a few relevant tools from os-mcp
     reads context://profile/name → "Aqeel"
3. Model proposes (output constrained to the tool's JSON schema):
     fs.create_directory { "location": "desktop", "name": "Aqeel" }
4. os-mcp → capd: schema valid; effect class local_write in the home folder;
     requested directly by the user and reversible → allowed without a prompt
5. Sandboxed provider creates ~/Desktop/Aqeel
6. Toast: "Created folder 'Aqeel' on Desktop · Undo"; audit log records the chain
```

- **Named locations, not paths.** `desktop` is resolved by the provider, so the model never builds file paths and can't be steered to write elsewhere.
- **Context, not guessing.** The name comes from the user's context store, and only the items the task needs are read.
- **No prompt because it's small and reversible.** "Delete the old folders on my desktop" is `consequential` and goes to the approval panel; voice can start it but not approve it.

**Making a small model reliable at tool calls:**
1. `os-mcp` offers only the few tools relevant to the request.
2. `llama.cpp` constrains output to the tool's JSON schema, so calls are always well-formed.
3. `capd` validates every call; a wrong one is rejected, never run.
4. Requests too complex for the local model can go to a cloud model, if the user allows it.
5. Tool-calling accuracy on everyday requests is part of the ADR-0010 benchmark.

**Two paths, each for what it's good at:**

| Where the user asks | What the model produces | Why |
|---|---|---|
| Voice or intent bar ("create a folder…", "email Acme the invoice") | `os-mcp` tool calls | Structured, policy-checked, undoable, logged |
| Terminal ("show the five biggest files") | Shell commands, shown before running (§4.19) | The user is in a shell and wants to see the command |

For everyday tasks, MCP tools are preferred over generated shell commands: `fs.create_directory` can't turn into `rm -rf`.

## 6. Build plan

The full phase-by-phase plan, with milestones, done-when criteria and estimates, is in [roadmap.md](roadmap.md). In short (Claude writes the code; Aqeel steers and tests):

| Phase | Milestone | Result | Rough time |
|---|---|---|---|
| 0 | M0 Foundations | Docs, ADRs, dev environment | done, apart from the VM |
| 1 | M1 First demos | `capd` v0, the attack demo, the voice prototype | built 2026-11-27 |
| 2 | M2 Safe agents | Sandboxed agents, full `os-mcp`, MCP gateway, AI model service, orchestrator v0 | built 2026-11-27 |
| 3 | M3 Context and permissions | Context store, provenance end to end, permissions engine, voice v1 engine | built 2026-11-27 |
| 4 | M4 Developer preview | **v0.1:** Wixzel shell on Hyprland, bootable images for VM, Surface and Pi 5 | 2–5 weeks, set by hardware |
| 4.1–4.4 | M4.1–M4.4 Your own AI environment | Control, make it yours, routines, share; updates to v0.1 | not estimated |
| 5 | M5 Its own face | **v0.2:** own Smithay compositor, boot, login, portals; passes the screenshot test | 3–6 weeks |
| 6 | M6 Daily driver | **v1.0:** AI-built apps, Store v1, updates v1, own apps, hardening | 1–2 months |
| 7 | Beyond v1.0 | Asahi, hardware adapters, Wixzel browser, dynamic software | ongoing |

The voice engine doesn't depend on the shell, so it starts in M1.

## 7. Open questions

1. Base distro: Fedora Atomic vs Arch (ADR-0005, proposed).
2. Local runtime: `llama.cpp` server managed by the model service (ADR-0010, proposed).
3. Preinstalled model: Gemma 4 E2B (Apache-2.0), pending the Pi 5 benchmark (ADR-0010).
4. Speech-to-text engine: benchmark candidates on the dev VM and real hardware.
5. ~~Broker IPC~~: JSON-RPC over a Unix socket (ADR-0007, accepted).
6. Sandbox mechanism: bubblewrap + seccomp inside systemd scopes, with SELinux (ADR-0009, proposed).
7. ~~UI toolkit~~: Slint (ADR-0006, accepted).
8. How agents are launched so their identity is reliable (wrapper command, desktop integration, or both). Settled by [ADR-0011](decisions/0011-agent-identity.md): `wx run` asks `capd` for a per-task socket, the only `capd` socket inside the agent's sandbox.
9. Wake word: whether to support it at all, and how to make the always-on mic acceptable.
10. Approval-fatigue budget: how to keep it to at most one approval per typical task.
11. Default browser shipped in the image: decided by the Pi 5 benchmark (§4.18).
12. ~~How `capd`, running as its own system user, opens folders in a user's home~~: settled by [ADR-0011](decisions/0011-agent-identity.md). `capd` runs as a service of each user, in the user's own systemd manager, with task sockets under `$XDG_RUNTIME_DIR`; it needs no system user, so it opens the user's folders with the user's own rights. A separate system user would protect against nothing more (ADR-0011, alternatives).

## 8. Deferred

Kept in the vision, designed later:

- **Hardware adaptation engine:** user-space device adapters exposed as capabilities. First spike: `mouse.battery.read` via a broker-passed hidraw handle. Raspberry Pi 5 lab later.
- **Dynamic software engine:** generated task environments. Declarative UI specs drawn by a trusted renderer come first; generated code only if proven necessary.
- **Own kernel:** possible late step, capability-based, with this system layer as its spec.
