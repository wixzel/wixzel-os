#!/bin/sh
# A stand-in for nmcli, for driving Settings on headless Sway: Wi-Fi on and
# connected to "Home-5G", three other networks, no cable. "Kitchen-2.4"
# joins with the password "letmein"; anything else is a wrong password.
# State lives in $TMPDIR: the radio, the joined network, forgotten ones.
d=${TMPDIR:-/tmp}
radio=$(cat "$d/fake-nmcli-radio" 2>/dev/null || echo enabled)
joined=$(cat "$d/fake-nmcli-joined" 2>/dev/null || echo Home-5G)
case "$*" in
  "-t -f DEVICE,TYPE,STATE device") printf 'wld0:wifi:connected\nlo:loopback:connected (externally)\n' ;;
  "-t -f TYPE,STATE device") printf 'wifi:connected\nloopback:connected (externally)\n' ;;
  "radio wifi") echo "$radio" ;;
  "radio wifi on") echo enabled > "$d/fake-nmcli-radio" ;;
  "radio wifi off") echo disabled > "$d/fake-nmcli-radio" ;;
  "-t -f IN-USE,SSID,SIGNAL,SECURITY device wifi list")
    for n in "Home-5G:84:WPA2" "Kitchen-2.4:61:WPA2" "Alex's phone:72:WPA3" "Cafe Guest:22:"; do
      name=${n%%:*}
      if [ "$name" = "$joined" ]; then c='*'; else c=' '; fi
      printf '%s:%s\n' "$c" "$n"
    done ;;
  "-t -f IP4.ADDRESS device show wld0") echo "IP4.ADDRESS[1]:192.168.1.24/24" ;;
  "device wifi connect Kitchen-2.4 password letmein") sleep 1; echo Kitchen-2.4 > "$d/fake-nmcli-joined"; echo "Device 'wld0' successfully activated." ;;
  "device wifi connect Cafe Guest") sleep 1; echo "Cafe Guest" > "$d/fake-nmcli-joined" ;;
  "device wifi connect "*) sleep 1; echo "Error: Connection activation failed: Secrets were required, but not provided." >&2; exit 4 ;;
  "connection delete id "*) echo none > "$d/fake-nmcli-joined"; echo "Connection successfully deleted." ;;
  *) echo "fake-nmcli: unexpected: $*" >&2; exit 2 ;;
esac
