# Wixzel OS

A beautifully designed, AI-native operating system, built on Linux.

Wixzel OS has its own desktop and apps, designed from scratch rather than borrowed from GNOME or KDE. AI agents are part of the system: each runs in a sandbox, and a broker (`capd`), not the AI, decides what it may touch.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/dark/desktop.jpg">
  <img src="docs/screenshots/light/desktop.jpg" alt="The Wixzel OS desktop with the Store and Files open">
</picture>

> **Developer preview.** The first preview, [v0.1.0-preview.1](https://github.com/wixzel/wixzel-os/releases/tag/v0.1.0-preview.1), is out for the Raspberry Pi 5. Expect rough edges. What works and what doesn't is below.

## Screenshots

<table>
  <tr>
    <td width="50%">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/dark/home.jpg">
  <img src="docs/screenshots/light/home.jpg" alt="Home, with every app, agents and Make something">
</picture>

<p align="center">Home</p>
    </td>
    <td width="50%">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/dark/ask.jpg">
  <img src="docs/screenshots/light/ask.jpg" alt="The Ask bar open over the desktop">
</picture>

<p align="center">Ask</p>
    </td>
  </tr>
  <tr>
    <td width="50%">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/dark/store.jpg">
  <img src="docs/screenshots/light/store.jpg" alt="The Store's Discover page">
</picture>

<p align="center">Store</p>
    </td>
    <td width="50%">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/dark/files.jpg">
  <img src="docs/screenshots/light/files.jpg" alt="Files with Settings open on Appearance">
</picture>

<p align="center">Files and Settings</p>
    </td>
  </tr>
</table>

<table>
  <tr>
    <td width="50%">

<img src="design/directions/final/frost-light-approval.jpg" alt="A system panel asking to allow an agent to delete three files, once">

<p align="center">The system asks before an agent deletes, sends or shares</p>
    </td>
    <td width="50%">

<img src="design/directions/final/frost-light-agents.jpg" alt="Settings showing three agents, their permissions and today's activity">

<p align="center">Settings: what each agent can touch</p>
    </td>
  </tr>
</table>

The screens are Wixzel OS designs based on the developer preview, the same ones as on [os.wixzel.com](https://os.wixzel.com). They follow your GitHub theme: light or dark. The agent panels show the approved design; agents haven't been tried on the Pi yet.

## What works today

- **The desktop on the Raspberry Pi 5.** The Pi image boots to the Wixzel desktop and is tested on a real Pi every round. It includes the welcome setup, login and lock screens, the dock, Files, Settings, light and dark themes, and window management. Open issues: [m4-pi-issues.md](docs/milestones/m4-pi-issues.md).
- **The agent guardrails, in the VM and CI.** The broker, its MCP bridge (`os-mcp`), the sandbox and the egress filter work, and the [attack suite](attack-suite/) tries to break each guardrail on every CI run. Agents haven't been tried on the Pi yet. The Pi's kernel also has no SELinux, so the sandbox is weaker there until we build our own kernel ([m4-rpi5.md](docs/milestones/m4-rpi5.md)).
- **Voice**, transcribed locally, in the VM.

## In progress

- **Other devices.** Images for x86-64 PCs and generic arm64 build on CI, but none has been booted on its hardware yet.
- **Updates without reflashing**, signed ([ADR-0026](docs/decisions/0026-signed-updates-for-the-pi.md)).
- **Using agents for everyday tasks** from the desktop ([m4-agents.md](docs/milestones/m4-agents.md)).
- **What v0.1 needs before release:** [m4-release.md](docs/milestones/m4-release.md).

## Try it on a Raspberry Pi 5

1. Download `wixzel-os-rpi5-VERSION.img.xz` and its `.sha256` from [Releases](https://github.com/wixzel/wixzel-os/releases) (the versions, such as `v0.1.0-preview.1`, not the `arm64-rpi5-dev-N` update bundles), and check it with `sha256sum -c`.
2. Flash the image to an SD card with Raspberry Pi Imager (Choose OS → Use custom). Skip Imager's OS customisation.
3. Boot the Pi with a screen, keyboard and mouse. The welcome setup takes it from there.

More detail is in [m4-rpi5.md](docs/milestones/m4-rpi5.md#flashing).

## Docs

- [Vision](docs/vision.md): what this OS is, who it's for, and why it exists
- [Architecture](docs/architecture.md): components, trust boundaries and the build plan
- [Threat model](docs/threat-model.md): what we defend against, and what we don't yet
- [Decision records](docs/decisions/): the choices made, and why
- [Roadmap](docs/roadmap.md): every phase and milestone, from the first demos to v1.0
- [Milestones](docs/milestones/): what's being built now ([M4](docs/milestones/m4.md))
- [Use cases](docs/use-cases.md): real problems Wixzel solves, each marked built, planned or idea

## Development

The system layer is Rust, and the UI is [Slint](https://slint.dev) on [Hyprland](https://hyprland.org) for now. Our own compositor comes later.

- **A dev VM:** a headless Fedora VM in [Lima](https://lima-vm.io).
  - Create it: `limactl create --name=wixzel-dev dev/lima/wixzel-dev.yaml && limactl start wixzel-dev`
  - Run the tests from the host: `dev/vm-cargo.sh test --workspace`
  - Try the broker: run `dev/capd-dev.sh` in the VM, then `wxctl list` in another VM shell.
  - Use it from Claude Code: `claude mcp add wixzel -- "$PWD/dev/os-mcp-vm.sh"`
  - See the attack demo: `dev/attack-demo.sh` in the VM.
- **Images:** CI builds an image for every target ([ci.yml](.github/workflows/ci.yml)).
- **How we work:** [CLAUDE.md](CLAUDE.md) has the rules. Design changes go in the docs first, and no guardrail counts as done without an attack-suite test.

## Security

Found a security problem? Please report it privately, as [SECURITY.md](SECURITY.md) says, not in a public issue.

## Licence

Wixzel OS's own code is under [Apache-2.0](LICENSE) ([ADR-0008](docs/decisions/0008-licence.md)). The exception is the shell and apps that use Slint: Slint is used under GPLv3, so those binaries are GPLv3 ([m4-toolkit.md](docs/milestones/m4-toolkit.md)). Third-party components keep their own licences, and the wallpapers are credited in [CREDITS.md](design/wallpapers/CREDITS.md).
