#!/bin/sh
# The desktop's setup, the same in every image (m4-pi-issues.md R2.18): runs
# inside the image's root after its packages (image/desktop-packages.txt),
# wixzel-os, wx-hyprland and image/rootfs are in. Called by the Pi's
# mkosi.postinst.chroot and by image/Containerfile. Needs
# /usr/share/wixzel/hypr/*.lua in the root (from image/rootfs).
set -eux

# The first boot: the welcome setup on tty1, the console prompt as its
# fallback, and Wi-Fi through iwd. The presets
# (usr/lib/systemd/system-preset/15-wixzel-desktop.preset) say the same,
# for builders that apply presets after this (mkosi).
systemctl enable wixzel-welcome.service wixzel-firstboot-user.service iwd.service
# The login screen (greetd on tty1, etc/greetd/config.toml): every boot after
# the first, and after Log out. Its user and home come from sysusers.d and
# tmpfiles.d at boot. greetd is the display manager, so boot to graphical.
systemctl enable greetd.service
# Apps until the Wixzel Store exists: Flathub, added on the first boot with
# a network (wixzel-flathub.timer; architecture §4.13).
systemctl enable wixzel-flathub.timer
systemctl set-default graphical.target
grep -q 'wx-shell login' /usr/share/wixzel/login/hyprland.lua
grep -q 'user = "wx-greeter"' /etc/greetd/config.toml
# The welcome setup sets the language and keyboard, and root stays locked:
# no systemd-firstboot questions on the console before it.
systemctl mask systemd-firstboot.service
visudo -cf /etc/sudoers.d/wixzel-welcome
systemctl --global enable wixzel-capd.service wixzel-automount.service wixzel-agent-update.timer \
  wixzel-crash-help.service wixzel-agent-usage.timer wixzel-model.service

# Logins: Fedora's default PAM setup (authselect's "local" profile, with
# pam_systemd, which gives user sessions their runtime folder and capd).
[ -e /etc/authselect/system-auth ] || authselect select local --force
grep -q pam_systemd /etc/pam.d/system-auth /etc/authselect/system-auth
# Saved app logins: the login password unlocks gnome-keyring at login, so
# apps never ask for a keyring password.
authselect enable-feature with-pam-gnome-keyring
grep -q pam_gnome_keyring /etc/authselect/system-auth

# The desktop's default config for new users, from Hyprland's own example
# (Hyprland 0.57 reads ~/.config/hypr/hyprland.lua): foot for the terminal
# (the example's kitty, dolphin and hyprlauncher aren't installed), a
# terminal opened at start, and Super+Enter for another.
ex=/usr/lib/wixzel/hyprland/share/hypr/hyprland.lua
if [ -f "$ex" ]; then
  mkdir -p /etc/skel/.config/hypr
  sed -e 's/^local terminal *= *"kitty"/local terminal    = "foot"/' \
      -e 's/^local fileManager *= *"dolphin"/local fileManager = "foot"/' \
      -e 's/^local menu *= *"hyprlauncher"/local menu        = "foot"/' \
      -e 's/^-- *suppressMaximizeRule:set_enabled(false)/suppressMaximizeRule:set_enabled(false)/' "$ex" |
    # The example's keys that clash with Wixzel's, or are for tiling and
    # workspaces Wixzel doesn't show (m4-pi-issues R2.63, R2.65): Super+V
    # toggled floating, which tiled windows on the voice key. Kept: Super+Q
    # and Super+C, the mouse drag and resize, and the media keys.
    sed -E -e '/^hl\.bind\(mainMod \.\. " \+ (M|E|V|R|P|J|S|SHIFT \+ S|left|right|up|down|mouse_down|mouse_up)",/d' \
           -e '/^for i = 1, 10 do$/,/^end$/d' > /etc/skel/.config/hypr/hyprland.lua
  if grep -nE '^hl\.bind\(mainMod \.\. " \+ (V|S|left|SHIFT \+ S)",|^for i = 1, 10' /etc/skel/.config/hypr/hyprland.lua; then
    echo "desktop-setup: the example's clashing keys are still there" >&2; exit 1
  fi
  grep -q 'mouse:272' /etc/skel/.config/hypr/hyprland.lua
  # The example ignores every app's maximise request (suppress_event =
  # "maximize" for all windows); its own commented-out line turns that off,
  # so an app's maximise button works (m4-pi-issues R2.28).
  grep -q '^suppressMaximizeRule:set_enabled(false)' /etc/skel/.config/hypr/hyprland.lua
  cat >> /etc/skel/.config/hypr/hyprland.lua <<'LUA'

-- Wixzel OS: none of Hyprland's own branding, nags or warnings (seen on
-- the Pi: a missing-guiutils banner and a slogan on the wallpaper).
hl.config({
    misc = {
        force_default_wallpaper          = 0,
        disable_hyprland_logo            = true,
        disable_splash_rendering         = true,
        disable_hyprland_guiutils_check  = true,
    },
    ecosystem = {
        no_update_news  = true,
        no_donation_nag = true,
    },
})
LUA
  # The Wixzel desktop (wx-shell, no terminal at start), each monitor as
  # Settings saved it, and its frames and motion, generated from the tokens,
  # in the stored light/dark choice.
  cat /usr/share/wixzel/hypr/desktop.lua /usr/share/wixzel/hypr/display.lua /usr/share/wixzel/hypr/theme.lua \
    >> /etc/skel/.config/hypr/hyprland.lua
  grep -q '^local terminal    = "foot"' /etc/skel/.config/hypr/hyprland.lua
  grep -q 'wx-shell desktop' /etc/skel/.config/hypr/hyprland.lua
  grep -q 'hyprland-theme-' /etc/skel/.config/hypr/hyprland.lua
  grep -q 'wixzel/display' /etc/skel/.config/hypr/hyprland.lua
fi

# The Wixzel look everywhere else: the pointer and icon themes by default
# (never Adwaita, which isn't installed), and foot themed from the tokens.
# These are the light defaults; `wx-shell theme dark` overrides them per user
# (~/.config/gtk-*/settings.ini, ~/.config/wixzel/foot-theme.ini).
mkdir -p /usr/share/icons/default
printf '[Icon Theme]\nInherits=Wixzel\n' > /usr/share/icons/default/index.theme
for v in 3.0 4.0; do
  mkdir -p /etc/gtk-$v
  # gtk-decoration-layout: the window buttons apps with their own title bar
  # draw, ours and in our order; `wx-shell theme` styles them like the title
  # bar's tiles (~/.config/gtk-3.0/gtk.css). Chromium takes its layout from
  # the settings portal instead: 90-wixzel.gschema.override, below.
  printf '[Settings]\ngtk-icon-theme-name=Wixzel\ngtk-cursor-theme-name=Wixzel\ngtk-decoration-layout=:minimize,maximize,close\n' > /etc/gtk-$v/settings.ini
done
# Flatpak apps (Firefox from the Store) can't see /etc/gtk-*, so they drew
# only Close (m4-pi-issues R2.59). Every Flatpak may read the account's own
# GTK settings and button style, which `wx-shell theme` writes to
# ~/.config/gtk-*/ (read-only): for every installation, and for the
# account's own (a user override, from /etc/skel).
for o in /var/lib/flatpak/overrides/global /etc/skel/.local/share/flatpak/overrides/global; do
  mkdir -p "$(dirname "$o")"
  printf '[Context]\nfilesystems=xdg-config/gtk-3.0:ro;xdg-config/gtk-4.0:ro;\n' > "$o"
done
# GSettings defaults (usr/share/glib-2.0/schemas/90-wixzel.gschema.override):
# the window buttons Chromium draws (m4-pi-issues.md R2.8). The override is
# copied in after the packages' own compile, so compile again.
glib-compile-schemas /usr/share/glib-2.0/schemas
[ "$(GSETTINGS_BACKEND=memory gsettings get org.gnome.desktop.wm.preferences button-layout)" = "':minimize,maximize,close'" ]
# foot: both palettes from the shared file, then the user's start theme
# (foot refuses a missing include, so skel ships the light one).
mkdir -p /etc/skel/.config/foot /etc/skel/.config/wixzel
printf 'include=/usr/share/wixzel/theme/foot.ini\ninclude=~/.config/wixzel/foot-theme.ini\n' \
  > /etc/skel/.config/foot/foot.ini
printf 'initial-color-theme=light\n' > /etc/skel/.config/wixzel/foot-theme.ini
# The usual folders in every new home (the desktop shows ~/Desktop; Files
# lists the rest), with the XDG names pointing at them. Without these a new
# home held only hidden settings (2026-11-28).
for d in Desktop Documents Downloads Music Pictures Videos; do mkdir -p "/etc/skel/$d"; done
cat > /etc/skel/.config/user-dirs.dirs <<'DIRS'
XDG_DESKTOP_DIR="$HOME/Desktop"
XDG_DOCUMENTS_DIR="$HOME/Documents"
XDG_DOWNLOAD_DIR="$HOME/Downloads"
XDG_MUSIC_DIR="$HOME/Music"
XDG_PICTURES_DIR="$HOME/Pictures"
XDG_VIDEOS_DIR="$HOME/Videos"
DIRS
fc-cache -s >/dev/null 2>&1 || true
# Default apps for xdg-open: web links and HTML in Chromium (preinstalled,
# R2.16). Added to the file wixzel-os installs (folders in Files), never
# replacing it.
m=/etc/xdg/mimeapps.list
mkdir -p /etc/xdg
grep -qx '\[Default Applications\]' "$m" 2>/dev/null || printf '[Default Applications]\n' >> "$m"
for t in x-scheme-handler/http x-scheme-handler/https text/html application/xhtml+xml; do
  grep -q "^$t=" "$m" || sed -i "/^\[Default Applications\]/a $t=chromium-browser.desktop" "$m"
done
# The URL handlers (x-scheme-handler/...) of what's installed now; dnf
# refreshes this when packages change.
update-desktop-database -q /usr/share/applications || true
# Sound, the microphone and saved logins start with each user session
# (socket-activated). mkosi's preset-all covers system units only.
systemctl --global enable pipewire.socket pipewire-pulse.socket wireplumber.service gnome-keyring-daemon.socket
# Portals on Hyprland: the wlr backend for screen sharing and screenshots,
# gnome-keyring for secrets; the rest (OpenURI) is in the portal itself.
mkdir -p /usr/share/xdg-desktop-portal
cat > /usr/share/xdg-desktop-portal/hyprland-portals.conf <<'PORTALS'
[preferred]
default=wlr
org.freedesktop.impl.portal.Secret=gnome-keyring
PORTALS
