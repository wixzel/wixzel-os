#!/bin/sh
# Checks a built image without booting it: run inside it, e.g.
#   podman run --rm -v ./image/check.sh:/check.sh:ro localhost/wixzel-os /check.sh
# Each line printed is one requirement from M4 §K or architecture §4.18,
# or one of the desktop's (the same in every image; image/rpi5/boot-check.sh
# runs this in the Pi image's root too).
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
# The welcome setup is in every image now (m4-pi-issues.md R2.18).
check "the welcome setup is packaged" test -x /usr/libexec/wixzel/wx-welcome-helper
check "its sudoers rule is valid" visudo -cf /etc/sudoers.d/wixzel-welcome
check "the welcome setup is on" systemctl is-enabled --quiet wixzel-welcome.service
# With SELinux on, a login can only start Hyprland if its programs are
# labelled as programs (m4-images.md). Images with a policy only (not the
# Pi's mkosi root, which has none).
# The policy's own list (matchpathcon needs SELinux on, and a container
# has it off).
fc=/etc/selinux/targeted/contexts/files/file_contexts
if [ -f "$fc" ]; then
  check "SELinux labels Hyprland's programs bin_t" \
    grep -qF '/usr/lib/wixzel/hyprland/bin(/.*)?	system_u:object_r:bin_t:s0' "$fc"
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
# The user's default grants: only the user, and capd's unit fills them in.
check "capd's default policy grants only the user" sh -c \
  'grep -o "\"subject\": *\"[^\"]*\"" /usr/share/wixzel/policy.json | sort -u | grep -qx "\"subject\": \"uid/@UID@\"" && ! grep -o "\"subject\": *\"[^\"]*\"" /usr/share/wixzel/policy.json | grep -vq "uid/@UID@"'
check "capd's policy is written on first start" test -x /usr/libexec/wixzel/capd-policy.sh
check "the model service's engine runs" /usr/libexec/wixzel/llama/llama --version
check "the model service is on for user sessions" systemctl --global is-enabled wixzel-model.service
check "sshd is not enabled" sh -c '! systemctl is-enabled sshd.service'
check "avahi is not enabled" sh -c '! systemctl is-enabled avahi-daemon.service >/dev/null 2>&1'
check "boot doesn't wait for the network" sh -c '! systemctl is-enabled NetworkManager-wait-online.service >/dev/null 2>&1'
check "zram-generator is configured" grep -q '^\[zram0\]' /usr/lib/systemd/zram-generator.conf
check "journald keeps logs in memory" grep -q '^Storage=volatile' /usr/lib/systemd/journald.conf.d/50-wixzel.conf
# The desktop, the same in every image (m4-pi-issues.md R2.18): what
# image/desktop-packages.txt, image/rootfs and image/desktop-setup.sh put
# in. Paths are under $r, the root (/ here: this runs inside the image).
r=
for f in usr/bin/Hyprland usr/bin/start-hyprland usr/bin/foot usr/bin/wx-shell usr/bin/swaybg etc/profile.d/wixzel-desktop.sh; do
  # Resolve links inside the image (wx-hyprland's /usr/bin entries are absolute links).
  p=$r/$f
  [ -L "$p" ] && { t=$(readlink "$p"); case $t in /*) p=$r$t ;; *) p=${p%/*}/$t ;; esac; }
  # Programs must be executable; profile.d scripts are only read.
  { [ -f "$p" ] && { [ -x "$p" ] || [ "${f#etc/}" != "$f" ]; }; } && ok "desktop: /$f" || no "desktop: /$f is missing"
done
grep -q '^local terminal *= *"foot"' "$r/etc/skel/.config/hypr/hyprland.lua" 2>/dev/null \
  && ok "desktop: new users get a Hyprland config with foot" || no "desktop: no default Hyprland config"
grep -q 'disable_hyprland_guiutils_check *= *true' "$r/etc/skel/.config/hypr/hyprland.lua" 2>/dev/null \
  && ok "desktop: no Hyprland branding or nags" || no "desktop: Hyprland's branding and nags are on"
grep -q '^suppressMaximizeRule:set_enabled(false)' "$r/etc/skel/.config/hypr/hyprland.lua" 2>/dev/null \
  && ok "desktop: apps' own maximise buttons aren't ignored" || no "desktop: every app's maximise request is ignored"
ls "$r"/usr/share/fonts/google-noto*/ >/dev/null 2>&1 && ok "desktop: fonts" || no "desktop: no fonts"
grep -q "wx-shell desktop" "$r/etc/skel/.config/hypr/hyprland.lua" 2>/dev/null \
  && ok "desktop: the Wixzel shell starts with Hyprland" || no "desktop: the Wixzel shell doesn't start"
for d in Desktop Documents Downloads Music Pictures Videos; do
  [ -d "$r/etc/skel/$d" ] || no "home: no ~/$d in new homes"
done
grep -q XDG_DESKTOP_DIR "$r/etc/skel/.config/user-dirs.dirs" 2>/dev/null \
  && ok "home: new homes get Desktop, Documents, Downloads, Music, Pictures, Videos" || no "home: no user-dirs.dirs in new homes"
# The portals need a graphical session (m4-pi-issues.md §2l).
[ -f "$r/usr/lib/systemd/user/wixzel-session.target" ] \
  && grep -q "wixzel-session.target" "$r/etc/skel/.config/hypr/hyprland.lua" 2>/dev/null \
  && ok "desktop: Hyprland starts the graphical session" || no "desktop: nothing starts the graphical session (no portals)"
# Apps with their own title bar get our window buttons (m4-pi-issues.md §2k).
[ -f "$r/usr/share/wixzel/theme/gtk-window-buttons-light.css" ] \
  && grep -q "gtk-decoration-layout=:minimize,maximize,close" "$r/etc/gtk-3.0/settings.ini" 2>/dev/null \
  && ok "desktop: apps' own window buttons are ours" || no "desktop: apps' own window buttons aren't set"
[ -x "$r/usr/bin/xdg-open" ] && ok "links: xdg-open" || no "links: no xdg-open (apps can't open links or sign-in callbacks)"
[ -x "$r/usr/bin/update-desktop-database" ] && ok "links: update-desktop-database" || no "links: no update-desktop-database"
grep -q '^x-scheme-handler/https=chromium-browser.desktop' "$r/etc/xdg/mimeapps.list" 2>/dev/null \
  && ok "links: web links default to Chromium" || no "links: no default browser in /etc/xdg/mimeapps.list"
grep -q update-desktop-database "$r/usr/share/wixzel/hypr/desktop.lua" 2>/dev/null \
  && ok "links: the user's own apps' URL handlers are registered at login" || no "links: user URL handlers aren't registered"
# Desktop plumbing apps expect (m4-gui-checklist.md, "Desktop plumbing").
for b in xdg-user-dirs-update wl-copy grim slurp bluetoothctl gnome-keyring-daemon; do
  [ -x "$r/usr/bin/$b" ] && ok "plumbing: $b" || no "plumbing: no $b"
done
for x in xdg-desktop-portal xdg-desktop-portal-wlr; do
  [ -x "$r/usr/libexec/$x" ] && ok "plumbing: $x" || no "plumbing: no $x (portals: OpenURI, screen sharing)"
done
grep -q '^default=wlr' "$r/usr/share/xdg-desktop-portal/hyprland-portals.conf" 2>/dev/null \
  && ok "plumbing: Hyprland uses the wlr portal" || no "plumbing: no hyprland-portals.conf"
grep -q pam_gnome_keyring "$r/etc/authselect/system-auth" 2>/dev/null \
  && ok "plumbing: the login unlocks the keyring" || no "plumbing: gnome-keyring isn't in PAM (apps would ask for a keyring password)"
for u in pipewire.socket pipewire-pulse.socket wireplumber.service gnome-keyring-daemon.socket; do
  ls "$r"/etc/systemd/user/*.wants/"$u" >/dev/null 2>&1 && ok "plumbing: $u for every user" || no "plumbing: $u isn't enabled for users"
done
[ -e "$r/usr/share/glib-2.0/schemas/org.gnome.desktop.interface.gschema.xml" ] \
  && ok "plumbing: GTK's settings schemas" || no "plumbing: no gsettings-desktop-schemas (GTK file choosers crash)"
grep -q 'XCURSOR_THEME' "$r/usr/share/wixzel/hypr/desktop.lua" 2>/dev/null \
  && ok "plumbing: Hyprland uses the Wixzel pointer" || no "plumbing: no XCURSOR_THEME in desktop.lua"
for f in icons/Wixzel/index.theme icons/Wixzel/cursors/default icons/Wixzel-Dark/index.theme \
  backgrounds/wixzel/pastel-sea.jpg fonts/wixzel/JetBrainsMono-Regular.ttf wixzel/hypr/desktop.lua; do
  [ -e "$r/usr/share/$f" ] && ok "desktop: /usr/share/$f" || no "desktop: /usr/share/$f is missing"
done
grep -q "Inherits=Wixzel" "$r/usr/share/icons/default/index.theme" 2>/dev/null \
  && ok "desktop: Wixzel pointers by default" || no "desktop: not the Wixzel pointers"
# Files (m4-gui-checklist.md §6): the app, its entry and icon, and the
# default for folders, so xdg-open and the desktop open folders in it.
[ -x "$r/usr/bin/wx-files" ] && ok "files: /usr/bin/wx-files" || no "files: /usr/bin/wx-files is missing"
grep -qx 'Exec=wx-files %U' "$r/usr/share/applications/org.wixzel.Files.desktop" 2>/dev/null \
  && grep -qx 'Icon=org.wixzel.Files' "$r/usr/share/applications/org.wixzel.Files.desktop" \
  && ok "files: its app entry" || no "files: org.wixzel.Files.desktop is missing or wrong"
[ -f "$r/usr/share/icons/Wixzel/scalable/apps/org.wixzel.Files.svg" ] \
  && ok "files: its icon" || no "files: no org.wixzel.Files icon in the Wixzel theme"
grep -qx 'inode/directory=org.wixzel.Files.desktop;' "$r/etc/xdg/mimeapps.list" 2>/dev/null \
  && ok "files: the default for folders" || no "files: not the default for folders (/etc/xdg/mimeapps.list)"
# Plugged-in drives: udisks2, and the user service that mounts them.
[ -x "$r/usr/bin/udisksctl" ] && ok "files: udisks2 (udisksctl)" || no "files: udisks2 isn't installed, so drives don't mount"
[ -f "$r/usr/lib/systemd/user/wixzel-automount.service" ] \
  && [ -L "$r/etc/systemd/user/default.target.wants/wixzel-automount.service" ] \
  && ok "files: drives mount when plugged in" || no "files: wixzel-automount.service missing or not enabled"
# Agents (m4-agents.md M1, M2): the catalogue, daily updates, Super+A.
[ "$(ls "$r"/usr/share/wixzel/profiles/*.json 2>/dev/null | wc -l)" -ge 2 ] \
  && ok "agents: the catalogue's profiles" || no "agents: no profiles in /usr/share/wixzel/profiles"
[ -L "$r/etc/systemd/user/timers.target.wants/wixzel-agent-update.timer" ] \
  && ok "agents: updated daily" || no "agents: wixzel-agent-update.timer isn't enabled"
[ -L "$r/etc/systemd/user/graphical-session.target.wants/wixzel-crash-help.service" ] \
  && ok "agents: crash help watches for crashes" || no "agents: wixzel-crash-help.service isn't enabled"
[ -L "$r/etc/systemd/user/timers.target.wants/wixzel-agent-usage.timer" ] \
  && ok "agents: usage read every 15 minutes" || no "agents: wixzel-agent-usage.timer isn't enabled"
grep -q 'wx agent start' "$r/usr/share/wixzel/hypr/desktop.lua" 2>/dev/null \
  && ok "agents: Super+A opens the default agent" || no "agents: no Super+A in desktop.lua"
# Light and dark (m4-toolkit.md): both themes installed, and new users'
# Hyprland and foot configs read the stored choice.
for f in hyprland-theme-light.lua hyprland-theme-dark.lua foot.ini; do
  [ -f "$r/usr/share/wixzel/theme/$f" ] && ok "theme: /usr/share/wixzel/theme/$f" || no "theme: /usr/share/wixzel/theme/$f is missing"
done
grep -q '^\[colors-dark\]' "$r/usr/share/wixzel/theme/foot.ini" 2>/dev/null \
  && grep -q '^\[colors-light\]' "$r/usr/share/wixzel/theme/foot.ini" \
  && ok "theme: foot has both palettes" || no "theme: foot.ini lacks a palette"
grep -q 'wixzel/theme"' "$r/etc/skel/.config/hypr/hyprland.lua" 2>/dev/null \
  && grep -q 'hyprland-theme-' "$r/etc/skel/.config/hypr/hyprland.lua" \
  && ok "theme: Hyprland reads the stored choice" || no "theme: Hyprland doesn't read the stored choice"
grep -q 'wx-shell theme --apply' "$r/etc/skel/.config/hypr/hyprland.lua" 2>/dev/null \
  && ok "theme: applied at login" || no "theme: not applied at login"
grep -qx 'include=/usr/share/wixzel/theme/foot.ini' "$r/etc/skel/.config/foot/foot.ini" 2>/dev/null \
  && grep -qx 'include=~/.config/wixzel/foot-theme.ini' "$r/etc/skel/.config/foot/foot.ini" \
  && grep -qx 'initial-color-theme=light' "$r/etc/skel/.config/wixzel/foot-theme.ini" \
  && ok "theme: foot follows the choice, light by default" || no "theme: foot doesn't follow the choice"
[ -e "$r/etc/skel/.config/wixzel/theme" ] && no "theme: a choice is baked into skel" || ok "theme: light until the user picks"
# Title bars on every window (hyprbars with Wixzel's tile buttons).
# A failure: an image built against an older wx-hyprland run boots without
# them (the desktop config skips a missing plugin), as on 2026-11-28.
[ -f "$r/usr/lib/wixzel/hyprland/lib/hyprbars.so" ] \
  && ok "titlebar: hyprbars in wx-hyprland" || no "titlebar: no hyprbars.so in wx-hyprland (ci.yml pins a run before it)"
for i in minus-bold square-bold copy-bold x-bold; do
  [ -f "$r/usr/share/wixzel/titlebar/$i-14.png" ] && ok "titlebar: icon $i" || no "titlebar: icon $i is missing"
done
grep -q 'hl.plugin.load(so)' "$r/etc/skel/.config/hypr/hyprland.lua" 2>/dev/null \
  && grep -q 'tile_buttons = true' "$r/usr/share/wixzel/theme/hyprland-theme-light.lua" \
  && ok "titlebar: loaded and themed" || no "titlebar: not loaded or not themed"
# The Store (m4-store.md): the app and its entry, and Flatpak to install with.
[ -x "$r/usr/bin/wx-store" ] && ok "store: /usr/bin/wx-store" || no "store: /usr/bin/wx-store is missing"
grep -qx 'Exec=wx-store' "$r/usr/share/applications/wixzel-store.desktop" 2>/dev/null \
  && ok "store: listed as an app" || no "store: no .desktop entry"
# Settings (m4-settings.md): the app, the saved display read at login and
# on reload, the chosen wallpaper, and the network rule for wheel.
[ -x "$r/usr/bin/wx-settings" ] && ok "settings: /usr/bin/wx-settings" || no "settings: /usr/bin/wx-settings is missing"
grep -qx 'Exec=wx-settings' "$r/usr/share/applications/wixzel-settings.desktop" 2>/dev/null \
  && ok "settings: listed as an app" || no "settings: no .desktop entry"
grep -q 'wixzel/display' "$r/etc/skel/.config/hypr/hyprland.lua" 2>/dev/null \
  && grep -q 'wixzel/wallpaper' "$r/etc/skel/.config/hypr/hyprland.lua" \
  && ok "settings: display and wallpaper read at login" || no "settings: display or wallpaper not read at login"
grep -q 'isInGroup("wheel")' "$r/usr/share/polkit-1/rules.d/50-wixzel-settings-network.rules" 2>/dev/null \
  && ok "settings: network rule for wheel" || no "settings: no network rule"
# Sound reads PipeWire with pw-dump and sets it with wpctl; the input level
# and the voice record with arecord (m4-settings.md, "Sound and Voice").
for b in pw-dump wpctl arecord; do
  [ -x "$r/usr/bin/$b" ] && ok "settings: sound: $b" || no "settings: sound: no $b"
done
# The first-boot welcome setup (m4-gui-checklist.md §5).
for f in usr/bin/wx-welcome usr/libexec/wixzel/wx-welcome-helper usr/bin/wx usr/bin/nm-online \
  usr/bin/curl usr/bin/bash; do
  [ -x "$r/$f" ] && ok "welcome: /$f" || no "welcome: /$f is missing"
done
for f in usr/share/wixzel/welcome/hyprland.lua usr/lib/systemd/system/wixzel-welcome.service usr/lib/sysusers.d/wixzel-welcome.conf; do
  [ -f "$r/$f" ] && ok "welcome: /$f" || no "welcome: /$f is missing"
done
[ "$(stat -c %a "$r/etc/sudoers.d/wixzel-welcome" 2>/dev/null)" = 440 ] \
  && ok "welcome: its sudoers rule, mode 0440" || no "welcome: /etc/sudoers.d/wixzel-welcome is missing or not 0440"
[ -L "$r/etc/systemd/system/multi-user.target.wants/wixzel-welcome.service" ] \
  && ok "welcome: runs on first boot" || no "welcome: wixzel-welcome.service isn't enabled"
[ "$(readlink "$r/etc/systemd/system/systemd-firstboot.service")" = /dev/null ] \
  && ok "welcome: no systemd-firstboot questions before it" || no "welcome: systemd-firstboot isn't masked"
[ ! -e "$r/var/lib/wixzel/welcome-done" ] && ok "welcome: not marked done in the image" || no "welcome: the image is marked done"
for l in en es fr de pt it tr nl pl id vi ru ar hi bn ml ta te kn zh ja ko; do
  # UTF-8-only locales (hi_IN, vi_VN, ...) have no .utf8 suffix.
  ls -d "$r"/usr/lib/locale/${l}_*.utf8 "$r"/usr/lib/locale/${l}_[A-Z][A-Z] 2>/dev/null | grep -q . \
    && ok "welcome: locale $l" || no "welcome: no $l locale (glibc-langpack-$l)"
done
grep -q 'start-hyprland' "$r/usr/lib/systemd/system/wixzel-welcome.service" 2>/dev/null \
  && ok "welcome: Hyprland starts through start-hyprland" || no "welcome: Hyprland isn't started through start-hyprland"
grep -q 'hl.dsp.exit()' "$r/usr/share/wixzel/welcome/hyprland.lua" 2>/dev/null \
  && ok "welcome: Hyprland exits when setup ends" || no "welcome: Hyprland's exit isn't the 0.57 dispatcher"
# Any of these paths there (a link counts: its target is inside the image,
# not on this machine). `ls a b` fails when either is missing.
any() { for p in "$@"; do [ -e "$p" ] || [ -L "$p" ] && return 0; done; return 1; }
# Apps until the Wixzel Store: Flatpak, Flathub added on the first boot.
[ -x "$r/usr/bin/flatpak" ] && ok "apps: flatpak is installed" || no "apps: flatpak isn't installed"
grep -q 'xdg-config/gtk-3.0:ro' "$r/var/lib/flatpak/overrides/global" 2>/dev/null \
  && ok "apps: Flatpak apps see the account's GTK settings (window buttons)" || no "apps: no global Flatpak override for GTK settings (R2.59)"
ls "$r"/etc/systemd/system/*.wants/wixzel-flathub.timer >/dev/null 2>&1 \
  && ok "apps: Flathub is added on the first boot" || no "apps: wixzel-flathub.timer isn't enabled"
# The login screen: greetd on tty1 runs wx-shell login (etc/greetd).
[ -x "$r/usr/bin/greetd" ] || [ -x "$r/usr/sbin/greetd" ] \
  && ok "login: greetd is installed" || no "login: greetd isn't installed"
any "$r"/etc/systemd/system/*.wants/greetd.service "$r/etc/systemd/system/display-manager.service" \
  && ok "login: greetd starts at boot" || no "login: greetd.service isn't enabled"
grep -q 'user = "wx-greeter"' "$r/etc/greetd/config.toml" 2>/dev/null \
  && ok "login: greetd runs the Wixzel login screen" || no "login: /etc/greetd/config.toml isn't ours"
grep -q 'wx-shell login' "$r/usr/share/wixzel/login/hyprland.lua" 2>/dev/null \
  && ok "login: its Hyprland starts wx-shell login" || no "login: /usr/share/wixzel/login/hyprland.lua is missing"
grep -q 'Conflicts=getty@tty1.service' "$r/usr/lib/systemd/system/greetd.service.d/wixzel.conf" 2>/dev/null \
  && ok "login: tty1's text login gives way" || no "login: greetd doesn't replace getty@tty1"
any "$r"/etc/pam.d/greetd "$r"/usr/lib/pam.d/greetd \
  && ok "login: greetd's PAM service" || no "login: no PAM service for greetd"
[ -f "$r/usr/lib/sysusers.d/wixzel-greeter.conf" ] && ok "login: its own user" || no "login: no wx-greeter user"
# Wi-Fi in the welcome: NetworkManager drives iwd, and polkit lets the
# welcome user scan and join.
grep -qx 'wifi.backend=iwd' "$r/usr/lib/NetworkManager/conf.d/50-wixzel-iwd.conf" 2>/dev/null \
  && ok "wifi: NetworkManager uses iwd" || no "wifi: NetworkManager isn't set to iwd"
[ -L "$r/etc/systemd/system/multi-user.target.wants/iwd.service" ] \
  && ok "wifi: iwd starts at boot" || no "wifi: iwd.service isn't enabled"
[ -x "$r/usr/lib/polkit-1/polkitd" ] && ok "wifi: polkit" || no "wifi: polkit isn't installed"
grep -q 'wifi.scan' "$r/usr/share/polkit-1/rules.d/50-wixzel-welcome-network.rules" 2>/dev/null \
  && ok "wifi: the welcome may scan and join" || no "wifi: no polkit rule for the welcome user"
# The lock screen (wx-shell lock): pam_unix's setuid helper checks the
# password, Super+L locks and brings back a dead lock screen.
[ -u "$r/usr/sbin/unix_chkpwd" ] && ok "lock: unix_chkpwd (setuid) checks the password" \
  || no "lock: /usr/sbin/unix_chkpwd is missing or not setuid (the lock screen can't unlock)"
grep -q 'wx-shell lock' "$r/usr/share/wixzel/hypr/desktop.lua" 2>/dev/null \
  && grep -q 'allow_session_lock_restore = true' "$r/usr/share/wixzel/hypr/desktop.lua" \
  && ok "lock: Super+L locks, and relaunches a dead lock screen" || no "lock: no Super+L or lock restore in desktop.lua"
# Screenshots (Print, Shift+Print): the desktop's script and what it runs.
[ -f "$r/usr/share/wixzel/hypr/screenshot.sh" ] \
  && ok "screenshots: /usr/share/wixzel/hypr/screenshot.sh" || no "screenshots: /usr/share/wixzel/hypr/screenshot.sh is missing"
[ -f "$r/usr/share/wixzel/hypr/screen-text.sh" ] && grep -q 'screen-text.sh' "$r/usr/share/wixzel/hypr/desktop.lua" \
  && ok "screen text: Super+Shift+T" || no "screen text: screen-text.sh or its key is missing"
[ -f "$r/usr/share/wixzel/hypr/voice-key.sh" ] && grep -q 'voice-key.sh' "$r/usr/share/wixzel/hypr/desktop.lua" \
  && ok "hold-to-talk: Super+D" || no "hold-to-talk: voice-key.sh or its key is missing"
grep -q 'mainMod .. " + D", hl.dsp.exec_cmd("sh /usr/share/wixzel/hypr/voice-key.sh")' "$r/usr/share/wixzel/hypr/desktop.lua" \
  && grep -q 'wx-shell snap left' "$r/usr/share/wixzel/hypr/desktop.lua" \
  && grep -q 'wx-settings keyboard' "$r/usr/share/wixzel/hypr/desktop.lua" \
  && ok "keys: Super+D talks, Super+arrows snap, Super+K lists the keys" || no "keys: the R2.63/R2.65 binds are missing from desktop.lua"
if [ -f "$r/etc/skel/.config/hypr/hyprland.lua" ]; then
  grep -q 'mainMod .. " + V", hl.dsp.window.float' "$r/etc/skel/.config/hypr/hyprland.lua" \
    && no "keys: a new account still gets Hyprland's Super+V float toggle" || ok "keys: Hyprland's clashing example keys are gone"
fi
[ -x "$r/usr/bin/wtype" ] \
  && ok "dictation types with wtype" || no "wtype isn't in the desktop packages"
[ -x "$r/usr/bin/tesseract" ] && ok "screen text: tesseract" || no "screen text: no tesseract"
for b in grim slurp wl-copy gdbus xdg-user-dir; do
  [ -x "$r/usr/bin/$b" ] && ok "screenshots: $b" || no "screenshots: no $b"
done
# Chromium's window buttons come from GSettings through the portal, not
# gtk-*/settings.ini (m4-pi-issues.md R2.8): our default, compiled.
[ -f "$r/usr/share/glib-2.0/schemas/90-wixzel.gschema.override" ] \
  && [ "$(GSETTINGS_BACKEND=memory gsettings get org.gnome.desktop.wm.preferences button-layout 2>/dev/null)" = "':minimize,maximize,close'" ] \
  && ok "desktop: GSettings' window buttons are ours (Chromium)" || no "desktop: button-layout's default isn't ':minimize,maximize,close' (90-wixzel.gschema.override not compiled?)"
# The browser (R2.16): installed, and its entry is the one mimeapps.list names.
[ -x "$r/usr/bin/chromium-browser" ] && [ -f "$r/usr/share/applications/chromium-browser.desktop" ] \
  && ok "browser: Chromium" || no "browser: Chromium isn't installed"
# Signing in to an agent's new account opens its page here (M4).
[ -x "$r/usr/libexec/wixzel/browser-entry" ] && grep -q 'libexec/wixzel/browser-entry' "$r/usr/share/wixzel/hypr/desktop.lua" \
  && ok "browser: browsers' entries without an app's CHROME_DESKTOP, at login" || no "browser: no browser-entry at login (R2.71)"
[ -x "$r/usr/libexec/wixzel/private-browser" ] \
  && ok "browser: the private window for agents' sign-ins" || no "browser: no /usr/libexec/wixzel/private-browser"
# The Pi's system updates (ADR-0026): Fedora's dnf5 must be able to record
# an install for the next restart, which is how an update installs; and the
# packages must own the image's files, so an update can change them.
if [ -f /usr/share/wixzel/update/target ]; then
  check "updates: dnf5 can install offline" sh -c 'dnf5 install --help | grep -q -- --offline'
  check "updates: dnf5 can downgrade offline" sh -c 'dnf5 downgrade --help | grep -q -- --offline'
  check "updates: dnf5 has the offline command" dnf5 offline --help
  check "updates: wx-sys reads this system" sh -c '/usr/bin/wx-sys update status | grep -q arm64-rpi5'
  check "updates: the packages own the image files" rpm -qf /usr/share/wixzel/hypr/desktop.lua /etc/nftables/wixzel.nft /usr/libexec/wixzel/edid-fallback
  check "updates: the desktop's packages are one package" rpm -q wixzel-desktop wixzel-os-rpi5
  check "updates: the download user exists" getent passwd wx-update
fi
# bootc images carry their kernel arguments; the Pi's are in cmdline.txt.
if [ -d /usr/lib/bootc ]; then
  check "quiet boot arguments" grep -q quiet /usr/lib/bootc/kargs.d/10-wixzel.toml
  # Updates (ADR-0026): signed images only from our registry, staged in
  # the background, applied on the user's restart, health-checked.
  check "updates: ghcr.io/wixzel needs a cosign signature" grep -q sigstoreSigned /etc/containers/policy.json
  check "updates: signatures are read as attachments" grep -q 'use-sigstore-attachments: true' /etc/containers/registries.d/wixzel.yaml
  if [ -s /usr/share/wixzel/update/cosign.pub ]; then ok "updates: the cosign key"; else
    echo "WARN updates: no cosign key, so this image can't take any update from ghcr.io/wixzel (dev/cosign-key.sh)"; fi
  check "updates: Fedora's auto-restarting update timer is off" sh -c '[ "$(systemctl is-enabled bootc-fetch-apply-updates.timer 2>/dev/null)" = masked ]'
  check "updates: the background download is on" systemctl is-enabled --quiet wixzel-bootc-stage.timer
  check "updates: greenboot is installed" rpm -q greenboot
  check "updates: the health check is there" test -x /etc/greenboot/check/required.d/50-wixzel.sh
  echo "info greenboot units enabled: $(systemctl list-unit-files 'greenboot*' --state=enabled --no-legend 2>/dev/null | cut -d' ' -f1 | tr '\n' ' ')"
fi
# The Pi 5 bootc experiment (image/rpi5/Containerfile.bootc).
if [ "${WX_CHECK_RPI5_BOOTC:-}" = 1 ]; then
  k=$(ls /usr/lib/modules)
  check "rpi5 bootc: one kernel, Raspberry Pi's" sh -c "[ \$(ls /usr/lib/modules | wc -l) = 1 ] && echo '$k' | grep -q -- '-v8-16k+\$'"
  check "rpi5 bootc: the kernel is where bootc looks" test -s "/usr/lib/modules/$k/vmlinuz"
  check "rpi5 bootc: an initrd with ostree's prepare-root" sh -c "lsinitrd /usr/lib/modules/$k/initramfs.img | grep -q ostree-prepare-root"
  check "rpi5 bootc: the device trees" test -s "/usr/share/raspberrypi2-kernel-wixzel/$k/boot/bcm2712-rpi-5-b.dtb"
  check "rpi5 bootc: the boot hook" test -x /usr/bin/rpi-bootc-bootloader
  check "rpi5 bootc: the hook runs when a deployment is finalized" test -s /usr/lib/systemd/system/ostree-finalize-staged.service.d/rpi-bootc-bootloader.conf
  check "rpi5 bootc: a good boot is confirmed" systemctl is-enabled --quiet wixzel-boot-confirm.service
  check "rpi5 bootc: composefs off (EROFS in the Pi's kernel unchecked)" grep -q 'enabled = no' /usr/lib/ostree/prepare-root.conf
  check "rpi5 bootc: the Wi-Fi firmware is uncompressed" test -e /usr/lib/firmware/brcm/brcmfmac43455-sdio.bin
fi
exit $fail
