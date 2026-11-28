#!/bin/sh
# A stand-in for nmcli, for driving the welcome setup on headless Sway: no
# cable, three networks, and "Home-5G" joins with the password "letmein".
case "$*" in
  "-t -f TYPE,STATE device") printf 'wifi:disconnected\nloopback:connected (externally)\n' ;;
  "-t -f IN-USE,SSID,SIGNAL,SECURITY device wifi list")
    if [ -e "${TMPDIR:-/tmp}/fake-nmcli-joined" ]; then c='*'; else c=' '; fi
    printf '%s:Home-5G:84:WPA2\n :Home:58:WPA2\n :Cafe Guest:22:\n :Home-5G:40:WPA2\n' "$c" ;;
  "device wifi connect Home-5G password letmein") sleep 1; : > "${TMPDIR:-/tmp}/fake-nmcli-joined"; echo "Device 'wlan0' successfully activated." ;;
  "device wifi connect "*) sleep 1; echo "Error: Connection activation failed: Secrets were required, but not provided." >&2; exit 4 ;;
  *) echo "fake-nmcli: unexpected: $*" >&2; exit 2 ;;
esac
