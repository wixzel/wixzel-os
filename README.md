# Wixzel OS

A Linux-based desktop operating system where you speak or type what you want, AI agents can safely act on it, and your data belongs to you, because the system, not the AI, decides what each agent may touch.

**Status:** phase 1, M1 first demos. Dev VM and Cargo workspace ready. Private.

## Docs

- [Vision](docs/vision.md): what this OS is, who it's for, why it exists
- [Architecture](docs/architecture.md): components, trust boundaries, build plan
- [Decision records](docs/decisions/): choices made, and why
- [Roadmap](docs/roadmap.md): every phase and milestone, from first demos to v1.0
- [Threat model](docs/threat-model.md): what we defend against
- [Milestones](docs/milestones/): what we build next ([M1](docs/milestones/m1.md))
- [Original brief](docs/original-brief.md): the starting document, kept for history

## Development

- **Now:** a headless Fedora VM in [Lima](https://lima-vm.io) on an M2 Mac (ARM64) for the broker, `os-mcp` and the voice prototype.
- **Later:** UTM for GUI work. Real-hardware tests on a Raspberry Pi 5 (ARM64) and a Surface Laptop 2 (x86-64).
- Images for every target are built on CI.

## Licence

[Apache-2.0](LICENSE) for Wixzel OS's own code ([ADR-0008](docs/decisions/0008-licence.md)). Third-party components keep their own licences.
