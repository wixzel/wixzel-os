# Wixzel OS GUI components checklist

Every visible piece of the Wixzel desktop, in the order we build it. All of it is Slint, styled only from the Wixzel tokens, and none of it may look like Linux (architecture §4.10).

**Stages:**
- **v0:** the next Pi image. Boot into a Wixzel desktop instead of stock Hyprland.
- **v1:** a daily-usable desktop.
- **Later:** after v1.

Each item is checked when you have reviewed it in the live preview, it looks right on the Pi, and it works in both light and dark.

## 1. Foundations

Everything else is built from these.

| ✓ | Item | What it is | Stage |
|---|---|---|---|
| ☐ | Design tokens | One file for colour, type, radius, spacing, elevation, blur and motion. It is taken from wixzel-ui and feeds Slint and the Hyprland borders. | v0 |
| ☐ | Light and dark themes | Both from the same tokens, switchable live. **Light is the default** (Aqeel, 2026-11-27); the boot screen stays black to match the firmware. One stored choice, `~/.config/wixzel/theme`, set by `wx-shell theme light\|dark`, drives wx-shell, Hyprland, foot and the GTK icon theme at login and live; how it works is in [m4-toolkit.md](m4-toolkit.md#light-and-dark-one-stored-choice-proposed-2026-11-28-branch-m4-themes). | v0 |
| ☐ | Typography | Wixzel font, type scale, weights and number style. | v0 |
| ☐ | Icon set | Wixzel icons for system, status and apps, never Adwaita. **Aqeel chose A, duotone on quiet tiles (2026-11-28)** over line, solid ink and soft colour: Phosphor duotone shapes in ink; apps on a muted tile (Terminal on an ink tile); files, folders and status as bare duotone shapes. Built 2026-11-28 as a freedesktop icon theme, `design/icons/build.sh` (Phosphor 2.1.1, hash-checked; output committed): **Wixzel** and **Wixzel-Dark**, 132 standard names each (apps, places, file types, status, actions, devices) plus a `-symbolic` copy of every one, which GTK recolours to the text colour. Colours come from the tokens: ink shapes, muted app tiles with a hairline, Terminal (foot) on the ink tile. The image copies both to `/usr/share/icons/` (Wixzel merges with the pointer theme already there; the icon theme's `index.theme` replaces the pointer's) and sets `gtk-icon-theme-name=Wixzel` in `/etc/gtk-3.0/settings.ini` and `/etc/gtk-4.0/settings.ini`; switching to dark should set Wixzel-Dark. Names it doesn't cover fall back to hicolor, never Adwaita, which the image doesn't install. Checked by rendering the files; not yet looked up by a real GTK app. **Smooth edges (2026-11-28):** the icons looked jagged on the Pi: Slint rasterised each SVG at its 256 px canvas and the software renderer shrank it to 12–22 px with one sample per pixel. Each icon now carries a 24 px size, and the icons drawn large (the Files grid, desktop tiles) have a 64 px copy in `IconsLarge`; `ui/icons/size.sh` keeps both after adding an icon. Not yet seen on the Pi. | v0 (status icons), v1 (all) || ☐ | Motion | Durations, easing, and how panels open and close. | v0 |
| ☐ | Materials | Surface, glass/blur, shadows and borders. | v0 |
| ☐ | Cursor theme | Wixzel cursor, replacing Hyprland's default. | v1 |
| ☐ | Wallpapers | Eight dreamy landscape photos from Unsplash, each marked Free there, under the Unsplash License (any use, no credit required; credited anyway in design/wallpapers/CREDITS.md). Pastel sea proposed as the default; the drawn tonal wallpaper stays as a fallback. Settings uses 320 px thumbnails (Aqeel, 2026-11-28: photos, not drawn art; approved 2026-11-28). Photographer names to add before release. | v0 |
| ☐ | System sounds | Startup, notification, error, and voice start/stop. | Later |

## 2. Basic components

Reused everywhere. All of them appear in the gallery window.

| ✓ | Component | Stage |
|---|---|---|
| ☐ | Button: primary, secondary, ghost, destructive | v0 |
| ☐ | Icon button | v0 |
| ☐ | Text field, including a search field | v0 |
| ☐ | Toggle switch | v0 |
| ☐ | Slider (volume, brightness) | v0 |
| ☐ | Checkbox and radio | v1 |
| ☐ | Dropdown / select | v1 |
| ☐ | Segmented control and tabs | v1 |
| ☐ | List row: icon, title, subtitle, trailing control | v0 |
| ☐ | Card | v0 |
| ☐ | Badge and status dot | v0 |
| ☐ | Tooltip | v1 |
| ☐ | Progress bar and spinner | v0 |
| ☐ | Avatar (user, agent) | v1 |
| ☐ | Divider and section header | v0 |
| ☐ | Scroll area | v0 |
| ☐ | Popover / menu, and context menu | Context menu direction A, grouped (Aqeel, 2026-11-28), from the context-menu branch (merged): `ContextMenu` in wx.slint, one submenu level, keyboard and type-to-find. Popover direction A, card (overlays branch, merged). Wired into the desktop (right-click; see m4-toolkit.md). v1 |
| ☐ | Dialog / sheet | Direction A, card (overlays branch, merged): `Dialog` in wx.slint. Wixzel prefers undo to asking first, so dialogs are only for what can't be undone. v1 |
| ☐ | Toast (small, temporary message) | Direction A (overlays branch, merged): `Toast` in wx.slint; used for Undo after Move to Trash on the desktop. v1 |
| ☐ | Keyboard shortcut hint (key caps) | v1 |
| ☐ | Empty and error states | v1 |
| ☐ | Gallery window showing every component and state | v0 |

## 3. Desktop shell

| ✓ | Surface | What's in it | Stage |
|---|---|---|---|
| ☐ | **Bottom bar** | Moved from the top to the bottom of the screen and made a taskbar/dock (Aqeel, 2026-11-28): Wixzel mark, pinned and running apps, workspaces, clock, ask button, and status for Wi-Fi, sound, battery and voice. Layout: **one dock** (direction C, Aqeel, 2026-11-28): a single floating pill centred at the bottom with the mark, apps, Ask, a green dot and "N agents" while agents are working (Aqeel, 2026-11-28), status and clock; no workspace buttons (Super 1–9 switch). Windows stop above it. **Livelier dock (Aqeel, 2026-11-28): direction C, "living status", without the hover lift.** Under the pointer an icon stays put and shows its name in an ink label above it; a click presses it in (96%); each open app has a dot under it, wider for the focused one; a launching app's icon hops once; the Ask pill becomes the agents' status line while one works (a soft green pulse and e.g. "Claude Code · editing 3 files", for agents run through `wx`); apps can show a count badge (danger colour); the Wi-Fi and volume icons show their level. Pinned: Terminal, Files and Settings. **Status area approved (Aqeel, 2026-11-28): direction C, the clock as the centre.** After Ask: one pill with the Wi-Fi and volume icons (showing their state: Wi-Fi off, volume level, muted), then the clock, which carries a red dot when there are unread notifications. The pill opens quick settings: four split tiles (Wi-Fi, Bluetooth, Dark, Do not disturb) where the big part toggles and a chevron slides to the details in the same panel, with a back button and the switch at the top (Wi-Fi: networks; Bluetooth: devices and "Pair a new device"; Dark: Light, Dark, Match the time of day; Do not disturb: for 1 hour, until tomorrow morning, until I turn it off); a volume slider with a chevron to the output. The clock opens the calendar with notifications below (dismiss one, Clear all; needs a notification service in the shell). No power in the dock: the power button in Wixzel Home's footer opens Sleep, Restart, Log out and Shut down (red, no confirm). Popups sharpen out of a blur. **Built (2026-11-28, m4-toolkit.md "The dock and its status area"):** all of the above, reading and setting the system through nmcli, wpctl and bluetoothctl, with the shell serving org.freedesktop.Notifications; popups fade and rise (Slint has no blur). Rendered with slint-viewer and unit-tested; not yet checked on a desktop or the Pi. **Running apps (2026-11-28, built):** the dock lists the pinned apps (Terminal, Files, Settings) and then every other open app, read from the compositor over wlr-foreign-toplevel (Hyprland has it); each running app has a dot, the focused one a wider one, and clicking a running app brings its window forward instead of opening another. Apps are matched to their window by `StartupWMClass` or the .desktop ID (e.g. Chromium installed with dnf shows with its icon). An open window with no installed app shows a generic icon. Unit-tested; not yet checked on a desktop or the Pi. | v0 |
| ☐ | **Ask bar** (Super+Space) | One field to type or speak what you want: answers inline, runs `wx do`, launches apps, searches files | v0 |
| ☐ | **Desktop: apps, files, widgets** | Apps, what's in `~/Desktop` and widgets (clock, agents, this device, a note) on the desktop (Aqeel, 2026-11-28). Direction A, Classic (Aqeel, 2026-11-28). Built: the grid desktop with the real `~/Desktop`, the four widgets, moving, edit mode, resize, remove, the widget picker and typing in the note, and photo thumbnails (see m4-toolkit.md). Not yet: bringing back a hidden app. | v0 |
| ☐ | Quick settings | Wi-Fi, Bluetooth, volume, brightness, dark mode, Do Not Disturb, power | v1 |
| ☐ | Notifications | Popups and a notification centre with history | v1 |
| ☐ | App launcher | Apps grid and search; may merge into the ask bar. **Installed apps (2026-11-28, branch m4-desktop):** Home's All apps, Home's search and the ask bar read every installed app from its `.desktop` entry (`crates/wx-shell/src/apps.rs`: the user's entries, then `$XDG_DATA_DIRS`; NoDisplay, Hidden, OnlyShowIn/NotShowIn and TryExec honoured). Terminal (foot) first under that name, the rest A to Z. Each app gets a Wixzel glyph from its categories (globe for a browser, folder for a file manager, gear for settings and so on, app window otherwise), not its own icon: the shell loads no SVG or icon files, and this keeps every app in the Wixzel look. Exec is split by the spec's quoting rules and run directly, never through a shell (Terminal=true apps run in foot). Home's pinned row is Terminal, Files and Settings when installed. Before this the list was fixed to Terminal, so an app installed with dnf never showed. Unit tests cover parsing, hiding, Exec splitting, glyphs and the order; not yet seen on the Pi. | v1 |
| ☐ | Links and default apps | Apps open links and sign-in callbacks through `xdg-open` (Aqeel, 2026-11-28: the Claude app's "Continue with Google" did nothing, Chromium logged "failed to execvp: xdg-open"). **Wired (2026-11-28, branch m4-desktop, not yet built in CI or seen on the Pi):** the Pi image installs xdg-utils and desktop-file-utils; `/etc/xdg/mimeapps.list` makes Chromium (`chromium-browser.desktop`, installed by the user with dnf) the default for http, https and HTML; the build runs update-desktop-database on `/usr/share/applications` (dnf refreshes it after installs) and each login runs it on `~/.local/share/applications`, so an app's own URL scheme (claude://) is found. An app installed for the user mid-session is found at the next login, unless its installer registers itself (most do, with xdg-mime). Not done: xdg-open going through the shell's own opener, and choosing defaults in Settings. check.sh checks each part. | v0 |
| ☐ | Desktop plumbing | What third-party apps (Chromium, Electron apps such as Claude, GTK apps) expect from a desktop, so they don't break (Aqeel, 2026-11-28, from the architecture review). **Wired in the Pi image (2026-11-28, branch m4-desktop, not yet built in CI or seen on the Pi):** shared-mime-info and xdg-user-dirs; xdg-desktop-portal with the wlr backend (OpenURI, screen sharing, screenshots; `hyprland-portals.conf`); gnome-keyring with libsecret for saved logins, unlocked by the login password through PAM (authselect `with-pam-gnome-keyring`), so nothing asks; PipeWire, WirePlumber and the PulseAudio and ALSA shims as socket-activated user services (sound, the microphone for voice); gsettings-desktop-schemas, dconf and at-spi2-core (GTK apps); wl-clipboard, colour emoji, bluez (USB adapters), grim and slurp; the Wixzel pointer set for Hyprland (`XCURSOR_THEME`), and the display handed to user services at login so the portals start. check.sh checks each part. **Weight (measured on Fedora 44 against the image's list plus wx-hyprland, no weak deps):** the light pieces add a few packages each; gnome-keyring and at-spi2-core bring GTK 3, Adwaita's themes (never shown) and Python 3, about 130 MB, which any GTK app installed later brings anyway. **Left out on purpose:** xdg-desktop-portal-gtk (a GNOME-looking file chooser; apps fall back to their own GTK one until Wixzel has a file-chooser portal), mesa-vulkan-drivers (125 MB; Hyprland draws with GLES; mesa-dri-drivers already comes with wx-hyprland), xdg-desktop-portal-hyprland and hyprpolkitagent (not packaged in Fedora 44). **Still to do for v0:** a notification service on org.freedesktop.Notifications (the approved status area's notification centre in wx-shell; until then notifications are dropped), and a polkit agent in Wixzel style (apps asking for admin rights fail until then); both need screens approved first. **Soon after:** udisks2 for USB drives, added by Files (files-app, merged 2026-11-28, with a wx-files automount user service; not yet tried with a real drive); gvfs only if an app needs GIO (Files does not), the Pi's own Bluetooth (Raspberry Pi's BCM4345C0 firmware), upower and power-profiles-daemon. **Later:** avahi and nss-mdns (the image turns avahi off today), cups, VPN plugins, fwupd, geoclue, and Flatpak (an open decision). | v0 |
| ☐ | Volume/brightness OSD | The small overlay when keys are pressed | v1 |
| ☐ | Window frames | Borders, rounding, gaps, shadows and animations from the tokens, through Hyprland. **Built:** `wx-design` writes `hyprland-theme-light.lua` and `-dark.lua` (2 px border, 10 px rounding, gaps 6/10, a low shadow, no blur, motion curves), and the image loads the stored choice at login. Checked by `--verify-config` only; not yet seen on the Pi. | v0 |
| ☐ | **Title bar on every window** | The app's name, and minimise, maximise and close on the right (Aqeel, 2026-11-27). Buttons are **full-height tiles** (direction E, Aqeel, 2026-11-28): 46 px wide, the full 40 px of the title bar, flush with the window edge; under the pointer they fill with the muted tone, close with red. Hyprland draws no title bars, so v0 uses the hyprbars plugin, built into `wx-hyprland` from pinned sources with a small patch of ours: stock hyprbars only draws circle buttons, so the patch draws rectangles the bar's height and adds the hover fill. Still to check that hyprbars builds against 0.57 and its Lua config. Hyprland has no minimise: the button moves the window to a hidden workspace, and the ask bar lists hidden windows to bring them back. **Built 2026-11-28 (branch `m4-desktop`, not yet built in CI or seen running):** hyprbars from hyprland-plugins 0.57.0 (pinned by hash) with our patch, `packaging/hyprland/hyprbars-tiles.patch`: `tile_buttons` draws close, maximise and minimise as tiles from plain `tile_*` settings, the close tile follows the bar's corner, icons are the Phosphor bold shapes as PNG masks (`design/titlebar`) tinted per state, and maximise shows the restore icon while maximised. The title is dimmed when the window isn't focused. The patch compiles out hyprbars' own Lua functions: wx-hyprland hides its Lua symbols (libinput loads Lua 5.4), so the plugin may call none, and the build refuses one that needs any. Sizes are tokens (`titlebar-height` 40, `titlebar-button` 46, `titlebar-icon` 14); colours come from each theme. Minimise moves the window to the hidden `special:minimized` workspace; until the ask bar lists hidden windows, Super+H shows or hides them. Checked: the plugin compiles against 0.57.2 and every symbol it needs is exported by Hyprland or its libraries; both themes pass `--verify-config`. Not checked: drawing, hover and clicks. Hyprland can't run in the dev VM (no GPU device), so the first look is on the Pi. | v0 |
| ☐ | Workspace overview | All windows at a glance | Later |
| ☐ | Window switcher (Alt+Tab): `wx-shell switch`, a centred panel of the open windows' app icons, last used first, with the picked window's title. **Built 2026-11-28 on Aqeel's ask, without screens approved first** (m4-pi-issues.md). Not checked on the Pi. | | v0 (built) |
| ☐ | Power menu | Lock, sleep, restart, shut down | v1 |
| ☐ | Lock screen | Direction A, quiet (Aqeel, 2026-11-28): the time, the date, the person and a password field on the dimmed wallpaper, with Wi-Fi, language, battery and power at the bottom; a wrong password shakes the field and says "Wrong password. Try again." **Built (2026-11-28, branch `lock-screen`, not yet built in CI or tried on the Pi):** `wx-shell lock` on ext-session-lock-v1, every screen locked, failing closed; the password checked by pam_unix's `unix_chkpwd` on a worker thread; one lock screen at a time. It locks on Super+L, on `loginctl lock-session` (Home's Lock item) and before sleep. If it dies, Super+L brings it back (`misc:allow_session_lock_restore`); else Ctrl+Alt+F2 and `loginctl unlock-session`. Unit-tested: the password states, the checker (with a stand-in), one at a time, the name from passwd. Not yet: idle lock (proposed in m4-rpi5.md: 5 min), and the Wi-Fi, language and power buttons. Details in [m4-rpi5.md](m4-rpi5.md#the-wixzel-desktop-in-the-image-wired-2026-11-28-branch-m4-desktop). | v1 |
| ◐ | Login screen (greetd) | Replaces the tty1 login: `wx-shell login` (`crates/wx-shell/src/login.rs`) as greetd's greeter, everyone on the device as avatars, the password checked by greetd's PAM. Unit tests cover the greetd messages against a stand-in. Not yet seen on the Pi. | v0 |
| ☐ | **Boot screen** | Silent boot: no kernel text and no rainbow screen, only the Wixzel mark centred on black (#0F0E0C) with the shell's small spinner below it, from early in the kernel's start-up until the welcome screen or desktop. **Aqeel chose B, mark and spinner on dark (2026-11-28)** over the mark alone and a light ground with a progress line; this replaces the earlier "no animation" call (2026-11-27). The first second or so (firmware) stays black. Not built yet. | v0 |
| ☐ | Shutdown/restart screen | Matches the boot screen | v1 |
| ☐ | Screenshot tool | Region, window or screen | Later |
| ☐ | Clipboard history | | Later |

## 4. AI surfaces

The parts that make Wixzel OS AI-first.

| ✓ | Surface | What's in it | Stage |
|---|---|---|---|
| ☐ | **Ask bar answers** | Streamed replies, steps being run, and the result card. A plan that changes something waits in a confirm state (steps, the change in plain words, a flag on any step that used outside content, Run and Cancel); plans that only read run at once. Designed and approved by Aqeel, 2026-11-28 | v0 |
| ☐ | **Voice overlay** | Listening indicator, live transcript, "doing it" state. v0: `wx-shell voice`, the pill driven by `wx voice --events`; holding the dock's mark listens in Home, and on release the pill shows thinking, the plan (Run or Cancel when it changes something), then done (m4-toolkit.md, "The voice overlay") | v0 (basic), v1 |
| ☐ | Agent panel | Agents installed and running, what each is doing, usage, stop | v1 |
| ☐ | Activity timeline | What AI did, with one-click undo (`wx timeline` / `wx undo`) | v1 |
| ☐ | Permission card | A quiet, one-tap card shown only when truly needed: Allow once, Always, Deny | v1 |
| ☐ | Local AI status | Model loaded, running on device vs cloud, download progress | v1 |
| ☐ | "Make me an app" | Describe an app, watch it build, then open it | Later |
| ☐ | Crash/error → ask AI | Turn an error notification into "fix this with AI" | Later |

## 5. Welcome setup (first boot)

A full-screen Wixzel flow that runs once, right after the boot screen. It replaces today's text account prompt on the console. Each screen can be skipped and done later in Settings, apart from the account screen.

| ✓ | Screen | What's in it | Stage |
|---|---|---|---|
| ☐ | **Hello** | Animated Wixzel welcome, with "Hello" in several languages | v0 |
| ☐ | **Language and keyboard** | | v0 |
| ☐ | **Wi-Fi** | Network list, password, or skip if on Ethernet | v0 |
| ☐ | **Account** | Name, username and password; no password rules | v0 |
| ☐ | **AI agents** | Pick Claude Code, Codex, Gemini CLI and others; sign in later from the terminal | v0 |
| ☐ | **Local AI** | Pick a model (Gemma 4 E2B by default) and download it in the background | v1 |
| ☐ | **Voice** | Say something to try it, then pick the hotkey | v1 |
| ☐ | Browser | Chromium, Firefox or Zen | v1 |
| ☐ | Look | Light/dark, accent colour and wallpaper | v1 |
| ☐ | Time zone | Detected, with a change option | v1 |
| ☐ | **Ready** | A short "your OS is ready" moment, then into the desktop with agents set up | v0 |
| ☐ | Progress dots, back/next, and keyboard-only navigation | | v0 |
| ☐ | Transitions between screens | | v0 |

### How it works (wx-welcome)

Status: built and run on headless Sway in the dev VM (2026-11-28), and packaged in the `wixzel-os` RPM and turned on in the Pi image. Not yet run on the Pi.

**Two programs, one crate (`crates/wx-welcome`).** Only the small helper runs as root; the screens never do.

- **`wx-welcome`** shows the approved screens (`ui/welcome/welcome.slint`) as one full-screen Wayland layer surface, using the shell's own layer-shell backend (`crates/wx-shell/src/layer.rs`, shared, not copied). It runs as an unprivileged system user, `wx-welcome`, in its own Hyprland session that exists only for setup.
- **`wx-welcome-helper`** does the four changes that need root, the same way `wx-sys` applies approved system changes: one action per run, JSON on stdin, every field checked again, fixed programs (`localectl`, `useradd`, `chpasswd`, `usermod`, `runuser`, `systemctl`) with a clean environment, never a shell. `wx-welcome` calls it through `sudo -n`; a sudoers rule lets the `wx-welcome` user run exactly that one program. Once setup is done the helper refuses everything, so the rule is dead after first boot.

**Runs once.** The marker is `/var/lib/wixzel/welcome-done`. The helper writes it as the last step; the systemd unit has `ConditionPathExists=!/var/lib/wixzel/welcome-done`, and `wx-welcome` itself exits at once if the marker is there. If the screens can't start at all (no display, a crash), the console account prompt runs after them as today, and it already does nothing once a user exists.

**In the images.** Both images install the one `wixzel-os` RPM, which carries both programs (and `wx`, which installs the picked agents), the setup session's Hyprland config, `wixzel-welcome.service`, the sudoers rule (`/etc/sudoers.d/wixzel-welcome`) and the `wx-welcome` user (sysusers). Only the Pi image turns it on (`20-wixzel-rpi5.preset`), since the `bootc` image has no Hyprland yet; when it gets the desktop, it needs the same preset line. On the Pi:

- **First-boot order:** logins open (`systemd-user-sessions`), then the welcome setup runs on tty1, then the console account prompt (`wixzel-firstboot-user`, the fallback, which does nothing once a user exists), then tty1's login. The console prompt used to run before logins opened; it now runs after the welcome, since the welcome's own session needs logins open (`pam_nologin`). No one can log in in that gap: no user exists, root is locked and SSH is off.
- **No console prompts before the welcome:** `systemd-firstboot` is masked in the Pi image. It used to ask on the console for the locale, keyboard, time zone and root password; the welcome now sets the language and keyboard, and root stays locked. The time zone stays UTC until it's set in Settings (the welcome has no time zone step yet).

**Each step, for real:**

| Screen | What happens | Skip |
|---|---|---|
| Language and keyboard | A pick calls the helper: `localectl set-locale LANG=…` and `localectl set-x11-keymap …` (console too). The keyboard also changes live in the setup session (`hyprctl keyword input:kb_layout`, or `swaymsg` on Sway), so "Type here to try it" types in the new layout. The new user's Hyprland config gets the layout when the account is made. | Continue keeps English (US) and the US layout |
| Wi-Fi | `nmcli` lists networks and joins one. While none are listed the card says "Looking for networks…" with a spinner and rescans every 3 s; after four empty scans it says none were found, with Try again. If Wi-Fi is off it is turned on; if NetworkManager isn't running, there is no wireless device, or it is unavailable or unmanaged, the card says so in plain words with Try again (the nmcli error goes to the journal). Once networks show, it rescans every 10 s. It runs as the setup user; a polkit rule (`50-wixzel-welcome-network.rules`) lets that user scan, turn Wi-Fi on and join. On Ethernet the screen is passed over in both directions. | "Skip for now" |
| Account | Name, username (made from the name until you edit it) and any non-empty password. The helper runs `useradd -m -G wheel -c NAME USER` and `chpasswd`. No password rules, no "type it again". If setup restarts after this step, the same username updates that account instead of failing. | Can't be skipped |
| Agents | The picks are saved in the user's `~/.config/wixzel/agents.json`. Every picked agent is installed as the user, in the background, by `wx agent install` (its own unit, `wixzel-agent-install-<id>`, which waits up to 10 minutes for the network), with its log in `~/.cache/wixzel/agent-install.log`. Claude Code, Codex and OpenCode use their vendors' installers; Gemini CLI comes from npm with a Node that `wx` fetches into the home (agents plan, m4-agents.md M1). One that fails installs on first launch instead. The cards have no "Sign in" button (Aqeel's call): the setup session runs as a different user and can't open the user's terminal, so you sign in to each agent from the terminal after setup. The subtitle says so. | Untick all, then Continue |
| Ready | "Start using Wixzel" calls the helper's `finish`: it saves the agents, starts the installs, writes the marker and gives greetd a config for this boot (in `/run`, gone at the next restart) whose `[initial_session]` logs the new user in once. Then the setup session ends and greetd starts the desktop as the user; after Log out or a restart, the login screen shows. | — |

Proven in the VM (`dev/welcome-run.sh`, screenshots `ui/previews/screens/25-welcome-sway-*`): the real binary and helper go through all six screens on headless Sway in light and dark, with real key presses and clicks. That covers picking a language and layout, a wrong Wi-Fi password and then a join through a stand-in `nmcli`, the account, the agents and Ready. Ready writes the agents file, the installer unit, the user's keyboard line, the autologin and the marker, then exits. The Ethernet pass-over works both ways with the VM's real `nmcli`. Unit tests cover every helper action against a test folder (commands logged, not run). Still needs the Pi: the Hyprland setup session under systemd, sudo, real `useradd` and `chpasswd`, localed, NetworkManager on Wi-Fi, the installers and the autologin hand-over.

Fixed on the way, with no visible change: the screens now take keys from the first frame (`forward-focus`), and Enter works again after joining a network (the focused password field had gone). The shell's layer backend no longer crashes when a keyboard goes away (unplugged, or each `wtype` in tests); this was in the dock and ask bar too.

Known limits in v0:
- The interface is English whichever language is picked. The language sets the system locale; the Pi image ships the langpacks for every language offered.
- The account is made when you press "Create account", so the button doesn't show its spinner (it takes well under a second).
- The hello screen redraws the whole screen every frame in software while its words animate.
- Networks, languages and agents can only be picked with the pointer: list rows and agent cards don't take keyboard focus.
- The Wi-Fi looking, none-found and problem states were added after a real Pi showed an empty card (2026-11-28); they reuse the card, Spinner and secondary button, with no new design.

Fits any screen (2026-11-28, found on the Pi): the window is the full output at its real size and scale. Under 900 × 640 logical px the layout goes compact (smaller Hello and headings, narrower padding), columns shrink to the width, and every page scrolls when it is taller than the screen, so nothing is clipped. Checked on headless Sway at 1024 × 768 (scale 1 and 2), 1920 × 1080 and 2560 × 1440.

## 6. Wixzel apps

Each app is its own project, reusing the same components.

| ✓ | App | Stage |
|---|---|---|
| ☐ | Settings: network, display, sound, AI and agents, voice, privacy, appearance, about/legal. Designed and approved by Aqeel (2026-11-28): one window, sidebar of 13 pages (Wi-Fi, Bluetooth, Display, Sound, Appearance, Voice, AI & agents, Permissions, Activity, Context, Default apps, Updates, About), all from shared parts. Previews in ui/settings/settings.slint. **Built 2026-11-28 as `wx-settings` (branch `settings-app`), moved up to v0 by Aqeel after the third Pi boot:** Display (resolution, refresh rate, size of everything, with a 15-second "Keep" for sizes a monitor didn't offer), Wi-Fi (on/off, join with the password eye, join a hidden network, forget), Appearance (light/dark, the eight wallpapers) and About (real device facts) work; the other pages show their layout turned off, with no example data. Opened from Home's Settings button, and listed as an app through its .desktop entry. Plan and limits: m4-settings.md. Seen on headless Sway only; Hyprland (title bar, reload, custom modes) needs the Pi. | v0 (Display, Wi-Fi, Appearance, About), v1 (the rest) |
| ☐ | Terminal theme: foot styled from the tokens now, our own terminal later | v0 (theme) |
| ☐ | Files. **Aqeel chose A, sidebar and grid (2026-11-28)** over a places bar with a list and a search-first layout: places and devices in a sidebar, a toolbar with the path, search and grid/list toggle, folders and files as tiles. **Screens approved (2026-11-28):** grid (5 tiles a row, folders on a plain ground, files on a card tile, the selected tile on a soft tint) and list (Name, Modified, Size; folders first) behind a grid/list switch in the toolbar, with the path ("Home › Downloads") and "Search <folder>"; the sidebar has Places (Home, Recent, Downloads, Documents, Pictures) and Devices (This Pi, drives with an eject button), the current place in solid ink; a right-click menu in the shell's style (Open, Open with…, Rename F2, Copy, Cut, Move to Trash Del in red), and Move to Trash acts at once with Undo, no confirm; a USB drive shows a bar with its name, space used, "12 of 32 GB free" and Eject; an empty folder shows its icon on a tile, "No pictures yet" and one line on what goes there; dark from the dark tokens. No model actions in the menu yet. **Trash added 2026-11-28 on Aqeel's ask, without screens approved first:** a Trash place last in Places, with Restore and Delete permanently on right-click and an Empty Trash bar (m4-pi-issues.md §2j). **Built 2026-11-28** (`crates/wx-files`, `ui/files/files.slint`, review screens 27 in light and dark); see m4-toolkit.md, "Files". Not checked on the Pi. | v0 (built) |
| ☐ | A Wixzel home layout in place of Documents, Downloads, Music, Pictures, Videos (Aqeel, 2026-11-28: "very traditional"). Shown: A Inbox, Projects and Library; B projects first; C as A, with Photos, Documents, Music and Videos as views by kind across the home (proposed). Projects are agent folders: capd grants an agent one folder. Parked by Aqeel until later; Files is built with the approved sidebar meanwhile, and decided in the architecture doc first. | Later |
| ☐ | System monitor | Later |
| ☐ | Store | Later |
| ☐ | Recovery screen ("roll back to last version") | Later |

## v0 at a glance

This is what the next Pi image shows:
- the boot screen
- the welcome setup: hello, language, Wi-Fi, account, AI agents, ready
- tokens and themes
- the basic components above marked v0, plus the gallery
- bottom bar
- ask bar with inline answers
- a basic voice overlay
- Wixzel wallpaper
- Wixzel window frames
- a themed terminal that no longer opens on login

**In the next Pi image (2026-11-28, `m4-desktop` at the Files merge, building in CI, not yet booted):** everything in the last image (wallpaper, desktop surface, dock, Wixzel Home on Super, ask bar on Super+Space, welcome setup, voice overlay, light and dark themes, title bars, pointer and icon themes), plus: the Settings app (display with the 2560 × 1440 keep row, Wi-Fi, appearance, wallpaper, about), the Files app (sidebar and grid, the default for folders, drives mounted when plugged in), installed apps in Home and the ask bar, running apps in the dock, xdg-open with Chromium as the default browser, the usual home folders, and the desktop plumbing (portals, saved logins, PipeWire sound and microphone, GTK's needs). Approved but not built yet: the boot screen (B). Built after this run started, so in the image after it: the livelier dock, its status area and notifications. Not yet: notification toasts, the polkit agent, the lock screen. Details in [m4-rpi5.md](m4-rpi5.md#the-wixzel-desktop-in-the-image-wired-2026-11-28-branch-m4-desktop).

**Pointer (added 2026-11-28).** A Wixzel cursor set, so the stock Linux theme (Adwaita) never shows: pointer, link, text, busy, move, resize, grab, not allowed, in ink with a white edge, drawn from Phosphor fill shapes. **Aqeel chose A, the classic arrow (2026-11-28), and approved the whole A family (arrow, link, text, busy, move, resize, grab, not allowed) the same day.** Built as the "Wixzel" XCursor theme (design/cursors/Wixzel) at 24, 32 and 48 px, with the standard cursor names aliased so every app finds it (`design/cursors/build.sh`, output committed). The image copies it to `/usr/share/icons/Wixzel` and writes `/usr/share/icons/default/index.theme` with `Inherits=Wixzel`, so Hyprland, foot and every toolkit use it with no per-app setting; wx-shell asks for the default arrow through cursor-shape-v1. Not yet seen on screen: headless Sway has no pointer, so this waits for the Pi. v0.
