# M4 release: v0.1, the first public preview

> **Status:** proposed, 2026-11-29 (Aqeel: "we need to make it ready to sell soon", then "I mean to release it first for public use"). Nothing below is done unless it says so. This is the gate between M4's build work and a public v0.1 ([roadmap.md](../roadmap.md) Phase 4: "v0.1 developer preview. The repo goes public around here, if Aqeel decides so").

The first release is free and public: people download an image, flash it to a Raspberry Pi 5 and use it. Selling (a ready-made Pi box, or paid extras) comes after people are using it. The Pi 5 goes first because it's the target we test on every round; the Surface and VM images follow when they're booted on their hardware.

## How we get there

1. **Feature freeze.** No new features until every check below passes on the Pi. Fixes only. Wanted features (the small scroll bounce, R2.29) wait for v0.2.
2. **Rounds.** CI builds a Pi image; Aqeel flashes it and goes through the checks; each failure becomes a row in [m4-pi-issues.md](m4-pi-issues.md); Claude fixes; repeat.
3. **Release** when one image passes every check on a freshly erased card, with no fix in between.

## A. The checks

Each is done on a freshly flashed card, by someone following only what's on screen. Pass means it works the first time, nothing Linux-looking shows (§4.10), and nothing needs a terminal.

| # | Check | Pass when | Status |
|---|---|---|---|
| 1 | First boot and setup | Boots to the welcome screen with no error lines; setup finishes (language, keyboard, Wi-Fi, account, look); lands on the desktop | Not passed: R2.27's Flathub line fixed in code, not checked |
| 2 | Wi-Fi | Joins a WPA2 network in setup and in Settings; reconnects after a restart | Not checked on hardware ([m4-rpi5.md](m4-rpi5.md)) |
| 3 | Windows | Open, move, resize, maximise, restore, minimise and close: our apps, Chromium, a Flathub app (Obsidian) | Not passed: R2.28 |
| 4 | Apps from the Store | Find, install, open, update and remove a Flathub app | Not checked end to end |
| 5 | AI model | Get a local model in Settings > AI Models, choose it, and the ask bar answers, with no restart (R2.25, R2.26) | Fixed in code, not checked |
| 6 | Voice | Dictate into a text field and give a spoken command | Not checked on this round's image |
| 7 | Web | Chromium opens, plays a video with sound, downloads a file to Downloads | Not checked |
| 8 | Files | Browse, open, copy, move, rename, delete to trash and restore; a USB stick shows up | Not checked |
| 9 | Settings | Display, sound, Bluetooth, Wi-Fi, appearance, keyboard, users; each change sticks after a restart | Partly checked in earlier rounds |
| 10 | Updates | An update published after the card was flashed reaches it, without reflashing and without losing the user's files | **In progress:** the interim package updates (ADR-0026, option A) are written, not yet built in CI or tried on the Pi; bootc (B) not started. See B |

**Budgets** (§4.14), measured on the Pi with the desktop running: idle memory ≤ 400 MB, boot ≤ 20 s from SD, 60 fps at 1080p. Last measured with Hyprland and one terminal only (350 MB); not with the Wixzel shell.

## B. Updates: the blocker

The Pi image is a plain disk image with no update path ([m4-rpi5.md](m4-rpi5.md): "no image updates or rollback yet"). Once strangers install it, every fix has to reach them, or each release strands everyone on the last one. **Decided (Aqeel, 2026-11-29): `bootc` on the Pi**, as the other images already use and architecture §4.13 describes: atomic updates and rollback. The other option was a signed package repository with `dnf` updates, which is closer to today's image but has no rollback. How the Pi's firmware boot works with `bootc` is still open (it loads the kernel straight from the FAT partition, with no GRUB); [ADR-0021](../decisions/0021-bootc-on-the-pi.md) (proposed) keeps the Pi's firmware and kernel and uses its tryboot for rollback; an SD-card test comes before any image work.

**Interim, until bootc (Aqeel, 2026-11-30: option C in [ADR-0026](../decisions/0026-signed-updates-for-the-pi.md)):** signed package updates for the test rounds. CI publishes our RPMs with a signed manifest; the Pi checks it and installs it on the next restart (`wx update`). This doesn't replace bootc for v0.1: it can't update the kernel or firmware, a power cut in the middle can leave it half done, and there's no automatic rollback. The x86-64 and arm64 bootc images get stock `bootc upgrade` with cosign signing, together with the Pi's bootc work.

Whichever is chosen, a check: flash release N, publish N+1, and the card updates with the user's files and settings intact.

## C. What the release needs besides the image

- **Release page:** the image, its SHA-256, the date, and the steps (flash with Raspberry Pi Imager, insert, power on). How releases are made is under "Releases and tags", below.
- **What works and what doesn't:** a plain list of known issues, kept current. Security claims say what the attack suite proves and what's only designed (vision's "honest claims"): for example, Hyprland can't make the approval panel unfakeable (m4.md, §4.6); that's M5's.
- **Licences:** the image ships GPL software (Linux, Hyprland, Slint under GPLv3 for the shell binaries, [m4-toolkit.md](m4-toolkit.md)). The source for every shipped binary is offered (the public repo, plus the pinned upstream sources), licence notices are in About > Legal, and Slint's attribution is shown there. Making the repo public is Aqeel's call (roadmap Phase 4); the GPLv3 route needs it public when the image ships.
- **Bug reports:** GitHub Issues on the public repo, linked from About.
- **Trademarks:** nothing in the image or on the page uses Fedora's or Raspberry Pi's marks beyond saying what it runs on.

### Releases and tags

Agreed with Aqeel, 2026-11-30. Built in `ci.yml`'s `release` job, which hasn't run yet.

- **A version is a git tag** `vMAJOR.MINOR.PATCH`, with `-preview.N` for previews: `v0.1.0-preview.1`, then `v0.1.0`. Aqeel pushes the tag; nothing else makes one.
- **A tag push builds everything** (`ci.yml`, as a push to main does). Once the Pi image passes its checks and boots in the container check (`rpi5`, `rpi5-boot`), the `release` job publishes a GitHub Release named after the tag with:
  - the card image as `wixzel-os-rpi5-TAG.img.xz`, with its `.sha256`;
  - the update bundle (`manifest.json`, its signature and the packages), the same as the dev build's;
  - notes from `docs/releases/TAG.md` if that file exists at the tag, otherwise standard notes: how to flash, and links to what works and the known issues.
- **Previews are marked pre-release.** A version without a suffix is marked Latest, so the repository's front page shows it.
- **The installer ISOs aren't on the GitHub Release** (ADR-0027). The x86-64 one is over GitHub's 2 GiB file limit. The tag also builds them (`installer-iso`), and the `release-iso` job uploads `wixzel-os-ARCH-TAG.iso` and its `.sha256` to the Cloudflare R2 bucket `wixzel-os-downloads`. They're served at `https://os.wixzel.com/dl/FILE` by a Pages Function in the site repo; R2 has no download fees, and it's free up to 10 GB stored. Agreed with Aqeel, 2026-11-30. The job needs the secrets `R2_ACCOUNT_ID`, `R2_ACCESS_KEY_ID` and `R2_SECRET_ACCESS_KEY`; the token can only reach that bucket. A failed ISO doesn't hold up the Pi release. The site lists an ISO only once it has booted on hardware, so an uploaded ISO isn't linked until then.
- **Dev builds don't change.** Every image run from `main` or a version tag still publishes its bundle as the pre-release `arm64-rpi5-dev-N`, which `wx update` follows. Runs on other branches build and sign the bundle but don't publish it (Aqeel, 2026-12-01). The Pi installs the highest-numbered bundle whatever branch it came from, so a work-in-progress branch would otherwise reach every Pi (build 143, from `m4-agents`, did). Following versions instead of dev builds is a change to the updater (ADR-0026's system-updates work), not part of this.
- **Not yet:** the version isn't written into the image (`/etc/os-release` still has the build number only), and the generic x86-64 and arm64 images aren't attached (they're bootc images, published to GHCR).

### Before the repository goes public

Checked 2026-11-30 on `main` and `m4-agents`, all 433 commits. **Done: the repository went public on 2026-11-30** (Aqeel), with the history as it was.

- **Secrets: none found.** A pattern scan of every diff (private keys, GitHub, AWS, Slack, Google, Anthropic and OpenAI tokens) found only test strings, each labelled as fake (for example "TEST KEY FOR THE WIXZEL ATTACK DEMO, NOT A REAL KEY"). No key files were ever committed; `cosign.pub` is a public key. The signing keys are GitHub secrets, which stay private. This was a grep, not a dedicated scanner such as gitleaks.
- **Personal details:** every commit's author and committer email is Aqeel's personal address, and it becomes public with the history. Changing it means rewriting every commit and force-pushing, which breaks every open worktree and session. Aqeel chose to keep the history as it is (2026-11-30); commits can use GitHub's noreply address from now on. The design previews' sample account is now `you@example.com`.
- **Done:** [SECURITY.md](../../SECURITY.md) (private reports through GitHub's Security tab), and the README's status.
- **CI on a public repo:** pull requests run `ci.yml` and `hyprland.yml` from forks with `pull_request`, which gets no secrets and a read-only token, and nothing uses `pull_request_target`. The jobs that use the signing secrets run only on pushes and manual runs. `ci.yml` now gives jobs read-only access unless they ask for more (a top-level `permissions: contents: read`). To do:
  - **Done, 2026-11-30:** repository settings: the default workflow permissions are read; "Allow GitHub Actions to create and approve pull requests" is off; workflows from outside contributors' pull requests need approval; private vulnerability reporting, secret scanning and push protection are on.
  - Forking is on: GitHub doesn't let a public repository turn it off. Fork pull requests still need approval to run workflows.
- **What assumes a private repository** (the system-updates work changes these):
  - The Pi's update token: `wx-update-fetch`, `wixzel-update-fetch.service` and `wx update`'s message.
  - ADR-0026's notes on tokens and GHCR.
  - `ci.yml`'s comment on cosign's transparency log.
  - The GHCR package `wixzel-os`: its visibility is set separately from the repository's.
- **Size:** the history packs to about 131 MB, most of it UI preview screenshots (`ui/previews`, 96 MB in the tree). That's fine for GitHub.
- **Done:** the roadmap's M0 line says the repository is public.

## D. Not in v0.1

Our own compositor, login and boot animation (M5). Paid features and preinstalled devices (later; a device sold with Wixzel preinstalled owes Slint's per-device fee, m4-toolkit.md). The Surface and generic arm64 images, until they're booted on their hardware.
