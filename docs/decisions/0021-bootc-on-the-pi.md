# 0021. The Pi 5 image is a bootc image, booted by the Pi's own firmware

- **Status:** Proposed
- **Date:** 2026-11-29
- **Idea:** Aqeel chose `bootc` for the Pi's updates ("bootc on the Pi"), for the v0.1 public release ([m4-release.md](../milestones/m4-release.md) §B)

## Context
The Pi 5 image is a plain `mkosi` disk image with no update path ([m4-rpi5.md](../milestones/m4-rpi5.md)). People who install v0.1 have to get fixes without reflashing, and a bad update mustn't leave the Pi unbootable. Architecture §4.13 already says the OS is one image, updated with `bootc` and rolled back if the new image fails its boot health check. The x86-64 and generic arm64 images already are `bootc` images.

The Pi is different. Its firmware (in the EEPROM) loads Raspberry Pi's kernel, device trees and `cmdline.txt` straight from the FAT boot partition. It runs no GRUB, U-Boot or UEFI, and it can't load the unified kernel image that bootc's newer backend needs. ostree, under `bootc`, keeps one kernel and initrd per deployment and tells a bootloader about them. None of its bootloader backends writes the Pi's `config.txt` or `cmdline.txt`.

What exists today (researched 2026-11-29; sources below; **nothing tried on our Pi yet**):

- **Fedora doesn't support the Pi 5 officially.** Peter Robinson's Fedora 44 test images (March 2026) boot through U-Boot's UEFI with Fedora's kernel. Testers report no NVMe or USB boot, SD hangs and lost HDMI after a reboot. None of them is an atomic or `bootc` image.
- **The Pi's firmware has A/B boot built in.** `autoboot.txt` picks the boot partition. `[tryboot]` sections and `os_prefix` point at another set of boot files. `reboot "0 tryboot"` boots the other set once, and a boot that isn't confirmed falls back by itself. Ubuntu (25.10 and later) and Bootlin's RAUC setup use it on the Pi 5 for atomic updates, with no U-Boot.
- **`rpi-bootc-bootloader`** (kfox1111, third party) does this for `bootc` images: it copies each deployment's kernel, initrd and device trees to the FAT partition and uses tryboot. Its own notes say FAT writes aren't atomic. We haven't tested it.
- `ostree-prepare-root` runs in an initramfs, so the Pi image needs an initrd, which it doesn't have today.

**Found 2026-11-30 (read, not tried):** `oci-native/archlinux-rpi` boots a bootc image (ostree backend) on a Pi 5 with the Pi's own firmware, with no U-Boot or UEFI, as this ADR plans. What it does:
- The kernel goes in `/usr/lib/modules/VER/vmlinuz`, and `dracut --no-hostonly` builds an initrd beside it with the `ostree` module.
- composefs is off (`prepare-root.conf`): whether Raspberry Pi's kernel has EROFS isn't known.
- The disk is made with `bootc install to-filesystem --bootloader none` onto partitions made in advance: a FAT boot partition, an xfs `/boot`, and an xfs root.
- `rpi-bootc-bootloader` runs from `ostree-finalize-staged.service`. It copies each deployment's files to `bootc/entries/ostree-N/` on the FAT partition and sets `os_prefix`.
- **A power cut during an update loses only the staged update**, because ostree finalizes it during a clean shutdown. The Pi comes back on the old system.

`gnathoi/juniper` (Apache-2.0) runs a bootc image on the Pi 5 too. It tries each update once with tryboot and keeps it only if a health check passes; it has tested microSD only. Both projects show the plan can work; neither is proof on our image.

## Decision
The Pi 5 image becomes a `bootc` image from the same Containerfile family as the others, keeping **Raspberry Pi's firmware, kernel and device trees**. Nothing in the boot chain changes, so the display stack stays the one that works today.

1. **An initrd.** The image gains a dracut initrd with ostree's `ostree-prepare-root`, built for Raspberry Pi's kernel.
2. **Boot slots on the FAT partition.** Each deployment's kernel, initrd, device trees and `cmdline.txt` (with its `ostree=` argument) are copied to their own directory (`os_prefix`). `config.txt`'s `[tryboot]` section names the new one.
3. **Our own small boot helper (`wx-boot`, Rust)**, run after `bootc` stages an update. It writes the new slot completely, with fsync, before anything points at it, and then reboots with tryboot. On the next boot, once the health check passes (shell, `capd` and network up, §4.13), it makes the new slot the default. The `[all]` section of `config.txt` is the one file it rewrites, written to a temporary file and renamed. If the new image doesn't pass, nothing is confirmed and the firmware boots the old slot.
4. **Rollback in Settings** points `[all]` at the previous slot, after an approval, like other system changes.
5. **Where we start:** a test on an SD card, and only then the image work. Steps:
   - Build the bootc Pi image with an initrd.
   - Install `rpi-bootc-bootloader` by hand, to learn what works.
   - Run `bootc update` and boot it with tryboot.
   - Cut the power in the middle of an update.
   - Break the new deployment on purpose, and check that the Pi comes back on the old one.
   
   `wx-boot` is written from what this test shows; it doesn't ship `rpi-bootc-bootloader`.

## Alternatives considered
- **A signed package repository with `dnf` updates.** Closest to today's image, but there's no rollback, and the image and the installed packages drift apart. Not chosen (Aqeel, 2026-11-29).
- **Two whole A/B partition pairs**, each a FAT and root (rpi-image-gen's layout, RAUC). The firmware rolls back everything, but it doubles the disk used and doesn't fit ostree, which keeps one shared object store. Kept as the fallback if `os_prefix` slots turn out to be unreliable.
- **U-Boot's UEFI, then GRUB or systemd-boot, then stock `bootc`.** The most upstream path, but NVMe boot isn't in a U-Boot release yet, and Fedora's testers report display problems. Revisit when Fedora supports the Pi 5 properly.
- **Shipping `rpi-bootc-bootloader` as is.** It's third-party code in the trusted boot path, and not in Rust (vision principle 13). We learn from it and write `wx-boot`.

## Consequences
- The Pi image updates like the other images and can roll back. This is release check 10 in m4-release.md.
- The FAT partition must hold two or three sets of boot files: an estimated 30 to 60 MB each (kernel, initrd, device trees, overlays; to be measured), within today's 512 MB.
- We keep following Raspberry Pi's kernel releases ourselves, now as part of the image.
- Not proven: that the firmware's tryboot falls back after a power cut (one report says a cold power cycle clears it), NVMe boot with this layout, and SELinux under ostree on Raspberry Pi's kernel. The first test checks the first; the other two need their own tests.
- Attack-suite tests: an update image that fails its signature check is refused; an unconfirmed boot falls back; an agent can't confirm a boot or choose the slot (only `wx-boot`, as root, at boot).

## Sources
- Fedora 44 Pi 5 images: https://discussion.fedoraproject.org/t/raspberry-pi-5-images-for-fedora-44/183204
- Pi firmware, `autoboot.txt`, tryboot, `os_prefix`: https://www.raspberrypi.com/documentation/computers/config_txt.html
- Ubuntu's tryboot A/B on the Pi: https://ubuntu.com/hardware/docs/boards/explanations/piboot-ab/
- RAUC on the Pi 5 (Bootlin): https://bootlin.com/?p=19769
- rpi-bootc-bootloader: https://github.com/kfox1111/rpi-bootc-bootloader
- bootc's composefs backend (needs a UKI and UEFI): https://bootc-dev.github.io/bootc/experimental-composefs.html
- ostree-prepare-root: https://ostreedev.github.io/ostree/man/ostree-prepare-root.html
