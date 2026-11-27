# 0005. Fedora Atomic as the base distribution

- **Status:** Proposed
- **Date:** 2026-11-27

## Context
We need a maintained base (ADR-0001) that fits stable, recoverable foundations, strong sandboxing, ARM64 development on an M2 Mac, and eventually native use on Apple Silicon.

## Decision (proposed)
Use Fedora Atomic / `bootc` image-based builds.

## Reasons
- Image-based updates with rollback fit "stable foundations, dynamic experiences".
- SELinux enforcing by default strengthens sandboxing.
- Asahi Linux (native Apple Silicon support) is Fedora-based.
- Good aarch64 and x86-64 support.

## Alternatives considered
- **Arch (archiso):** simpler to hack on and proven by Omarchy, but rolling releases and no built-in image rollback.
- **Debian/Ubuntu:** stable and familiar, but weaker image-based tooling for this use.

## Open consideration: Omarchy's users
Omarchy (on Arch) already has a large audience that wants an AI-heavy Linux desktop, but it has no agent sandboxing or permissions. If our system layer stays distro-agnostic, it could also ship as a package Omarchy/Arch users install, which would be a fast route to first users while our own OS image matures. That would favour keeping Arch packaging in mind even if Fedora is our base.

## Open consideration: Claude Desktop packaging
As of late 2026, the official Claude Desktop for Linux (beta) is packaged only for Ubuntu and Debian. On a Fedora base it would run in a Debian container (Distrobox) until a Fedora or Flatpak package exists. That works, and Claude Desktop runs sandboxed as an agent anyway, but a Debian base would get vendor packages like this directly. Weigh this when accepting this ADR (architecture §4.17).

## To validate before accepting
- Build and boot a minimal `bootc` image in the ARM64 VM.
- Confirm our services package cleanly as RPMs.
- Check whether this Mac model is supported by Asahi.
- Raspberry Pi 5 is a supported target (architecture §4.14). Check upstream kernel support for its RP1 I/O chip, whether Fedora's kernel can be used or Raspberry Pi's is needed, and how image updates work with the Pi's firmware boot.
- Surface Laptop 2: boot Fedora with the `linux-surface` kernel and check Wi-Fi, touch and suspend.
