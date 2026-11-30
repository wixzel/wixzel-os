# M4 · Raspberry Pi 5 image (arm64-rpi5)

> **Status:** built and checked in CI, 2026-11-27 (branch `m4-images`); **booted on a Raspberry Pi 5 (8 GB) the same day**, twice: first a console-only build, then a build with all the fixes from the first boot and a desktop (Hyprland), which drew its first frame on the Pi. The fixes from the second boot (below) are in CI, not yet on hardware. Scope is [m4.md §K](m4.md#k-images-updates-and-ci): the `arm64-rpi5` variant "starts as a `mkosi` image if `bootc` doesn't work with the Pi's firmware boot yet" (architecture §4.13). It's a plain, non-atomic disk image for an SD card or NVMe: no image updates or rollback yet. The desktop is stock Hyprland 0.57.2 (our `wx-hyprland` RPM, built by `.github/workflows/hyprland.yml`) with the `foot` terminal, started on login at the screen. On `m4-desktop` the image also starts the Wixzel shell (wallpaper, desktop, dock, Home), [below](#the-wixzel-desktop-in-the-image-wired-2026-11-28-branch-m4-desktop); that build is not yet in CI or on the Pi.

## What's in it

| Part | What | Where it comes from |
|---|---|---|
| Boot partition (FAT32, 512 MB, GPT type ESP) | `kernel_2712.img`, the `bcm2712*` device trees, `overlays/`, `config.txt`, `cmdline.txt` | Raspberry Pi's prebuilt firmware repository at tag `1.20260915` (kernel 6.18.50, 16 KB pages), SHA-256 pinned in `image/rpi5/firmware`; `config.txt` from `image/rpi5/config.txt`; `cmdline.txt` written by `build.sh` |
| Root partition (ext4) | Fedora 44 aarch64, a small package set (`image/rpi5/mkosi.conf`), our services' RPM, Raspberry Pi's kernel modules (`6.18.50-v8-16k+`) | Fedora's repositories through `mkosi` 26; our RPM from `image/build-rpm.sh` (the same RPM as the `bootc` image) |

The same settings as the `bootc` image ([m4-images.md](m4-images.md)), from `image/rootfs`: our `os-release`, `generic-logos` instead of Fedora's, no firewalld, tuned, abrt or PackageKit, static nftables rules, zram, logs in memory, `capd` as a user service with the default-deny policy, the SSH server off. Fedora's kernel and bootloader aren't installed: the Pi's own firmware loads Raspberry Pi's kernel from the FAT partition, with no initrd (the kernel has ext4, the SD controller, NVMe and GPT built in, checked in CI).

**Unit defaults** are systemd preset files (`image/rootfs/usr/lib/systemd/*-preset/`, `image/rpi5/rootfs/…/20-wixzel-rpi5.preset`), since `mkosi` applies presets last. **Logins** use Fedora's `authselect` "local" profile with `pam_systemd`.

**First boot:** the root partition grows to fill the card (`systemd-repart`, `/usr/lib/repart.d/10-root.conf`); the welcome setup (`wixzel-welcome.service`, [m4-gui-checklist.md §5](m4-gui-checklist.md)) runs full screen on tty1 and sets the language, keyboard, Wi-Fi and the first user, an administrator (`sudo`); if it can't start, `wixzel-firstboot-user` asks on the screen for the first user's name and password instead. `systemd-firstboot` is masked, so nothing asks on the console first; the time zone stays UTC until Settings sets it. No password or SSH key is in the image; root is locked.

**Hook for the compositor:** `image/rpi5/build.sh` installs every RPM in `$WX_EXTRA_RPMS` too, so the `wx-hyprland` RPM from `.github/workflows/hyprland.yml` goes in by pointing that variable at its artifact once that workflow is on `main`.

## Built and checked in CI

The `rpi5` job (`ubuntu-24.04-arm`, `fedora:44` container) builds the image with `image/rpi5/build.sh`, checks it with `image/rpi5/check.sh`, and uploads `wixzel-os-rpi5.img.xz` and its `.sha256` as the artifact `wixzel-os-rpi5` (kept 14 days). The `rpi5-boot` job runs on the runner itself (the build container has no systemd) and runs `image/rpi5/boot-check.sh`.

Current build (run 46027993888, commit 4403640): 1.1 GB image, **111 MB** as `.img.xz`, SHA-256 `3b0ee7eaa3f798d62b3ee304f6489ae625d56414be552c5fb193e8582f09cea3`. About 5 minutes for the build, plus the container boot.

**Found on the Pi 5** (bootloader 2025/03/03), with an earlier build: the bootloader found the GPT boot partition but read 0 clusters ("Unable to read partition as FAT"), because `systemd-repart` had made the FAT with 4096-byte sectors and the Pi reads only 512. Fixed with `SectorSize=512`; `check.sh` now checks it. Earlier builds (runs 46021337267 and 46024286390) have this fault; 46021337267 also had sshd on and nftables and `capd` off (`mkosi` applies presets after our script; now preset files).

**Checked without the Pi:**
- GPT with one FAT boot partition (ESP type) and an arm64 root partition with the UUID `cmdline.txt` names.
- The boot files: `kernel_2712.img`, `bcm2712-rpi-5-b.dtb` and `bcm2712d0-rpi-5-b.dtb` (both board revisions), the KMS overlay, `overlay_map.dtb`, `config.txt` (`kernel_2712.img`, 64-bit, no initramfs), `cmdline.txt` (one line, `root=PARTUUID=…`).
- The kernel and modules match (`6.18.50-v8-16k+`, read from the kernel image), `modules.dep` is built, and the modules we need are there (nf_tables, zram, vc4, v3d, brcmfmac).
- The kernel's own configuration (from its `configs` module): GPT, ext4, the SD controller and NVMe built in, 16 KB pages.
- No Fedora kernel or bootloader; every account locked; no SSH key.
- `boot-check.sh`: the root's settings (`image/check.sh`, the same checks as the `bootc` image) and a boot of the root in `systemd-nspawn`, which must settle with nftables loaded, the SSH server off and `capd` running for a user.

## On the Pi 5 (2026-11-27)

Raspberry Pi 5, 8 GB, bootloader 2025/03/03, 128 GB SD card, HDMI and Ethernet. Image from run 46027993888 (512-byte FAT), with some fixes applied by hand where noted.

| | Result |
|---|---|
| Boots | yes: Raspberry Pi's kernel, our root, systemd, first-boot setup, login |
| Page size | 16384 (16 KB) |
| Memory used at idle | **239 MB** of 8 GB (no desktop); budget is ≤ 400 MB with the desktop |
| Boot to login | **1.1 s kernel + about 1.7 s userspace** once the network wait and the repeated account prompt are out (measured 1.1 + 8.3 s with them; 6 s of that was waiting for the network); budget ≤ 20 s from SD |
| Failed units | none |
| Firewall | `table inet wixzel` loaded; from another machine on the network every probed port (22, 80, 443, 5353, 8080) is closed, ping answers |
| SSH server | disabled |
| `capd` | runs in the user session; `wxctl list`: "No capabilities are granted to you." (default deny) |
| `sudo` | works for the first user |
| GPU | `card0`, `card1`, `renderD128` (vc4 display, v3d 3D) |
| Temperature at idle | 52 °C |
| Ethernet | address by DHCP; DNS and the internet work |
| Wi-Fi | **no wireless device** (firmware); fixed, see the second boot |
| Bluetooth | firmware missing (`BCM4345C0*.hcd`); not fixed yet |

**Found on the Pi, fixed in the image (each now checked in CI):**
1. The bootloader couldn't read the boot FAT: `systemd-repart` made it with 4096-byte sectors, and the Pi reads only 512 ("Unable to read partition as FAT"). Now `SectorSize=512`.
2. The first-account prompt: no `awk` in the image, so it came back on every boot (45 s of boot waiting for input); `passwd`'s length and dictionary checks made setting a password a fight; extra Enters at the time zone list answered it. Now two plain questions (name, password twice) set with `chpasswd`, discarding earlier keypresses, run once.
3. The root partition grew to the card's size but its ext4 stayed at 520 MB (the GPT grow flag is read only when systemd finds the root itself). Now `x-systemd.growfs` in `fstab`.
4. `clear`, `reset`, `awk`, `which`, `tar` and an editor were missing. Added (`ncurses`, `gawk`, `which`, `tar`, `nano`, `bash-completion`).
5. Boot waited 6 s for the network (`NetworkManager-wait-online`). Disabled; a finalize script undoes `preset-all` turning it back on.
6. No Wi-Fi: Raspberry Pi's kernel can't load compressed firmware (`CONFIG_FW_LOADER_COMPRESS` off) and Fedora's is xz-compressed. The image unpacks it, and the Pi 5 uses the Pi 4's CYW43455 board file (same chip; **unverified on the Pi 5**).

Earlier, from CI's container boot: presets re-enabled sshd and left nftables and `capd` off; `pam_systemd` was missing.

## Second boot on the Pi 5: the desktop (2026-11-27)

Same Pi, image from run 46037605884 (commit c455205; the same image as the all-green run 46039048800, which changed only CI's checks). It has all six fixes above, the `wixzel-os` hostname, the `wx do` work-folder fix, `wixzel-selftest`, and the desktop.

| | Result |
|---|---|
| Account prompt | two questions, then login; worked first time |
| Hostname | `wixzel-os` |
| Desktop | **Hyprland starts on login at the screen and draws on the Pi's GPU**, with a `foot` terminal open (first frame anywhere) |
| Memory used, Hyprland and one `foot` window | **350 MB** of 8058 MB (7708 MB available, swap unused): about 111 MB over the console's 239 MB; budget ≤ 400 MB |
| Root file system | grew to fill the card (118 GB) |
| Wi-Fi | **the device now exists** (named `wld0`, not `wlan0`); not yet connected to a network |
| `wixzel-selftest` | 22 ok, 1 fail (its own bug: it looked for `wlan0`). Passed: no failed units, firewall on, sshd off, `sudo`, GPU, DNS and internet, `capd` and `wxctl`, `wx ps`/`requests`/`log`/`timeline`/`undo`, and a real sandboxed agent run: it wrote in its project, couldn't read `~/.ssh`, couldn't write to the home folder, couldn't reach the internet |
| Boot | 1.1 s kernel + 25.7 s userspace, but on the first boot, which includes waiting at the account prompt; a later boot isn't measured yet |
| Temperature | 56 °C with the desktop |

**Found on the second boot, fixed in the image:**
7. Hyprland showed a "hyprland-guiutils is not installed" banner and its slogan on the wallpaper. New users' config now turns off the guiutils check, the splash, the logo wallpaper, update news and the donation nag (`check.sh` checks it; Hyprland's `--verify-config` accepts it and rejects unknown keys).
8. `wixzel-selftest` looked for `wlan0`; it now finds any wireless device.

Also fixed before this boot, found by CI or in the VM: `wx do` refused its own work folder (it was inside the protected `~/.local/share/wixzel`; now `~/.cache/wixzel/orchestrator`); the build needed `xz` to unpack firmware; Hyprland's config check in CI ran as root, which Hyprland refuses.

**Not checked yet on hardware:** a Wi-Fi connection; boot time without the account prompt; a power cut after first boot (the `bootc` image loses first-boot writes, [m4-images.md](m4-images.md)); NVMe; the display at 60 fps (needs the compositor).

## Third boot on the Pi 5: the welcome setup (2026-11-28)

Aqeel ran the first image with the welcome setup, on a 2K (2560 × 1440) MSI monitor. Found, and fixed on `m4-desktop` (**not yet built in CI or booted**):

1. **The Wi-Fi list was empty**, with no spinner and no error. NetworkManager's Wi-Fi plugin needs wpa_supplicant or iwd and the image has only iwd, so it needs `wifi.backend=iwd` (`/usr/lib/NetworkManager/conf.d/50-wixzel-iwd.conf`), and iwd is now enabled by preset. polkit is now installed, with a rule letting the `wx-welcome` user scan, turn Wi-Fi on and join. The screen now shows looking, none-found and problem states (m4-gui-checklist.md §5). Not changed: rfkill and the regulatory country (the defaults are assumed fine; not checked).
2. **Red banner "started without start-hyprland":** the welcome service now runs `start-hyprland -- --config …`.
3. **The welcome didn't fit** (Hello cut off, black bars, the keyboard card clipped), **and the desktop came up 4:3 and pillarboxed**: both Hyprland configs now ask for the monitor's highest resolution at scale 1 (`hl.monitor{ mode = "highres" }`), and the welcome adapts to any size and scale. Why the output came up 4:3 isn't known yet: the monitor's mode list or preferred mode may not have been read. Needs `cat /sys/class/drm/card*-HDMI-A-*/modes` and `hyprctl monitors` from the Pi.
4. **The keyboard card listed no layouts, and Language showed only English (US):** both lists were there but squeezed to zero height by the clipped window; they now keep at least 64 px and the page scrolls.
5. **A white screen with only the pointer after setup** (blocked v0): the welcome's Hyprland session didn't end, because Hyprland 0.57 ignores `hyprctl dispatch exit`, so tty1's login for the new user never started. It is now `hyprctl dispatch "hl.dsp.exit()"`, and if the session is still up 5 s later every process of the setup user is sent SIGTERM, so setup can't leave a blank screen. The account and marker were already written by then, so restarting gets past it.
6. **The account fields' examples were a real person's name:** now "First and last name" and "Made from your name" (the username is still made from the name as it's typed). The tests and `dev/welcome-run.sh` use "Alex Morgan".
7. **The account page's buttons overlapped the fields:** the same fit bug as 3; the page now scrolls above the footer (checked at 1024 × 768, scale 2, and 2560 × 1440).

After a restart, and after Log out, the login screen shows: greetd on tty1 runs `wx-shell login` (`LoginScreen` in `ui/lock/lock.slint`, direction A) in a Hyprland session of its own as the unprivileged `wx-greeter` user (`etc/greetd/config.toml`, `usr/share/wixzel/login/hyprland.lua`). The password goes to greetd, so PAM checks it and unlocks the keyring; greetd then starts the person's desktop. The welcome's one-boot autologin is greetd's `[initial_session]` in `/run/wixzel/greetd-welcome.toml`. `check.sh` checks greetd, its config, its PAM file and the greeter user, and also the iwd backend, the iwd unit, polkit and its rule, start-hyprland and the exit dispatcher.

## The Wixzel desktop in the image (wired 2026-11-28, branch `m4-desktop`)

Built and checked locally; **not yet built in CI or booted on the Pi.** New users' Hyprland config (`/etc/skel/.config/hypr/hyprland.lua`) ends with `/usr/share/wixzel/hypr/desktop.lua` and the light Hyprland theme from `design/generated`. At login Hyprland starts:

| What | How |
|---|---|
| Wallpaper | `swaybg` with `/usr/share/backgrounds/wixzel/pastel-sea.jpg` (all eight wallpapers and their credits are in that folder) |
| Desktop surface | `wx-shell desktop`: apps, `~/Desktop`, the right-click menu, Move to Trash with Undo |
| Dock | `wx-shell`: the Wixzel mark opens Home; right-click it for the quick menu |
| Super (tap and let go) | `wx-shell home`, again to close |
| Super+Space | `wx-shell ask` |
| Super+Enter | a `foot` terminal (no terminal opens at login any more) |

Also installed: the Wixzel pointer and icon themes (`/usr/share/icons/Wixzel`, `Wixzel-Dark`, the default pointer theme through `/usr/share/icons/default/index.theme`, GTK's `settings.ini`), JetBrains Mono in `/usr/share/fonts/wixzel`, and the light `foot` theme in new users' `~/.config/foot/foot.ini`. Home and the ask bar have no Hyprland open animation (layer rules), since they draw their own. Hyprland 0.57's `--verify-config` accepts the whole config (in the VM). `check.sh` checks `wx-shell`, `swaybg`, the themes, the wallpaper, the font and that the shell starts.

**Title bars (2026-11-28):** `wx-hyprland` now also builds `hyprbars.so` (our tile-button patch) into `/usr/lib/wixzel/hyprland/lib`; the desktop config loads it when present, and the themes set its look. The image needs a wx-hyprland built with it: CI's image job takes wx-hyprland from a pinned run (`run-id` in `ci.yml`), which has to move to the first run that has the plugin. `check.sh` checks the plugin, its icons and that it's loaded and themed. Details in m4-gui-checklist.md, "Title bar on every window".

**The lock screen (2026-11-28, branch `lock-screen`, not yet built in CI or tried on the Pi):** `wx-shell lock` puts up the approved lock screen (direction A, quiet: `ui/lock/lock.slint`) on an ext-session-lock-v1 lock. The first screen gets the lock screen; every other screen, and any plugged in while locked, gets a plain dark surface. It locks on Super+L, on `loginctl lock-session` (Home's Lock item runs that), and before sleep: the dock holds a logind "delay" sleep inhibitor and lets go once the screen is locked, or after 2 s. Only one lock screen runs at a time (a `flock` on `$XDG_RUNTIME_DIR/wixzel/lock.pid`).

- **Password:** checked by pam_unix's setuid helper `/usr/sbin/unix_chkpwd` (from the `pam` package), on a worker thread, with `nonull`, so an empty password never unlocks. That is the same check pam_unix makes for a program that isn't root. It checks only the local password, so no PAM service file is added: other modules (faillock, a fingerprint reader) need libpam itself, through unsafe FFI the workspace denies. If that is wanted later, it means a small PAM helper crate allowed `unsafe`, plus `/etc/pam.d/wixzel-lock`. Wrong tries aren't counted or locked out (the design: "nothing is locked out"); unix_chkpwd logs each failure to the journal.
- **Fails closed:** if the lock screen crashes, the session stays locked (the compositor keeps the lock). Hyprland then shows its own "lock screen died" screen.
- **Getting back in:** press Super+L. It's bound with `locked = true` and `misc:allow_session_lock_restore` is on, so it starts a new lock screen in place of the dead one. If that doesn't work, press Ctrl+Alt+F2, log in on the console, and run `loginctl unlock-session` (or `pkill -f "wx-shell lock"` then `loginctl unlock-session`), then press Ctrl+Alt+F1 to get back. Over SSH, `loginctl unlock-session <id>` does the same.
- **Idle lock (proposed, not built):** dim after 4 min idle and lock at 5 min, through ext-idle-notify-v1 in the dock, with a row in Settings to change it (Never, 1, 5, 15 or 30 min). Not built: it needs Aqeel's say on the default and a Settings row.
- **Not wired yet:** the lock screen's Wi-Fi, language and power buttons do nothing yet, and its battery icon is always "high" when there's a battery.

`check.sh` checks that `unix_chkpwd` is present and setuid, and that desktop.lua binds Super+L and allows lock restore.

Not done yet: the dark theme at login, switching theme live, the boot screen, and memory on the Pi with the shell running (budget ≤ 400 MB; on the VM's debug build the dock is 20 MB, the desktop 38 MB and Home 38 MB while open).

## System updates (ADR-0026, option A; written 2026-11-30, worked on the Pi 2026-11-30)

**On the Pi, 2026-11-30:** a card flashed with build 129 found build 131 on GitHub with no token (an empty `/etc/wixzel/update-token`; the repository is public), downloaded it, installed it with `wx update install` and a restart, and came back as build 131. The 11 attack tests in `attack-suite/tests/updates.rs` pass in CI (run 131). Not yet confirmed on that card: that a file and a changed setting were kept, and `wx update back`.

A new CI build reaches a card that's already set up, keeping the account, files and settings, without reflashing. It's the interim path until the Pi image is bootc ([ADR-0021](../decisions/0021-bootc-on-the-pi.md)).

- **What an update carries:**
  - every package the image is made of: `wixzel-os` (now with the image's own files, `image/rootfs`), `wixzel-os-rpi5` (`image/rpi5/rootfs` without `fstab`, and the update target), `wixzel-desktop` (`desktop-packages.txt` as one package), and `wx-hyprland`;
  - the desktop setup, which runs again after an update.

  Not carried: the kernel, firmware, `config.txt`, `cmdline.txt`, `fstab` and partitions. Changing those still needs a reflash.
- **How it's checked:** CI signs the bundle's `manifest.json` with an Ed25519 key (the `WX_UPDATE_KEY` secret). The image trusts the public keys in `image/update-keys`. `sudo wx-sys update stage` refuses all of these: a bad signature, another target or channel, a build that isn't newer, a file that isn't a plain `.rpm` name, a size or hash that doesn't match. It copies each file into `/var/lib/wixzel/update/staged` as it hashes it, and `dnf5` installs that copy. `attack-suite/tests/updates.rs` tries each way in.
- **When it installs:** on the next restart, through `dnf5`'s offline transaction (`system-update.target`), then one more restart. `wixzel-update-settle.service` then keeps the installed bundle, and the previous one for `wx update back`.
- **Where it comes from:** a pre-release tagged `arm64-rpi5-dev-RUN_NUMBER` on the repository, made by the `rpi5` job. The same bundle is in the job's artifact, in `bundle/`. The Pi looks 10 minutes after starting and every 6 hours, or on `wx update check` / Check now. The releases are public, so no token is needed (from build 132; builds 129–131 need the file `/etc/wixzel/update-token` to exist, and an empty one works). A private fork can put a read-only token in `/etc/credstore/wixzel-update-token`.
- **Commands:**
  - `wx update check`
  - `wx update install [--from DIR]`
  - `wx update back`
  - `wx update restart`
  - `wx update status`

  `wx update status --json` is what Settings shows.

### Settings › Updates (build 132; wording approved by Aqeel 2026-11-30; on the Pi, 131 → 132 kept Wi-Fi and Chromium data and the page offered 133)

The top card, one at a time (`update_view` in `crates/wx-settings/src/system.rs`):

| State | Title | Below it | Button |
|---|---|---|---|
| Up to date | Wixzel OS is up to date | Build 131 · checked 10 minutes ago | Check now |
| Checking | Checking for updates… | | |
| Ready | Build 132 is ready to install | Built 30 Nov · the build's note | Install |
| Getting ready | Getting the update ready… | | |
| Waiting | Build 132 installs when you restart (or "Build 129 comes back…") | It takes a few minutes. Your files and settings stay. | Restart now |
| Problem | Couldn't check for updates / The update couldn't be installed | the reason | Try again |

While it checks or gets an update ready (build 134 on), the card shows a spinner, what's happening now and, while bytes move, a bar. `wx-update-fetch` and `wx-sys update stage` write `progress` (`FRACTION<TAB>TEXT`, -1 when unknown) in their state folders: "Downloading build 133 (63 of 150 MB)", "Checking and copying the update (…)", then "Preparing the install…" with no bar, because dnf5 doesn't say how far it is. The file goes when they finish.

Below it, the approved "Go back" group, only when a build is kept: "Return to build 129", "The version before this one, kept in case you need it. Your files stay.", Go back. The schedule, early-updates and metered rows stay greyed out (soon). On a system without these updates (bootc, a VM) the page shows the version and build date, as before.

The buttons start system services: `wixzel-update-fetch` (Check now), `wixzel-update-install` (`wx-sys update stage` on the downloaded bundle), `wixzel-update-back` and `wixzel-update-restart`. There's no polkit agent on the desktop, so there's no password prompt. Instead, `50-wixzel-update.rules` lets an administrator in the active local session start only these four units, with nothing else allowed. That's safe enough because each can only install a build signed with our key, or the kept previous one, checked as root. Agents and providers run under capd's user service, outside the session, so the rule doesn't match them. An attack test pins the rule to these four units and the `start` verb. A failed service leaves its message in `/run/wixzel-update/NAME.err`, which the page shows.

**Setting it up once:**
1. **The key.** Run `dev/update-key.sh NAME ~/wixzel-update-key.pem` on the Mac, commit `image/update-keys/NAME.pub`, and put the private key in the secret with `gh secret set WX_UPDATE_KEY --repo wixzel/wixzel-os < ~/wixzel-update-key.pem`. Keep an offline copy.
2. **The first update reaches the card by hand**, with no reflash and no setup redone, because the card's image has no updater yet. Download the `wixzel-os-rpi5` artifact on the Mac (`gh run download RUN -n wixzel-os-rpi5`), copy its `bundle` folder to a USB stick, and on the Pi run `sudo dnf install /run/media/$USER/STICK/bundle/*.rpm`, then restart. From then on, `wx update` does it.
3. **Builds 129–131 only:** `sudo mkdir -p /etc/wixzel && sudo touch /etc/wixzel/update-token`, so their updater runs (it needs the file, not a token). From build 132 nothing is needed.

**Shown on the Pi:** `dnf5 install --offline` with local files, and GitHub's asset redirect. **Not yet:** `dnf5 downgrade --offline` (`wx update back`). **To improve:** every update downloads all the packages, about 150 MB, even unchanged ones (build 131's `wx-hyprland` was the same as 129's). **Not proven by this design:** an update interrupted by a power cut (an RPM transaction isn't atomic; the console's `wx update back` is the way out).

**Known gap:** an existing account's `~/.config/hypr/hyprland.lua` is a copy of `desktop.lua`, `display.lua` and `theme.lua` made when the account was created, so desktop-config fixes don't reach it through an update. ADR-0026 item 6 proposes loading the system files instead; it waits on Aqeel's OK.

## bootc experiment (ADR-0021 step 5, ADR-0026 B; written 2026-11-30, not yet built in CI or tried on the Pi)

The Pi as a bootc image, on a **spare card** (it doesn't replace the image above). The CI run that builds it is opt-in: `gh workflow run ci.yml --ref BRANCH -f pi_only=true -f pi_bootc=true`.

How it's made:

- `image/rpi5/bootc-prep.sh` unpacks the pinned firmware release: Raspberry Pi's kernel goes to `/usr/lib/modules/KVER/vmlinuz` with its modules, and the device trees and overlays to `/usr/share/raspberrypi2-kernel-wixzel/KVER/boot/`. It also fetches `rpi-bootc-bootloader` v0.0.8, pinned by SHA-256 (BSD-2-Clause or Apache-2.0).
- `image/rpi5/Containerfile.bootc` builds on the generic arm64 image. Fedora's kernel comes out, the files from bootc-prep.sh go in, and dracut makes an initrd with ostree. composefs is off, because the Pi kernel's EROFS support is unchecked. `ostree-finalize-staged` runs the hook at shutdown, which copies the new deployment into a FAT slot (`bootc/entries/ostree-N/`, through `os_prefix`) and writes `tryboot.txt`. `wixzel-boot-confirm.service` runs `rpi-bootc-bootloader sync` once greetd and nftables are up, which makes a good boot the default.
- `image/rpi5/bootc-disk.sh` makes the card image. It has a FAT partition with 512-byte sectors and an ext4 root, and runs `bootc install to-filesystem --bootloader none` with `--target-imgref ghcr.io/wixzel/wixzel-os:dev-arm64-rpi5`. The first slot is written by hand, the way the hook lays out later slots.
- CI checks the image with `image/check.sh` and `WX_CHECK_RPI5_BOOTC=1`, uploads the card image as `wixzel-os-rpi5-bootc`, and pushes and signs `dev-arm64-rpi5` when the cosign secret exists.

The trial, in order. Each step is unverified until it's done on the Pi:

1. Flash the artifact onto a spare card and boot it. Expect the desktop and the welcome setup, like the package image. If it doesn't boot, read the UART (`console=ttyAMA10`).
2. `bootc status` should show the image `ghcr.io/wixzel/wixzel-os:dev-arm64-rpi5`. The registry is private, so put a token with `read:packages` in `/etc/ostree/auth.json`. If the signature policy isn't enforced for an install that came from a local image, run `bootc switch --enforce-container-sigpolicy ghcr.io/wixzel/wixzel-os:dev-arm64-rpi5` and note it.
3. Make a file and change a setting. Run a second CI build, then `sudo bootc upgrade`, then `systemctl reboot "0 tryboot"`. Check that the new build is running, that `rpi-bootc-bootloader sync` made it the default, and that the file and setting are still there. This is the m4-release check 10 for bootc.
4. Pull the power while an upgrade is staged. The old deployment should boot, because ostree finalizes only at a clean shutdown.
5. Install an image that fails its health check (for example, greetd disabled). The tryboot should fail and the next normal boot should be the old slot. Check whether greenboot rolls bootc back as well.
6. Push an unsigned image, or one signed with another key, to a test tag, and `bootc switch` to it. It must be refused.

If the trial works, `rpi-bootc-bootloader` (a POSIX sh script from outside the project) gets replaced by `wx-boot` in Rust, and the Pi moves to bootc (ADR-0026 option C).

## Security note: the Pi's kernel has no SELinux or Landlock

Raspberry Pi's kernel is built without SELinux and without Landlock (`# CONFIG_SECURITY_SELINUX is not set`, `# CONFIG_SECURITY_LANDLOCK is not set`; AppArmor is built in, with no LSMs enabled by default). So on this image the agent sandbox (ADR-0009) has its namespaces, seccomp and the egress filter, but **not** the `wixzel_agent` SELinux domain. That is weaker than on the VM and the Surface, and it has to be fixed before the Pi counts as a v0.1 target: either our own build of Raspberry Pi's kernel with SELinux turned on, or Fedora's kernel once it supports the Pi 5's RP1 chip (ADR-0005's open question). Until then, don't treat agent isolation on the Pi as equal to the other targets.

## Flashing

Download the artifact from the CI run (or `gh run download RUN --repo wixzel/wixzel-os -n wixzel-os-rpi5`), then check it:

```sh
sha256sum -c wixzel-os-rpi5.img.xz.sha256     # macOS: shasum -a 256 -c …
```

Then either:
- **Raspberry Pi Imager:** Choose OS → Use custom → `wixzel-os-rpi5.img.xz` → the SD card. Skip Imager's "OS customisation": it's for Raspberry Pi OS and doesn't apply.
- **`dd`** (Linux; `/dev/sdX` is the card, check it first, everything on it is erased):
  ```sh
  xz -dc wixzel-os-rpi5.img.xz | sudo dd of=/dev/sdX bs=4M conv=fsync status=progress
  ```

## What to look for

- **Screen (HDMI 0, next to the power socket):** the Pi's bootloader screen, then very little (quiet boot), then "Welcome to Wixzel OS. Create your account." (a user name and the password twice), then a text login. Logging in there starts the desktop (on `m4-desktop` builds: wallpaper, desktop and dock; on earlier builds a terminal); Super+Enter opens a terminal, Super opens Home, Super+C closes one, Super+M leaves. Ctrl+Alt+F2 is a plain text login. `touch ~/.config/wixzel/no-desktop` stops the desktop starting.
- **Serial** (the Pi 5's 3-pin UART connector, 115200 baud): kernel and systemd messages go there too (`console=ttyAMA10`). The first-boot prompts are on the screen only.
- **If nothing appears after the bootloader screen:** the bootloader didn't find or didn't load the kernel. A photo of the bootloader's diagnostic screen says why.
- **If the kernel starts but stops at "Waiting for root device":** the root partition wasn't found (GPT or `PARTUUID`).
- **Network:** Ethernet should work with no setup. Wi-Fi: `sudo nmcli device wifi connect "SSID" --ask`. The Wi-Fi device is `wld0`; if `nmcli device` shows no wifi device, the firmware didn't load (`dmesg | grep brcmfmac`).
- **Worth noting once logged in:** `wixzel-selftest` checks most of it in one go; also `free -m` (memory), `systemd-analyze` (boot time).
- **If the desktop doesn't start:** you're back at the text prompt with a note; the log is `$XDG_RUNTIME_DIR/hypr/*/hyprland.log` (`~/.cache/hyprland/` after a crash).
- **Drag and drop and the clipboard (ADR-0018, `m4-dnd` builds), in Files:**
  - Select: click, Ctrl-click, Shift-click, Ctrl A, and the rubber band on empty space (it scrolls at the edges).
  - Drag files between two Files windows: same drive moves, a USB drive copies, and the pill says which. Undo on the toast and Ctrl Z put them back.
  - Drag onto a sidebar place, a drive, or Trash.
  - Drag files from Files into Chromium (an upload box) and into foot (the path is typed).
  - Drop an image or text from Chromium into Files (text becomes a `.txt` file).
  - Ctrl C and Ctrl X in Files, then Ctrl V in another Files window; copy text in Settings and paste it in Chromium, and back.

## Files

| File | What |
|---|---|
| `image/rpi5/mkosi.conf` | Distribution, packages, no bootloader or kernel |
| `image/rpi5/mkosi.repart/` | The two partitions (sizes, types, the root's fixed UUID) |
| `image/rpi5/mkosi.postinst.chroot` | The trims and units, in the image |
| `image/rpi5/firmware` | The pinned Raspberry Pi firmware release and its SHA-256 |
| `image/rpi5/config.txt` | The Pi firmware's settings |
| `image/rpi5/rootfs/` | fstab, the first-boot grow, the first-user prompt, the desktop's Hyprland part (`usr/share/wixzel/hypr/desktop.lua`) |
| `image/rpi5/build.sh` | RPM, firmware, mkosi |
| `image/rpi5/check.sh`, `boot-check.sh` | The checks above |
| `image/rpi5/bundle.sh`, `sign-bundle.sh` | The update bundle and its signature (ADR-0026) |
| `image/rpi5/bootc-prep.sh`, `Containerfile.bootc`, `bootc-disk.sh`, `bootc/` | The bootc experiment (above; ADR-0021 step 5) |

Fourth boot (2026-11-28). The image from CI run 46107568611 still had no
title bars: ci.yml pinned wx-hyprland run 46028777150, from before hyprbars,
and image/rpi5/check.sh only warned. ci.yml now pins 46106870103, whose RPM
has `/usr/lib/wixzel/hyprland/lib/hyprbars.so` (checked by listing the RPM),
and the check fails without it. The Wixzel OS logo was jagged: the software
renderer shrank the 1355 × 234 PNG about 11 times without smoothing; Lockup
now draws a copy pre-scaled to its height (design/logo/scale.sh). Password
fields have an eye button that shows or hides the text. Still open: the
2560 × 1440 MSI monitor gets a 4:3 picture, likely no EDID read (Linux then
offers only modes up to 1024 × 768); waiting on `hyprctl monitors` and the
connector's `modes` and `edid` from the Pi.

The 4:3 picture: `hyprctl monitors` showed HDMI-A-1 with no make, model or
size and only 1024x768 and below, so no EDID reached the kernel. Adding
`video=HDMI-A-1:2560x1440R@60D` to cmdline.txt on the Pi gave the full
2560 x 1440 picture. That fixes this one monitor; the image doesn't carry it,
since it would force the mode on every monitor. Not known yet: whether the
cable or adapter drops DDC. A display setting with a manual mode is the
general answer.
