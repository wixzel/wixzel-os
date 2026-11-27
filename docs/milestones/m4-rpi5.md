# M4 · Raspberry Pi 5 image (arm64-rpi5)

> **Status:** built and checked in CI, 2026-11-27 (branch `m4-images`); **booted on a Raspberry Pi 5 (8 GB) the same day**; the fixes for what that found are in CI, and the build with all of them is not yet on hardware. Scope is [m4.md §K](m4.md#k-images-updates-and-ci): the `arm64-rpi5` variant "starts as a `mkosi` image if `bootc` doesn't work with the Pi's firmware boot yet" (architecture §4.13). It's a plain, non-atomic disk image for an SD card or NVMe: no image updates or rollback yet, and no desktop (no compositor or Wixzel shell; Hyprland is being packaged separately).

## What's in it

| Part | What | Where it comes from |
|---|---|---|
| Boot partition (FAT32, 512 MB, GPT type ESP) | `kernel_2712.img`, the `bcm2712*` device trees, `overlays/`, `config.txt`, `cmdline.txt` | Raspberry Pi's prebuilt firmware repository at tag `1.20260915` (kernel 6.18.50, 16 KB pages), SHA-256 pinned in `image/rpi5/firmware`; `config.txt` from `image/rpi5/config.txt`; `cmdline.txt` written by `build.sh` |
| Root partition (ext4) | Fedora 44 aarch64, a small package set (`image/rpi5/mkosi.conf`), our services' RPM, Raspberry Pi's kernel modules (`6.18.50-v8-16k+`) | Fedora's repositories through `mkosi` 26; our RPM from `image/build-rpm.sh` (the same RPM as the `bootc` image) |

The same settings as the `bootc` image ([m4-images.md](m4-images.md)), from `image/rootfs`: our `os-release`, `generic-logos` instead of Fedora's, no firewalld, tuned, abrt or PackageKit, static nftables rules, zram, logs in memory, `capd` as a user service with the default-deny policy, the SSH server off. Fedora's kernel and bootloader aren't installed: the Pi's own firmware loads Raspberry Pi's kernel from the FAT partition, with no initrd (the kernel has ext4, the SD controller, NVMe and GPT built in, checked in CI).

**Unit defaults** are systemd preset files (`image/rootfs/usr/lib/systemd/*-preset/`, `image/rpi5/rootfs/…/20-wixzel-rpi5.preset`), since `mkosi` applies presets last. **Logins** use Fedora's `authselect` "local" profile with `pam_systemd`.

**First boot:** the root partition grows to fill the card (`systemd-repart`, `/usr/lib/repart.d/10-root.conf`); `systemd-firstboot` asks for the locale and time zone; `wixzel-firstboot-user` asks on the screen for the first user's name and password and makes them an administrator (`sudo`). No password or SSH key is in the image; root is locked.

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
| Wi-Fi | **no `wlan0`**: fixed in the image, not yet checked on the Pi |
| Bluetooth | firmware missing (`BCM4345C0*.hcd`); not fixed yet |

**Found on the Pi, fixed in the image (each now checked in CI):**
1. The bootloader couldn't read the boot FAT: `systemd-repart` made it with 4096-byte sectors, and the Pi reads only 512 ("Unable to read partition as FAT"). Now `SectorSize=512`.
2. The first-account prompt: no `awk` in the image, so it came back on every boot (45 s of boot waiting for input); `passwd`'s length and dictionary checks made setting a password a fight; extra Enters at the time zone list answered it. Now two plain questions (name, password twice) set with `chpasswd`, discarding earlier keypresses, run once.
3. The root partition grew to the card's size but its ext4 stayed at 520 MB (the GPT grow flag is read only when systemd finds the root itself). Now `x-systemd.growfs` in `fstab`.
4. `clear`, `reset`, `awk`, `which`, `tar` and an editor were missing. Added (`ncurses`, `gawk`, `which`, `tar`, `nano`, `bash-completion`).
5. Boot waited 6 s for the network (`NetworkManager-wait-online`). Disabled; a finalize script undoes `preset-all` turning it back on.
6. No Wi-Fi: Raspberry Pi's kernel can't load compressed firmware (`CONFIG_FW_LOADER_COMPRESS` off) and Fedora's is xz-compressed. The image unpacks it, and the Pi 5 uses the Pi 4's CYW43455 board file (same chip; **unverified on the Pi 5**).

Earlier, from CI's container boot: presets re-enabled sshd and left nftables and `capd` off; `pam_systemd` was missing.

**Not checked yet on hardware:** the build with all six fixes (Wi-Fi, the new prompt, growing the root); a power cut after first boot (the `bootc` image loses first-boot writes, [m4-images.md](m4-images.md)); NVMe; the display at 60 fps (needs the compositor).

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

- **Screen (HDMI 0, next to the power socket):** the Pi's bootloader screen, then very little (quiet boot), then the first-boot prompts: locale and time zone, then "Welcome to Wixzel OS. Create your account." Then a text login. No desktop yet.
- **Serial** (the Pi 5's 3-pin UART connector, 115200 baud): kernel and systemd messages go there too (`console=ttyAMA10`). The first-boot prompts are on the screen only.
- **If nothing appears after the bootloader screen:** the bootloader didn't find or didn't load the kernel. A photo of the bootloader's diagnostic screen says why.
- **If the kernel starts but stops at "Waiting for root device":** the root partition wasn't found (GPT or `PARTUUID`).
- **Network:** Ethernet should work with no setup. Wi-Fi: `sudo nmcli device wifi connect "SSID" --ask`. If `nmcli device` shows no `wlan0`, the Wi-Fi firmware is missing (`dmesg | grep brcmfmac`).
- **Worth noting once logged in:** `free -m` (idle memory), `systemd-analyze` (boot time), `systemctl --failed`, `getconf PAGESIZE` (should be 16384).

## Files

| File | What |
|---|---|
| `image/rpi5/mkosi.conf` | Distribution, packages, no bootloader or kernel |
| `image/rpi5/mkosi.repart/` | The two partitions (sizes, types, the root's fixed UUID) |
| `image/rpi5/mkosi.postinst.chroot` | The trims and units, in the image |
| `image/rpi5/firmware` | The pinned Raspberry Pi firmware release and its SHA-256 |
| `image/rpi5/config.txt` | The Pi firmware's settings |
| `image/rpi5/rootfs/` | fstab, the first-boot grow, the first-user prompt |
| `image/rpi5/build.sh` | RPM, firmware, mkosi |
| `image/rpi5/check.sh`, `boot-check.sh` | The checks above |
