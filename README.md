# Wixzel OS

A Linux-based desktop operating system where you speak or type what you want, AI agents can safely act on it, and your data belongs to you, because the system, not the AI, decides what each agent may touch.

**Status:** phase 4, M4 developer preview, not released yet. The Raspberry Pi 5 image boots to the Wixzel desktop and is tested on a Pi each round. `capd`, the `os-mcp` bridge, the sandbox and the voice engine work, and the attack suite runs in CI. Much is unfinished: see [the open Pi issues](docs/milestones/m4-pi-issues.md) and [what v0.1 still needs](docs/milestones/m4-release.md).

## Security

Found a security problem? Please report it privately, as [SECURITY.md](SECURITY.md) says, not in a public issue.

## Docs

- [Vision](docs/vision.md): what this OS is, who it's for, why it exists
- [Architecture](docs/architecture.md): components, trust boundaries, build plan
- [Decision records](docs/decisions/): choices made, and why
- [Roadmap](docs/roadmap.md): every phase and milestone, from first demos to v1.0
- [Threat model](docs/threat-model.md): what we defend against
- [Use cases](docs/use-cases.md): real problems Wixzel solves, each marked built, planned or idea
- [Milestones](docs/milestones/): what we build next ([M1](docs/milestones/m1.md))
- [Original brief](docs/original-brief.md): the starting document, kept for history

## Development

- **Now:** a headless Fedora VM in [Lima](https://lima-vm.io) on an M2 Mac (ARM64) for the broker, `os-mcp` and the voice prototype.
  - Create it: `limactl create --name=wixzel-dev dev/lima/wixzel-dev.yaml && limactl start wixzel-dev`
  - Test from the Mac: `dev/vm-cargo.sh test --workspace`
  - Try `capd`: run `dev/capd-dev.sh` in the VM, then `wxctl list` in another VM shell
  - Use it from Claude Code on the Mac: `claude mcp add wixzel -- "$PWD/dev/os-mcp-vm.sh"`
  - Voice: `dev/voice-models.sh` in the VM downloads the speech models; `dev/voice-record.sh` on the Mac records your benchmark set; then `wx-voice-bench --set local/voice-set` in the VM ([notes](docs/milestones/m1-voice.md))
- **Later:** UTM for GUI work. Real-hardware tests on a Raspberry Pi 5 (ARM64) and a Surface Laptop 2 (x86-64).
- Images for every target are built on CI.

## Licence

[Apache-2.0](LICENSE) for Wixzel OS's own code ([ADR-0008](docs/decisions/0008-licence.md)). Third-party components keep their own licences.
