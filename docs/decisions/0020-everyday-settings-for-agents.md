# 0020. Agents change everyday settings through capd; protected settings stay in Settings

- **Status:** Proposed
- **Date:** 2026-11-29
- **Idea:** Aqeel ("add essential settings to os-mcp")

## Context
People ask an agent or the ask bar for small things: "turn the volume down", "switch to dark mode", "connect to my home Wi-Fi", "set brightness to 60%". Today the agent can't do any of them. The architecture's guardrail table (§4.15, "Guardrails themselves") says agents can't change "policy, permissions, settings, the audit log or installed providers", and that those change only through Settings on a trusted surface.

That row protects the guardrails, and "settings" was too broad a word for it. Turning the volume down doesn't weaken any guardrail. Changing a grant, a model key or the update channel does. The rule needs to split the two,. Aqeel's preference applies to the first set: no confirm steps and no friction for everyday settings.

## Decision

### 1. Two sets of settings
**Everyday settings.** Agents may read and change these through `capd`, like any other capability:

| Area | Read | Change |
|---|---|---|
| Sound | output volume and mute, input volume, output and input device (with the lists) | the same |
| Appearance and display | dark or light, wallpaper (with the list), display scale, brightness when the hardware has a backlight | the same |
| Wi-Fi | on or off, the network in use, saved networks, nearby networks | on or off; join a saved network or an open one; forget a saved network |
| Bluetooth | on or off | on or off |
| Default apps | web browser, code editor, music and video, Files | the same, to an installed app that opens that kind of file |
| Voice | "When a text box is focused" (type or do), "Clean up what I say" | the same |
| About | version, model, memory, disk (read only) | nothing |

**Protected settings.** These stay Settings-only and are never in os-mcp: permissions and grants, agents, AI models and keys, accounts and password, updates, policy, the audit log and Activity, Context, and providers. No capability exists for them, so there is nothing to grant. Settings changes them on its trusted surface, as before.

### 2. One capability per area
Grants in `capd` are per capability, so each area is its own capability. The user (or a grant) can then allow "change the sound" without allowing "forget a Wi-Fi network":

- `settings.read` (effect class `read`): any area, or all of them, plus About;
- `settings.sound.set`, `settings.appearance.set`, `settings.wifi.set`, `settings.bluetooth.set`, `settings.default_apps.set`, `settings.voice.set` (each `local_write`, `confirmation: never`).

Each set takes only its own area's keys, with a closed schema. Every value is an enum, a bounded integer or a boolean, apart from three strings:
- a Wi-Fi network name, used only when it equals a name NetworkManager itself listed;
- an output or input device, used only when it equals a device PipeWire listed (the command gets PipeWire's numeric id, never the text);
- an app's desktop id, checked by `capd` (`x-format: desktop-id`) and then required to be an installed app that opens that kind of file.

No value is ever put into a shell command line. Commands run as argument lists. The two that go through the compositor (the theme and the wallpaper, below) are fixed strings chosen from an enum.

### 3. No friction
Everyday settings are a normal capability: granted, audited, shown in Activity, reversible. There are no extra prompts, no confirmation and no "are you sure". Each change returns the values it replaced (`before`), so the agent can put them back when asked. Activity shows "changed the sound settings" and the like.

Forgetting a Wi-Fi network is the one change an agent can't undo by itself, because the saved password goes with it. It's still allowed: the user can ask for it, and joining again only needs the password typed in Settings.

### 4. Wi-Fi passwords are typed by the user
A Wi-Fi password is a secret, and secrets never pass through an agent (threat model T12). So the Wi-Fi capability has no password field. An agent can join a network that's already saved, or an open one. For a new secured network it gets a plain refusal (`needs_password`) saying that the user types the password in Settings › Wi-Fi. Nothing opens by itself.

### 5. Who grants it
The user's own subject (the ask bar's plans, `wx do`) gets the seven capabilities in the image's default policy, like the local file tools. Agents get none by default. Profiles don't grant capabilities, and the image's policy gives agents nothing (attack test `the_images_default_policy_gives_agents_nothing`). So an agent asks once, through `os_permission_request` or the permission prompt, and the user's grant covers it from then on.

### 6. Where the provider runs
One provider program, `settings`, serves all seven manifests. It runs as the user, because `capd` already runs as the user (ADR-0011), in `capd`'s one-shot bubblewrap sandbox with a new resource kind, `session`:
- **No network**, no other process's view, and no home folder beyond a short allowlist: `~/.config/mimeapps.list`, `~/.config/wixzel/display` and `~/.config/wixzel/voice/` (writable for the set capabilities), and `~/.config/wixzel/theme`, `~/.config/wixzel/wallpaper` and `~/.local/share/applications` (read only). The rest of `~/.config/wixzel` (policy, keys, models, agents, accounts) and the rest of the home aren't there.
- **The session's sockets**: PipeWire's, Hyprland's and the system D-Bus (for NetworkManager, BlueZ and logind), plus a read-only `/sys` for the backlight.

The logic is Settings' own: the shared parts move from the Settings window into a small crate, `wx-settings-core`, that both use. A choice made by an agent is stored where Settings stores it, and Settings shows it.

The theme and the wallpaper are applied by the compositor (`hyprctl dispatch` with a fixed command), because both outlive the one-shot sandbox: `wx-shell theme` updates the running terminals and agents, and `swaybg` keeps drawing.

**What the sandbox doesn't stop.** Hyprland's socket lets its client run commands in the session, so a compromised `settings` provider could escape through it. The protection is that the provider is ours, small and pinned by hash, and that its input reaches it already validated by `capd`. This is the same trust we give `wx-sys`, and it's written down so it isn't mistaken for isolation.

## Alternatives considered
- **One `settings.set` with a key and a value.** Fewer manifests, but grants couldn't tell sound from Wi-Fi, and the value's schema couldn't be precise without `oneOf`, which `capd`'s schema subset doesn't have.
- **Settings-only for everything (the old rule).** It's safe, but "turn the volume down" would need the user to do it themselves, which is the friction this decision removes.
- **Agents type Wi-Fi passwords.** Convenient, but the password would pass through the model and its provider's cloud. Refused.
- **An unsandboxed settings helper.** Simpler, but every bug in it would have the user's whole home. The allowlist costs little.

## Consequences
- Architecture §4.15's "Guardrails themselves" row names the protected settings and points here.
- `capd` learns a `session` resource kind and an `x-format: desktop-id`. `os-mcp` needs no new code for the tools: they come from the manifests, as every capability's do.
- Wi-Fi changes from `capd`'s user service may be refused by polkit. The image's rule allows only local, active sessions, and a user service isn't in one. **Unverified until it's tried on the Pi**; the fix would be a polkit rule for the provider, which needs care so it doesn't also let agents' sandboxes in.
- Existing installs keep their policy file; only new ones get the user's grants (`capd-policy.sh` copies the template once).

## Open questions
1. Should Activity's Undo put back a setting's `before` values directly, as it does for files? Proposed: yes, later. For now the agent does it when asked.
2. Which monitor does "display scale" change when several are connected? Proposed: the focused one, as now.
