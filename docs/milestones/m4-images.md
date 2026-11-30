# M4 · images: bootc for x86-64 and arm64-generic, and the voice test fix

> **Status:** in progress, 2026-11-27 (branch `m4-images`). Scope is [m4.md §K](m4.md#k-images-updates-and-ci). Built so far: the `bootc` image definition for `x86-64` and `arm64-generic`, built and checked in CI on both architectures and booted (arm64) in QEMU on the dev Mac; the Raspberry Pi 5 image is in [m4-rpi5.md](m4-rpi5.md). Not yet: signing, background updates and rollback, Plymouth and greetd, the `linux-surface` kernel, CI booting the x86-64 image. Since round 2 (m4-pi-issues R2.18) the desktop (Hyprland, wx-shell, the apps and first-boot setup) is in these images too, from the same package list and files as the Pi (image/desktop-packages.txt, image/desktop-setup.sh, image/rootfs); not yet booted on x86-64 or arm64-generic hardware.

## Part 1: the voice tests in CI

M3 left the voice tests red in CI (x86-64) and green in the VM (arm64): command mode heard "new paragraph" as "you paragraph", and the names WER test failed in one CI run (49.5% → 49.5%) but passed in others.

**Cause:** CI synthesized the names test set itself, and speech synthesis isn't reproducible. Regenerating the set in the same arm64 VM gave different bytes for every file than the earlier VM run; x86-64 differs more. So CI and the VM were testing different audio, and CI's audio changed from run to run.

**Fix:** the set M3's numbers were measured on is stored in the repository, `crates/voice/tests/data/names/` (1.5 MB, 44 files), with a `SHA256SUMS` the tests check (`the_names_set_is_the_stored_one`; every file listed must match, and every file must be listed). CI no longer installs espeak-ng or runs `dev/voice-names-set.sh`, which now only regenerates the stored set and its sums (only when `dev/voice-names.txt` changes; then re-measure).

**Why in the repository, not fetched like the models:** the repository is private, so a release asset would need a token in CI and in the VM; 1.5 MB is small; and the audio is the test's input, so it belongs with the numbers it produces, reviewable in the same commit.

**Result:** CI is green. On the stored audio, x86-64 CI and the arm64 VM give the same numbers to the decimal: names 43.1% → 38.5% with the vocabulary, plain sentences 5.3% → 5.3%. M3 §F's claim holds on both architectures; [m3-voice.md](m3-voice.md) says so. CI prints the numbers in a step of its own.

## Part 2: the bootc image

### What it is

`image/Containerfile`, one definition for both architectures (built on the target architecture):

1. **Build stage** (`fedora:44`): compiles our services in release mode and packages them as one RPM, `wixzel-os` (`image/build-rpm.sh`, `image/wixzel-os.spec`): `capd`, `wxctl`, `os-mcp`, `wx`, `wx-sys`, `wx-sandbox`, `wx-orchestrator`, `wx-model`, `wx-voice` in `/usr/bin` (they find each other side by side); the providers in `/usr/libexec/wixzel/providers`; their manifests in `/usr/share/wixzel/manifests`, **pinned to the installed providers' paths and SHA-256** at package time; the agent profiles; `capd`'s user unit and its policy template: **the user's own local file tools** (create a folder on the Desktop, list, search, read, create, rename, copy, delete and replace text files, system info, the quarantined reader), filled in with the user's uid by `capd-policy.sh` the first time `capd` starts (Aqeel, 2026-11-28, after the ask bar had no tools on the Pi). Agents get nothing from it; everything else stays denied until granted.
2. **Image** (`quay.io/fedora/fedora-bootc:44`):
   - our RPM, `nftables`, `zram-generator`;
   - **branding:** `fedora-logos` swapped for Fedora's neutral `generic-logos`; `/usr/lib/os-release` says "Wixzel OS 0.1 (developer preview)", `ID=wixzel`, `ID_LIKE=fedora` (`fedora-release` stays, for dnf's release version);
   - **trimmed** (architecture §4.18): firewalld, tuned, abrt, PackageKit and GNOME Software removed if present; the SSH server disabled;
   - **nftables** with static rules (`/etc/nftables/wixzel.nft`): drop incoming except replies, loopback, ICMP and DHCPv6; drop forwarding; drop-ins in `/etc/nftables/wixzel.d/`;
   - **zram:** `min(ram, 8 GB)`, zstd;
   - **journald in memory** (`Storage=volatile`, 48 MB);
   - **quiet boot** (`/usr/lib/bootc/kargs.d/10-wixzel.toml`);
   - **`capd`** as a user service for every user (`wixzel-capd.service`), starting from the default-deny policy (`~/.config/wixzel/policy.json`, created from `/usr/share/wixzel/policy.json` if missing);
   - `bootc container lint` passes.

`image/dev/Containerfile` adds what only the dev setup needs: the SSH server, a firewall drop-in for port 22, and a persistent journal for debugging. It's never shipped.

### Checked in CI

The `image` job builds the image on `ubuntu-24.04` (x86-64) and `ubuntu-24.04-arm` (arm64) and runs `image/check.sh` inside it: os-release, the removed packages, `generic-logos`, our RPM, every binary starts and finds its libraries, 16 manifests each pinned to its provider's hash, nftables and `capd` enabled, sshd disabled, zram, the in-memory journal, quiet boot.

| | x86-64 | arm64 |
|---|---|---|
| Job time (build + check) | ~5 min | ~5 min |
| Release compile (cold cache) | 2 min 46 s | 2 min 31 s |
| Image size (local, uncompressed) | 2.07 GB | 2.18 GB |

Checks that caught real bugs while building this: rpm's post-install step rewrote the providers after the spec pinned their hashes, so `capd` would have refused every provider (fixed: no post-install rewriting); the Fedora bootc base **enables sshd** (fixed: disabled).

### Booted (arm64, dev setup)

`dev/image-build.sh` builds both images in the dev VM (rootful podman, 2 compile jobs to fit 3 GB); `dev/image-disk.sh` installs the dev image onto a 12 GB disk with `bootc install to-disk --via-loopback` (root's SSH key from a throwaway key, serial console added) and converts it to qcow2 (2.1 GB); `dev/image-boot.sh` boots it in QEMU and smoke-tests it over SSH. The dev VM can't run a VM itself (no nested virtualisation on the M2), so the boot runs on the Mac with QEMU and HVF; the same script uses KVM on x86-64 Linux, for CI later.

**First boot, 2026-11-27, all checks pass:**
- SSH up 33 s after QEMU started; `systemctl is-system-running`: running, no failed units.
- Wixzel OS 0.1 (developer preview), Fedora kernel 7.3.6-200.fc44.aarch64.
- nftables table loaded, input policy drop; zram 1.9 GB zstd; journal in `/run/log/journal`; `quiet` on the kernel command line; no firewalld, tuned, abrt or PackageKit; `bootc status` sees the booted image.
- `capd` runs in a user session (a test user with lingering), and `wxctl list` answers.
- **341 MiB** memory used after boot (2 GB VM, before the desktop was added); `systemd-analyze`: 1.2 s kernel + 3.4 s initrd + 9.5 s userspace = 14.1 s.

### A USB image for the Surface Laptop 2

**Planned 2026-11-30 (Aqeel: "Surface USB first"), not built or booted yet.** Until now CI made the `x86-64` image only as a container image, which a PC can't boot. For the Surface's first test, CI also makes a disk image to write to a USB stick, so the Surface boots Wixzel from the stick and Windows stays as it is.

- **How:** `image/usb-disk.sh` runs `bootc install to-disk --via-loopback --generic-image` onto a 14 GiB raw file, as `dev/image-disk.sh` does for the VM. `--generic-image` puts the bootloader at the removable-media path (`EFI/BOOT/BOOTX64.EFI`), which any UEFI PC boots from a stick. The installed system follows `ghcr.io/wixzel/wixzel-os:dev-x86-64` for updates. The file is compressed with `xz` and kept as the run's `wixzel-os-x86-64-usb` artifact for 14 days.
- **When:** only when asked for (`surface_usb` on a manual run), like the Pi bootc experiment: it adds about 20 minutes and isn't needed on every run.
- **The kernel is Fedora's, not `linux-surface`** (§4.13 plans `linux-surface` for this target; not done). Fedora's kernel may not drive the Surface Laptop 2's built-in keyboard, touchpad or touch screen, so the first boot needs a USB keyboard and mouse at hand. Which parts work is the first result to record.
- **Secure Boot:** the image boots through Fedora's `shim`, signed with Microsoft's third-party key. The Surface's UEFI (Volume-up + power) must allow "Microsoft and 3rd party CA", or have Secure Boot off.
- **Found 2026-11-30: changing that setting broke Windows on Aqeel's Surface.** A Windows update (16 Nov 2026) had moved its boot manager to one signed with "Windows UEFI CA 2023", and had added that certificate to the firmware's Secure Boot list. Changing the Secure Boot configuration in the Surface UEFI rebuilt the list from the firmware's defaults, which have only the 2011 certificates. Read from the stick: the list (`db`) held "Microsoft Corporation UEFI CA 2011" and "Windows Production PCA 2011", and `bootmgfw.efi` was signed by "Windows UEFI CA 2023". So the firmware refused Windows ("Couldn't find a bootable operating system"), even with "Microsoft only" set again. The internal disk and its boot files were untouched; `bootloader-update.service` refused to update anything for the same reason (no 2023 certificate). **Until our boot chain is signed for the 2023 certificates, the USB instructions must say: don't change the Secure Boot setting on a PC whose Windows has had 2026's boot manager update. Turn Secure Boot off instead, and have the BitLocker recovery key at hand.** Getting Windows back (done on the Surface): Secure Boot set to None, BitLocker recovery key once, Windows starts. Adding the 2023 certificate from Windows (AvailableUpdates 0x40) can't work there: with Secure Boot off the Surface deletes `db` (Get-SecureBootUEFI: "Variable is currently undefined"), and turning it on loads the 2011-only defaults again. Nor can `bcdboot` put an older boot manager back: Windows' own copy (`C:\Windows\Boot\EFI`) is signed through "Windows Production PCA 2026". So Windows stays with Secure Boot off until a Surface firmware update adds the 2023 certificates to the defaults.
- **The stick adds a "Fedora" boot entry** on its first boot (shim's fallback, `EFI/BOOT/fbx64.efi`) and puts it first, so with the stick removed the PC stops at that entry. Planned: remove `fbx64.efi` from the USB image so it never touches the PC's boot list.
- **Power cuts:** the open bug below (first-boot writes lost on XFS) applies, so the first boots end with a proper shut down, not a held power button.
- **Not proven by this:** the root filesystem stays 14 GiB on a bigger stick; installing onto the Surface's own disk is a later step.

### A VM image for the MacBook Air M2

**Planned 2026-11-30 (Aqeel: test the images on "my Macbook Air M2"); built (run 46429950518) and booted on the Air the same day: it reaches the welcome setup, which needed the SELinux fix below.** The Mac can't run Wixzel natively: that needs Asahi Linux's kernel and boot chain, which is outside M4. So the Mac runs the `arm64-generic` image in a VM. The headless boot above used the dev image without the desktop, built in the dev VM. This test is the full desktop image, built in CI.

- **How:** `image/usb-disk.sh` takes the image to follow for updates as a third argument. CI's `mac-vm` job (`ubuntu-24.04-arm`) builds the image, installs it onto a 14 GiB disk following `ghcr.io/wixzel/wixzel-os:dev-arm64-generic`, and converts the disk to compressed qcow2. It keeps the disk as the run's `wixzel-os-arm64-vm` artifact for 14 days.
- **When:** only when asked for (`mac_vm` on a manual run), like `surface_usb`.
- **On the Mac:** `dev/mac-vm.sh DISK.qcow2` boots the disk in QEMU with HVF (UEFI from QEMU's own `edk2` files), in a window with a virtio GPU, USB keyboard and tablet, 4 cores and 3 GB of memory, at the Mac's own screen resolution. The Mac has 8 GB, so stop the dev VM (`limactl stop wixzel-dev`) first, or give it less (`WX_MEM=2048`).
- **Graphics are the open question.** Homebrew's QEMU has no 3D for the guest, so Hyprland has to use Mesa's software renderer (llvmpipe), if it starts at all. Expect it to be slow. Whether the desktop comes up, and how it feels, is the first result to record. If it doesn't come up, the next things to try are UTM (its virtio GPU has 3D through ANGLE) and the serial console (`WX_SERIAL=1`).
- **Not proven by this:** anything about the Mac's own hardware. This is the `arm64-generic` image on a virtual machine.

### Found: the welcome setup couldn't start where SELinux is on

**Found 2026-11-30 in the Mac VM (run 46429950518's disk); fixed in the image, not yet booted with the fix.** On the Surface stick and in the Mac VM the welcome setup failed at once ("Failed to start wixzel-welcome.service") and the console's "Create your account" prompt came instead. It wasn't the Surface's screen.

- **Cause:** our Hyprland build (`wx-hyprland`) puts its programs in `/usr/lib/wixzel/hyprland/bin/`, which Fedora's SELinux policy labels `lib_t`, as it does all of `/usr/lib`. The welcome service logs in through PAM (`PAMName=login`), so it runs in `unconfined_t`, and a domain can only be entered through a program labelled as one (`bin_t`). The journal: `Failed to execute /usr/bin/start-hyprland: Permission denied`, status 203/EXEC, and the AVC `denied { entrypoint } ... path=".../start-hyprland" tcontext=...:lib_t`. Logging in after setup starts Hyprland the same way, so it would have failed too.
- **Why the Pi never saw it:** its images install with SELinux off (`bootc install --disable-selinux`, and the mkosi image has no policy). The x86-64 and arm64-generic disks install with SELinux enforcing.
- **Proof:** with SELinux permissive for one boot (`enforcing=0`), the same disk's welcome setup started (Hyprland and its session running as `wx-welcome`).
- **Fix:** a policy module, `wixzel_hyprland` (`image/rootfs/usr/share/wixzel/selinux/wixzel_hyprland.cil`), labels `/usr/lib/wixzel/hyprland/bin(/.*)?` as `bin_t`; the Containerfile installs it with `semodule`, so `bootc install` labels the files with it. Its libraries stay `lib_t`. Tried in the VM: after `semodule -i`, `matchpathcon` gives `bin_t` for the programs and still `lib_t` for `lib/`. `image/check.sh` fails an image whose policy doesn't label `start-hyprland` `bin_t`. Not proven until a disk built with it boots enforcing.
- **Also in that boot's journal, not looked at yet:** `wixzel-firstboot-user.service` failed, with an SELinux denial of a unit start from `xdm_t`.
- **Screen size in the VM:** QEMU's virtio GPU offers modes up to 5120 × 2160, and the welcome setup's config takes the highest mode at scale 1, so its screen came up far too big. `dev/mac-vm.sh` now asks for the Mac's own resolution (2880 × 1864 on this Air) and scales the window to fit; the welcome setup still picks the highest mode, so in the VM it was set to 2880 × 1864 at scale 2 by hand (`hyprctl eval`). A real display setting for the welcome setup is a later step.

### Open: a failed boot after a power cut

**Reproduced, not fixed.** If the power goes (QEMU killed, no shutdown) shortly after the first boot, the next boot has `systemd-resolved`, `systemd-oomd` and `avahi-daemon` failing and no SSH, though the login prompt appears. Seen twice in four tries; the other two times everything passed. Fine every time:
- a reboot from inside the system;
- a clean power-off, then a new boot.

**Evidence so far:** the two boots have different machine IDs, so the first boot's `/etc/machine-id` never reached the disk. The services that fail all run as system users that `systemd-sysusers` creates on first boot, and `sshd` needs one too. So the likely cause is the first boot's writes in `/etc` (machine ID, `passwd`/`group`, keys) being lost or left empty on XFS when the power goes before they're flushed. This isn't confirmed from that boot's journal yet. Power cuts are normal on a Pi or a laptop, so before v0.1 the first boot must sync what it writes (or bake the system users into the image), with a test that kills the machine at different points of the first boot. Until then, **shut it down cleanly after its first boot.**

### Also found

- The bootc install still says Fedora in places a user can see: the EFI boot entry and folder (`EFI/fedora`, "Fedora" in the firmware's boot menu) and the default hostname (`fedora`). GRUB's menu shows our name. To fix with the boot branding (Plymouth, greetd) in §K.
- `avahi-daemon` comes with the Fedora bootc base; §4.18 has network discovery off by default, so it's now disabled (and checked).
- Image builders apply systemd presets after our own setup: `mkosi` re-enabled sshd and left nftables and `capd` off in the Pi image until the defaults moved into preset files (`image/rootfs/usr/lib/systemd/*-preset/10-wixzel.preset`), which both images now share. Caught by the Pi image's container boot.
- Model engine and speech models aren't in the image: `wx-model` needs `llama.cpp`, and our pinned build of it is for Ubuntu. The model service downloads models at run time (§4.13); the engine needs a Fedora build.

## Files

| File | What |
|---|---|
| `image/Containerfile` | The bootc image |
| `image/build-rpm.sh`, `image/wixzel-os.spec` | Our services as one RPM (shared with the Pi image) |
| `image/rootfs/` | nftables, zram, journald, kernel arguments |
| `image/os-release`, `image/policy.json`, `image/wixzel-capd.service` | Our name, the default-deny policy, `capd`'s user unit |
| `image/check.sh` | Checks a built image without booting it |
| `image/usb-disk.sh` | An image as a disk: a USB stick for a PC (`x86-64`), or the Mac VM (`arm64-generic`) |
| `dev/mac-vm.sh` | Boots the Mac VM disk in QEMU, in a window |
| `image/dev/` | The dev variant (SSH, persistent journal) |
| `dev/image-build.sh`, `dev/image-disk.sh`, `dev/image-boot.sh` | Build in the VM, install to a disk, boot and smoke-test |
| `crates/voice/tests/data/names/` | The stored names test set and its `SHA256SUMS` |
