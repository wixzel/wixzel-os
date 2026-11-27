# M4 · Raspberry Pi 5 image (arm64-rpi5)

> **Status:** built and checked in CI, 2026-11-27 (branch `m4-images`); **not yet booted on a Pi.** Scope is [m4.md §K](m4.md#k-images-updates-and-ci): the `arm64-rpi5` variant "starts as a `mkosi` image if `bootc` doesn't work with the Pi's firmware boot yet" (architecture §4.13). It's a plain, non-atomic disk image for an SD card or NVMe: no image updates or rollback yet, and no desktop (no compositor or Wixzel shell; Hyprland is being packaged separately).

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

**Not checked, and can't be without the hardware:** that the Pi 5 boots it. QEMU can't emulate a Pi 5, and the container boot uses the CI machine's kernel, not Raspberry Pi's. What could go wrong on the Pi: the bootloader not taking the GPT boot partition (it should: the Pi 5's bootloader reads GPT), the display, Wi-Fi (Fedora's `brcmfmac-firmware` may lack the Pi 5's board file), and the first-boot prompts.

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
