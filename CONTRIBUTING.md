# Contributing to Wixzel OS

Thanks for helping. This guide says how the repository is laid out, how to build and test it, and the rules every change follows. Wixzel OS is a developer preview, so things move fast and some edges are rough.

## What Wixzel OS is

Wixzel OS is a Linux system with its own desktop and apps on top. You type or speak what you want, AI agents act on it, and the system, not the AI, decides what each agent may touch. It's based on Fedora. The system layer is in Rust, and the desktop and apps use [Slint](https://slint.dev) on a patched Hyprland.

What we build ourselves: the shell and apps, the Frost design system, the agent system, local voice, and the images with their updates and SELinux policy. What we take from others: the kernel, the Fedora base, greetd, foot, PipeWire, and apps from Flathub.

Read [docs/vision.md](docs/vision.md) and [docs/architecture.md](docs/architecture.md) before a large change.

## The repository

| Path | What it is |
|---|---|
| `crates/capd` | The capability broker, and its client library. It decides what each agent may do. |
| `crates/wx-ipc` | The socket transport that `capd`, its clients and providers share |
| `crates/os-mcp` | The system's MCP server: agents reach the OS through it, with `capd` behind it |
| `crates/sandbox` | The agent sandbox (bubblewrap, protected places hidden) and the egress filter; `wx-sandbox` |
| `crates/cmd-risk` | A fixed risk label for a shell command before it runs (ADR-0025) |
| `crates/orchestrator` | Turns a request into a plan that `capd` runs (`wx do`) |
| `crates/wx-model` | The model service: llama.cpp and cloud models behind per-agent sockets |
| `crates/voice` | The voice engine (`wx-voice`): local speech-to-text, vocabulary, modes, checked cleanup |
| `crates/wx` | The `wx` command: run, list and stop agents, and more |
| `crates/wxctl` | A command-line client for `capd` |
| `crates/wx-sys` | Runs approved system changes and system updates under sudo |
| `crates/wx-shell` | The desktop shell: dock, ask bar, voice overlay, Home, lock screen |
| `crates/wx-platform` | Our Slint platform on Wayland: layer surfaces, windows, the lock screen |
| `crates/wx-files`, `wx-settings`, `wx-store`, `wx-welcome` | Files, Settings, the Store (Flathub) and the first-boot setup |
| `crates/wx-settings-core` | Everyday settings without a window, shared by Settings and the settings provider |
| `crates/design` | `wx-design`: writes the Slint, Hyprland and foot themes from `design/tokens.json` |
| `providers/` | Capability providers that `capd` runs |
| `attack-suite/` | Tests that try to break each guardrail. They run in CI. |
| `profiles/` | One profile per known agent |
| `selinux/` | The `wixzel_agent` SELinux policy module |
| `ui/` | Slint sources for the shell and apps, `tokens.slint` (generated), and previews in `ui/previews/` |
| `design/` | `tokens.json`, icons, fonts, wallpapers, the logo, and the HTML mockups in `design/directions/` |
| `image/` | The bootc image (`image/Containerfile`), the Pi 5 image (`image/rpi5/`), the live installer, updates |
| `packaging/hyprland/` | `wx-hyprland`: Hyprland from pinned, hash-checked sources, with our patches, as an RPM |
| `dev/` | Scripts for the dev VM, running apps headless, and rendering previews |
| `docs/` | Vision, architecture, threat model, roadmap, milestones, and ADRs in `docs/decisions/` |

## Set up and build

The toolchain is stable Rust with `rustfmt` and `clippy`, set in [`rust-toolchain.toml`](rust-toolchain.toml). `rustup` picks it up on its own. The workspace uses edition 2024.

The system crates are Linux-only (bubblewrap, Wayland, Unix sockets), so the tests run on Linux.

**On macOS**, work in a headless Fedora VM in [Lima](https://lima-vm.io):

```sh
limactl create --name=wixzel-dev dev/lima/wixzel-dev.yaml && limactl start wixzel-dev
dev/vm-cargo.sh test --workspace
```

`dev/vm-cargo.sh` runs cargo inside the VM, on this checkout. It fetches the hash-checked voice and model libraries first.

**On Fedora Linux**, install what CI installs, then fetch the libraries and run the same checks:

```sh
sudo dnf install gcc gcc-c++ git bubblewrap bzip2 curl libxkbcommon-devel fontconfig-devel wayland-devel
dev/fetch-sherpa-onnx.sh && dev/fetch-llama.sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Some tests skip themselves when a model or tool is missing. CI fetches them all and runs everything.

Other things you can run:

- `dev/capd-dev.sh` (in the VM) runs `capd` with the in-repo providers. Try it with `wxctl list` from another shell.
- `dev/attack-demo.sh` (in the VM) shows the attack demo.
- `claude mcp add wixzel -- "$PWD/dev/os-mcp-vm.sh"` connects Claude Code to `os-mcp` in the VM.
- `dev/settings-run.sh`, `dev/files-run.sh`, `dev/welcome-run.sh` and `dev/theme-run.sh` run an app on headless Sway in the VM and save screenshots.
- `dev/render-*-previews.sh` render Slint previews to PNG with `slint-viewer`.

### What only CI builds

Keep local builds light. The heavy builds run in CI ([`.github/workflows/`](.github/workflows/)):

- **The images**: the bootc images for x86-64 and arm64, and the Raspberry Pi 5 SD-card image. They build on pushes to `main` and on version tags, not on pull requests.
- **`wx-hyprland`**: built by `hyprland.yml` when `packaging/hyprland/` changes, including on pull requests. The images use a pinned run of it, so a patch change also needs the run ID updated in `ci.yml`, after it's merged.
- **Opt-in builds** (the maintainer starts these by hand): installer ISOs, a USB image, a Mac VM disk, and the Pi bootc experiment.

If your change needs an image to test, say so in the pull request.

### Try it on a Raspberry Pi 5

Download `wixzel-os-rpi5-VERSION.img.xz` and its `.sha256` from [Releases](https://github.com/wixzel/wixzel-os/releases) and check it with `sha256sum -c`. Write it with Raspberry Pi Imager (Choose OS, then Use custom) and skip Imager's OS customisation. Start the Pi with a screen, keyboard and mouse.

`wx update status` prints the build number. Put it in any bug report.

## Rules

These come from [CLAUDE.md](CLAUDE.md), which has the full list.

- **Rust for the system layer, POSIX `sh` for glue.** No Python or Node in system services.
- **Enforcement lives in `capd` and the sandbox,** never in a prompt or in trusting a model's output. Model output is never run without checking it.
- **No guardrail counts as done without an attack-suite test** that tries to break it and fails.
- **Budgets are requirements,** measured on the Raspberry Pi 5 (architecture §4.14). A change that breaks a budget isn't done.
- **Terminology** follows architecture §1: capability, provider, grant, handle. "Capability" never means a Linux `CAP_*` bit.
- **Design changes go in the docs first.** Update `docs/architecture.md` or write an ADR, then change the code.

### ADRs

Decisions are recorded in [docs/decisions/](docs/decisions/), with a template in its README. Follow accepted ADRs. Don't quietly contradict proposed ones. An accepted ADR isn't changed without the maintainer: a changed decision gets a new ADR that supersedes the old one. Records are never deleted.

### The UI

- **It must not look like Linux** (architecture §4.10). No GNOME or KDE apps or styling in anything users see.
- **Follow Frost**, the design system in [ADR-0016](docs/decisions/0016-frost-design-system.md). The approved previews in `design/directions/final/` are the reference.
- **Tokens come from one place:** `design/tokens.json`. Don't hard-code colours or sizes. After you change it, run `cargo run -p wx-design` to rewrite `ui/tokens.slint` and the files in `design/generated/`. The tests fail if they're stale.
- **No "AI" labels or sparkle icons.** AI actions get plain verbs, like "Answer it, or do it for me".
- **Show it.** A pull request that changes what users see includes screenshots or rendered previews, light and dark. Ask before changing anything user-visible in the design; a preview is the easiest way to ask.

### Wording

Write the way the existing docs are written: short sentences, plain words, no marketing. Say what's proven, what's proposed and what's hoped for, and don't fake demos. The same goes for text in the UI.

## Workflow

1. **Open an issue first** for anything large: a new feature, a design change, a new dependency, anything that needs an ADR. Small fixes can go straight to a pull request.
2. **Branch and open a pull request against `main`.** Keep it small and focused, with tests. For `capd`, `os-mcp` and the sandbox, write the tests before the feature.
3. **Write commit messages like the ones in `git log`:** a short first line that starts with the area and says what changed, such as `Settings: search, and settings results in Home` or `cmd-risk: the last word is pushed without the macro's dead assignment`. Put the reason in the body, and the ADR or issue it relates to.
4. **CI must pass.** On a pull request, CI runs `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace`, which includes the attack suite. Run the same checks before you push.

## Security

Report a vulnerability privately, as [SECURITY.md](SECURITY.md) says: through this repository's Security tab, not a public issue.

`capd`, the sandbox, `cmd-risk`, `os-mcp`, the SELinux policy in `selinux/`, and update signing are the guardrails. A change to any of them:

- comes with tests, and an attack-suite test for any guardrail it adds or changes;
- updates [docs/threat-model.md](docs/threat-model.md) or the architecture doc when it changes what we defend against;
- gets a closer, slower review than other changes.

## Licence

Wixzel OS's own code is under [Apache-2.0](LICENSE) ([ADR-0008](docs/decisions/0008-licence.md)). The crates that use Slint (`wx-shell`, `wx-platform`, `wx-files`, `wx-settings`, `wx-store`, `wx-welcome`) are GPL-3.0-only, because Slint is used under GPLv3. Each crate's `Cargo.toml` says which.

By opening a pull request, you agree that your contribution is licensed under the licence of the code it changes.
