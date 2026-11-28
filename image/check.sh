#!/bin/sh
# Checks a built image without booting it: run inside it, e.g.
#   podman run --rm -v ./image/check.sh:/check.sh:ro localhost/wixzel-os /check.sh
# Each line printed is one requirement from M4 §K or architecture §4.18.
set -u
fail=0
ok() { echo "ok   $1"; }
no() { echo "FAIL $1"; fail=1; }
check() { what=$1; shift; if "$@" >/dev/null 2>&1; then ok "$what"; else no "$what"; fi; }

. /usr/lib/os-release
[ "$NAME" = "Wixzel OS" ] && ok "os-release says Wixzel OS" || no "os-release says $NAME"
check "the default hostname is wixzel-os" grep -qx DEFAULT_HOSTNAME=wixzel-os /usr/lib/os-release
for p in firewalld tuned abrt PackageKit gnome-software fedora-logos; do
  if rpm -q --quiet "$p"; then no "$p is installed"; else ok "$p is not installed"; fi
done
check "generic-logos replaces fedora-logos" rpm -q generic-logos
check "our services are an RPM" rpm -q wixzel-os
for b in capd wxctl os-mcp wx wx-sys wx-sandbox wx-orchestrator wx-model wx-voice; do
  # Starts and finds its libraries: --version, or its own usage error. Not:
  # timed out (124), can't run (126), not found or a missing library (127),
  # or killed by a signal (128 and up).
  timeout 5 /usr/bin/$b --version </dev/null >/dev/null 2>&1
  code=$?
  case $code in 124|126|127) no "$b exits with $code" ;; *) [ $code -lt 128 ] && ok "$b starts" || no "$b died with $code" ;; esac
done
check "capd prints its version" /usr/bin/capd --version
# The welcome setup is packaged everywhere and turned on only where there's
# a desktop: the Pi image, whose preset enables it (image/rpi5/boot-check.sh
# runs this file in that root too).
check "the welcome setup is packaged" test -x /usr/libexec/wixzel/wx-welcome-helper
check "its sudoers rule is valid" visudo -cf /etc/sudoers.d/wixzel-welcome
if [ -f /usr/lib/systemd/system-preset/20-wixzel-rpi5.preset ]; then
  check "the welcome setup is on (the Pi's desktop)" systemctl is-enabled --quiet wixzel-welcome.service
else
  check "the welcome setup is off (no desktop here)" sh -c '! systemctl is-enabled wixzel-welcome.service >/dev/null 2>&1'
fi
n=$(ls /usr/share/wixzel/manifests/*.json | wc -l)
[ "$n" -ge 10 ] && ok "$n manifests installed" || no "only $n manifests"
pinned=1
for m in /usr/share/wixzel/manifests/*.json; do
  exe=$(sed -n 's/.*"exec": "\([^"]*\)".*/\1/p' "$m")
  sha=$(sed -n 's/.*"sha256": "\([0-9a-f]*\)".*/\1/p' "$m")
  [ "$(sha256sum "$exe" | cut -d' ' -f1)" = "$sha" ] || { no "$m is not pinned to $exe"; pinned=0; }
done
[ $pinned = 1 ] && ok "every manifest is pinned to its provider's hash"
check "nftables is enabled" systemctl is-enabled nftables.service
check "capd is enabled for user sessions" systemctl --global is-enabled wixzel-capd.service
check "sshd is not enabled" sh -c '! systemctl is-enabled sshd.service'
check "avahi is not enabled" sh -c '! systemctl is-enabled avahi-daemon.service >/dev/null 2>&1'
check "boot doesn't wait for the network" sh -c '! systemctl is-enabled NetworkManager-wait-online.service >/dev/null 2>&1'
check "zram-generator is configured" grep -q '^\[zram0\]' /usr/lib/systemd/zram-generator.conf
check "journald keeps logs in memory" grep -q '^Storage=volatile' /usr/lib/systemd/journald.conf.d/50-wixzel.conf
# bootc images carry their kernel arguments; the Pi's are in cmdline.txt.
if [ -d /usr/lib/bootc ]; then
  check "quiet boot arguments" grep -q quiet /usr/lib/bootc/kargs.d/10-wixzel.toml
fi
exit $fail
