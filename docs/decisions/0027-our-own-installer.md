# 0027. Our own installer: a live USB that is Wixzel, with "Install" in the welcome setup

- **Status:** Accepted (Aqeel, 2026-11-30: "Approved, start", after "Wixzel OS" replaced "Wixzel" in the screens). He chose the direction the same day ("we need the best possible, less friction for users to install and setup"; then "Our own installer" over Fedora's Anaconda). The screens are in `ui/previews/installer-preview.slint`. Nothing is built yet: step 1 below (a test ISO in CI) comes first.
- **Date:** 2026-11-30
- **Idea:** Installing should be as easy as Omarchy's: one download from os.wixzel.com, written to a USB stick, a few questions, done. It should look like Wixzel from the first screen to the desktop.

## Context

- **What a user can get today.** There's a Pi image for an SD card, an x86-64 disk image that runs Wixzel from a USB stick but installs nothing, and an arm64 VM disk (m4-images.md). None of them puts Wixzel on a PC's own disk.
- **How Omarchy does it.** It ships one ISO a release, with a `.sha256` file next to it. You write it with balenaEtcher, Rufus or Caligula, boot it with Secure Boot off, and answer about five questions. It then installs onto the internal disk, encrypted by default, either on the whole disk or in free space beside another system.
- **Fedora's installer (Anaconda)** can install a bootc image from an ISO (`anaconda-iso`). But its screens are Fedora's, which breaks §4.10 ("The UI must not look like Linux"). Hiding them with an automatic kickstart would leave a disk wiped with little warning, and no way to keep Windows.
- **A live ISO from our own image.** osbuild's `image-builder` (bootc-image-builder's successor) has a `bootc-generic-iso` type. The ISO's root filesystem is a squashfs of a bootc container image (`/LiveOS/squashfs.img`), and it boots straight into that image as a live session. Its labels and boot entries come from `/usr/lib/bootc-image-builder/iso.yaml` in the image. AlmaLinux builds its live ISOs this way. This hasn't been tried with our image yet.
- **The welcome setup** (`wx-welcome`, `ui/welcome/welcome.slint`) already runs before any login, full screen, in our design. It's a sequence of pages, with root changes going through `wx-welcome-helper` (sudoers).

## Decision

1. **One ISO per architecture,** `wixzel-os-x86-64.iso` and `wixzel-os-arm64.iso`, each with a `.sha256` file and a signature, built in CI with `image-builder --type bootc-generic-iso` from the same image the updates use. It's a hybrid ISO, so Etcher, Rufus, Ventoy, `dd` and VMs all take it. The Pi keeps its SD-card image (see 7).
2. **The stick boots into Wixzel itself,** not a separate installer system: our boot screen, then the welcome setup. Its first page offers **Try Wixzel OS**, which keeps going as today in a session that is forgotten at shutdown, or **Install on this computer**.
3. **Install asks four things, on our own pages:**
   - **Where:** the computer's disks, by name and size. The USB stick itself isn't offered.
   - **How:** use the whole disk (everything on it is erased), or the free space beside Windows. The free-space option appears only when there's enough (at least 32 GB).
   - **Encrypt:** on by default. The disk is unlocked with the TPM when there is one, else with a passphrase at start.
   - **Confirm:** one sentence that says what will be erased, with a button named for what it does ("Erase and install").

   Then a progress page, and "Remove the USB stick and restart". After the restart, the welcome setup runs on the installed system as it does on the Pi: language, Wi-Fi, account, look, and the rest.
4. **The install is `bootc install`, run by `wx-welcome-helper`** (root, behind sudoers). The welcome app only sends the choices, as fixed arguments that the helper checks: the disk by its stable `/dev/disk/by-id` name, the mode, and encryption on or off. Nothing the user types reaches a command line.
   - Whole disk: `bootc install to-disk --block-setup tpm2-luks` (or plain, if encryption is off). (Built as `to-filesystem` on our own partitions instead: see "Steps 2–4".)
   - Free space: the helper makes the partitions in the free space, and then runs `bootc install to-filesystem` into them.
   - The system installed follows `ghcr.io/wixzel/wixzel-os:<channel>-<arch>` for updates.
   - The image to install comes from the stick, so installing needs no internet: an OCI archive of the same image on the ISO, or the live root itself if bootc can install from it. Which of the two, and the ISO size that follows, is the first thing to try.
5. **No shrinking Windows.** v1 doesn't resize NTFS or BitLocker partitions. If there's too little free space, the page says how to make room in Windows (Disk Management, "Shrink Volume") and that the BitLocker recovery key should be at hand.
6. **Secure Boot:** the ISO boots through Fedora's shim, signed with Microsoft's third-party key (2011). The download page and the stick's first page say to turn Secure Boot off rather than change its setting, because of what happened on the Surface (m4-images.md). Signing for the 2023 certificates is a separate, later step.
7. **The Pi:** os.wixzel.com publishes a Raspberry Pi Imager repository file (`os_list` JSON), so Imager can list Wixzel with its image, size and checksum. Imager also writes the card. Getting into Imager's own default list is Raspberry Pi's decision, and we'd ask later.
8. **Download page:** os.wixzel.com shows one download per device, with the checksum, how to write the stick, and the Secure Boot step. The files sit on GitHub Releases of wixzel/wixzel-os until there's a better host.

## Alternatives considered

- **Anaconda ISO** (`anaconda-iso`): one CI job, so it would ship soonest. But it looks like Fedora (§4.10), and automating it away loses the choice of disk and Windows. Kept only as a fallback if the live ISO can't be made to work.
- **A separate minimal installer system** (own initramfs, text or small graphical UI): it duplicates the welcome setup and can't let you try before installing.
- **Keep the run-from-USB disk images:** no install onto the internal disk at all, and USB sticks are slow and wear out.

## Attack-suite tests

- The helper refuses a disk that isn't a whole disk listed by `lsblk` as not removable and not the boot medium, and it refuses a disk named any way other than by its `by-id` path. Each test tries the refused disk and expects a refusal.
- The helper refuses an install from anything except the image on the stick, so an image reference can't be passed in.
- `wx-welcome` can't run the helper's install except through its sudoers rule, and not at all on an installed system (no live-session marker).

## Consequences

- **Easier:** one download per PC, one look from the first screen, trying before installing, and the same image and update path as the containers.
- **Harder:**
  - Partitioning free space safely next to Windows.
  - TPM unlock across firmware updates.
  - The ISO's size, if it carries the image twice.
  - A live session that forgets what it does (an overlay in RAM, so 4 GB is the minimum on the stick).
- **To do, in order:**
  1. Build one ISO in CI from today's image and boot it in the Mac VM and on the Surface, to find out whether it works and how big it gets.
  2. Install to a whole disk from the live session, in the VM.
  3. Build the installer pages and the helper, with tests first.
  4. Free space beside Windows, on the Surface.
  5. Encryption.
  6. The Pi Imager file and the download page.
- **Open:** whether bootc can install from the live root without a second copy (it can read the stick's container storage: proven in CI, 2026-12-01); how `image-builder` handles our SELinux labels (it doesn't label the squashfs: see the next section); and arm64 PCs with UEFI beyond VMs (none to test on).

## Step 1, the test ISO (2026-11-30)

CI's `installer-iso` job (only when asked for, with `installer_iso` on a manual run) builds `wixzel-os-x86-64.iso` and `wixzel-os-arm64.iso`. It follows AlmaLinux's ISO build (atomic-ci's `build-iso` action), as osbuild documents it. Nothing of it has run yet.

- **The live layer** (`image/live/Containerfile`) is our image plus what a live boot needs:
  - `dracut-live`, and an initramfs rebuilt with `dmsquash-live`, so it finds the squashfs on the stick by the ISO's label;
  - the CD-boot GRUB, and shim and GRUB copied from bootupd's files into `/boot/efi`;
  - the ISO tools image-builder runs from inside the image: squashfs-tools, xorriso, isomd5sum and python3.

  `bootloader-update.service` is masked, so the stick doesn't touch the PC's boot list. The menu and label come from `image/live/iso.yaml`. This layer is only the live session; what gets installed is the plain image.
- **The ISO:** `image-builder build --bootc-ref localhost/wixzel-os:live --bootc-installer-payload-ref localhost/wixzel-os:ci bootc-generic-iso`, run from `ghcr.io/osbuild/image-builder-cli` with root's container storage. The payload is the plain image, kept on the ISO for an offline install.
- **SELinux is permissive in the live session** (`enforcing=0` on the stick's boot line, as AlmaLinux does). Proven in CI's VM test (2026-12-01): image-builder's `bootc-generic-iso` leaves every file on the squashfs `unlabeled_t`, so with SELinux enforcing, systemd stays in `kernel_t` and stops at start ("Failed to allocate manager object"). With `enforcing=0` it boots to the welcome setup. Aqeel chose this over labelling the squashfs ourselves (2026-12-01). What it costs: while Wixzel runs from the stick, including "Try Wixzel OS", SELinux only logs and doesn't stop anything, so the `wixzel_agent` confinement isn't enforced there; capd and the sandbox's own checks still are. The installed system isn't affected: `bootc install` labels it from the image's policy, and it boots enforcing. Labelling the squashfs, so the stick can enforce too, stays a later improvement.
- **Not built in step 1:** the Try or Install pages, the helper, a live-session marker (all three in "Steps 2–4", below), and forgetting what the live session wrote. In step 1 the live session is the plain image, and it runs the welcome setup as a first boot does.

## Try it first (planned 2026-11-30)

Aqeel: "omarchy has a try option too", then "yes" to planning one, Mac first. Omarchy's download page offers "Try it first" without installing anything: a native Mac app, a guided setup on Windows, and a session streamed to a browser tab. We plan the same, in this order.

1. **Mac (Apple Silicon), first.** A small Mac app, "Wixzel OS", runs the arm64 image in a VM and opens it in a window. It downloads the disk on its first start and keeps it, so what you do is kept between runs. The window's size becomes the screen, and the clipboard is shared with macOS.
   - **Today we have only the parts:** the `mac-vm` CI disk and `dev/mac-vm.sh` on Homebrew's QEMU. That has no 3D for the guest, so Hyprland draws in software and is slow. Using it means Terminal and a GitHub login.
   - **The first thing to try:** run the same disk under `krunkit` (libkrun), whose virtio-gpu gives a Linux guest Vulkan through Venus and MoltenVK. If it works with our Hyprland, the app is a thin wrapper around it. If it doesn't, Apple's Virtualization framework is the fallback, with a virtio GPU but no 3D for Linux guests. Nothing of this has been tried yet.
   - Tested on Aqeel's MacBook Air M2.
2. **Windows (x86-64), second.** A guided setup that makes a Hyper-V VM (or one under QEMU with Windows' hypervisor) from the x86-64 disk. GPU acceleration for a Linux guest on Windows is the open question. Tested on the Surface Laptop 2.
3. **Web, later or never.** Every visitor would get a cloud VM, paid for per visitor, running AI agents for anonymous strangers. That's a cost, a security and an abuse question first. Not planned until those have answers.

os.wixzel.com shows a "Try it first" row above the installer downloads, with only the options that work. Until the Mac app works, it shows none.

## Steps 2–4, the install (2026-12-01)

How the install is built. Proposed here first; what's proven is marked.

- **The image to install is already on the stick.** image-builder's `--bootc-installer-payload-ref` copies the plain image into the live root's container storage (`/var/lib/containers/storage`, as `localhost/wixzel-os:ci`; read from osbuild's `images` source, `OSFromContainer`). So the stick needs no second archive, and the install is `bootc install --source-imgref containers-storage:localhost/wixzel-os:ci`, run on the live system (bootc's documented way to install from outside a container, as Anaconda does). Not proven yet: whether container storage on the live root, which is an overlay in RAM, can be read there. If it can't, the helper points `CONTAINERS_STORAGE_CONF` at storage in `/run` with the stick's store as a read-only additional store.
- **The live session is marked** by `/usr/lib/wixzel/live-session`, which only the live layer has, and only the live layer has the sudoers rule for the install (`/etc/sudoers.d/wixzel-installer`). An installed system has neither, so its helper refuses the install twice over.
- **The install lives in its own crate,** `crates/wx-install` (no UI toolkit, so the attack suite can use it). `wx-welcome-helper disks` and `wx-welcome-helper install` hand their JSON to it.
  - `disks` lists the disks Wixzel can go on, from one `lsblk` call: whole disks, not removable, not read-only, nothing on them mounted, not the stick (the `WIXZEL-OS` label, or `/run/initramfs/live`), at least 32 GB. Each comes with its `/dev/disk/by-id` name, its model and size, whether Windows is on it, and whether "Beside Windows" can be offered: a GPT disk with Windows, an EFI system partition, and at least 32 GB in one free stretch. It also says whether there's a TPM 2.0.
  - `install` takes `{"disk", "mode", "encrypt", "passphrase"}` and nothing else: an unknown key (an image, a target, a command) is refused. The disk must be one `disks` lists, named by its by-id path, which must also lead to that disk. The passphrase is asked for only when there's no TPM, goes to `cryptsetup` on stdin, and is never logged.
  - The image installed is a constant, and so is the one it follows: `ghcr.io/wixzel/wixzel-os:dev-x86-64` or `dev-arm64-generic` (`--target-imgref`, as `image/usb-disk.sh`).
- **What runs:**
  - Whole disk: a new GPT table (EFI 512 MiB, `/boot` 1 GiB, the rest for the system), the system part locked with LUKS2 when asked, then `bootc install to-filesystem [--karg luks.uuid=…]`. (Not `to-disk`: see the scratch space below.)
  - Beside Windows: two partitions in the largest free stretch (`/boot` 1 GiB, then the system), Windows' own EFI partition shared, nothing moved or resized, then `bootc install to-filesystem`. Locked like the above, or with the TPM through `systemd-cryptenroll` (as bootc's `tpm2-luks` does). GRUB gets a "Windows" entry and a 5-second menu, from `/boot/grub2/custom.cfg`, which bootupd's static config reads.
  - Scratch space on the new disk: bootc unpacks each image layer into the host's `/var/tmp`, which on the stick is in RAM. The largest layer is 728 MiB compressed, and CI's VM (6 GB) ran out ("no space left on device"). So while bootc runs, `/var/tmp` is a bind mount of `lost+found/wixzel-tmp` on the new root filesystem (bootc's empty-root check skips `lost+found`), removed afterwards.
- **The pages** follow the approved drafts: Try or install, Where (disk, then Beside Windows or Erase), Lock the disk, Ready, Installing, Installed. Beyond the drafts, approved by Aqeel from screenshots (2026-12-01): two passphrase fields on Lock when there's no TPM; on Where, the line when there's too little free space (how to make room in Windows) and the message when no disk can take Wixzel; on Ready for Erase, a warning and an "Erase and install" button; and the failed state on Installing ("Try again", "Try Wixzel OS"). The progress page names the step, without a time estimate, since there's nothing to base one on.
- **Tests:** unit tests in `wx-install` for the disk list and each plan; `attack-suite/tests/installer.rs` for the ADR's attacks; and CI's `installer-test` job, which boots the ISO in QEMU, installs in both modes through the helper, starts the installed disk and checks `bootc status` and the welcome setup there.
