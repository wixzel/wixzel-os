# 0026. Signed updates reach the Pi: packages now, bootc later

- **Status:** Accepted, option C (Aqeel, 2026-11-30: "go with C"). Option A is being built first; nothing of it has run on the Pi yet.
- **Date:** 2026-11-30
- **Idea:** Aqeel reflashes the SD card and redoes first-boot setup for every CI build. A new build should reach a card that's already set up, keeping the account, files and settings. Release check 10 in [m4-release.md](../milestones/m4-release.md) needs the same.

## Context
- **[ADR-0021](0021-bootc-on-the-pi.md) (proposed)** is the v0.1 plan: the Pi image becomes a `bootc` image, booted by the Pi's firmware, with tryboot rollback and our own `wx-boot`. Nothing of it is built. It begins with an SD-card experiment (initrd, `ostree-prepare-root` on Raspberry Pi's kernel, tryboot through a power cut). The experiment could fail, and then the fallback is two whole A/B partition pairs. Realistically it's weeks of work, with several Pi rounds.
- **The Pi image today** is a plain `mkosi` image: Fedora 44 on ext4, `dnf5` and the RPM database kept (`CleanPackageMetadata=no`), with Raspberry Pi's kernel and firmware on the FAT partition.
- **What we change** reaches the image three ways:
  1. **Our two RPMs.** `wixzel-os` (every crate, the providers, design assets, the units) and `wx-hyprland` (the compositor).
  2. **Image files outside any package.** `image/rootfs`, `image/rpi5/rootfs`, `os-release`, `desktop-packages.txt`, and what `desktop-setup.sh` and `mkosi.postinst.chroot` do at build time.
  3. **The kernel and firmware.** These are pinned and rarely move.

  Of the commits since 2026-11-27 that touched code or the image, 237 touched only (1), 41 touched (1) and (2), and 30 touched only (2). No commit touched (3).
- **Existing users don't get desktop fixes even after an update.** `desktop-setup.sh` *copies* `desktop.lua`, `display.lua` and `theme.lua` into `/etc/skel/.config/hypr/hyprland.lua`, so each user has a frozen copy made when the account was created. Any update path (bootc too) has to fix this, or a fix to the desktop config only reaches accounts made after it.
- **The repository is private.** CI artifacts, release assets and GHCR packages of a private repository all need a token to download. Making the update files public before the source is public would also ship GPLv3 binaries (Slint in `wx-shell`, [m4-toolkit.md](../milestones/m4-toolkit.md)) without their source. So nothing anonymous until the repo goes public (Aqeel's call, roadmap Phase 4).
- **An update must not be a way in.** Whoever can put files where the Pi fetches them (a stolen token, a LAN neighbour, a USB stick, an agent writing to the download folder) mustn't be able to install code. So the Pi checks a signature, made in CI, over everything it installs, with a key that ships in the image. The way the files travel is untrusted.

## Options

**A. Signed package updates now (interim), bootc as planned for v0.1.** CI publishes an **update bundle**: our RPMs plus a signed manifest. The Pi verifies it and installs it with `dnf5` on the next restart. This is not ADR-0021's rejected "dnf repository" as the *release* design. It's a stopgap for the test rounds, and ADR-0021 stays the v0.1 plan.
- *Reaches:* (1) at once. (2) once the image files move into packages (below). (3) never: a kernel or firmware change still means reflashing, which so far hasn't happened.
- *Rollback:* the previous bundle stays on the card, and `wx update back` reinstalls it. There's no automatic rollback at boot, but nothing in the boot chain changes, so a bad update breaks the desktop, not the boot. The console (Ctrl+Alt+F2) still works for `wx update back`.
- *Cost:* about two or three days of code, then **one last reflash** to get the updater onto the card. Or, to skip that reflash, install the first bundle by hand once (`sudo dnf install ./*.rpm` from a USB stick or Downloads), with no setup redone.

**B. bootc only (ADR-0021), nothing interim.** Do the SD-card experiment now and build `wx-boot`. This gives atomic updates, automatic rollback, and kernel and firmware updates too. But the pain lasts until the whole thing works on the Pi, likely weeks, and the experiment may push it to the A/B-partition fallback. Moving to it costs one reflash either way, since an ext4 `mkosi` card can't become an ostree card in place (`bootc install to-existing-root` with the Pi's firmware boot is untested).

**C. A, then B.** A now, for the rounds. B in parallel, as the v0.1 gate. The Settings page, the approval and owner-only rules, the token, and moving image files into packages all carry over. The signature doesn't carry over as is: bootc images are signed with cosign and checked by the container stack's policy. A's Ed25519 manifest stays for RPM bundles only.

**The other devices (x86-64 and arm64-generic).** These images are already `bootc` images, built on `fedora-bootc` with the normal UEFI and GRUB boot, so none of the Pi's firmware problem applies. They update the way Fedora's atomic images do:
- `bootc upgrade` fetches the new image in the background, and it's applied on the next restart.
- `bootc rollback` goes back to the previous image.
- A boot health check (greenboot, or our own) rolls back by itself when the new image fails.

What's missing is all on our side ([m4-images.md](../milestones/m4-images.md): "Not yet: signing, background updates and rollback"):
- CI builds and checks these images but never pushes them anywhere.
- Nothing signs them.
- The image has no pull credentials or signature policy.

The steps:
1. CI pushes each architecture's image to GHCR under one multi-arch tag per channel, e.g. `ghcr.io/wixzel/wixzel-os:dev`, with the `arm64-rpi5` variant kept apart.
2. CI signs it with cosign (sigstore).
3. The image's `/etc/containers/policy.json` requires that signature for `ghcr.io/wixzel`, with the public key shipped in the image. The check is done by bootc's own container stack, not our code.
4. The same Settings page runs `bootc upgrade` and `bootc rollback` through `wx-sys`.

While the repository is private, GHCR needs a pull token on the device (`/etc/ostree/auth.json`), the same problem and the same answer as the Pi's token.

So option A is for the Pi only, since `/usr` on a `bootc` device is read-only and `dnf install` isn't how it updates. Option B, on the other devices, is a few days of CI and image work, not weeks. Nobody runs those images on hardware yet (m4-release.md §D), so this can follow the Pi, but it's small enough to do together with the Pi's bootc work.

**Recommendation: C.** A removes nearly all the reflashing within days. B is still needed for v0.1: kernel updates, real rollback, and an atomic install that a power cut can't break.

## Decision (for option A; *shared* marks the parts every update path uses)

1. **The bundle** (A only). `manifest.json` lists, for each file, its name, size and SHA-256, plus:
   - `format`
   - `target` (`arm64-rpi5`)
   - `channel` (`dev` for now)
   - `build`: a number that only goes up (CI's run number)
   - `version`, `commit` and `built`
   - plain-words `notes`

   `manifest.json.sig` is an **Ed25519** signature over the manifest's exact bytes. The files are RPMs for A, or an image reference and digest for B.
2. **The key** (A only; bootc images get a cosign key of their own). Aqeel generates an Ed25519 key pair. The private half goes only into a GitHub Actions secret (and an offline backup). The public half is committed at `image/update-keys/` and installed to `/usr/share/wixzel/update/keys/`. The keys ship in a signed package, so a signed update can rotate them.
3. **The check** (A only; Rust, in `wx-sys`, using `ring`, which the workspace already has). The Pi refuses an update if:
   - the signature doesn't verify against a shipped key;
   - the target or channel isn't this device's;
   - its `build` isn't newer than the installed one (no replaying an old, signed, buggy build), except `wx update back` to the one kept bundle;
   - a file isn't in the manifest, or a file name has a `/` or `..`;
   - a size or hash doesn't match.

   Files are first copied into a root-only folder (`/var/lib/wixzel/update/staged`, 0700) and checked *there*, so nothing can swap them after the check.
4. **Installing** (A only). It runs on the next restart, so nothing changes under the user while they work (§4.13). `wx-sys update stage` checks the bundle and records a `dnf5 --offline` transaction. Restarting runs it in `system-update.target`, before the desktop starts, and then restarts again. New Fedora dependencies come from Fedora's own signed repositories, as at image build time. Our RPMs aren't GPG-signed: the manifest's hash is the check.
5. **Image files become packages** (A, and simpler for B). These move out of the image build into the spec:
   - `wixzel-os-image`: `image/rootfs`, `os-release`, and `desktop-setup.sh` run from `%posttrans`. The script has to be idempotent, and that gets checked.
   - `wixzel-os-rpi5`: `image/rpi5/rootfs`, except `fstab`, which stays an image file.
   - `wixzel-desktop`: a meta package whose `Requires` are `desktop-packages.txt`.

   Our `/etc` files are `%config`, so an update replaces them and keeps a `.rpmsave` of any local edit. `os-release` moving into a package means Settings' "Built …" date follows updates. The Containerfile and `mkosi` then install these packages instead of copying the folders.
6. **Users' desktop config follows the system** (*shared*; **needs Aqeel's OK**, it changes what's in users' config folder). New accounts get a `hyprland.lua` that *loads* `/usr/share/wixzel/hypr/{desktop,display,theme}.lua` instead of containing copies, and then the user's own lines. On first login after the update, an existing account's frozen file is kept as `hyprland.lua.before-update` and replaced with the new one. Not verified: that Hyprland 0.57's Lua allows `dofile` (CI's `--verify-config` check will show it).
7. **Where updates are published** (the token is *shared*; bootc images go to GHCR instead). CI's `rpi5` job also builds the bundle, signs it, and uploads it as a pre-release on the repository (tag `arm64-rpi5-dev-<run number>`), so it doesn't expire after 14 days like artifacts. The Pi gets it one of two ways:
   - **From GitHub's public releases** (the repository went public on 2026-11-30, so no token is needed; until then a read-only token was put on Aqeel's Pi). The download is done by a system service running as its own user, `wx-update`, with no other rights. A private fork can give it a read-only token through systemd's `ImportCredential=` (`/etc/credstore/wixzel-update-token`); a stolen token can read the repository but can't get anything installed, because of the signature. polkit lets an administrator at the device start it (Check now), and, from Settings › Updates, start the services that install the downloaded update, go back and restart (each runs one fixed `wx-sys update` command; m4-rpi5.md, "Settings › Updates").
   - **From a folder** (a USB stick, Downloads): `wx update --from DIR`. No token needed.

   When the repository goes public, the same releases are fetched with no token, and nothing else changes.
8. **Who may update.** Like other system changes, an update needs the user's approval: `wx-sys` runs under sudo, and Settings asks first. It's owner-only, so no agent can stage, apply or roll back an update. Agents also can't write the staged folder or the token.
9. **Settings, Updates** (wired only after asking Aqeel about the words and buttons). The design's Check now, Install updates and Go back rows get these jobs: Check now fetches and checks, Install updates means restart to install, and Go back reinstalls the kept bundle. "Get updates early" stays "Not available yet" until there's a second channel.

## Attack-suite tests (option A)
- A bundle signed by another key, or with no signature: refused, nothing staged.
- One changed byte in an RPM, or in the manifest after signing: refused.
- A file in the folder that the manifest doesn't list: never copied or installed. A manifest name with `/` or `..`: refused.
- A replayed older signed bundle, or a bundle for another target or channel: refused.
- A file swapped after the check (in the user's download folder): has no effect, because the staged copy is what's checked and installed.
- An agent calling the update: denied, because it's owner-only.

## Consequences
- Once one card has the updater, most rounds need no reflash: fixes come from Settings or `wx update`, and the account, `/home`, `/var` and settings stay as they are, because the package manager touches only the files it owns. Kernel or firmware changes, partition changes, and anything only `mkosi` does still need a reflash until bootc (B).
- Not proven by A: an update cut off by a power loss in the middle. An RPM transaction isn't atomic, and the card could be left half-updated (the console's `wx update back` is the way out). B fixes that.
- CI gets one secret (the signing key) and `contents: write` on the `rpi5` job, for the release.
- This doesn't contradict ADR-0021: bootc stays the v0.1 update system. A is marked interim in m4-release.md §B.

## How A is built (2026-11-30)
- **Package versions.** Each CI build's packages have Release = the run number, so each bundle is a real upgrade for `dnf`. `/usr/share/wixzel/update/build` holds the same number, and that's what "newer" is measured against.
- **Which packages get installed.** Only the packages whose NEVRA differs from the installed bundle's are handed to `dnf5`, so an unchanged `wx-hyprland` is skipped. Going back uses `dnf5 downgrade`.
- **After the restart.** `wixzel-update-settle.service` checks that the installed build is the staged one. It keeps that bundle as the installed one, and the one before it as the copy `wx update back` uses. If the install didn't happen, it says so and clears the staged copy.
- **Files other packages own.** `greetd`'s config, `nftables.conf` and `zram-generator.conf` belong to Fedora packages. `wixzel-os-image` keeps our copies in `/usr/share/wixzel/image-files` and puts them in place when it's installed, and again whenever those packages are updated. `/etc/fstab` stays an image file.
- **Not verified until CI and the Pi run it:**
  - `dnf5 install --offline` and `dnf5 downgrade --offline` with local RPMs on Fedora 44
  - running `desktop-setup.sh` from `%posttrans`
  - GitHub's asset redirect, followed by `wx-update-fetch`

## How the other devices are built (B, 2026-11-30; Aqeel: "skip A, start B now")
Written, not yet built in CI or run on any device:
- **CI publishes.** CI's `image` job pushes each image to `ghcr.io/wixzel/wixzel-os` with two tags: `dev-ARCH` (what installed systems follow) and `ARCH-RUN_NUMBER`. It signs each by digest with cosign, using the `COSIGN_PRIVATE_KEY` and `COSIGN_PASSWORD` secrets, made by `dev/cosign-key.sh`. The signature isn't sent to the public transparency log, because the repository is private. Without the secret, nothing is pushed.
- **The images refuse unsigned updates.** `image/bootc/` holds the signature rules: `policy.json` requires a signature from the key at `/usr/share/wixzel/update/cosign.pub` for anything under `ghcr.io/wixzel`, and `registries.d` reads the signatures that cosign attaches.
- **Background downloads, applied on restart.** `wixzel-bootc-stage.timer` runs `bootc upgrade` without `--apply`, every 6 hours. Fedora's `bootc-fetch-apply-updates.timer` is masked, because it restarts the computer by itself.
- **A health check rolls back a bad image.** greenboot is installed with `/etc/greenboot/check/required.d/50-wixzel.sh`: the firewall, the login screen, and `capd`.
- **`wx update` on a bootc system** drives `bootc`: `upgrade --check`, `upgrade`, `rollback` and `status`, each with sudo.

Not known until it runs:
- **Does `bootc upgrade` enforce the signature policy on its own?** Or does the system need `bootc switch --enforce-container-sigpolicy ghcr.io/wixzel/wixzel-os:dev-ARCH` once (community reports conflict)? An image installed from a local build follows no registry until it's switched like this anyway.
- **Pull authentication.** While the repository is private, pulling needs a token on the device, assumed to go in `/etc/ostree/auth.json` (unverified). GHCR needs a classic token with `read:packages`.
- **Rollback with greenboot.** Whether greenboot 0.16 (`greenboot-rs`) rolls back a bootc system, and which of its units have to be enabled. `image/check.sh` prints what's enabled.
- **Publishing.** Whether the Actions token may create the package in the `wixzel` organization.
