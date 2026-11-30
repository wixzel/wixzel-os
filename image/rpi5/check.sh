#!/bin/sh
# Checks the Pi 5 image without the Pi (docs/milestones/m4-rpi5.md):
# partitions, boot files, config.txt and cmdline.txt, the kernel's modules
# and config. The root's settings (image/check.sh) and a boot of the root
# in a container are image/rpi5/boot-check.sh. Runs as root (loop devices).
# QEMU can't emulate a Pi 5, so none of this shows the Pi boots it.
# Usage: image/rpi5/check.sh IMAGE.img
set -u
img=$1
here=$(cd "$(dirname "$0")" && pwd)
fail=0
ok() { echo "ok   $1"; }
no() { echo "FAIL $1"; fail=1; }

uuid=$(sed -n 's/^UUID=//p' "$here/mkosi.repart/10-root.conf")
parts=$(sfdisk --json "$img")
echo "$parts" | grep -q '"label": *"gpt"' && ok "GPT partition table" || no "not GPT"
esp=$(echo "$parts" | grep -c 'C12A7328-F81F-11D2-BA4B-00A0C93EC93B')
[ "$esp" = 1 ] && ok "one FAT boot partition (ESP type)" || no "$esp boot partitions"
# The Pi's bootloader reads only 512-byte-sector FAT ("clusters 0", "Unable
# to read partition as FAT" otherwise): bytes per sector at offset 11.
bstart=$(echo "$parts" | tr -d ' \n' | sed 's/},{/}\n{/g' | grep '"node"' | sed -n 1p | sed 's/.*"start":\([0-9]*\).*/\1/')
bps=$(dd if="$img" bs=1 skip=$((bstart * 512 + 11)) count=2 2>/dev/null | od -An -tu2 | tr -d ' ')
[ "$bps" = 512 ] && ok "boot FAT has 512-byte sectors" || no "boot FAT has $bps-byte sectors (the Pi needs 512)"
echo "$parts" | grep -qi "B921B045-1DF0-41C3-AF44-4C6F280D3FAE" && ok "an arm64 root partition" || no "no arm64 root partition"
echo "$parts" | grep -qi "\"uuid\": *\"$uuid\"" && ok "root partition UUID $uuid" || no "root partition UUID isn't $uuid"

# Partition N's offset and size in bytes, as mount options.
part() {
  sfdisk --json "$img" | tr -d ' \n' | sed 's/},{/}\n{/g' | grep '"node"' | sed -n "${1}p" \
    | sed 's/.*"start":\([0-9]*\).*"size":\([0-9]*\).*/\1 \2/' \
    | awk '{ printf "offset=%d,sizelimit=%d", $1 * 512, $2 * 512 }'
}
mnt=$(mktemp -d)
mkdir -p "$mnt/boot" "$mnt/root"
trap 'umount "$mnt/boot" "$mnt/root" 2>/dev/null; rm -rf "$mnt"' EXIT
mount -o "ro,loop,$(part 1)" "$img" "$mnt/boot" || { no "can't mount the boot partition"; exit 1; }
mount -o "ro,loop,$(part 2)" "$img" "$mnt/root" || { no "can't mount the root partition"; exit 1; }

b=$mnt/boot
for f in kernel_2712.img bcm2712-rpi-5-b.dtb bcm2712d0-rpi-5-b.dtb config.txt cmdline.txt overlays/vc4-kms-v3d-pi5.dtbo overlays/overlay_map.dtb; do
  [ -s "$b/$f" ] && ok "boot/$f" || no "boot/$f is missing"
done
grep -qx 'kernel=kernel_2712.img' "$b/config.txt" && grep -qx 'arm_64bit=1' "$b/config.txt" \
  && grep -qx 'auto_initramfs=0' "$b/config.txt" && ok "config.txt loads kernel_2712.img, 64-bit, no initramfs" || no "config.txt"
[ "$(wc -l < "$b/cmdline.txt")" = 1 ] && grep -q "root=PARTUUID=$uuid " "$b/cmdline.txt" \
  && ok "cmdline.txt is one line and names the root partition" || no "cmdline.txt"

r=$mnt/root
kver=$(ls "$r/usr/lib/modules" | grep -- '-v8-16k+$')
[ -n "$kver" ] && ok "modules for kernel $kver" || no "no -v8-16k+ modules"
[ -s "$r/usr/lib/modules/$kver/modules.dep" ] && ok "modules.dep built for $kver" || no "no modules.dep"
for m in nf_tables zram vc4 v3d brcmfmac; do
  grep -q "/$m\.ko" "$r/usr/lib/modules/$kver/modules.dep" && ok "module $m" || no "module $m missing"
done
# The kernel image names its version; it must match the modules.
if LC_ALL=C grep -qa "Linux version $kver " "$b/kernel_2712.img" \
  || { gzip -dc < "$b/kernel_2712.img" 2>/dev/null | LC_ALL=C grep -qa "Linux version $kver "; }; then
  ok "kernel_2712.img is $kver"
else
  no "kernel_2712.img isn't $kver"
fi
# The kernel's own config (configs.ko): what the image relies on.
cfg=$(mktemp)
ko=$(find "$r/usr/lib/modules/$kver" -name 'configs.ko*' | head -1)
case $ko in *.xz) xz -dc "$ko" ;; *) cat "$ko" ;; esac > "$cfg.ko"
off=$(LC_ALL=C grep -obUa IKCFG_ST "$cfg.ko" | head -1 | cut -d: -f1)
tail -c +$((off + 9)) "$cfg.ko" | gzip -dc 2>/dev/null > "$cfg"
for o in EFI_PARTITION EXT4_FS MMC_SDHCI_BRCMSTB BLK_DEV_NVME ARM64_16K_PAGES; do
  grep -qx "CONFIG_$o=y" "$cfg" && ok "kernel has $o built in" || no "kernel lacks CONFIG_$o=y"
done
for o in SECURITY_SELINUX SECURITY_LANDLOCK; do
  grep -qx "CONFIG_$o=y" "$cfg" && echo "note $o: yes" || echo "note $o: not in this kernel"
done
rm -f "$cfg" "$cfg.ko"
grep -q '^PARTLABEL=boot */boot/firmware' "$r/etc/fstab" && ok "fstab mounts the boot partition" || no "fstab"
[ -f "$r/usr/lib/repart.d/10-root.conf" ] && ok "first boot grows the root partition" || no "no repart.d"
grep -q "^PARTUUID=$uuid .*x-systemd.growfs" "$r/etc/fstab" && ok "first boot grows the root file system" || no "fstab doesn't grow the root file system"
[ -z "$(ls "$r/boot" 2>/dev/null | grep -v firmware)" ] && ! ls "$r"/usr/lib/modules | grep -q fc44 \
  && ok "no Fedora kernel or bootloader" || no "a Fedora kernel or bootloader is installed"
if awk -F: '$2 !~ /^[!*]/ { bad = 1 } END { exit !bad }' "$r/etc/shadow" 2>/dev/null; then
  no "an account has a password, or an empty one, in the image"
else
  ok "no password baked in (every account locked)"
fi
ls "$r"/root/.ssh/authorized_keys "$r"/home/*/.ssh/authorized_keys >/dev/null 2>&1 && no "an SSH key is baked in" || ok "no SSH key baked in"
# Raspberry Pi's kernel reads only uncompressed firmware.
n=$(find "$r/usr/lib/firmware" -name '*.xz' | wc -l)
[ "$n" = 0 ] && ok "firmware is uncompressed" || no "$n compressed firmware files (the Pi's kernel can't read them)"
for f in cypress/cyfmac43455-sdio.bin brcm/brcmfmac43455-sdio.bin brcm/brcmfmac43455-sdio.clm_blob brcm/brcmfmac43455-sdio.raspberrypi,5-model-b.txt; do
  [ -e "$r/usr/lib/firmware/$f" ] && ok "Wi-Fi firmware $f" || no "Wi-Fi firmware $f is missing"
done
# The desktop (Hyprland, the shell, apps, welcome, plumbing) is the same in
# every image and checked by image/check.sh, which image/rpi5/boot-check.sh
# runs in this root.
# A monitor that sends no EDID gets Wixzel's (m4-pi-issues.md §2c, §5).
[ "$(wc -c < "$r/usr/lib/firmware/edid/wixzel-fallback.bin" 2>/dev/null)" = 256 ] \
  && [ -x "$r/usr/libexec/wixzel/edid-fallback" ] \
  && [ -f "$r/usr/lib/udev/rules.d/70-wixzel-edid-fallback.rules" ] \
  && ok "display: the fallback EDID, its script and udev rule" || no "display: the fallback EDID is incomplete"
# Commands the Pi image adds to its base (image/rpi5/mkosi.conf).
for c in clear reset awk which tar nano less sudo wixzel-selftest; do
  [ -x "$r/usr/bin/$c" ] && ok "command $c" || no "command $c is missing"
done
# System updates (ADR-0026): what this system is, the build number updates
# compare, the keys, and the units (the rest is checked in the root by
# image/check.sh).
u=$r/usr/share/wixzel/update
[ "$(cat "$u/target" 2>/dev/null)" = arm64-rpi5 ] && ok "updates: target arm64-rpi5" || no "updates: no arm64-rpi5 target"
b=$(cat "$u/build" 2>/dev/null)
case $b in
  ''|*[!0-9]*) no "updates: no build number" ;;
  0) if [ -n "${GITHUB_RUN_NUMBER:-}" ]; then no "updates: build 0 in CI (WX_BUILD not passed)"; else ok "updates: build 0 (a local build)"; fi ;;
  *) ok "updates: build $b" ;;
esac
n=$(ls "$u"/keys/*.pub 2>/dev/null | wc -l)
[ "$n" -gt 0 ] && ok "updates: $n signing key(s)" || echo "WARN updates: no signing key, so this image refuses every update (image/update-keys)"
[ -x "$r/usr/bin/wx-update-fetch" ] && ok "updates: the downloader" || no "updates: no wx-update-fetch"
[ -e "$r/etc/systemd/system/timers.target.wants/wixzel-update-fetch.timer" ] \
  && [ -e "$r/etc/systemd/system/multi-user.target.wants/wixzel-update-settle.service" ] \
  && ok "updates: the timer and the settle step are on" || no "updates: the update units aren't enabled"
[ -f "$r/usr/share/wixzel/image-files/desktop-setup.sh" ] && ok "updates: the image files are packaged" || no "updates: no image-files"

exit $fail
