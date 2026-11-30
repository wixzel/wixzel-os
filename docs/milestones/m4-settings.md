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
| Sound | `pw-dump`: outputs and microphones and which is the default; `wpctl get-volume` for each default's volume; the input level from the voice's recorder while the page is open | Output and microphone (`wpctl set-default`), output volume and input volume (`wpctl set-volume`) |
| Voice | `~/.config/wixzel/voice/settings` | "When a text box is focused" (Type it, Do it) and "Clean up what I say", stored there; Microphone is Sound's |
| Permissions | `wx permissions --json` and `wx permissions expired --json` (capd's `permissions.list` and `.expired`, owner only; m3-permissions.md) | Turn off: `wx permissions revoke KIND AGENT TARGET [--project DIR]`, or `wx untrust` for a folder, at once with no confirm step; Turn back on: `wx permissions restore` |
| Default apps | The `.desktop` files and mimeapps.list, read the way Files opens things (`wx_files::apps`) | Web browser, Code editor, Music and video, Files: written to `~/.config/mimeapps.list` (and an existing `~/.config/DESKTOP-mimeapps.list`) |
| Keyboard | Nothing: the list is written in `ui/settings/keyboard.slint` | Nothing yet (see "Keyboard, in detail") |
| Updates | The version from os-release and when the image was built (`BUILD_ID`, which the image builds now write; else os-release's own file time) | Nothing |

Bluetooth, Agents, Activity and Context are described in m4-agents.md and
R2.13. Rows in the design that hold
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

## More than one display

**Proposed and approved 2026-11-30 (Aqeel: "recognize multiple display and
option to set primary display (so the dock and desktop all appear on that
display)", "the options to mirror / extend displays", then "Yes, build it"
to the draft in ui/previews/displays-preview.slint). Built the same day;
CI compiles and tests it. Nothing here has run on a machine with two
displays yet.**

Before this, the Display page showed only the first monitor, and the
shell's surfaces (dock, desktop, ask bar, Home) took whichever output
Hyprland gave them, so with two displays they could land on either.

- **Recognised:** every monitor in `hyprctl monitors all -j` (`all`, so a
  mirrored one is listed too) is drawn at the top
  of the page, side by side to scale, the main one with a small dock.
  Clicking one shows its resolution, size and refresh rate below.
- **Extend or Mirror** (only shown with two or more): Extend is one desktop
  across the displays, the others placed to the right of the main one.
  Mirror shows the main display's picture on every display (Hyprland's
  `mirror` monitor rule); the settings below then apply to the main one.
- **Main display:** the dock, the desktop's icons and widgets, the ask bar,
  Home, the status panel, the app menu and notifications go there. New
  windows still open where the pointer is (Hyprland's choice), so the row
  says only "The dock and the desktop are here". With nothing saved, the
  main one is the display at 0 × 0. If it's unplugged, the dock and the
  desktop open on a display that's left, and end when it comes back, so
  they start again on it.
- **Saved** in `~/.config/wixzel/display` beside the per-monitor lines:
  `main eDP-1` and `mirror on|off`. `display.lua` reads them: the main one
  at 0 × 0, the others `auto-right`, or mirroring the main one.
- **The shell:** wx-platform (`crates/wx-platform/src/main_display.rs`)
  binds each of those layer surfaces to the main display's `wl_output`,
  found by its name (`wl_output` version 4 or xdg-output) on a queue of its
  own before the surface is made. desktop.lua now starts the dock and the
  desktop in a loop that runs them again when they end, so Settings ends
  them (by their command line, read from `/proc`) when the main display
  changes, and they come back on the new one.
- **Existing accounts:** `~/.config/hypr/hyprland.lua` is copied when the
  account is made (ADR-0026 item 6), so an account made before this build
  keeps the old display.lua and desktop.lua: the main display still takes
  the dock and the desktop when they start, but Mirror, the placement
  beside the main one and the restart loop only work in new accounts until
  that gap is closed.
- **Mirrored:** the settings below the switch are the main display's, and
  its resolution is the one shown.
- **Tests:** reading more than one display, saving the new lines beside the
  per-monitor ones, choosing the main one (saved name, then the one at
  0 × 0, then the first), reading `main` from the file (and refusing
  anything that isn't a connector name), which surfaces go on the main
  display, and that only the dock and the desktop are ended.
- **Later, not in this step:** dragging displays to arrange them, a dock on
  every display, and per-display wallpapers.

## Sound and Voice, in detail

Built 2026-11-29. CI builds and tests it; it hasn't been tried on the Pi,
so nothing here has played or recorded real sound yet.

- **Devices** come from `pw-dump` (JSON) rather than `wpctl status`, whose
  tree is drawn for people and changes between versions. Outputs are the
  `Audio/Sink` nodes, microphones the `Audio/Source` ones, each named by
  `node.description` (else `node.nick`). The default is the `default`
  metadata's `default.audio.sink` / `default.audio.source`; without one,
  the node with the highest `priority.session`, as WirePlumber picks.
  The parser's tests (`crates/wx-settings/src/sound.rs`) use sample output
  written down from pw-dump's format, not captured from a device.
- **Choosing** an output or microphone runs `wpctl set-default ID`;
  WirePlumber keeps the choice. Volumes go through `wpctl set-volume` on
  `@DEFAULT_AUDIO_SINK@` / `@DEFAULT_AUDIO_SOURCE@` (0 to 100 %; setting
  the output's also unmutes it, as the status panel does), sent at most
  every 80 ms while a slider moves. The design has no mute here.
- **Input level** ("Speak to test") records with the voice's recorder
  (`WX_VOICE_RECORDER`, else `arecord` on the default microphone) only while
  the Sound page is open, and shows its loudness the way the voice pill
  does. Nothing is kept. It restarts when another microphone is chosen.
- **Voice's choices** live in `~/.config/wixzel/voice/settings`, one
  `key=value` a line (`crates/wx-settings/src/voice.rs`):
  `focused=type|do` is read by `voice-key.sh`: with `do`, the words are a
  request even with a window in front. Wayland doesn't say whether a text
  field has the focus, so "a text box is focused" means "a window is in
  front", as before. `cleanup=off` is read by `wx-voice`
  (`crates/voice/src/settings.rs`), which then skips the cleanup as
  `--no-cleanup` does, for typing and requests alike.
- **Microphone** on the Voice page is Sound's list: the voice records from
  the default microphone (arecord through PipeWire's ALSA plugin), so one
  choice serves both.
- **Start talking**: Super+D, held or pressed once, as the row says.
  `voice-key.sh` times the press: let go after 0.4 s or more, it sends; a
  quicker press keeps listening until the next press sends. Changing the
  key isn't built, so Change stays off.
- **Not built, so still "Not available yet":** Alert sounds (the system
  plays no alert sounds to switch), Wake word (not built). The preview.s
  "Words to know" group (the voice vocabulary file) isn't in the app yet.
- The image now installs `pipewire-utils` (pw-dump) and `alsa-utils`
  (arecord, the voice's default recorder, which wasn't installed), and
  `image/check.sh` looks for both and `wpctl`.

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

## Keyboard, in detail

Asked for on 2026-11-30 (m4-pi-issues R2.66): "List, then editable".

- **Step 1, built (not tried on the Pi):** a page after Default apps that
  lists every key Wixzel sets up, in three groups: Wixzel (Home, Ask, Talk,
  Start an agent, the power menu, Lock, Terminal, this page), Windows (the
  switcher and the R2.65 window keys) and Screenshots. Super+K opens it
  (`wx-settings keyboard`), and search finds it ("shortcuts", "snap"...).
  The list is fixed in `ui/settings/keyboard.slint`; the keys themselves
  are bound in `desktop.lua`. A unit test in `wx-settings` (search.rs)
  fails if a listed key isn't bound there, or Super+V comes back.
- **Step 2, not built:** changing a key. The plan is a file of the user's
  own keys (`~/.config/wixzel/keys`) that `desktop.lua` reads after its
  defaults, a "Change" button per row that records the next key pressed,
  and a warning when it clashes. Until then the page says changing them
  isn't available yet.
- **Accounts made before this image** keep Hyprland's example keys in
  `~/.config/hypr/hyprland.lua` (Super+V floats a window, Super+arrows move
  focus), since the account copy is made once. A new image's accounts get
  the cleaned copy (`image/desktop-setup.sh`).

## Search, in detail

Approved preview: `docs/previews/agents/10-settings-search.slint` (Aqeel,
2026-11-29).

- The index is `crates/wx-settings/src/search.rs`: every row and section the
  pages draw, the page it's on, and other words people use ("mic",
  "dark", "hostname"). Home reads the same file (`wx-shell`'s
  `settings_search`).
- Each word typed has to start a word of the entry (title, section, page or
  extra words). Words of four letters or more may be one letter off, eight or
  more two, so "blutooth" and "volme" still match.
- Typing in the sidebar's field swaps the page for the results, grouped by
  page in sidebar order; pages with nothing that matches fade. Enter opens the
  first result, Esc or × clears and goes back to the page you were on.
- Opening a result shows its page and lights the row (or section) with that
  title for 1.5 s. `wx-settings PAGE "ROW"` does the same, which is how Home's
  settings results open (also when Settings is already open).
- Home shows up to three settings results, after apps and files, with the
  page's icon.

## Not done yet

- A drop-down's list is the context menu's look, opened under the field.
- The account row is drawn but does nothing.
- Search doesn't scroll a long page to the row it lights; every page but
  Agents fits the window at the default size.
- Search hasn't been built in CI or tried on the Pi.
- Settings doesn't follow changes made elsewhere while it's open (it reads
  each page when it's opened).
- Seen running only on headless Sway in the dev VM; Hyprland (title bar,
  resolution, scale, reload) needs the Pi.
