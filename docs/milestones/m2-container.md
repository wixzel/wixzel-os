# M2 · the agent's own dev container: design notes

> **Status:** written and built 2026-11-27, after a probe in the dev VM. Parent spec: [m2.md §C](m2.md#c-the-agents-own-dev-container).

## What the probe showed

The spec proposed an overlay straight on the host's `/usr`, `/etc` and `/var`, with root inside the agent's user namespace. **That can't work:** the host's files belong to the real root, which an unprivileged user namespace can't map, so inside they belong to `nobody` and even the namespace's root with `CAP_DAC_OVERRIDE` can't write to them (`touch /usr/bin/x`: permission denied).

## The design

- **A base:** a copy of `/usr` and `/etc` owned by the user, plus an empty `/var`, in `~/.local/share/wixzel/base/<host version>`. The version is the host's rpm database (its time and size), so a system update makes a new base. On btrfs (Fedora's default) `cp -a --reflink=auto` makes it in about 2.5 seconds and uses no extra disk; elsewhere it costs about 1.8 GB once. Files only root can read (`/etc/shadow`) aren't copied.
- **A container per agent and project:** overlays of `/usr`, `/etc` and `/var` on the base, with their upper layers in `~/.local/share/wixzel/containers/<agent>/<project hash>`. Inside, the agent is uid 0 of its namespace with seven capabilities: `CHOWN`, `DAC_OVERRIDE`, `FOWNER`, `FSETID`, `SETUID`, `SETGID`, `SETFCAP`. These reach only what the namespace maps, which is the user's own uid, and `no_new_privs` still holds, so a package's setuid binary gains nothing.
- **On by default** in the shipped profiles (`"dev_container": true`), and with `wx run --dev-container`.
- **SELinux:** the policy allows `wx_agent_t` those capabilities in `cap_userns` only. `wx` labels the base and container folders as ordinary home content, since they sit in Wixzel's own folder.
- **`wx reset AGENT PROJECT`** throws the container away; `wx reset AGENT` throws away the agent's home layer. Both refuse while the agent runs.

## Limits

- Only one uid is mapped, so a package that installs files owned by another user (a service account) fails to unpack them. Developer packages are root-owned; a range from `/etc/subuid` through `newuidmap` would fix it, later.
- Fedora's mirrors are many third-party hosts, so at the Balanced level `dnf` asks about each new mirror. Pinning the container's repositories to one host on the list is the next step; the online test uses Full access.
- When the host updates, existing containers keep the old base until reset.
