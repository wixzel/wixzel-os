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
# The desktop.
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
ls "$r"/usr/share/fonts/google-noto*/ >/dev/null 2>&1 && ok "desktop: fonts" || no "desktop: no fonts"
grep -q "wx-shell desktop" "$r/etc/skel/.config/hypr/hyprland.lua" 2>/dev/null \
  && ok "desktop: the Wixzel shell starts with Hyprland" || no "desktop: the Wixzel shell doesn't start"
for d in Desktop Documents Downloads Music Pictures Videos; do
  [ -d "$r/etc/skel/$d" ] || no "home: no ~/$d in new homes"
done
grep -q XDG_DESKTOP_DIR "$r/etc/skel/.config/user-dirs.dirs" 2>/dev/null \
  && ok "home: new homes get Desktop, Documents, Downloads, Music, Pictures, Videos" || no "home: no user-dirs.dirs in new homes"
# A monitor that sends no EDID gets Wixzel's (m4-pi-issues.md §2c, §5).
[ "$(wc -c < "$r/usr/lib/firmware/edid/wixzel-fallback.bin" 2>/dev/null)" = 256 ] \
  && [ -x "$r/usr/libexec/wixzel/edid-fallback" ] \
  && [ -f "$r/usr/lib/udev/rules.d/70-wixzel-edid-fallback.rules" ] \
  && ok "display: the fallback EDID, its script and udev rule" || no "display: the fallback EDID is incomplete"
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
# The first-boot welcome setup (m4-gui-checklist.md §5).
for f in usr/bin/wx-welcome usr/libexec/wixzel/wx-welcome-helper usr/libexec/wixzel/agent-install/claude-code \
  usr/libexec/wixzel/agent-install/opencode usr/bin/curl usr/bin/bash; do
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
for l in en es fr de pt it tr; do
  ls -d "$r"/usr/lib/locale/${l}_*.utf8 >/dev/null 2>&1 \
    && ok "welcome: locale $l" || no "welcome: no $l locale (glibc-langpack-$l)"
done
grep -q 'start-hyprland' "$r/usr/lib/systemd/system/wixzel-welcome.service" 2>/dev/null \
  && ok "welcome: Hyprland starts through start-hyprland" || no "welcome: Hyprland isn't started through start-hyprland"
grep -q 'hl.dsp.exit()' "$r/usr/share/wixzel/welcome/hyprland.lua" 2>/dev/null \
  && ok "welcome: Hyprland exits when setup ends" || no "welcome: Hyprland's exit isn't the 0.57 dispatcher"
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
for c in clear reset awk which tar nano less sudo wixzel-selftest; do
  [ -x "$r/usr/bin/$c" ] && ok "command $c" || no "command $c is missing"
done

exit $fail
