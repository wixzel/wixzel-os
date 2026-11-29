# M4 §A: toolkit spike and before-starting checks

> **Status:** before-starting checks done 2026-11-27; toolkit decided: **Slint** (Aqeel, 2026-11-27, ADR-0006 accepted). The Slint feasibility check (stage 1, in the VM) is next. Spec: [m4.md §A](m4.md#a-design-tokens-and-the-toolkit-spike), [ADR-0006](../decisions/0006-ui-toolkit.md).

## Slint's licence for an OS shell

Slint is offered under GPLv3, a royalty-free licence (v2.0) and a commercial licence. What the royalty-free text says (read 2026-11-27, `LicenseRef-Slint-Royalty-free-2.0` in Slint's repository):

- It covers **Desktop Applications**: "a computer program that is designed to run on a general-purpose computer (PC or notebook), typically installed and executed locally on the computer's operating system". A shell that *is* part of the operating system isn't clearly inside that wording. **Unclear.**
- It excludes **Embedded Systems**, "a computer system designed to perform a specific task within a larger mechanical or electrical system". A Pi 5 running a general-purpose desktop OS isn't that, but the Pi is the kind of device the exclusion is usually read against. **Probably fine; worth confirming.**
- **Attribution:** show the `AboutSlint` widget in an About screen, or the "Made with Slint" badge on the download page. About → Legal (M4 §E) can carry it.
- It doesn't permit distributing an application that **exposes Slint's APIs**. AI-built apps (architecture §4.17) draw declarative UI specs through a trusted renderer; if that renderer is Slint and the spec language maps onto Slint's, that could count as exposing them. **Matters in M6, not M4.**

**What it means for us:**
- If the royalty-free licence doesn't apply, the **GPLv3** option does. Our own source stays Apache-2.0 (ADR-0008; Apache-2.0 code may be combined into a GPLv3 work), but the shell *binaries* we ship are GPLv3 as a whole, with source offered under About → Legal. ADR-0008 already names this as the fallback. It's acceptable for the OS; it would matter only to someone who wants to ship our shell closed.
- **Slint's FAQ on embedded royalties** (seen by Aqeel, 2026-11-27): no embedded royalties are needed "for non-commercial, personal, or open source projects"; commercial projects pay a one-time fee per device. So even if the Pi 5 counted as an embedded system, an open-source Wixzel OS owes nothing. Two conditions follow: the project has to actually be open source when it ships (the repo is private today; the roadmap opens it around v0.1), and if Wixzel OS is ever sold preinstalled on devices, that is a commercial project and the per-device fee would apply. The open-source route is most likely Slint under GPLv3, which is the fallback above.
- **Not a blocker for stage 1.** Before accepting ADR-0006 with Slint, Aqeel should ask Slint (info@slint.dev) whether an OS shell on PCs and the Pi 5 is a Desktop Application under the royalty-free licence. That's an outside message, so it's his to send.

## The compositor: Hyprland isn't in Fedora

Fedora 44 doesn't package Hyprland (checked in the dev VM, 2026-11-27). Third-party COPR repositories do (`solopasha/hyprland`, reported abandoned; forks such as `lionheartp/Hyprland`; others), and Hyprland's own build pulls a family of libraries (aquamarine, hyprutils, hyprlang, hyprcursor, hyprgraphics, hyprwayland-scanner) whose versions COPRs have trouble keeping in step.

Fedora 44 does package **Sway** 1.11, **niri** 26.04, **labwc** 0.9.6, **Wayfire** 0.10.1, **cage** and **Weston**.

This doesn't block stage 1: the spike only needs `wlr-layer-shell`, which Sway, niri, labwc and Wayfire all support. It does need a decision before §B and §K (what the image ships), because putting a COPR's binaries in a signed OS image means trusting whoever builds that COPR. The options, for Aqeel:

| Option | For | Against |
|---|---|---|
| Build Hyprland and its libraries ourselves in CI, from pinned, hash-checked sources, into our own RPMs | Keeps the architecture as written; we control what ships | A C++ build family to maintain on two architectures until M5 replaces it |
| Ship a COPR's packages | Fastest | A third party's builds inside a signed OS image; a supply-chain hole in an OS whose point is trust |
| Use a compositor Fedora packages (niri or Wayfire) for M4 | Fedora-built, signed and updated with the base; niri is Rust | Changes architecture §4.10's choice; each must be checked for rounded corners, blur and animations (the reasons Hyprland was picked), and Sway's tiling look was ruled out as a tell |

M4's compositor is temporary either way: M5 replaces it with our own Smithay compositor.

**Decision (Aqeel, 2026-11-27): build Hyprland ourselves in CI.** How:

- **Pinned sources, checked by hash before anything is built** (`packaging/hyprland/sources`): Hyprland's own full source tarball (its release asset, which carries the `udis86` and `tracy` subprojects), aquamarine, hyprutils, hyprlang, hyprcursor, hyprgraphics, hyprwayland-scanner and hyprland-protocols at their release tags, glaze at the tag Hyprland names (otherwise Hyprland's CMake fetches it from git at build time, unpinned), and Lua. Where upstream publishes a checksum (Lua's download page, GitHub's digest for Hyprland's release asset) it's checked against ours; for tag archives the hash is the one we took on the day we pinned it.
- **Two dependencies Fedora 44 doesn't meet:** Hyprland 0.57 needs **Lua 5.5** (Fedora 44 has 5.4.8) and **glaze** (not packaged). Both are built privately into the bundle: Lua as a static library, glaze as headers. The system's Lua is untouched.
- **One self-contained package, `wx-hyprland`,** installed under a private prefix (`/usr/lib/wixzel/hyprland`) with the libraries found by `RPATH`, and `Hyprland` and `hyprctl` linked into `/usr/bin`. Nothing it installs can clash with, or be replaced by, a Fedora package of the same libraries, and the whole set updates together with the image.
- **Everything else from Fedora:** Wayland, wayland-protocols, libinput, libxkbcommon, Mesa, libdrm, libseat, Pango, Cairo and the rest come from Fedora's signed repositories.
- **Built in its own CI workflow** (`.github/workflows/hyprland.yml`), on x86-64 and arm64, only when `packaging/hyprland/` changes, because the build is far heavier than the rest of the workspace. Its output is the RPM the image build (§K) installs.
- **Updates** are a change to the pinned versions and hashes, reviewed like code.

**First build (2026-11-27, in the dev VM, arm64):** Hyprland 0.57.2 and its libraries build from the pinned sources into `wx-hyprland-0.57.2-1.fc44.aarch64.rpm` (63 MB). What it took and what was checked:

- Fedora 44's `libinput` links the system's **Lua 5.4**, so Hyprland's process holds both Lua versions. Hyprland links with `--export-dynamic`, which would let `libinput` bind to our Lua 5.5 functions and crash when it runs Lua. Our Lua is built with hidden symbols, and the build refuses a `Hyprland` that exports any `lua_` symbol (checked: none).
- The package's `Requires` are generated by RPM from what the binaries link, minus our private libraries, which it neither requires nor provides; it adds `hwdata`, `xkeyboard-config` and `mesa-dri-drivers` by hand. The private libraries are found by `RUNPATH`.
- `Hyprland --version` runs, and it loads its Lua config. **It hasn't drawn a frame yet:** the VM has no GPU, aquamarine needs a GPU device to allocate buffers, and headless Sway with the software renderer doesn't offer the protocols aquamarine's nested Wayland backend needs. So the first real start is on hardware (the Pi 5, or the Surface), or in CI with a virtual GPU later.

## Testing the UI headless

Sway 1.11 from Fedora runs in the dev VM with its headless backend and the software renderer (`WLR_BACKENDS=headless`, `WLR_RENDERER=pixman`), at 1920×1080, and `grim` takes screenshots of it (checked 2026-11-27). So the spike and the shell's screenshot tests can run in the VM and in CI's Fedora container without a GPU, on a wlroots compositor with the same layer-shell protocol. Frame timing measured this way means nothing; that's stage 2, on hardware.

## Stage 1 (next): Slint feasibility

Flutter isn't built: Aqeel chose Slint on memory, language and licence (ADR-0006). The approval panel in Slint, reading `design/tokens.json`, as a layer-shell surface on headless Sway in the VM, then on `wx-hyprland`. Checked, in order of risk:

1. **Layer-shell.** Slint has none built in. Try a maintained community crate first; otherwise a small window backend of our own on Slint's platform API (`smithay-client-toolkit` for the layer surface, Slint's renderer on top). Done when the panel anchors, takes keyboard focus exclusively and blocks input below it.
   **Decided 2026-11-28 (Aqeel): our own backend.** The one community crate, layer-shika 0.3, is AGPL-3.0-or-later and draws with femtovg on the GPU. Its network clause would reach the shell, against ADR-0006, and GPU drawing has an unknown memory cost on the Pi. Ours is a few hundred lines in `crates/wx-shell`: smithay-client-toolkit opens the layer surface and a shared-memory buffer, Slint's `MinimalSoftwareWindow` renders into it, and pointer and keyboard events are passed through. Images and glyphs are pre-rendered at build time (`EmbedForSoftwareRenderer`), so the shell decodes no SVG or font at run time.
2. **Accessibility.** The panel's AT-SPI tree, read with a screen-reader tool, names every control and the action text.
3. **Input methods.** Text entry through `zwp_text_input_v3`, which voice dictation (§4.9) needs.
4. **Memory and start-up.** Resident memory with the panel shown, and launch to first frame (software rendering in the VM, so a ceiling, not the Pi figure).
5. **Fidelity.** Screenshots next to the Wixzel reference.

Results go here. A blocker that can't be worked around goes to a new ADR (iced first, Flutter second).

## Stage 1 results

**Layer-shell: works (2026-11-28).** `wx-shell` puts the dock (direction C) on a wlr-layer-shell surface with our own backend (`crates/wx-shell/src/layer.rs`, since moved to `crates/wx-platform`, which the shell, Settings, setup and Files all use): anchored bottom, left and right, a 72 px exclusive zone, transparent outside the pill, pointer events passed to Slint, and a live clock. On headless Sway in the VM (pixman, 1600×900) it draws the dock as designed (`ui/previews/screens/16-shell-dock-sway.png`).

- **Memory:** 16.0 MB resident, debug build, VM (14.7 MB before the static font weights). A ceiling, not the Pi figure.
- **Fonts:** glyphs are baked at build time at each font file's default weight, and Manrope's variable font defaults to 200, so all text drew thin. Fixed by importing static Manrope files for the five weights we use (400 to 800), cut from the variable font with fontTools' instancer.
- **Pointer:** on entering the dock, wx-shell asks the compositor for the default shape (cursor-shape-v1), drawn from the Wixzel cursor theme. The link hand over tiles needs Slint to report its `mouse-cursor`, which `MinimalSoftwareWindow` doesn't expose; the whole dock shows the arrow for now.
- **Keyboard (2026-11-28):** `wx-shell ask` opens the ask bar on a full-screen overlay surface with exclusive keyboard focus (xkbcommon through sctk, with key repeat). Typing, Up and Down, Enter and Esc work on headless Sway, driven by `wtype`; picking Terminal starts foot and closes the bar, and the dock's reserve keeps the new window above it. Requests run `wx do --events` (m2-orchestrator.md): a plan that needs approval shows its steps, any outside-content flags and the effect in plain words, and Run or Enter answers `allow`, Cancel or Esc `deny`. **Whole chain proven 2026-11-28** in the dev VM with `dev/ask-chain.sh`: capd with the in-repo providers, the model service running Qwen2.5 0.5B Instruct (Q4_K_M, hash-pinned; small enough for the VM, not the Gemma 4 E2B default), the orchestrator in its sandbox, and the bar on headless Sway. "make a text file on the desktop called notes.txt that says hello" became a one-step `fs.create_text_file` plan; capd held it for approval; Return ran it and the file holds "hello" (screens 17 and 18). Esc on the same kind of plan sent `deny`: the audit log shows `net.deny` then `plan.run` refused, and no file was made. For the test, `fs.create_text_file` is set to always ask in the script's throwaway state, because none of the in-repo providers that the dev policy grants asks on its own (only `git.push` does). A plan at or below `local_write` runs without the confirm step, as designed (a folder on the Desktop, about 14 s from Enter with a warm model). A stand-in `wx` (`crates/wx-shell/tests/fake-wx.sh`, chosen with `WX=`) drives the bar without the chain. Not proven: a real model's plan quality (a 0.5B model is only good enough for one-step requests), timings on the Pi 5, steps ticking one by one (capd reports no per-step progress, so they tick together at the end).
- **Scale (2026-11-28):** the layer backend follows the output's integer scale (`wl_surface.preferred_buffer_scale`, 1 to 4): the buffer is the logical size times the scale, set with `set_buffer_scale`, and Slint gets the scale factor, so text and icons are sharp on HiDPI screens. Pointer positions stay logical. Baked glyphs shrink well but don't grow, so `SLINT_FONT_SIZES` also bakes 88 px (the 44 px clock at scale 2). Checked on headless Sway at 2560 × 1440, scale 2. Fractional scales round down to the integer below; not checked on the Pi. **Since round 2 (m4-pi-issues R2.10):** where the compositor has wp-fractional-scale-v1 and wp-viewporter, every surface (shell, Settings, setup, Files, the lock screen) draws at the exact fractional scale and is shown 1:1; app icons and desktop photo thumbnails are made at the exact pixel size they're drawn, and `SLINT_FONT_SIZES` adds the 1.25 sizes. Not built or checked yet.
- **Not done yet:** fractional scale, accessibility, input methods, and running on wx-hyprland.
- **Status icons** show placeholder values until NetworkManager, PipeWire and `wx ps` are wired in.

## The desktop: apps, files and widgets

**Chosen 2026-11-28 (Aqeel): direction A, Classic**, and anything can go anywhere, as on an Android home screen. Design: `ui/shell/desktop.slint` (review screens 19 and 20).

- **Surface.** `wx-shell desktop` is a layer-shell surface on the bottom layer (above the wallpaper, below windows), anchored on all sides with no exclusive zone of its own, so it ends above the dock. It's transparent: the compositor draws the wallpaper (hyprpaper; swaybg in the VM), so the shell never decodes the 2560 px photos. It takes the pointer, and the keyboard only on demand.
- **Grid.** Cells of 100 × 120 px at scale 1, inside a 24 px margin; the screen's size sets how many columns and rows there are (15 × 6 on 1600 × 900 with the dock). An icon takes one cell. Widgets span cells: clock 3 × 1, agents 3 × 2, this device 3 × 2, note 3 × 2. Nothing overlaps.
- **Where things are kept.** `~/.config/wixzel/desktop.json` holds the cell of every app, widget and Desktop file (files by name). It's a protected location, so no agent can read the layout or rearrange it. A new file in `~/Desktop` takes the first free cell, column by column from the top left; a deleted file frees its cell. If the screen shrinks, anything that no longer fits goes to the first free cell, and the saved place is kept until the user moves it.
- **Data.** The shell lists `~/Desktop` itself (every 2 s in v0; inotify later). The clock is local. This device: `statvfs` on `/` and `/proc/meminfo`. Agents: `wx ps` for what's running and capd's `audit.timeline` (M3 §E) for what just happened, in the timeline's own words. The note is plain text in `~/.config/wixzel/note.txt`.
- **Opening.** A click selects; a double click opens. Apps start. A folder opens Terminal in it until there's a Files app. Other files open with `xdg-open` when it's installed, and otherwise do nothing yet.
- **Moving things, edit mode, adding widgets** (approved 2026-11-28, review screens 20). Press and drag moves anything, in edit mode or not: the item lifts, an outline shows the cell it will land in (red where it doesn't fit), and letting go over a taken or off-grid cell puts it back. Long-press on empty desktop, or **Edit desktop** in the right-click menu, starts edit mode: faint cells, a remove button on every item, and a bar with **Add widget** and **Done** (Esc also ends it). In edit mode a click on a widget shows its resize frame; dragging a handle resizes it in whole cells (clock 2–6 × 1–2, the others 2–6 × 2–4), never over something else. Removing an app hides it; removing a widget takes it off (Add widget brings it back). The picker lists the four widgets, dims the ones already on the desktop, and adds a widget on a click (first free space, or a note saying there's no room) or by dragging it out to a cell. No confirm steps: everything here is undone by moving it back or adding it again.
- **The note.** Click it to type; a click anywhere else ends typing. Every edit is saved to `note.txt` straight away. Typing doesn't end when the keyboard focus blinks (a popup, a new keyboard): only a click does.
- **The layout file.** `{"version": 1, "items": [{"id": "widget:clock", "col": 12, "row": 0, "w": 3, "h": 1}, …], "hidden": ["app:Terminal"]}`. Ids are `app:NAME`, `widget:KIND` and `file:NAME`. `w` and `h` are saved only for a resized widget; a size outside its kind's limits is ignored. A desktop with no file gets the default widgets; once the file exists, a removed widget stays removed. Saved atomically (a temporary file, then rename).
- **Not in v0:** widgets from other apps, more than one desktop page, icons for apps that aren't pinned.

**Built 2026-11-28 (the static desktop).** `wx-shell desktop` runs on headless Sway in the VM (review screen 21): Terminal, the real `~/Desktop` (folders, a PDF, text and image files), and the clock, agents and this-device widgets down the right, drawn over the compositor's wallpaper. A file added while it runs takes the next free cell within 2 s and is saved to `desktop.json`; a restart keeps every place. Storage and memory are read live. Unit tests cover placement (saved cells kept, no overlaps, nothing dropped off a shrunken grid but its place kept, a full grid leaving things out), file kinds, the agents widget from a timeline answer (and nothing from a tampered log), and times.

- **Memory:** 35 MB resident, debug build, VM, most of it the full-screen buffers (1600 × 828 × 4 bytes, twice). To measure on the Pi with a release build; redrawing only what changed is the planned saving.
- **Font sizes:** Slint's software renderer bakes glyphs only at font sizes written as literal numbers, and ours come from the type tokens, so large text (the clock) drew at the largest size baked (19 px). `.cargo/config.toml` now names the token sizes in `SLINT_FONT_SIZES`. This fixed text sizes in the dock and the ask bar too.
- **Not yet:** the local model's line in this device, and a way to bring back a hidden app (v0 has none; deleting its id from `hidden` in `desktop.json` does it by hand).

**Built 2026-11-28 (arranging).** Proven on headless Sway in the VM with a real pointer: `crates/wx-shell/examples/virtual-pointer.rs` is a wlr virtual pointer driven by lines on stdin (`move X Y`, `down`, `up`, `rdown`, `rup`), because headless Sway's seat has no pointer and Sway's `seat cursor` commands send no motion while a button is held. Keys come from `wtype`, pictures from `grim`. Checked, each by the saved `desktop.json` or `note.txt`: right-click menu with Edit desktop; click to select; drag a file to a new cell; a drop on a widget refused and the file put back; long-press into edit mode; resizing the clock to 5 × 1; removing the agents widget; the picker with on-desktop widgets dimmed; adding agents by a click (first free space) and a note by dragging it out; Done, and Esc; typing in the note. One test-tool quirk: each `wtype` run makes a new virtual keyboard, and its first few keys are lost while Sway hands over the keyboard, so the test sends a modifier and waits before the real keys (`wtype -k Shift_L -s 400 …`); a real keyboard isn't affected. Unit tests cover the fit check (overlaps, the grid's edge), widget size limits, and the layout file keeping cells, sizes and hidden apps. Memory: 41 MB resident, debug build, 1600 × 900.

**Built 2026-11-28 (photo thumbnails, Aqeel's go-ahead).** JPEG, PNG and WebP files on the desktop show the picture, cropped to a centred square. `crates/wx-shell/src/thumbs.rs` decodes on one worker thread, one picture at a time, with the `image` crate (0.25, decoders only; already in the lockfile, so nothing new was downloaded). The decoder is held to limits, since a desktop file can come from anywhere: files over 64 MB, sides over 16,384 px and decodes needing over 256 MB are refused, and they keep the image icon, as do broken files, files that aren't what their name says, GIF and HEIC. Thumbnails are 112 px squares (the 56 px tile at scale 2), about 50 KB each, kept in memory by path and modified time: a changed file is decoded again, and a gone one is dropped. The photo's EXIF orientation is applied. Checked on headless Sway with the 2560 px wallpapers as Desktop photos, plus a fake `.png` that kept its icon. A photo copied in while the desktop ran showed within one refresh. Memory: 44 MB resident after three photos (41 MB without), with a 68 MB peak while decoding (debug build). Unit tests cover the crop and scale, broken and disguised files, a PNG header claiming 20,000 × 20,000, and which names are tried. Not checked: a rotated phone photo (orientation is applied but no test file had it), and the Pi's decode time.

## Wixzel Home and the desktop menu (wired 2026-11-28)

Wixzel Home (docs/design/wixzel-home.md, direction C) and the context menu, dialog, popover and toast were designed on their own branches and merged into m4-desktop on Aqeel's word.

- **`wx-shell home`** is a short process like the ask bar: an overlay surface above the dock that takes the keyboard. Running it again while Home is open closes it, so Hyprland binds Super to it. `--quick` shows the quick menu (Settings, Lock, Sleep, Restart, Shut down; sleep and power go through `systemctl`, lock through `loginctl lock-session`). It keeps its pid in `$XDG_RUNTIME_DIR/wixzel/home.pid`.
- **The dock's mark:** click opens Home, right-click the quick menu, and the mark gets its ink ring while Home is open (the dock checks the pid file every 300 ms, so it's right however Home opened). The dock writes the mark's centre to `$XDG_RUNTIME_DIR/wixzel/dock-mark-x`, and Home grows out of it. Press and hold starts voice: Home opens listening and letting go sends (see "The voice overlay" below).
- **What Home shows:** pinned and all apps (Terminal in v0), the three newest Desktop files under For you, agents running now from `wx timeline --json` (nothing if the log fails its check), and while typing: matching apps, Desktop files, then Ask and Make. Ask runs the request in the ask bar (`wx-shell ask --run`), which shows the plan and asks before anything changes; Make, New app and New widget open the ask bar with the text typed in (`--text`), since the app and widget tools (ADR-0015) aren't built yet. Settings and account only close Home: there's no Settings app yet.
- **Desktop right-click** (`crates/wx-shell/src/desktop_menu.rs`) shows only rows that work in v0. On the desktop: Ask Wixzel…, Tidy up the desktop (a request through the ask bar), New ▸ App…, Widget…, Folder, Text file. On a file or folder: Ask about this file, Summarise (files only), Open, Open in Terminal, Move to Trash. On an app: Open. The rest of the approved menus (paste, sort, rename, share, wallpaper, pin) comes with the pieces they need. The desktop surface now takes the keyboard on demand, for the menu's arrows and Esc.
- **Move to Trash** follows the freedesktop Trash spec (`~/.local/share/Trash`, `.trashinfo` written first and claimed with create-new, path percent-encoded) and shows a toast with **Undo**, which puts the file back unless something new took its name. Nothing asks first. A restored file takes the next free cell rather than its old one.
- **No "AI" labels:** the ask row reads "Answer it, or do it for me"; Settings' page is "Agents" ("Where models run"); welcome asks you to "Pick your agents".

**Checked 2026-11-28** on headless Sway in the VM (review screens 23 and 24): the dock, desktop and Home together; Home placed over the mark with the ring on; typing "term" lists Terminal, then Ask and Make; running the command again closes Home; `--quick` shows the quick menu and Esc closes it. Memory, debug build: Home 38 MB while open (0 when closed), dock 20 MB, desktop 38 MB. Unit tests cover the agents list (and a tampered log), Trash (info file, a second file of the same name, Undo never overwriting) and new names never clashing. **Not checked:** anything that needs a pointer (the mark's click, hold and right-click, and the desktop menu), because headless Sway has none; the Pi.


## The voice overlay (v0)

The approved pill (`ui/shell/voice-overlay.slint`, review screens 07–10) driven by the voice engine (`crates/voice`, m3-voice.md). Status: **built and checked on headless Sway in the dev VM, 2026-11-28** (branch `m4-voice-overlay`); not yet run with a microphone or on the Pi 5.

**Processes.** The shell doesn't link the speech engine: sherpa-onnx and the models stay in `wx-voice`, so the dock and the ask bar stay small. `wx-shell voice` is a short process like the ask bar. It runs `wx voice --mode intent --events` as a child and draws what it reports, the way the ask bar draws `wx do --events`.

**`wx voice --events`** (new in `wx-voice`). One utterance, reported as JSON lines on stdout:
- `{"event":"level","level":0.42}` about ten times a second while listening (the loudness of the last 100 ms, 0 to 1);
- `{"event":"words","text":"…"}` each time a phrase is decoded, with all the words so far;
- `{"event":"released"}` once the audio has ended and the last phrase is being decoded and cleaned up;
- `{"event":"heard",…}` the utterance as `--json` prints it (raw, heard, text, cleanup);
- in intent mode, `{"event":"intent","request":"…"}`. With `--events`, `wx-voice` doesn't run `wx do` itself: the shell does, so it can show the plan and ask before anything changes.
Stdin carries the release: a line `send`, or stdin closing, ends the utterance. Audio comes from `--file WAV`, fed at the pace of speech so words appear as they would live (the file's end is a release too), or from the microphone: a recorder writing 16 kHz mono 16-bit samples to stdout, `arecord -q -t raw -f S16_LE -r 16000 -c 1` by default, or the command in `WX_VOICE_RECORDER`. The audio stays in memory and is dropped with the session, as in M3.

**States** (a small state machine in `crates/wx-shell/src/voice.rs`, unit-tested):
- **Listening:** the red mic, the waveform from `level`, the words so far.
- **Thinking:** from `released` until the request is known; the words stay.
- **Doing:** the request runs through the ask bar's own code (`request.rs`, `wx do --events`). A plan that changes something shows above the pill as an ink card of steps with what it changes, Cancel and Run, and waits; Enter runs, Esc cancels (it denies). Plans that only read run at once. The card was approved by Aqeel on 2026-11-28 over handing the plan to the ask bar.
- **Done:** the check for 1.5 s, then the pill closes. A short answer from `wx do` shows as the pill's text, a long one as "Done".
- **Failed** (a fifth look for the pill, added with the card): a warning icon and the reason for 4 s, then it closes. Nothing heard closes at once.
- **Esc** at any point: while listening or thinking it stops `wx-voice` and throws the audio away; while a plan waits it denies it; while a plan runs it only closes the pill and `wx do` carries on, as with the ask bar.

**Starting and sending.** `wx-shell voice` starts listening; `wx-shell voice --send` releases (it writes `send` to `$XDG_RUNTIME_DIR/wixzel/voice.sock`). Running `wx-shell voice` while one is listening sends too, so a single key can toggle. The voice process keeps its pid in `voice.pid`.

**The dock and Home (the hand-off).** Holding the Wixzel mark opens Home already listening, as docs/design/wixzel-home.md says, and starts `wx-shell voice --home`. While the key or button is held, Home is where you look: its field turns ink with the live words and the waveform (Home's approved listening mode), and the pill isn't drawn. Letting go sends. From `released` on, Home closes and the pill takes over at thinking, then doing and done. In this mode the voice process starts Home itself (`wx-shell home --listen`) and feeds it the level and words on Home's stdin, so only one process ever holds the audio. Esc in Home cancels the voice too. A voice started from a key, not the mark, uses the pill from the start.

**Not in v0:** pause-to-send (the hold decides), dictation and command modes in the overlay (intent only), the mic indicator in the dock, and system sounds.

**Checked 2026-11-28** on headless Sway in the VM with `dev/voice-overlay.sh` (review screens 25–26): a recording (`local/voice-set/10.wav`) went through the real engine (Parakeet 110M, no cleanup model), played at the pace of speech. The pill listened with the waveform following the level, went to thinking on the recording's end, and the request ran through `request.rs` against the stand-in `wx do` (`crates/wx-shell/tests/fake-wx-voice.sh`): the plan card waited, Return ran it, done showed the answer and the pill closed. Esc on the plan denied it and closed the pill. With `--home` (started as the mark's hold starts it), Home opened listening with the live level, closed on release, and the pill took over. Unit tests cover the state machine (`voice.rs`: listening, thinking, doing, the plan and its answers, done, failures, Esc in each state, nothing heard, the Home hand-off) and the level and sample conversion (`live.rs`).

- **Live words** appear only when the VAD closes a phrase at a pause of 0.25 s or more. Neither recording paused that long, so in both runs the words showed only once sent (the engine's events confirm it). Streaming partial words needs a streaming model; not in v0.
- **Not checked:** the microphone (no recorder or mic in the VM; `arecord` is the untested default), holding and letting go of the mark by hand (headless Sway has no pointer), the Hyprland key binding, a real `wx do` behind the pill (the ask bar's chain run covers that code), and anything on the Pi 5: memory, latency from release to text, and frame time.
- Home's listening copy says "or pause, to send". Pause-to-send isn't built; the hold decides.

## Light and dark: one stored choice (built 2026-11-28, merged into m4-desktop)

One setting decides the theme for the whole desktop. It applies at login and switches live while the desktop runs. Light is the default (Aqeel, 2026-11-27). No new UI comes with this: the Settings "Look" page is v1 and waits for Aqeel's approval, and the welcome setup gets no new step.

- **Where the choice lives:** `~/.config/wixzel/theme` (`$XDG_CONFIG_HOME/wixzel/theme` when that's set), holding one word, `light` or `dark`. A missing or unreadable file, or any other word, means light. Only `wx-shell theme` writes it, by writing a temporary file and renaming it over the old one, so a reader never sees half a word.
- **`wx-shell theme`** prints the current choice. **`wx-shell theme light|dark`** stores it and then updates each piece below. `wx-shell theme --apply` only rewrites the per-user files below (foot's start theme, GTK's settings) from the stored choice, without changing it or touching running programs. Hyprland runs it at start, so the files match the choice before any app opens, even if the choice was edited by hand.
- **wx-shell:** the dock and `wx-shell desktop` run for the whole session, so each reads the file every 500 ms and flips its `dark` property when the word changes. That's one small read per process each tick, and no repaint unless the word changed. Home and the ask bar are short processes and read the file when they start. `WX_THEME=light|dark` in the environment still overrides the file, for previews and tests, and turns the watching off.
- **Hyprland (window frames and motion):** the user's `~/.config/hypr/hyprland.lua` (from skel) ends with a short loader. It reads the same file with Lua's `io.open` and runs `/usr/share/wixzel/theme/hyprland-theme-<light|dark>.lua` with `dofile`. Checked: Hyprland 0.57.2's `--verify-config` runs `io.open`, `os.getenv` and `dofile`, and fails on a missing theme file. `wx-shell theme` then runs `hyprctl reload`, so Hyprland runs the config again with the new frames. The loader has no `hyprland.start` hook of its own, so a reload doesn't start a second dock.
- **foot (the terminal):** one generated file, `/usr/share/wixzel/theme/foot.ini`, holds both palettes as `[colors-light]` and `[colors-dark]`, foot 1.27's names (`[colors]` is deprecated). The user's `~/.config/foot/foot.ini` includes that file and then `~/.config/wixzel/foot-theme.ini`, a single line `initial-color-theme=light|dark` that `wx-shell theme` writes. New terminals start in the chosen theme. Running ones switch because `wx-shell theme` sends each of the user's own foot processes SIGUSR1 (dark) or SIGUSR2 (light), as foot(1) documents. Skel ships a light `foot-theme.ini`, because foot refuses a config whose include is missing.
- **GTK icons:** `wx-shell theme` sets `gtk-icon-theme-name` (`Wixzel` or `Wixzel-Dark`), `gtk-application-prefer-dark-theme` and `gtk-cursor-theme-name=Wixzel` in `~/.config/gtk-3.0/settings.ini` and `~/.config/gtk-4.0/settings.ini`. These override `/etc/gtk-*/settings.ini`, which stays light. Other lines in those files are kept. GTK reads these files only when an app starts, so running GTK apps keep the old icons until they restart. v0 has no GTK apps.
- **Pointer:** one Wixzel pointer theme, ink with a white edge, which reads on both light and dark, so it doesn't change with the theme.

**Checked 2026-11-28 in the VM** (`dev/theme-run.sh`, review screens `ui/previews/screens/26-theme-run-*`). On headless Sway, `wx-shell theme dark` flipped the running dock, the desktop (files and widgets) and two running foot terminals to dark within the 1.5 s the script waits. A foot opened afterwards started dark. `wx-shell theme light` flipped all of them back. With no file the choice reads light. The per-user foot and GTK files were rewritten each time. Hyprland 0.57.2's `--verify-config`, run as nobody, loads only the matching theme file for each choice (none, light, dark, " dark ", an unknown word), and passes the whole new-user config (example + desktop.lua + loader) in both light and dark. Unit tests cover reading (light unless the file says dark), storing (whole-file rename, no temp file left), the foot and GTK files, and keeping the user's other GTK settings. The generator test checks foot.ini has both palettes and no deprecated `[colors]`. `image/rpi5/check.sh` checks the installed themes, the skel loader, `--apply` at login, foot's includes and that no choice is baked into skel.

**Not proven (needs the Pi):** `hyprctl reload` redrawing the frames in the new theme under a running Hyprland (the VM can't run Hyprland, only check its config), and that the reload doesn't disturb the running session (no second dock: the loader has no start hook, but this is unobserved). GTK apps picking up the icon theme (none in v0). The 500 ms check's cost on the Pi, expected to be negligible (one small file read per tick in two processes).

## The dock and its status area (built 2026-11-28)

Direction C, approved by Aqeel (m4-gui-checklist.md, "Bottom bar"). One pill:
the Wixzel tile, the apps, the Ask pill, the Wi-Fi and sound pill, the clock.

- **The surface.** The dock's layer surface is its 72 px reserve plus 40 px of
  headroom, where app names show above their icons. Windows keep clear of the
  reserve only, and an input region (`Placement::input_height`, new in the
  layer backend) makes the headroom take no clicks, so they reach the window
  underneath.
- **Apps.** Hover shows the name in an ink label; a press shrinks the tile to
  96%; starting an app that isn't running hops its tile once. A count badge
  shows the app's waiting notifications, matched by the notification's app
  name to the app's name.
- **Ask pill.** "Ask" while nothing runs; while agents run through `wx`, the
  first one's latest step ("Claude Code · editing 3 files") or "2 agents
  working", with a green dot that pulses every 0.8 s. The pulse redraws the
  dock while agents work, and only then.
- **Status.** A thread reads Wi-Fi (nmcli), the default output's volume
  (wpctl) and running agents (`wx timeline --json`) every 3 s; each tool is
  held to 3 s, and one that's missing or fails shows as off, never as a
  guessed value.
- **Panels** are `wx-shell status --panel quick|clock`, short processes like
  Home: an Overlay layer over the screen, Esc or a click outside closes them,
  and the dock shows which one is open from their pid file. They line up with
  the dock's right end (the dock writes it to `dock-right-x`).
  - Quick settings: Wi-Fi (radio on/off, the networks from NetworkManager's
    last scan and a fresh scan on opening; a saved or open network joins at
    once, a new one with a password opens Settings' Wi-Fi page), Bluetooth
    (power, paired devices to connect or disconnect; "Pair a new device"
    opens Settings' Bluetooth page; without an adapter it says so), Dark
    (Light, Dark, or match the time of day: light 07:00 to 19:00, checked by
    the dock each minute, stored as `~/.config/wixzel/theme-auto`), Do not
    disturb (`~/.config/wixzel/dnd`: an hour, until 07:00 tomorrow, or until
    turned off), and the volume with the outputs.
  - The clock's panel: the month (from `date`, Monday first) and the
    notifications, newest first, each dismissable, with Clear all.
- **Notifications.** The dock serves `org.freedesktop.Notifications` on the
  session bus (zbus, blocking, on its own thread; zbus was already in the
  tree through Slint). Each one is kept in
  `$XDG_RUNTIME_DIR/wixzel/notifications.json` (the newest 50; gone at
  logout); the dock reads it when it changes for the red dot and the counts.
  No pop-up toasts yet: they aren't designed. With another notification
  service already on the bus, the dock logs it and goes on without.
- **Power** moved into Home's footer: its button opens Sleep, Restart, Log
  out and Shut down (red), with no confirm step. Log out ends the session
  through logind. The right-click quick menu gained Log out too.
- **Not as designed:** popups fade and rise but don't blur (Slint has no
  blur); Do not disturb keeps the bell icon when on (no bell-slash in the
  icon set yet); battery shows only where there is one.

## Files (built 2026-11-28, not yet on the Pi)

Aqeel's approved design A (sidebar and grid), as specified in the GUI checklist §6. Code: `crates/wx-files` (a library for the file work, `wx-files` for the window), `ui/files/files.slint`. Review screens: `ui/previews/screens/27-files-*-{light,dark}.png`, made by `dev/files-run.sh light|dark` on headless Sway in the VM.

- **Window.** An xdg toplevel, app id `org.wixzel.Files`, 1000 × 640 by default, drawn by Slint's software renderer into shared memory, redrawing only what changed. Hyprland's hyprbars draws the 40 px title bar, so the app draws none. It opens through the shared platform crate (`crates/wx-platform`, `run_window`), which replaced its own copy of the shell's layer code (`src/window.rs`), and keeps its pixels between frames (`install_reused`).
- **Opening.** `wx-files [PATH|file://URI]`; no argument opens Home. `org.wixzel.Files.desktop` (Name=Files, Categories=System;FileManager;, MimeType=inode/directory;) is what wx-shell's app list picks up and pins. `/etc/xdg/mimeapps.list` makes Files the default for folders (`/usr/share/applications/mimeapps.list` belongs to shared-mime-info, so it isn't used).
- **Places.** Home, Recent, Downloads, Documents, Pictures, read from `~/.config/user-dirs.dirs` with the usual defaults. Recent is files changed in the last 30 days, two folders deep under Home (hidden ones skipped), plus GTK's `recently-used.xbel`. Devices: This Pi (`/`) and removable drives, read from `/proc/self/mountinfo` (a `/dev/*` source mounted under `/run/media` or `/media`), checked every 500 ms.
- **Drive bar.** Name, a used-space track and "12 of 32 GB free" (`statvfs`, 1000-based units). Eject runs `udisksctl unmount` and `power-off`, or `umount` when udisks2 isn't there, on a worker thread, then says "You can unplug X now". This Pi shows the bar without Eject.
- **Mounting drives** (udisks2 added to the Pi image, Aqeel, 2026-11-28; about 19 MiB with libblockdev and nss). `wixzel-automount.service`, a user service on for every session, runs `wx-files --automount`: it reads `/proc/partitions` every 2 s and, when that changes, asks `lsblk` for hot-plugged filesystems that aren't mounted and mounts each with `udisksctl mount`, once per plugging-in (an ejected drive left in isn't mounted again). Swap, encrypted volumes and every partition of the disk the system runs from are skipped. udisks2's polkit rules let the user at the seat (the tty1 login that starts the desktop) mount, unmount and power off without a password, and udisks mounts at `/run/media/$USER/LABEL`, where Files looks.
- **File work** (`src/ops.rs`). Copy and paste never overwrite: a taken name becomes "name 2.ext". Cut and paste moves with `renameat2(RENAME_NOREPLACE)`, and copies then removes across drives. Copying a folder into itself is refused. Rename refuses a taken name, "/", "." and "..". Move to Trash follows the freedesktop Trash spec: `~/.local/share/Trash` for Home, `$drive/.Trash-$uid` for a drive, `.trashinfo` written first with `create_new`, so two files with one name never clash. It acts at once; the toast's Undo (or Ctrl Z) puts the last one back, and never over a file that has taken its place.
- **Opening files.** Files reads `mimeapps.list` (user, then `/etc/xdg`, then the data dirs, honouring Removed Associations) and the `.desktop` files itself, and runs the app's Exec line with the field codes filled in; `xdg-open` is the fallback, and with neither it says "No app here opens PDFs yet". Open with… lists the apps that name the file's type. The type comes from the extension (a small table), not from reading the file.
- **Keys.** Arrows, Home, End, Return, Delete, F2, Esc, Ctrl C/X/V/Z, Ctrl F (search), Alt Left or Backspace (up a folder). The grid/list choice is kept in `~/.config/wixzel/files-view`. The theme follows `~/.config/wixzel/theme` like the shell.

**Proven in the VM.** 21 tests (20 against temp folders): listing and sorting, copy (free names, never overwriting, trees with links, not into itself), move, rename refusals, trash with its info file, two trashes of one name, undo, undo not replacing a new file, folder trash, the trashinfo path encoding, user dirs, Recent and xbel, drives from mountinfo, which plugged-in devices get mounted (not the system disk, swap or encrypted ones), sizes, dates, types, Exec lines and default apps. On headless Sway with a virtual pointer and `wtype`: the grid with a selection, the right-click menu, the list, Move to Trash then Undo (checked on disk: the file and its `.trashinfo` appeared in the Trash, then the file came back), rename, a 32 GB ext4 drive mounted at `/run/media/$USER/TRAVEL USB` with its bar, and the empty Pictures folder, in light and dark.

**Not proven (needs the Pi or a decision).**
- Hyprland's title bar over the window (the VM runs Sway).
- A real drive plugged into the Pi: mounting by itself, Eject powering it off, and polkit allowing both without a password. The VM can't show this (its loop drives aren't hot-plugged and an SSH login isn't at the seat); the test covers which devices are picked. exFAT and NTFS rely on the kernel's drivers (mkosi skips udisks2's weak dependencies, exfatprogs and ntfs-3g).
- `xdg-open` isn't in the image either; Files doesn't need it for apps with `.desktop` files.
- Memory and speed on the Pi (release build), and real pointer and keyboard.
- The RPM and `image/rpi5/check.sh` additions haven't run in an image build yet.

**Small differences from the approved screens, for Aqeel.** Long names end in "…" on one line instead of wrapping to two (Slint's software renderer doesn't wrap and elide together). A drive's name is cut short in the 156 px sidebar ("TRAVEL …") beside its eject button. A search with no matches shows "No matches for X", and an empty-space right-click has no menu (Ctrl V pastes); neither was in the approved screens.
