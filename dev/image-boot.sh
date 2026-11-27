#!/bin/sh
# Boot a Wixzel OS disk (dev/image-disk.sh) in QEMU and smoke-test it over
# SSH: on the Mac (arm64, HVF) or on Linux (x86-64, KVM).
# Usage: dev/image-boot.sh DISK.qcow2 [SSH_KEY]
#   SSH_KEY: the private key whose public half dev/image-disk.sh installed
# Leaves the VM running when WX_KEEP=1; the console log is DISK.console.
set -eu
disk=$1
key=${2:-$HOME/.ssh/id_ed25519}
port=${WX_SSH_PORT:-2222}
log=$disk.console
case "$(uname -s)-$(uname -m)" in
  Darwin-arm64)
    share=$(dirname "$(command -v qemu-system-aarch64)")/../share/qemu
    vars=$disk.vars
    [ -f "$vars" ] || { cp "$share/edk2-arm-vars.fd" "$vars"; truncate -s 64M "$vars"; }
    set -- qemu-system-aarch64 -machine virt,highmem=on -accel hvf -cpu host \
      -drive "if=pflash,format=raw,readonly=on,file=$share/edk2-aarch64-code.fd" \
      -drive "if=pflash,format=raw,file=$vars" ;;
  Linux-x86_64)
    code=/usr/share/OVMF/OVMF_CODE_4M.fd
    [ -f $code ] || code=/usr/share/edk2/ovmf/OVMF_CODE.fd
    set -- qemu-system-x86_64 -machine q35 -accel kvm -cpu host -bios "$code" ;;
  *) echo "image-boot: no QEMU setup for $(uname -s)-$(uname -m)" >&2; exit 1 ;;
esac
"$@" -smp 2 -m 2048 -drive "if=virtio,format=qcow2,file=$disk" \
  -netdev "user,id=n0,hostfwd=tcp:127.0.0.1:$port-:22" -device virtio-net-pci,netdev=n0 \
  -display none -serial "file:$log" -daemonize -pidfile "$disk.pid"
start=$(date +%s)
trap '[ "${WX_KEEP:-0}" = 1 ] || kill "$(cat "$disk.pid")" 2>/dev/null' EXIT

ssh_vm() {
  ssh -q -i "$key" -p "$port" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null \
    -o ConnectTimeout=5 -o BatchMode=yes root@127.0.0.1 "$@"
}
until ssh_vm true 2>/dev/null; do
  if [ $(( $(date +%s) - start )) -gt 300 ]; then
    echo "image-boot: no SSH after 5 minutes; console:" >&2; tail -40 "$log" >&2; exit 1
  fi
  sleep 3
done
echo "image-boot: SSH up after $(( $(date +%s) - start )) s (from QEMU start)"

ssh_vm sh -s <<'CHECKS'
set -u
fail=0
ok() { echo "ok   $1"; }
no() { echo "FAIL $1"; fail=1; }
state=$(systemctl is-system-running --wait 2>/dev/null)
[ "$state" = running ] && ok "system is running" || { no "system is $state"; systemctl --failed --no-legend; }
. /etc/os-release; echo "     $PRETTY_NAME, kernel $(uname -r), $(uname -m)"
nft list table inet wixzel >/dev/null 2>&1 && ok "nftables rules loaded" || no "no wixzel nftables table"
nft list chain inet wixzel input | grep -q "policy drop" && ok "input policy is drop" || no "input policy isn't drop"
zramctl --noheadings | grep -q zram0 && ok "zram swap: $(zramctl --noheadings --output DISKSIZE,ALGORITHM | head -1 | xargs)" || no "no zram"
journalctl --header 2>/dev/null | grep -q "/run/log/journal" && [ ! -d /var/log/journal/"$(cat /etc/machine-id)" ] && ok "journal is in memory" || no "journal isn't in memory"
grep -qw quiet /proc/cmdline && ok "quiet boot" || no "no quiet on the command line"
for u in firewalld tuned abrtd packagekit; do
  systemctl cat "$u.service" >/dev/null 2>&1 && no "$u.service exists" || ok "no $u"
done
bootc status --format=json | grep -q '"booted"' && ok "bootc sees the booted image" || no "bootc status failed"
# capd as a user, the way a session runs it.
id wxtest >/dev/null 2>&1 || useradd -m wxtest
loginctl enable-linger wxtest
for i in $(seq 1 30); do
  systemctl --user -M wxtest@ is-active wixzel-capd.service >/dev/null 2>&1 && break
  sleep 1
done
if systemctl --user -M wxtest@ is-active wixzel-capd.service >/dev/null 2>&1; then
  ok "capd runs in a user session"
  su - wxtest -c 'XDG_RUNTIME_DIR=/run/user/$(id -u) wxctl list' >/tmp/caps 2>&1 \
    && ok "wxctl lists $(grep -c . /tmp/caps) lines of capabilities" || { no "wxctl list failed"; cat /tmp/caps; }
else
  no "capd isn't running for a user"; journalctl --user -M wxtest@ -u wixzel-capd --no-pager | tail -20
fi
echo "     memory used: $(free -m | awk '/^Mem:/ {print $3}') MiB of $(free -m | awk '/^Mem:/ {print $2}') MiB"
echo "     $(systemd-analyze 2>/dev/null | head -1)"
exit $fail
CHECKS
