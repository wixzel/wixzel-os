<p align="center">
  <img src="design/logo/out/h128/wixzel-os-textlogo_b.png#gh-light-mode-only" alt="Wixzel OS" height="64">
  <img src="design/logo/out/h128/wixzel-os-textlogo_w.png#gh-dark-mode-only" alt="Wixzel OS" height="64">
</p>

<p align="center">
  <strong>Wixzel OS lets you set up your own AI environment, with security enforced by the system.</strong><br>
  Its own desktop and apps, with AI agents built into the system.
</p>

<p align="center">
  <a href="https://os.wixzel.com/download"><strong>Download</strong></a> ·
  <a href="https://os.wixzel.com">Website</a> ·
  <a href="https://github.com/wixzel/wixzel-os/releases">Releases</a> ·
  <a href="docs/vision.md">Vision</a>
</p>

<p align="center">
  <a href="https://github.com/wixzel/wixzel-os/releases"><img src="https://img.shields.io/github/v/release/wixzel/wixzel-os?include_prereleases&filter=v*&label=release&color=111318" alt="Latest release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/licence-Apache--2.0-111318" alt="Licence: Apache-2.0"></a>
  <a href="https://github.com/wixzel/wixzel-os/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/wixzel/wixzel-os/ci.yml?branch=main&label=CI" alt="CI"></a>
</p>

<img src="docs/screenshots/light/desktop.jpg#gh-light-mode-only" alt="The Wixzel OS desktop with the Store and Files open">
<img src="docs/screenshots/dark/desktop.jpg#gh-dark-mode-only" alt="The Wixzel OS desktop with the Store and Files open">

## Features

- **Its own desktop.** A dock, Home, Files, Settings, a Store, login and lock screens, all in one design language, light or dark. Designed from scratch, not a themed GNOME or KDE.
- **Ask for anything.** Press <kbd>Super</kbd> <kbd>Space</kbd> and type, or just talk. Ask a question, or hand it the job.
- **Voice that stays on your machine.** Hold a key and speak in any app. Speech is transcribed locally, and rambling becomes clean sentences.
- **The AI asks, the system decides.** A broker, `capd`, gives each task only what it needs, and asks you before anything is deleted, sent or shared. The rules live in the system, not in the AI's prompt.
- **Works with your agents.** Claude Code and other agents run as you by default. Turn on an agent's sandbox and it connects through `os-mcp`, the system's MCP server, under the system's rules.
- **Open source**, built on Linux and written in Rust.

## Screenshots

<table>
  <tr>
    <td width="50%">

<img src="docs/screenshots/light/home.jpg#gh-light-mode-only" alt="Home, with every app, agents and Make something">
<img src="docs/screenshots/dark/home.jpg#gh-dark-mode-only" alt="Home, with every app, agents and Make something">

<p align="center">Home</p>
    </td>
    <td width="50%">

<img src="docs/screenshots/light/ask.jpg#gh-light-mode-only" alt="The Ask bar open over the desktop">
<img src="docs/screenshots/dark/ask.jpg#gh-dark-mode-only" alt="The Ask bar open over the desktop">

<p align="center">Ask</p>
    </td>
  </tr>
  <tr>
    <td width="50%">

<img src="docs/screenshots/light/store.jpg#gh-light-mode-only" alt="The Store's Discover page">
<img src="docs/screenshots/dark/store.jpg#gh-dark-mode-only" alt="The Store's Discover page">

<p align="center">Store</p>
    </td>
    <td width="50%">

<img src="docs/screenshots/light/files.jpg#gh-light-mode-only" alt="Files with Settings open on Appearance">
<img src="docs/screenshots/dark/files.jpg#gh-dark-mode-only" alt="Files with Settings open on Appearance">

<p align="center">Files and Settings</p>
    </td>
  </tr>
  <tr>
    <td width="50%">

<img src="design/directions/final/frost-light-approval.jpg" alt="A system panel asking to allow an agent to delete three files, once">

<p align="center">The system asks before an agent acts</p>
    </td>
    <td width="50%">

<img src="design/directions/final/frost-light-agents.jpg" alt="Settings showing three agents, their permissions and today's activity">

<p align="center">Settings → Agents (coming next)</p>
    </td>
  </tr>
</table>

## Install

| Device | Download | How |
|---|---|---|
| **Raspberry Pi 5** | [Latest release](https://github.com/wixzel/wixzel-os/releases) | Write the image to an SD card with Raspberry Pi Imager and start the Pi |
| **PCs and laptops** (x86-64) | Coming soon | Write the installer to a USB stick, start from it and install |
| **ARM PCs** (arm64) | Coming soon | The same installer, for ARM |

Step-by-step instructions are on the [download page](https://os.wixzel.com/download).

**On a Raspberry Pi 5:**

1. Download `wixzel-os-rpi5-VERSION.img.xz` and its `.sha256` from [Releases](https://github.com/wixzel/wixzel-os/releases), and check it with `sha256sum -c`.
2. Open Raspberry Pi Imager, choose Raspberry Pi 5, then **Choose OS → Use custom** and pick the image. Skip Imager's OS customisation.
3. Start the Pi with a screen, keyboard and mouse. The welcome setup asks for your language, Wi-Fi and account, then opens the desktop.

## Status

Wixzel OS is in **developer preview**. The desktop, apps, setup and updates run on the Raspberry Pi 5 today; some edges are still rough.

Coming next:

- The installer for PCs and laptops, x86-64 and ARM
- Settings → Agents and the agent panel: every agent, what it may reach and what it did today
- Agents set up during install, ready when the desktop appears

More:

- [Roadmap](docs/roadmap.md), from the first preview to v1.0
- [Current milestone](docs/milestones/m4.md) and [known issues](docs/milestones/m4-pi-issues.md)

## How it works

Wixzel OS is a Linux system with its own interface on top. The system layer is written in Rust; the desktop and apps use [Slint](https://slint.dev), on [Hyprland](https://hyprland.org) for now.

When you ask Wixzel OS for something, by typing or by voice, the request goes through `capd`, the capability broker. It grants only what that task needs (a folder, a network host, a setting) and asks you first when it matters. Agents you run yourself, like Claude Code, work with your own rights, like any other app, and can be put in a sandbox from Settings. An [attack suite](attack-suite/) tries to break every guardrail on each CI run.

- [Vision](docs/vision.md): what Wixzel OS is, who it's for, and why
- [Architecture](docs/architecture.md): components, trust boundaries and budgets
- [Threat model](docs/threat-model.md): what it defends against, and what it doesn't yet
- [Decision records](docs/decisions/): the choices made, and why
- [Use cases](docs/use-cases.md): real problems it solves

## Build it

<details>
<summary>Development setup</summary>

<br>

Development happens in a headless Fedora VM in [Lima](https://lima-vm.io).

- Create it: `limactl create --name=wixzel-dev dev/lima/wixzel-dev.yaml && limactl start wixzel-dev`
- Run the tests from the host: `dev/vm-cargo.sh test --workspace`
- Try the broker: run `dev/capd-dev.sh` in the VM, then `wxctl list` in another VM shell.
- Use it from Claude Code: `claude mcp add wixzel -- "$PWD/dev/os-mcp-vm.sh"`
- See the attack demo: `dev/attack-demo.sh` in the VM.

CI builds an image for every target ([ci.yml](.github/workflows/ci.yml)). [CLAUDE.md](CLAUDE.md) has the rules we work by: design changes go in the docs first, and no guardrail counts as done without an attack-suite test.

</details>

## Contributing

Contributions are welcome. [CONTRIBUTING.md](CONTRIBUTING.md) has the repository map, how to build and test, and the rules every change follows.

## Security

Found a security problem? Please report it privately, as [SECURITY.md](SECURITY.md) says, not in a public issue.

## Licence

Wixzel OS's own code is under [Apache-2.0](LICENSE) ([ADR-0008](docs/decisions/0008-licence.md)). The shell and apps that use Slint are GPLv3, because Slint is used under GPLv3 ([m4-toolkit.md](docs/milestones/m4-toolkit.md)). Third-party components keep their own licences, and the wallpapers are credited in [CREDITS.md](design/wallpapers/CREDITS.md).
