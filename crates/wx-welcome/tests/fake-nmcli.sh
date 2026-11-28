#!/bin/sh
# A stand-in for nmcli, for driving the welcome setup on headless Sway: no
# cable, three networks, and "Home-5G" joins with the password "letmein".
# FAKE_NMCLI_WIFI picks a problem instead: down (NetworkManager stopped),
# none (no Wi-Fi device), unavailable (no supplicant), off (radio off and
# can't be turned on), empty (scans find nothing).
p=${FAKE_NMCLI_WIFI:-}
[ "$p" = down ] && { echo "Error: NetworkManager is not running." >&2; exit 8; }
case "$*" in
  "-t -f DEVICE,TYPE,STATE device")
    case $p in
      none) printf 'eth0:ethernet:unavailable\nlo:loopback:connected (externally)\n' ;;
      unavailable) printf 'wld0:wifi:unavailable\nlo:loopback:connected (externally)\n' ;;
      *) printf 'wld0:wifi:disconnected\nlo:loopback:connected (externally)\n' ;;
    esac ;;
  "radio wifi") [ "$p" = off ] && echo disabled || echo enabled ;;
  "radio wifi on") echo "Error: org.freedesktop.NetworkManager.enable-disable-wifi request failed: not authorized." >&2; exit 1 ;;
  "-t -f TYPE,STATE device") printf 'wifi:disconnected\nloopback:connected (externally)\n' ;;
  "-t -f IN-USE,SSID,SIGNAL,SECURITY device wifi list")
    [ "$p" = empty ] && exit 0
    if [ -e "${TMPDIR:-/tmp}/fake-nmcli-joined" ]; then c='*'; else c=' '; fi
    printf '%s:Home-5G:84:WPA2\n :Home:58:WPA2\n :Cafe Guest:22:\n :Home-5G:40:WPA2\n' "$c" ;;
  "device wifi connect Home-5G password letmein") sleep 1; : > "${TMPDIR:-/tmp}/fake-nmcli-joined"; echo "Device 'wlan0' successfully activated." ;;
  "device wifi connect "*) sleep 1; echo "Error: Connection activation failed: Secrets were required, but not provided." >&2; exit 4 ;;
  *) echo "fake-nmcli: unexpected: $*" >&2; exit 2 ;;
esac
