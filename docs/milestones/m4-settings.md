# M4: Settings (v0)

The Settings app, `wx-settings`, built from the design Aqeel approved on
2026-11-28 (`ui/settings/settings.slint`: one window, a sidebar of 13 pages).
Aqeel moved it forward from v1 after the third Pi boot (2026-11-28): without
it there was no way to fix the resolution, change the scale or join Wi-Fi
after setup.

## What it is

- A normal window (an `xdg_toplevel`), so Hyprland gives it the Wixzel title
  bar like any app. It uses the shell's own Slint backend
  (`crates/wx-shell/src/layer.rs`), which now opens either a layer surface or
  a window; the app draws in software like the rest of the shell.
- Opened from Wixzel Home's Settings button, or as an app (its `.desktop`
  entry, `wixzel-settings.desktop`, which Home, the dock and the ask bar
  list), or as `wx-settings [page]`.
- One process. Pages read the system when they open and change it through
  the same tools the system uses: `hyprctl` for the display, `nmcli` for
  networks, `wx-shell theme` for light and dark.

## Pages in v0

Working end to end:

| Page | Reads | Changes |
|---|---|---|
| Display | `hyprctl monitors -j`: the monitor, its modes, scale | Resolution, refresh rate and size of everything (scale), saved in `~/.config/wixzel/display` and applied with `hyprctl reload` |
| Wi-Fi & network | `nmcli` (the same parsing as the welcome) | Wi-Fi on/off, join (password with show/hide), forget |
| Appearance | `~/.config/wixzel/theme`, the wallpaper in `~/.config/wixzel/wallpaper` | Light or dark (`wx-shell theme`), wallpaper (swaybg restarted) |
| About | os-release, `/proc/device-tree/model`, `/proc/meminfo`, `statvfs("/")`, the host name | Nothing |

The other pages (Bluetooth, Sound, Voice, Agents, Permissions, Activity,
Context, Default apps, Updates) show their approved layout with the controls
turned off and the note "Not available yet". Rows in the design that hold
example data (device names, events, agents' grants) are left out rather than
shown with made-up values. Aqeel approved this faded state on 2026-11-28,
along with "Forget" on the connected network, where the design had
"Details".

## Display, in detail

- **The monitor's own modes** come from `hyprctl monitors -j`
  (`availableModes`). The resolution list shows each size once, best first;
  refresh rates for the chosen size are in their own list.
- **Monitors that don't describe themselves.** When the monitor sent no EDID
  (no make, no model, 0 × 0 mm, nothing above 1024 × 768, as Aqeel's MSI on
  the Pi 5), the list adds common sizes (1280 × 720 up to 3840 × 2160 at
  60 Hz). Hyprland tries a size it wasn't offered as a custom mode and falls
  back when the driver refuses it (`src/output/Monitor.cpp`). A monitor can
  still accept the mode and show nothing, so a size picked this way is kept
  only after "Keep" is pressed: otherwise the old one comes back after
  15 seconds. This inline "Keep this resolution?" row (Go back, Keep) was
  added after the previews; Aqeel approved it on 2026-11-28. It replaces the
  `video=` kernel argument workaround.
- **Size of everything** offers the design's 100, 125, 150 and 200 %.
  Hyprland needs a scale that divides the screen into whole pixels; when the
  chosen one doesn't (150 % of 2560 × 1440), the nearest one that does is
  used (here 160 %), and the row says so. The shell draws at the next whole
  scale and Hyprland shrinks it, which stays sharp (m4-toolkit.md).
- **Saved** as `~/.config/wixzel/display`, one line per monitor:
  `HDMI-A-1 2560x1440@60 1.25`. The desktop config reads it at start and on
  every reload (`/usr/share/wixzel/hypr/display.lua`), falling back to the
  monitor's best mode at scale 1. Brightness and night light stay off: the
  Pi has no backlight control for an HDMI monitor.

## Wi-Fi, in detail

The welcome's code (`crates/wx-welcome`) lists networks, joins and explains
failures; Settings reuses its parsing. Joining and forgetting change
NetworkManager's system connections, which a desktop user without a password
prompt can't do by default, so a polkit rule
(`/usr/share/polkit-1/rules.d/50-wixzel-settings-network.rules`) lets local,
active members of `wheel` (the account the welcome makes) scan, turn Wi-Fi
on and off, and add or remove connections. Nothing else.

## Not done yet

- A drop-down's list is the context menu's look, opened under the field.
- Search in the sidebar, and the account row, are drawn but do nothing.
- Settings doesn't follow changes made elsewhere while it's open (it reads
  each page when it's opened).
- Seen running only on headless Sway in the dev VM; Hyprland (title bar,
  resolution, scale, reload) needs the Pi.
