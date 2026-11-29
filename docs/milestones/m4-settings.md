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
| Permissions | `wx permissions --json` and `wx permissions expired --json` (capd's `permissions.list` and `.expired`, owner only; m3-permissions.md) | Turn off: `wx permissions revoke KIND AGENT TARGET [--project DIR]`, or `wx untrust` for a folder, at once with no confirm step; Turn back on: `wx permissions restore` |
| Default apps | The `.desktop` files and mimeapps.list, read the way Files opens things (`wx_files::apps`) | Web browser, Code editor, Music and video, Files: written to `~/.config/mimeapps.list` (and an existing `~/.config/DESKTOP-mimeapps.list`) |
| Updates | The version from os-release and when the image was built (`BUILD_ID`, which the image builds now write; else os-release's own file time) | Nothing |

The other pages (Sound, Voice) show their approved layout with the
controls turned off and the note "Not available yet" (Bluetooth, Agents,
Activity and Context are in m4-agents.md and R2.13). Rows in the design that hold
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

## Permissions, Default apps and Updates, in detail

Built 2026-11-29 from the approved design (`settings.slint`), in
`ui/settings/system.slint` and `crates/wx-settings/src/system_pages.rs`;
the words and the mimeapps.list edit are in `src/system.rs`, with unit
tests. CI builds it; none of it has been run yet, on the dev VM or the Pi.
It was checked by rendering the pages in slint-viewer with sample data.

- **Permissions.** One group per agent ("By agent"), or per folder, site or
  capability ("By folder or site"), each row saying what it allows and when
  it was last used ("Reach the internet · in ~/code/app · used 2 minutes
  ago"), with Turn off. The row goes at once, `wx` revokes it, and the page
  is read again; a running task's next call is refused (capd checks on
  every call). Only what an agent *may* do is listed: a remembered "Don't
  allow" isn't shown, as removing it would only ask again. "Not used for 30
  days · Turned off for you" lists answers that lapsed (capd keeps them 14
  days), with Turn back on. `permissions.*` is owner only, so no agent can
  call any of it (attack-suite/tests/permissions.rs). A trusted folder has
  no record of use, so its row says only "Open and change".
- **Not built in Permissions:** the "Admin session" row stays "Not
  available yet": there is no 15-minute admin session in wx-sys or capd.
  The design's "Install apps · Ask every time" drop-down isn't shown:
  capd has no per-capability ask/allow setting to change.
- **Default apps.** Only apps whose `.desktop` file says they open the type
  are offered (a browser: `x-scheme-handler/https` or `http`; a code
  editor: `text/plain`; music and video: `video/mp4`, `audio/mpeg`,
  `video/webm` or `audio/ogg`; Files: `inode/directory`). A choice sets
  every type in its row that the app lists (a browser also gets http and
  https, as `xdg-settings set default-web-browser` does), keeping the rest
  of the file; the file is written whole beside itself and renamed over,
  following a link. In the image today that should offer Chromium for the web and
  Files for folders; Code editor and Music and video say "None installed".
  **Terminal** stays "Not available yet": the shell always opens foot, and
  there's nothing else to pick.
- **Updates.** The card shows the version and "Built 28 Nov 2026 · updates
  come as a new image for now". There's no OS update system on the Pi
  image yet (a plain mkosi image, no bootc; architecture §4.13), so
  Install updates and Get updates early stay "Not available yet", and the
  design's Check now, metered-network and Go back rows aren't shown.

## Not done yet

- A drop-down's list is the context menu's look, opened under the field.
- Search in the sidebar, and the account row, are drawn but do nothing.
- Settings doesn't follow changes made elsewhere while it's open (it reads
  each page when it's opened).
- Seen running only on headless Sway in the dev VM; Hyprland (title bar,
  resolution, scale, reload) needs the Pi.
