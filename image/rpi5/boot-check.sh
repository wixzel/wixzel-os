#!/bin/sh
# Runs image/check.sh in the Pi 5 image's root, then boots the root in
# systemd-nspawn and checks that it settles and our units run (docs/milestones/m4-rpi5.md). Needs a host where systemd
# is PID 1 (CI runs it on the runner itself, not in a container), as root.
# This is a container on the build machine's kernel, not the Pi's.
# Usage: image/rpi5/boot-check.sh IMAGE.img
set -u
img=$1
fail=0
ok() { echo "ok   $1"; }
no() { echo "FAIL $1"; fail=1; }
part() {
  sfdisk --json "$img" | tr -d ' \n' | sed 's/},{/}\n{/g' | grep '"node"' | sed -n "${1}p" \
    | sed 's/.*"start":\([0-9]*\).*"size":\([0-9]*\).*/\1 \2/' \
    | awk '{ printf "offset=%d,sizelimit=%d", $1 * 512, $2 * 512 }'
}
mnt=$(mktemp -d)
r=$mnt/root
mkdir -p "$r"
trap 'umount "$r" 2>/dev/null; rm -rf "$mnt"' EXIT
mount -o "ro,loop,$(part 2)" "$img" "$r" || { no "can't mount the root partition"; exit 1; }

# The root's own settings, the same checks as the bootc image.
cp "$(dirname "$0")/../check.sh" "$mnt/check.sh"
systemd-nspawn -q --register=no --volatile=overlay -D "$r" --bind-ro="$mnt/check.sh:/run/check.sh" \
  --pipe /bin/sh /run/check.sh || fail=1

# The first-account prompt: make an account through the real script, then
# check its password verifies (and a wrong one doesn't), and that the
# script does nothing once an account exists.
cat > "$mnt/firstuser.sh" <<'FU'
#!/bin/sh
printf 'wxfirst\nab12\nab12\n' | /usr/libexec/wixzel/firstboot-user >/tmp/fb.out 2>&1 || { cat /tmp/fb.out; exit 1; }
grep -qiE 'BAD PASSWORD|error|not found' /tmp/fb.out && { echo "passwd complained:"; cat /tmp/fb.out; exit 1; }
id -nG wxfirst | grep -qw wheel || exit 1
printf 'ab12\0' | /usr/sbin/unix_chkpwd wxfirst nullok || exit 1
printf 'wrong\0' | /usr/sbin/unix_chkpwd wxfirst nullok && exit 1
/usr/libexec/wixzel/firstboot-user </dev/null | grep -q Welcome && { echo "asked again"; exit 1; }
[ -f /home/wxfirst/.config/hypr/hyprland.lua ] || { echo "the new account has no Hyprland config"; exit 1; }
exit 0
FU
systemd-nspawn -q --register=no --volatile=overlay -D "$r" --bind-ro="$mnt/firstuser.sh:/run/firstuser.sh" \
  --pipe /bin/sh /run/firstuser.sh && ok "the first-account prompt makes a working account, once" || no "the first-account prompt"

# The desktop's config loads in the image's own Hyprland (it can't draw
# here: no GPU). Hyprland refuses root and needs a runtime folder, as on
# the Pi, where a logged-in user runs it.
hl=$(systemd-nspawn -q --register=no --volatile=overlay -D "$r" --pipe --user=nobody \
  --setenv=HOME=/tmp --setenv=XDG_RUNTIME_DIR=/tmp \
  /usr/bin/Hyprland --verify-config --config /etc/skel/.config/hypr/hyprland.lua 2>&1)
if echo "$hl" | grep -q '^config ok'; then
  ok "the desktop's config loads in Hyprland"
else
  no "Hyprland rejects the desktop's config"
  echo "$hl" | grep -vE '^\s*$' | tail -15 | sed 's/^/     /'
fi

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
  echo "unit edid-fallback $(systemctl is-enabled wixzel-edid-fallback 2>/dev/null) $(systemctl is-active wixzel-edid-fallback 2>/dev/null)"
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
  # In the container there's no monitor, so it finds nothing to do and exits.
  grep -q '^unit edid-fallback enabled active' "$out/result" \
    && ok "the fallback EDID service runs at boot" || no "the fallback EDID service doesn't run"
  grep -q '^capd active' "$out/result" && ok "capd runs in a user session" || no "capd doesn't run"
else
  no "the container boot gave no result; console:"
  tail -40 "$out/console"
fi
rm -rf "$out"
exit $fail
