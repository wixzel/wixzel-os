# 0008. Apache-2.0 licence for Wixzel OS's own code

- **Status:** Accepted
- **Date:** 2026-11-27

## Context
The repository needs a licence before it's ever made public, and choosing early avoids relicensing later. Wixzel OS combines its own code with GPL components it doesn't modify (the Linux kernel, many system packages) and possibly Slint, which is offered under GPLv3, a royalty-free licence and a commercial licence.

## Decision
Our own code (services, shell, compositor, tools, docs) is licensed under Apache-2.0. Third-party components keep their own licences, and the OS lists them all under About → Legal, with source offered where the GPL requires it.

## Alternatives considered
- **GPLv3 / AGPLv3:** stops closed forks, but discourages adoption and reuse, especially of the broker and agent-security pieces by others.
- **MIT:** similarly permissive, but has no explicit patent grant.

## Consequences
- Anyone can reuse the code, including commercially. The Wixzel name and logo are protected by trademark, not by the code licence.
- If Slint is chosen (ADR-0006), its royalty-free licence must allow use in an OS shell; otherwise the UI code would fall under its GPLv3 option.
- Contributions are accepted under the same licence.
