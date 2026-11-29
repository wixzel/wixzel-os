# Threat model

> **Status:** draft v0.1, 2026-11-27. Covers the system layer: `capd`, `os-mcp`, the agent sandbox, the AI model service, the voice service and trusted surfaces. Guardrails are in [architecture §4.15](architecture.md#415-ai-guardrails); trust boundaries are in [§3](architecture.md#3-trust-boundaries).

## What we protect

| Asset | Examples |
|---|---|
| **Secrets** | SSH keys, passwords, keyrings, browser data, cloud credentials, API keys |
| **Personal data and context** | Documents, email, the context store (finance, health, identity) |
| **The user's intent** | Agents act on what the user asked, not on what some content told them |
| **Integrity of the system** | Policy, permissions, the audit log, installed providers, the OS image |
| **External accounts** | Things done in the user's name: email sent, code pushed, money spent |
| **Availability** | The machine stays responsive; a runaway agent can't freeze it |
| **Privacy of speech** | Audio is captured only when the user means it, and never stored by default |

## Who might attack

| Adversary | How they reach us | Main goal |
|---|---|---|
| **Malicious content** | Text in an email, web page, README, PDF, issue, tool output | Steer an agent: prompt injection |
| **A manipulated or buggy agent** | Any agent, including our own orchestrator | Read secrets, exfiltrate data, take unwanted actions |
| **A malicious MCP server or provider** | Installed from the Store or added by the user | Abuse its access, lie in its annotations |
| **A malicious AI-built app** | Generated code installed as an app | Escape its sandbox, gather data |
| **A tampered model** | A model file with hidden behaviour | Produce harmful tool calls on a trigger |
| **Spoofed input** | Audio from a video or another person; fake UI drawn by an app | Trigger or approve actions |
| **Network attacker** | Update or download channels | Install a modified image, app or model |

## Threats and defences

> **Since [ADR-0022](decisions/0022-agents-run-with-the-users-rights.md) (2026-11-30):** coding agents run outside the sandbox unless the user turns it on for them. For such an agent, the sandbox defences below (T1, T2's egress filter, the protected locations) don't apply: it has the user's rights, as on any desktop. They still apply to agents with the sandbox on, and `capd`'s defences still apply to Wixzel's own AI.

| # | Threat | Defence | Where |
|---|---|---|---|
| T1 | An injected instruction makes an agent read `~/.ssh` | Protected locations aren't mounted; `ssh-agent` socket not passed; SELinux denies protected file types | Sandbox, ADR-0009 |
| T2 | An injected instruction makes an agent send data out | Egress filter with per-agent hosts; outbound secret scan; sinks refuse untrusted values; consequential sends need approval | Sandbox, `capd`, AI model service |
| T3 | Untrusted content changes the plan | Plans as data; the planner sees only the user's request; a quarantined reader returns labelled values only | Orchestrator, §4.5 |
| T4 | An agent claims to be another agent or the user | Identity from the per-task socket the agent connects on, plus `SO_PEERCRED`, never self-declared (ADR-0011) | `os-mcp`, `capd` |
| T5 | An agent approves its own action | Approvals only on the compositor's trusted surface; never MCP elicitation; voice can't approve | Compositor, §4.6 |
| T6 | An app draws a fake approval panel | Trusted surfaces are drawn by the compositor, dim the screen and accept only real input. Best-effort on Hyprland; full on our own compositor | Compositor |
| T7 | An agent changes policy, permissions or the audit log | These live outside every sandbox and change only through Settings; hash-chained audit log | `capd`, SELinux |
| T8 | A provider or MCP server is swapped for a malicious version | Hash-pinned providers; a version asking for more permissions is asked about again | `capd`, Store |
| T9 | A provider abuses its access | One-shot sandbox per call, only the handles that call needs, no network unless declared | `capd`, ADR-0009 |
| T10 | A runaway agent loops, spends or freezes the machine | Per-task limits on actions, time, tokens and spend; loop detection; CPU and memory caps; `systemd-oomd` | `capd`, cgroups |
| T11 | A destructive action loses the user's work | Snapshot before deleting or overwriting outside the project; undo | `capd` |
| T12 | A user is tricked into granting secrets in a prompt | Secrets are never offered in prompts, only in Settings with a warning | Permissions, §4.16 |
| T13 | A generated shell command does damage | Shown before running; a deterministic parser labels risk; risky commands need explicit confirmation | Terminal, §4.19 |
| T14 | Audio triggers an action | Push-to-talk by default; wake word off; destructive voice commands need on-screen confirmation | Voice service |
| T15 | Sensitive context reaches a cloud model | Routing: sensitive → local only; outbound secret scan | AI model service |
| T16 | A tampered image, app or model is installed | Signed OS images; Flatpak signatures; models checked by hash from verified sources | Updates, Store |
| T17 | An AI-built app escapes or overreaches | Sandboxed runtime, manifest permissions shown at install, access only through portals and capabilities | App runtime, §4.17 |
| T18 | An agent uses an everyday setting to reach a protected one, or to run commands (a Wi-Fi name, wallpaper or app id as shell) | Protected settings have no capability at all; each area's schema is closed, values are enums, bounded numbers or names the system itself listed; commands run as argument lists, never through a shell; no Wi-Fi password field ([ADR-0020](decisions/0020-everyday-settings-for-agents.md)) | `capd`, `settings` provider |

Each defence needs an attack-suite test before it counts as done.

## Assumptions

- The Linux kernel, systemd, root and the base image are trusted.
- The user is the owner of the machine and isn't the adversary.
- Hardware and firmware aren't compromised.

## Out of scope (for now)

- Physical attacks, cold-boot attacks, evil-maid attacks beyond full-disk encryption.
- Firmware and supply-chain compromise of the hardware.
- Unsandboxed native apps the user installs outside the Store: they keep normal user rights, as on any Linux.
- Side channels (timing, cache) between sandboxes.
- An agent writing poor or subtly wrong code inside the project it was given.

## Known residual risks

- **Kernel bugs** can break isolation. SELinux is the backstop; image updates are the fix.
- **Balanced mode allows reading most of the home folder.** A fooled agent could leak non-secret files through an allowed host. Provenance and egress logging reduce this; Strict mode removes most of it.
- **Copies of secrets** outside protected locations are caught only on a best-effort basis by the secret scanner.
- **Trusted surfaces on Hyprland** are best-effort until our own compositor (phase 5).
- **The `settings` provider holds Hyprland's socket**, through which a compromised provider could run commands in the session. It's first-party, pinned by hash and gets only validated input (ADR-0020).
- **Small local models** can misread requests. Schema-constrained output and `capd` validation stop malformed or unauthorised calls, but not every wrong-but-allowed one. Undo and approvals limit the damage.
