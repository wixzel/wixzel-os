#!/bin/sh
# Checks the Pi 5 image without the Pi (docs/milestones/m4-rpi5.md):
# partitions, boot files, config.txt and cmdline.txt, the kernel's modules
# and config, the root's settings (image/check.sh), and a boot of the root
# in systemd-nspawn with our units. Runs as root (loop devices).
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
[ -f "$r/usr/lib/repart.d/10-root.conf" ] && ok "first boot grows the root" || no "no repart.d"
[ -z "$(ls "$r/boot" 2>/dev/null | grep -v firmware)" ] && ! ls "$r"/usr/lib/modules | grep -q fc44 \
  && ok "no Fedora kernel or bootloader" || no "a Fedora kernel or bootloader is installed"
if awk -F: '$2 !~ /^[!*]/ { bad = 1 } END { exit !bad }' "$r/etc/shadow" 2>/dev/null; then
  no "an account has a password, or an empty one, in the image"
else
  ok "no password baked in (every account locked)"
fi
ls "$r"/root/.ssh/authorized_keys "$r"/home/*/.ssh/authorized_keys >/dev/null 2>&1 && no "an SSH key is baked in" || ok "no SSH key baked in"

# The root's own settings, the same checks as the bootc image.
cp "$here/../check.sh" "$mnt/check.sh"
systemd-nspawn -q --register=no --volatile=overlay -D "$r" --bind-ro="$mnt/check.sh:/run/check.sh" \
  --pipe /bin/sh /run/check.sh || fail=1

# Boot the root in a container and look at its units.
out=$(mktemp -d)
cat > "$out/wxcheck.sh" <<'CHECK'
#!/bin/sh
# Waits for the boot to settle, records what matters, powers off.
for i in $(seq 1 120); do
  s=$(systemctl is-system-running 2>/dev/null)
  case $s in running|degraded) break ;; esac
  sleep 1
done
{
  echo "state $s"
  systemctl --failed --no-legend --plain | sed 's/^/failed /'
  for u in nftables NetworkManager systemd-resolved; do echo "unit $u $(systemctl is-active $u)"; done
  echo "unit sshd $(systemctl is-enabled sshd 2>/dev/null)"
  nft list table inet wixzel >/dev/null 2>&1 && echo "nft loaded" || echo "nft missing"
  useradd -m wxtest && loginctl enable-linger wxtest
  for i in $(seq 1 30); do
    systemctl --user -M wxtest@ is-active wixzel-capd >/dev/null 2>&1 && break; sleep 1
  done
  echo "capd $(systemctl --user -M wxtest@ is-active wixzel-capd 2>&1)"
  journalctl -b --no-pager -p err | tail -20 | sed 's/^/err /'
} > /run/out/result 2>&1
systemctl poweroff
CHECK
chmod +x "$out/wxcheck.sh"
printf '[Service]\nType=simple\nExecStart=/run/out/wxcheck.sh\n' > "$out/wxcheck.service"
timeout 300 systemd-nspawn -q --register=no --volatile=overlay --private-network -D "$r" \
  --bind="$out:/run/out" --bind-ro="$out/wxcheck.service:/etc/systemd/system/wxcheck.service" \
  -b -- systemd.wants=wxcheck.service wixzel.firstboot=no systemd.firstboot=no > "$out/console" 2>&1
if [ -s "$out/result" ]; then
  sed 's/^/     /' "$out/result"
  grep -qE '^state (running|degraded)' "$out/result" && ok "the root boots in a container" || no "the root didn't finish booting"
  grep -q '^unit nftables active' "$out/result" && grep -q '^nft loaded' "$out/result" && ok "nftables rules load" || no "nftables"
  grep -q '^unit sshd disabled' "$out/result" && ok "sshd is off" || no "sshd isn't off"
  grep -q '^capd active' "$out/result" && ok "capd runs in a user session" || no "capd doesn't run"
else
  no "the container boot gave no result; console:"
  tail -40 "$out/console"
fi
rm -rf "$out"
exit $fail
