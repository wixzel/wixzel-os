# The fallback for when the login screen (greetd, etc/greetd) is off:
# starts the desktop (Hyprland, for now) when you log in on the first
# screen (tty1) with the text login. Ctrl+Alt+F2 gives a text login
# without it, and ~/.config/wixzel/no-desktop turns it off. If the desktop
# stops, you're back at this shell, with where to look. Only under `login`
# (agetty's): greetd sources this file too, and starts the desktop itself.
if [ "$(tty)" = /dev/tty1 ] && [ -z "${WAYLAND_DISPLAY:-}" ] \
  && [ "$(cat /proc/$PPID/comm 2>/dev/null)" = login ] \
  && [ ! -e "$HOME/.config/wixzel/no-desktop" ] && command -v start-hyprland >/dev/null 2>&1; then
  start-hyprland
  echo "The desktop stopped. Its log: \$XDG_RUNTIME_DIR/hypr/*/hyprland.log (~/.cache/hyprland/ after a crash)."
fi
