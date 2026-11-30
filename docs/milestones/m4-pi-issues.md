# M4 desktop: issues found on the Pi (2026-11-28)

Seen by Aqeel on the Pi 5 (2560×1440 MSI monitor, scale 1) with the CI image
built from m4-desktop. What we know about each cause is marked as known or
suspected.

## Round 2: the image from ca564de (CI run 46141397078), on the Pi 2026-11-28

Aqeel: "many things improved". Issues seen so far, newest last:

| # | Issue | Status |
|---|---|---|
| R2.1 | **Files draws a broken window.** At first only the title bar and a strip at the top show: two small squashed copies of the sidebar and grid side by side, a large "Devices" label, and the rest see-through. Hovering makes items appear one by one at the right size (photos 2026-11-28). Cause known: Files keeps its pixels between frames (`ReusedBuffer` in `crates/wx-files/src/window.rs`), and at the monitor's 1.25 scale Hyprland sends buffer scale 2 after the first frame was drawn at scale 1. Slint repainted only what changed, so the old frame stayed, read at the new row width. | Fixed in code (102099f): a new buffer size clears the kept pixels and repaints the whole window. Not pushed. |
| R2.2 | **The desktop's right-click menu still sometimes stays open** after clicking elsewhere (photo 2026-11-28: the menu open with the pointer outside it). The round-1 fix (§2f) closes it when its window loses keyboard focus; a click on the dock or on the bare desktop doesn't move focus, so it stays. When exactly it stays is not yet known. | Fixed in code (1a87f6b), not built yet: the menu closes 300 ms after the pointer leaves for the dock or a window, and on any press outside. |
| R2.3 | **"Ask Wixzel…" is cut to "Ask Wixz…"** in the same menu: the shortcut "Super+Space" takes the room. The menu should be wide enough for both. Also in the photo: the first two rows both look highlighted at once (the hover tint left on "Ask Wixzel…" while "Tidy up the desktop" is hovered, or a press state). | Fixed in code (1a87f6b), not built yet: rows size to their content (menu 208 to 380px) and clear their hover. The two AI rows still share a tinted block, which in light mode is close to the hover tint: a design call for Aqeel. |
| R2.4 | **Clicking an open app in the dock jumps the pointer to the middle of its window.** The dock brings the window forward (foreign-toplevel activate), and Hyprland moves the pointer to a window it focuses that way, unless its cursor no-warps setting is on. Suspected: set no-warps in desktop.lua; check the option's Lua name in 0.57. | Fixed in code (8774e3b): `cursor.no_warps`. Not built yet. |
| R2.5 | **Settings runs off the right edge of the screen** (photo 2026-11-28, Display page at scale 1.25): the "Not available yet" labels are cut and the window's right edge isn't visible. Its "Not available yet" labels also sit above their rows, not in them. Not yet looked into: the window's size against the screen at 125 %, or a placement rule. | Fixed in code (48fe855), not built yet: the window fits the focused monitor's logical size; "Not available yet" sits in its row or heading. |
| R2.6 | **Picking 144 Hz shows the keep row, but the monitor stays at 60 Hz** (photo 2026-11-28: the list offers 144, 120, 100, 75 and 60 Hz, and 60 stays ticked). Hyprland must be refusing the mode or falling back to 60. Suspected: the fallback EDID lists 2560×1440 only at 60 Hz (one timing, 241.5 MHz), so any faster rate is a custom mode Hyprland or the Pi's vc4 driver turns down; at 144 Hz the pixel clock (about 580 MHz, CVT-RB) is near the Pi 5's HDMI limit. Also wrong: Settings shows the keep row for a change that didn't happen. To learn: whether 120 and 100 Hz hold, `hyprctl monitors` after a try, and whether the fallback EDID is in use at all (make "WXZ"). | Fixed in code (48fe855), not built yet: Settings reads `hyprctl monitors` back, offers Keep only when the mode applied, and otherwise restores the previous mode and says so. Why the Pi refuses 144 Hz is still unknown. |
| R2.7 | **No screenshot key.** `grim` and `slurp` are in the image, but nothing is bound: Aqeel had to ask how to take one. Wanted: a key (Print, and Super+Shift+S for an area) that saves to Pictures/Screenshots with a toast. | Fixed in code (8774e3b): Print and Super+Shift+S save to Pictures/Screenshots, copy, and notify. Not built yet. |
| R2.8 | **Chromium: our title bar is gone (2f27398 works), but Chromium still draws a lone round close** and no minimise or maximise (photos 2026-11-28). So `gtk-decoration-layout` in `/etc/gtk-*/settings.ini` isn't what Chromium reads. Suspected: now that the portal starts (round-1 fix), GTK and Chromium take the button layout from the portal's settings, `org.gnome.desktop.wm.preferences button-layout`, whose GNOME default is `appmenu:close`. Fix to try: a gschema override in the image setting `button-layout` to `:minimize,maximize,close` (confirmed on the Pi 2026-11-28: `gsettings get org.gnome.desktop.wm.preferences button-layout` prints `'appmenu:close'`; after `gsettings set … ':minimize,maximize,close'` and a Chromium restart, Chromium shows minimise, maximise and close, square and flat, which looks right). So the image fix is that default as a gschema override. The round shape is Chromium's own Classic theme; whether the GTK theme mode picks up our tile style is still to check. | Fixed in code (8774e3b): the gschema override (`:minimize,maximize,close`), confirmed on the Pi by hand. |
| R2.9 | **Double-clicking Chromium's tab strip to maximise glitches** (photo 2026-11-28: after it, the window's border and its content don't line up; the content is narrower than the frame). Chromium asks for maximise (xdg-toplevel set_maximized) on a floating window; Hyprland's handling of that, with our float rule and our own maximise (fullscreen mode "maximized"), is suspected. | Fixed in code (e4d0e69, wx-hyprland patch), CI build pending: Hyprland no longer forces xdg maximized at map, and tells apps their real maximized state. |
| R2.10 | **App icons and tiles have jagged edges** in the dock and in All apps (photos 2026-11-28): the Chromium icon's circle and the rounded tiles look stair-stepped; Aqeel wants them smoother. Suspected, to check in order: (1) our surfaces draw at buffer scale 2 and Hyprland scales them down to 1.25 without smoothing, which would roughen every edge; (2) third-party icons are scaled from a big PNG with nearest-neighbour sampling in Slint's software renderer (try `image-rendering: smooth`, or pick the icon size nearest what we draw, or prefer the SVG); (3) the rounded tiles' corners aren't anti-aliased enough at this size. | Fixed in code (1a87f6b), not built yet: surfaces draw at the fractional scale (fractional-scale and viewporter), app icons are scaled smoothly to the exact size. Files and the lock screen draw the same way (8a5a682). Desktop photo thumbnails are made at the tile's size for the scale (70 px at 1.25), and the baked font sizes include the 1.25 ones. |
| R2.11 | **Chromium's own minimise and maximise buttons do nothing; only close works** (after the R2.8 button-layout change, 2026-11-28). Chromium asks through xdg-toplevel (`set_minimized`, `set_maximized`). Suspected: Hyprland has no minimise of its own and drops `set_minimized`; our minimise is the hyprbars button moving the window to `special:minimized`, so the request needs to reach that same path (a Hyprland event or hook for the minimise request, or the hyprbars patch handling it). For maximise, Hyprland's answer to `set_maximized` on our floating windows (the same path as R2.9's double-click) is to check: it needs to do what our own maximise does (fill the screen above the dock). | Fixed in code (e4d0e69 and 8774e3b), CI build pending: Hyprland sends minimise requests on as an event, desktop.lua moves the window to the minimized workspace; maximise uses the patched state. |
| R2.12 | **Chromium opens with its top off the screen, every time** (photo 2026-11-28): the tab strip and its window buttons are above the screen's top edge, so the window can't be moved until it's dragged down from what's left of the top. Suspected: Chromium asks for a size near the screen's full height (its remembered size, or its size after a maximise), and our float rule centres it on the whole screen, not the area above the dock, so a tall window spills over the top. Fix: on open, cap a floating window to the area above the dock (with a margin) and keep its top on screen; check whether Hyprland's rule can size it (`size` with a max) or the window.open hook has to move it. | Fixed in code (8774e3b): new floating windows are shrunk and moved to fit the screen. Not built yet. |
| R2.13 | **Bluetooth, in the next build** (Aqeel, 2026-11-28). Today the image has bluez and the quick-settings tile and device list read and set it through bluetoothctl, but the Pi's own controller runs without its patch file (`BCM4345C0.hcd`, see round 1) and Settings' Bluetooth page is its layout only, turned off. To do: (1) the Pi's firmware in the image (Raspberry Pi's `bluez-firmware`, pinned and hash-checked when CI builds the image; Fedora 44 doesn't ship it: checked 2026-11-28 with `dnf repoquery -l` over every `*firmware*` package for aarch64, which has only two other Broadcom `.hcd` files, so it has to come from Raspberry Pi. **Aqeel, 2026-11-28: leave it out for now**, so the next build doesn't fetch it; the Pi's own controller stays without its patch file and a USB adapter is the dependable way to test); (2) Settings > Bluetooth working: on/off, nearby devices, pair, connect, disconnect, forget, the same bluetoothctl calls as quick settings; (3) pairing that asks for a code (keyboards, some phones) needs a pairing agent and a small confirm-the-code screen, **approved by Aqeel 2026-11-28 as previewed** (ui/previews/bt-pair-preview.slint, screens/r2-bt-pair-*: a phone shows the code with Cancel and Pair; a keyboard shows the code to type, "Waiting for the keyboard" and Cancel only); (4) Bluetooth headphones: check the image's PipeWire has its bluez5 plugin so they play sound. | Fixed in code (48fe855), not built yet: the Bluetooth page and pairing dialog as approved, through bluetoothctl. No Pi firmware (Aqeel: leave it out). Headphone sound needs PipeWire's bluez5 plugin, to check. |
| R2.14 | **Initial setup should ask for the theme and the wallpaper** (Aqeel, 2026-11-28). Today wx-welcome goes Hello, language and keyboard, Wi-Fi, account, AI agents, ready, and the desktop starts with the default look. Add a "Make it yours" step: Light, Dark or Match the time of day, and the eight wallpapers (the same choices as Settings > Appearance, saved the same way, so Settings shows what was picked). Suggested place: after the account, before AI agents; skippable like the others. **Approved by Aqeel 2026-11-28 as previewed** (ui/previews/setup-look-preview.slint, screens/r2-setup-look-*): "Make it yours", Light and Dark cards (picking one switches setup at once; Automatic waits until Settings has it), the eight wallpapers in a 4×2 grid with a tick on the picked one and its name above, Continue. | Fixed in code (ae2bde3), not built yet: "Make it yours" is page 4 of 7, as approved. |
| R2.15 | **More languages in setup** (Aqeel, 2026-11-28). Today: 8 (English US and UK, Spanish, French, German, Portuguese, Italian, Turkish), each with its glibc langpack in the image (wx-welcome `LANGUAGES`, image/rpi5/mkosi.conf). What a language gives today: dates, numbers and the language apps like Chromium use; Wixzel's own screens aren't translated yet, so they stay in English. Each new one needs its langpack and keyboard layout; languages in other scripts also need their Noto font for the language list and apps to show them (a few MB each; Chinese, Japanese and Korean share one large font, about 100 MB or more), and usernames made from names in other scripts need a rule (`derive-username` folds Latin accents only). **Aqeel, 2026-11-28: add Hindi, Malayalam, Tamil, Telugu, Kannada, Bengali, Arabic, Russian, Dutch, Polish, Indonesian, Vietnamese, Chinese (Simplified), Japanese and Korean** (23 in all), with their langpacks, keyboard layouts and Noto fonts, CJK included (measure the image's growth; Arabic also needs right-to-left text to show correctly in the list). | Fixed in code (ae2bde3, 8774e3b), not built yet: 23 languages, 21 layouts, their langpacks and Noto fonts (about 88 MiB). Non-Latin layouts come second to US, Alt+Space switches. The Noto fonts drawing at run time on the Pi is unproven. |
| R2.16 | **A browser in the image** (Aqeel asked, 2026-11-28): today it's installed by hand (`sudo dnf install -y chromium`). Possible: add it to image/rpi5/mkosi.conf. Fedora 44 aarch64 sizes (dnf repoquery, 2026-11-28): Chromium 158, about 342 MB installed; Firefox 161, about 322 MB; most of their libraries (GTK 3) are already in the image. Chromium is what's been tested on the Pi (R2.8, R2.9, R2.11, R2.12); pin it in the dock if it's added. **Aqeel, 2026-11-28: Chromium**, preinstalled and pinned in the dock after Terminal, Files and Settings. | Fixed in code (8774e3b, 1a87f6b): Chromium in every image (about 410–465 MiB) and pinned in the dock. Not built yet. |
| R2.17 | **Agents haven't been tried on the Pi yet; Aqeel: they're the main thing** (2026-11-28). In the image today (image/build-rpm.sh, wixzel-os.spec): capd (a user service; rpi5-boot checks it starts), wx, os-mcp, wx-orchestrator, wx-model, wx-voice, wx-sandbox, the providers, policy.json, and setup's installers for Claude Code and OpenCode (fetched at setup, so they need the internet). Not checked on the Pi: an agent picked in setup actually installed and signed in; `wx run` starting it sandboxed and asking for grants; the ask bar's `wx do` making a plan and running it; voice. Likely gap: the image has no local model (no llama.cpp or model file), so wx-model has only cloud models, which need a key set up somewhere a user can find. Plan: [m4-agents.md](m4-agents.md) (Aqeel, 2026-11-28: match Omarchy's seven agent features first, then beat them). | Planned: [m4-agents.md](m4-agents.md), after this round's image. |
| R2.18 | **The desktop is only in the Pi image** (Aqeel asked, 2026-11-28: "Wixzel OS will work on other devices too right?"). The x86-64 and arm64-generic bootc images (image/Containerfile) have the system services but no compositor, shell or apps (m4-images.md), and on this branch CI builds only the Pi image. Fix in this pass: one shared desktop package list and rootfs used by every image (wx-hyprland for each arch, the shell, apps, setup, portals, fonts, langpacks, Chromium), with only the Pi's kernel, boot files and EDID fallback kept Pi-only; check.sh checks the desktop in every image; CI builds all three on push to this branch, the Pi one still first. Then test the arm64 image in a VM on the Mac (UTM or QEMU) and the x86-64 one on the Surface Laptop 2 (its linux-surface kernel is separate, m4-images.md). | Fixed in code (8774e3b), not built yet: the desktop packages and setup are shared by all three images. |
| R2.19 | **Chromium's own maximise button overshoots the screen** (photos 2026-11-28, image from m4-agents): the window grows a little and moves, but its right and bottom edges run off the screen and the close button is cut. Chromium's button turns to "restore", so Chromium believes it's maximised. **Checked in the source (Hyprland 0.57.2 with hyprland-xdg-states.patch, hyprbars-tiles.patch, desktop.lua):** Chromium's `set_maximized` becomes Hyprland's "maximized" mode, both the internal and the client state, because `sync_fullscreen` is on by default. Hyprland then sets the window's box to the floating work area: the monitor less the dock's exclusive zone (wx-shell `main.rs` reserves it) and `gaps_out` (10). It configures Chromium with that size and the maximised state in one configure. Nothing of ours changes the box afterwards. The `window.open` hook runs only at open, the `center` rule is static, and hyprbars reserves no height on a window that draws its own title bar. Restoring brings back the size from before the maximise, centred in the work area. So on paper Hyprland asks for the right size. **Suspected, not proven:** Chromium draws a surface bigger than the size it was configured with. Hyprland doesn't clip a floating window to its box, so the extra runs off the screen. The monitor is at scale 1.25, and in the photos Chromium's tab strip and toolbar are roughly 1.6× their normal size in logical pixels, which suggests Chromium is mixing two scale factors (similar reports with Chromium on Hyprland and KWin at fractional scales). **To check on the Pi** (decides client side or Hyprland side): (1) `hyprctl monitors -j` for the work area (size, scale, reserved); (2) `hyprctl clients -j`, Chromium's entry (`at`, `size`, `xwayland`, `fullscreen`, `fullscreenClient`), before and after clicking its maximise; (3) the same at scale 1 (Settings → Display); (4) Chromium started with `--force-device-scale-factor=1.25`. If `size` after maximise equals the work area while the window still runs off the screen, Chromium is drawing larger than configured. The fix then belongs in the image's Chromium flags or a Hyprland patch that clips to the window's box. If `size` itself is too big, the cause is in Hyprland and the patch. Then: does our own title-bar maximise on Terminal or Files fill the area correctly, and does an Electron app (Claude) overshoot like Chromium does? | Fixed in code, not built (2026-11-29): the last part of this cell. History: investigated 2026-11-28 (branch pi-chromium-maximize), then measured on the Pi. **Seen again 2026-11-29 (photos, after the earlier window fixes):** a new, unmaximised Chromium window shows a band about 40 px wide of see-through frame (the wallpaper blur) along its top and left edges only, and its content runs to the frame's right edge. Chromium's maximise doesn't grow the window: Chromium fills its own frame (the band goes) but the frame keeps its floating size and place (Aqeel). **Likely cause, from hyprland-xdg-states.patch (not proven):** the patch stopped telling every window it is maximised at map, so Chromium now draws its client-side shadow margin, and the band is that margin with the Frost blur behind it. On its maximise, Chromium is told it's maximised (it drops the margin) but the floating window's box isn't resized. **Measured on the Pi, 2026-11-29 (`hyprctl`):** the monitor is 2560×1440 at scale 1 (not 1.25), with 88 px reserved at the bottom. Chromium floats at 658,16, size 1245×1320, so its box is on screen and the band is inside it. After Chromium's own maximise, nothing changes: same `at` and `size`, `fullscreen: 0`, `fullscreenClient: 0`. So Hyprland never applies the request, while Chromium still drops its margin as if maximised. The scale theory above is ruled out. **WAYLAND_DEBUG on the Pi:** Chromium sends `xdg_toplevel.set_maximized`, and no configure follows, so Hyprland drops it. Hyprland's own maximise (`hl.dsp.window.fullscreen({mode="maximized"})`, the title bar's command) does nothing on Chromium either. The 0.57.2 source (read 2026-11-29) routes both to `CFullscreenController::setFullscreenMode` and shows no filter that would stop them. So the fault is in the maximise itself for this window, not in the patch's request handling. Then the same maximise aimed at Chromium by name (`window="class:chromium-browser"`) filled the area above the dock perfectly (Aqeel), and when Chromium's own maximise is clicked, Chromium un-maximises as soon as focus moves (Hyprland's next configure doesn't say maximised). So Hyprland can maximise the window; only the app's request is lost. Aqeel sees the same with every app that draws its own title bar. **First fix (9c75f20, superseded before it was built):** the app's request went to Hyprland's internal maximise. **Band, cause from the source (0.57.2, read 2026-11-29):** Hyprland's renderer ignores a window's xdg geometry for its main surface (the crop in `ElementRenderer.cpp` is commented out: "we always set MAXIMIZED anyways"), so an app that draws a client-side shadow has it drawn inside its box. Upstream avoids that by telling every app it's maximised; our patch had stopped doing so, which made the band. Tiled states don't help: Hyprland already sends all four to every window, and the band was there with them. **Fix (in code, not built, 2026-11-29):** hyprland-xdg-states.patch tells apps they're maximised again, as upstream does. Maximise on a floating window is no longer Hyprland's maximised mode (that mode also caused R2.21): it resizes the window's box to the work area above the dock and keeps the box before it for restore (`Config::Actions::wixzelToggleMaximise`). The title bar's maximise and double-click (`hl.dsp.window.fullscreen`, mode "maximized") and an app's own `set_maximized` or `unset_maximized` all toggle it, and hyprbars shows its restore icon from the same state. **Trade-off:** an app with its own title bar (Chromium, Claude, and our Settings and Files) always shows its restore icon, since it's always told it's maximised; its button still toggles. Telling apps the truth needs Hyprland to crop to the xdg geometry when rendering and in input, which is a bigger patch. **Not covered:** an app asking to start maximised opens at its normal size (the request comes before the window maps and is dropped); dragging a maximised window moves it without restoring it. **To check on the Pi:** the band is gone; Chromium's button, the title bar's button and a double-click each maximise and restore; Chromium's F11 and back leaves it as it was. **2026-11-29, first Pi image after the fix (CI run 46255213489):** Chromium's band and Files' maximise were unchanged, because that image still had the old Hyprland. CI doesn't build Hyprland for images; it takes the wx-hyprland package from a pinned run of the hyprland workflow, and the pin wasn't moved. It now points at run 46255212866 (ee77473, this fix). **Checked on the Pi 2026-11-30 (Aqeel, CI run 46301883985, Hyprland run 46298980181):** fixed; maximise and windows behave in Wixzel's own apps and in Chromium and other apps. |
| R2.20 | **Alt+Tab's pick doesn't come to the front** (Aqeel, 2026-11-28). **Cause, from the source (Hyprland 0.57.2 `FocusState.cpp`, wx-shell `layer.rs`):** the switcher is an overlay layer that holds the keyboard. Hyprland refuses to focus any window while such a layer is mapped. When Alt was let go, `layer::run` returned without destroying the surface or waiting for Hyprland, and `switch.rs` dispatched `focus` and then `bring_to_top` right away. The focus could be refused, and `bring_to_top` raises whichever window has focus, which was the old one. When the switcher finally went away, Hyprland refocused the old window too. | Fixed in code, not built yet: `layer::run` destroys its surface and waits (a Wayland roundtrip) until Hyprland has removed it. The switcher then raises the pick by its address (`alter_zorder`), not whichever window has focus. Not verified on the Pi. |
| R2.21 | **A window above a maximised one takes no clicks** (Aqeel, 2026-11-29): with Chromium maximised by the title bar's command, Terminal opened on top, and every click on Terminal went to Chromium. **Cause, from the source (Hyprland 0.57.2):** maximise was Hyprland's maximised fullscreen mode. Setting it marks every other window on the workspace as not allowed over fullscreen and blocks its input (`IFullscreenHandler::setNoMembersAboveFullscreen`); a floating window is let back over only when it gets focus. That marking only blocks input, so a window can be blocked while still drawn on top. Which later step re-blocked Terminal isn't known (no log), and the mode also allowed only one maximised window per workspace. | Fixed in code, not built (2026-11-29): maximise is a plain resize, not that mode (R2.19), so nothing is blocked and windows stack and take clicks as usual. To check on the Pi: maximise Chromium, open Terminal, click and type in it; click Chromium and it comes to the front; maximise both. **2026-11-29, first Pi image after the fix (CI run 46255213489):** Chromium's band and Files' maximise were unchanged, because that image still had the old Hyprland. CI doesn't build Hyprland for images; it takes the wx-hyprland package from a pinned run of the hyprland workflow, and the pin wasn't moved. It now points at run 46255212866 (ee77473, this fix). **Checked on the Pi 2026-11-30 (Aqeel, CI run 46301883985, Hyprland run 46298980181):** fixed; maximise and windows behave in Wixzel's own apps and in Chromium and other apps. |
| R2.22 | **The dock shows no dots under open apps** (Aqeel, 2026-11-29, photo). Not a fault: ADR-0016's Frost bar was drawn with no running indicators, and wx-shell still knew which apps were open. Aqeel wants them. | Fixed in code (2026-11-29): Frost's dock app has a dot under each open app and a short bar under the focused one, like the older dock styles; ADR-0016 updated. Rendered with slint-viewer in light and dark; not built or seen on the Pi. |
| R2.23 | **Scrollbars need fixing** (Aqeel, 2026-11-29). **Found in the code:** Files' folder and the agent picker had no scroll bar at all. The shared `ScrollArea` (Settings, Welcome) drew a 4 px indicator you couldn't grab, placed inside the scrolled content, so it slid away as the page scrolled. Dragging with the mouse panned the content, as on a phone, which fights selecting and dragging files. | Fixed in code (2026-11-29): one `ScrollBar` (ui/components/layout.slint) in Settings, Welcome, Files and the agent picker. It stays on the right edge, is thin at rest and wider under the pointer; drag the thumb, or click the track to move a page. A mouse drag no longer pans; the wheel, touchpad, touch and the bar scroll. Checked with slint-viewer (compiles; Files renders with the bar); dragging not tried, not built. Apps that aren't ours (Chromium, GTK apps) draw their own scroll bars and aren't changed. |
| R2.24 | **Sidebars don't scroll in a short window** (Aqeel, 2026-11-29): in Settings and Files, with the window made small, the lower sidebar items are cut off and can't be reached. The sidebars were plain layouts with nothing to scroll them. | Fixed in code (2026-11-29): below the title-bar strip, both sidebars are a `ScrollArea` with the scroll bar (R2.23). Checked with slint-viewer (compiles; Settings unchanged at full size); not built. |
| R2.25 | **The ask bar says the model service refused (403): "orchestrator has no model access … models.json"** (Aqeel, 2026-11-29). **Cause, from the code:** the ask bar's planner only gets a model once one is set up: `wx get install` (setup's "On this device" download) or a cloud account (setup's Cloud or Both) adds it to `~/.config/wixzel/models.json`. On this Pi neither finished or neither was chosen, so the file has no model and no entry for the planner, and the model service's refusal told the user to edit a JSON file. Which setup step failed on the Pi isn't known yet (its log is `~/.cache/wixzel/agent-install.log`). | Fixed in code, not built (2026-11-29): with no model and no cloud account at all, the model service answers 503 "No AI model is set up yet. Add a cloud account or get a model in Settings > AI Models." A unit test covers it; the attack-suite test for an agent without access now has a cloud backend, so it still tests the policy and not the empty case. Getting a model (Settings > AI Models) gives the planner its entry. Not done: setup doesn't tell you when the download fails. |
| R2.26 | **The ask bar stays refused after a model is set up** (Aqeel, 2026-11-29): after R2.25 he had already downloaded a model in Settings and chosen it for the ask bar, and the ask bar still said "orchestrator has no model access". He shouldn't have to restart anything; setup should finish on its own. **Cause, from the code (not seen on the Pi):** the model service read models.json only when it started. Settings' `wx` wrote the file correctly (the planner's entry included) and then ran `systemctl --user restart wixzel-model.service`, ignoring whether that worked. A service still running with its start-up settings refuses the planner exactly like this, until a reboot. Why the restart didn't take on the Pi isn't known. | Fixed in code, not built (2026-11-29): the model service checks models.json and the keys folder on each request and reads them again when they change. Only the policy is read again (models, backends, agents, default, keys); the engine, its sandbox, the log and capd's socket stay as started. A file that doesn't parse or fails the checks keeps the last good policy. Attack-suite test: a grant written after start is used by an already open task without a restart, taking it away refuses at once, and a broken or invalid file never opens up what was refused. `wx` still restarts the service too. On the Pi image from before this fix, rebooting after getting a model is the workaround. |
| R2.27 | **The first boot shows a Flathub failure before setup** (Aqeel, 2026-11-29: "it showed flathub failed or something and the welcome screen"). **Cause, from the image:** `wixzel-flathub.service` adds Flathub once there's a network, and on the first boot there's none until setup's Wi-Fi step. So `flatpak remote-add` failed, and systemd printed its `[FAILED]` line on the boot screen (`systemd.show_status=auto` shows failures even with `quiet`). It retried each minute, so Flathub was still added once online. Nothing was broken, but a Linux boot message showed (§4.10). | Fixed in code, not built (2026-11-29): `wixzel-flathub.timer` starts the service a minute after boot and each minute after, until Flathub's key is there. While offline the service ends as a success with a line in the journal, so nothing shows as failed. check.sh checks the timer is enabled. Not checked: whether any other unit prints on the first boot. |
| R2.28 | **Maximise still fails on the image with the R2.19 fix** (Aqeel, 2026-11-29, CI run 46258211280, photos of Obsidian). (1) Terminal's title-bar maximise fills the screen and its title bar goes off the top. (2) Chromium's and Obsidian's own maximise buttons only switch the app's look (the button turns to restore and the app drops its frame inset); the window keeps its size and place. Chromium's inset is now even on every side. (3) Files', Settings' and the Store's maximise buttons do nothing. Every app that draws its own title bar fails; only our title bar's button changes the window. **Cause of (1), from the source:** a floating window's box is its content; hyprbars draws the title bar above it as a reserved extent. wixzelToggleMaximise set the content to the whole work area, so the bar landed above the screen. **(2) and (3): not known.** Read in the 0.57.2 source, an app's request should reach `CWindow::onUpdateState` and the same toggle. That it doesn't, while the app's button flips its look, suggests the request isn't reaching the toggle at all: for example the window isn't floating when asked, or the request is handled by Hyprland's own maximised mode, which leaves a floating window's box alone. Apps also start showing their maximise icon, so they aren't being told they're maximised at map as upstream intends. | (1) Fixed in code, not built (2026-11-29): the maximised box is the work area less the window's decorations, set in one step (`setTargetGeom`). (2) and (3): the patch now logs each app maximise request and each maximise at INFO ("wixzel: …", `hyprctl rollinglog`) to find where the request goes. Needs a look on the Pi: `hyprctl clients` for an app with its own title bar, before and after its maximise (floating, fullscreen, fullscreenClient, size). Later the same day: on the Pi, `hl.dsp.window.fullscreen({ mode = "maximized" })` aimed at Chromium maximised it properly, and the app's own button still did nothing, so the toggle works and the request is lost before it. Read again in the source (xdg-shell's `shouldIgnoreInitialMaximizeds`, the backend's inverted request, `onUpdateState`), every check should let it through; still not known where it goes. (3) Worked around in code, not built: under Hyprland, wx-platform's maximise (Files, Settings, the Store) runs the title bar's own `hyprctl dispatch` instead of the xdg request, so it no longer depends on the lost path. On the Pi (CI run 46269364871, 2026-11-29): Files', Settings', the Store's and Terminal's maximise work. Files' button kept its maximise icon, since Hyprland tells every window it's maximised; fixed in code, not built: under Hyprland wx-platform counts the window maximised from the size its maximise gave until the size changes (`MaxTrack`, unit-tested). Chromium is a native Wayland window (`xwayland: 0`) and still fails. The image's log was empty because Hyprland's `debug:disable_logs` is on by default, so the INFO lines are never kept; With logs on, Hyprland's log file showed Chromium's request arriving: `asks to maximise (mapped true, floating true, suppressed true)`. **Cause of (2) and (3), found:** the config new users get is Hyprland's own example (image/desktop-setup.sh), and the example has a `suppress_event = "maximize"` rule for every window ("Ignore maximize requests from all apps"), so `onUpdateState` skipped every app's request. The title bar's button is a dispatch, which the rule doesn't touch. Fixed in code, not built: desktop-setup.sh turns the rule off with the example's own commented-out `suppressMaximizeRule:set_enabled(false)`, and check.sh checks it. **Then, on the Pi with the rule turned off by hand:** Chromium's maximise filled the area, and its button then never asked to restore. Chromium's source (`WaylandToplevelWindow::Restore`, `SetWindowState`) shows why: told it's maximised from the start, it takes restore to mean going back to its previous state, maximised, so it sends nothing. Apps need their real state, which brought back R2.19's band. **Fix for both (in the Hyprland patch, not built, not compiled; 2026-11-29, Aqeel chose it over giving Chromium our title bar):** the renderer cut an oversized buffer from its top-left corner, so a client-side shadow on the top and left showed inside the box. It now cuts from the xdg geometry, and subsurfaces move by the same offset, which is where input already put them (`CViewHitTester`). Apps aren't told they're maximised at map; `wixzelToggleMaximise` tells them their state. Not known until tried on the Pi: whether every app's shadow is cut cleanly (GTK, Electron, Chromium), and how it looks during the open animation, where the cut is skipped. Still not handled: a window maximised and then dragged or resized keeps telling its app it's maximised until the next toggle. Upstream's 586c01e (#16444, resets the initial-commit flag on unmap) isn't the cause: a window maps once before its button is used. **Checked on the Pi 2026-11-30 (Aqeel, CI run 46301883985, Hyprland run 46298980181):** fixed; maximise and windows behave in Wixzel's own apps and in Chromium and other apps. |
| R2.29 | **Scrolling is slow and stiff** (Aqeel, 2026-11-29: "scrolling is very slow. it should be smooth fluid", "with some small elasticity"). **Cause:** wx-platform passed Hyprland's scroll distance on unchanged, 15 px a wheel notch; Slint on other platforms moves 60. | Fixed in code, not built (2026-11-29): a wheel notch moves 60 px (from `value120`), which Slint's Flickable animates over 180 ms; a touchpad's scroll stays one to one. **Elasticity not done:** Slint 1.19's Flickable has a bounce, but turns it on only on iOS, and `.slint` code can't set it. It needs a newer Slint that exposes it, or our own overscroll in ScrollArea. |
| R2.30 | **The ask bar took 7 minutes to "create a folder on desktop"** with a local model (Aqeel, 2026-11-29, Qwen3, size not noted). **Likely cause, not measured:** Qwen3 thinks before answering by default, a long hidden chain written at a few tokens a second on the Pi 5's CPU, and wx-model started llama.cpp with thinking left on. Other possible costs, not yet measured: the prompt (tools and instructions), loading the model from SD after it was unloaded, more than one model call per request. | Thinking turned off in code, not built (2026-11-29): wx-model starts the engine with `--reasoning off` (llama.cpp b12810 sets `enable_thinking` false in the chat template), unit-tested on the arguments. Not checked: the time on the Pi afterwards. The engine's own timings are in `$XDG_RUNTIME_DIR/wixzel/model-engine/engine.log` (prompt eval and eval time); a request should be measured before and after. |
| R2.31 | **Third-party app icons in the dock look jagged** (Aqeel, 2026-11-29, photo: Chromium). **Cause, from the code:** the Frost dock draws an app's own icon 40 px wide (`FrostApp`, ui/shell/taskbar.slint), but wx-shell sized it for 34 px (`apps::image(.., 34)`, from an older dock style). A PNG icon was scaled smoothly to 34 px and then stretched to 40 px by Slint's software renderer, which takes the nearest pixel. SVG icons were fine: Slint draws them at the size shown. | Fixed in code, not built (2026-11-29): the dock asks for `DOCK_ICON` (40), the size FrostApp draws; the slint file notes the pairing. The switcher (64) and Ask (32) already matched. Not checked: Home's icons (46 and 30), and the hover lift's 1.06 scale, which stretches any icon a little while hovered. |
| R2.32 | **The Store shows only "Installing" and a spinner, never how far the download is** (Aqeel, 2026-11-29). **Cause, from flatpak's source (1.16):** the Store ran `flatpak install --noninteractive`, and that flag swaps in flatpak's quiet transaction (app/flatpak-quiet-transaction.c), which prints "Installing REF" and no percentage. The Store's percentage reader and progress bar were there, with nothing to read. | Fixed in code, not built (2026-11-29): install and update run with `-y` and without `--noninteractive`, so flatpak prints a line per update ("Installing 2/3… 45%  1.2 MB/s", its output when not a terminal; it flushes each line). The Store reads whole lines, so a split read can't turn 45% into 5%, and says "Installing 2 of 3" when there are several parts, as each part's bar restarts. With stdin closed, flatpak answers any question `-y` doesn't cover with "no" itself, so nothing waits. Not checked on the Pi: the bar moving, and an install that needs a runtime. Removing stays `--noninteractive` (it downloads nothing). |
| R2.33 | **Dragging an app from All apps in Home onto the dock doesn't pin it** (Aqeel, 2026-11-29). **Causes, from the code:** (1) Home is a full-screen overlay, above the dock, and its whole surface takes pointer input, so the compositor offered the drag to Home itself (which takes no drops) and never to the dock under it. (2) The dock read the installed apps once, at login, and ignored a drop of any app it didn't know, so an app installed later from the Store couldn't be pinned. | Fixed in code, not built (2026-11-29): (1) wx-platform's new `data::start_drag_through` gives the dragging surface an empty input region until the drag ends, then the whole surface again; Home drags its apps with it and stays open. (2) The dock reads the apps again when a dropped app isn't in its list, and when pins.json changes. **Not proven:** that Hyprland offers a drag to the surface under one with an empty input region (Wayland says input regions decide pointer focus, and a drag's focus follows it); to check on the Pi. |
| R2.34 | **No right-click menu on apps in the dock or in Home's All apps** (Aqeel, 2026-11-29: "show a context menu for pinned apps in dock to unpin, open etc."). | Built in code, not built (2026-11-29), in the shell's context menu (direction A). The rows fit the app: **Open** (**New window** while it has one), **Pin to dock** or **Unpin from dock**, and, in the dock, **Close window** / **Close N windows** for its open windows (asked through wlr-foreign-toplevel, so an app can ask to save first). A window no installed app owns offers only Close. Unpin from the menu shows the same Undo toast as dragging a pin off. The dock is too short to hold a menu, so it opens `wx-shell app-menu`, a full-screen overlay showing the menu just above the app, which prints the row picked for the dock to act on; a press anywhere else closes it. Home's menu is drawn in Home, and a press outside closes only the menu. Not checked on the Pi; unit tests cover the rows and the arguments the dock passes. |
| R2.36 | **The Agents popover opens at the dock's left edge, not over the agents pill** (Aqeel, 2026-11-29, photo). **Cause, from the code:** the popover centres on `dock-ask-x`, which the dock wrote from `ask-mid`; only the older dock style (2) measured it, so in the Frost dock it stayed 0. | Fixed in code, not built (2026-11-29): the Frost dock measures its agents pill (or its Ask button while no agents pill shows) and reports that centre. Not checked on the Pi. |
| R2.37 | **Home's Timeline link does nothing** (Aqeel, 2026-11-29). Home drew it, but nothing was wired to its click; there's no timeline screen yet. | Fixed in code, not built (2026-11-29), Aqeel's choice: Timeline closes Home and opens the dock's Agents popover (sessions with Open, Stop, Undo, and Activity). Not checked on the Pi. |
| R2.38 | **Home should open with the Agents popover's slide up** (Aqeel, 2026-11-29). It scaled out of the Wixzel mark instead. | Changed in code, not built (2026-11-29): Home fades in while it slides 6 px up, with the popover's duration and easing. Not checked on the Pi. |
| R2.39 | **Pressing Super+Space again and again stacks a new Ask bar over the last each time** (Aqeel, 2026-11-29). **Cause, from the code:** every `wx-shell ask` started its own bar, and nothing checked for one already open. | Fixed in code, not built (2026-11-29): Ask is one at a time, like the Agents popover. Super+Space again closes the open bar; an Ask with something in it (from Home or the desktop menu) replaces the open one. Not checked on the Pi. |
| R2.40 | **Clicking "Ask or search" in the dock opens the Agents popover** (Aqeel, 2026-11-29). **Cause, from the code:** in the Frost dock both the Ask button and the agents pill called the one pill callback, which opens the Agents popover once an agent has run that day. | Fixed in code, not built (2026-11-29): in the Frost dock, Ask always opens Ask and the agents pill always opens the Agents popover. The older dock style keeps its one pill. Not checked on the Pi. |
| R2.41 | **Dock popovers sit at different heights** (Aqeel, 2026-11-29: Home, Agents, quick settings, the calendar). **From the code:** in the Frost dock, whose top is 76 px up, Home ended 24 px above the dock, its quick menu 22 px, app menus 18 px, and Agents and the status panels 2 to 4 px over it. | Fixed in code, not built (2026-11-29): one token, `Desktop.popover-bottom` (88 px, the bar's reserve), so every dock popover ends one bar margin (12 px) above the bar. Not checked on the Pi. |
| R2.42 | **Micro-motions in the dock** (Aqeel, 2026-11-30): picked from a mock of nine, all but the clock and the Wixzel mark. | Built in code, not built or run (2026-11-30): press, launch and focus dots, apps joining and leaving, the agents pill, status icons and the drop target, as [docs/design/dock-motion.md](../design/dock-motion.md) says. Not checked on the Pi. |
| R2.43 | **Open in the Agents popover doesn't bring the session forward** (Aqeel, 2026-11-30, photo). **Likely cause, from the code:** Open ran `wx session show` and closed the popover at once; the focus request reached Hyprland while the popover held the keyboard, and closing it gave focus back to the window that had it. | Fixed in code, not built (2026-11-30): Open waits until the popover has gone, then brings the session's window forward through the compositor's window list, as the dock's clicks do; with no window, `wx session show` opens one. Not checked on the Pi. |
| R2.44 | **Claude Code started in a Terminal never shows in the Agents list** (Aqeel, 2026-11-30). **Cause:** only agents started with Super+A, Home or the picker ran as sessions; typing `claude` ran it straight through `wx run`. | Fixed in code, not built (2026-11-30), with R2.45: typed in a Terminal, an agent runs as a session in that Terminal, so it's listed, survives the window closing, and Open finds that Terminal by its process. Not checked on the Pi. |
| R2.45 | **Claude Code typed in a Terminal ran outside the sandbox** (Aqeel, 2026-11-30, photo: it worked in the whole home folder, had no Wixzel tools and listed the user's own connectors). **Cause:** nothing on the image ran `wx install-wrappers` or put the wrappers on PATH, so `claude` was the vendor's program itself. The same held for every agent. | Fixed in code, not built (2026-11-30): each login runs `wx install-wrappers`, which keeps the wrappers first on PATH in every Terminal (`~/.bashrc.d`), and each agent's wrapper goes through `wx agent launch`. Not checked on the Pi. Running the program by its full path, or from another shell, still bypasses it. **Superseded 2026-11-30 by ADR-0022:** the wrappers now run agents as the user unless their sandbox is on (R2.46). |
| R2.46 | **The sandbox gets in the way of ordinary work** (Aqeel, 2026-11-30): writes outside the project went to a private copy, SSH and `gh` couldn't sign in, localhost and Docker weren't there, and new hosts waited for an answer. | Changed in code, not built (2026-11-30), [ADR-0022](../decisions/0022-agents-run-with-the-users-rights.md): agents run as the user, Omarchy-style; **Run sandboxed** in Settings > Agents (`wx agent sandbox ID on`) puts one back in the sandbox. The ask bar and voice still go through capd. Agents started any other way are listed in the dock and the Agents popover by their process, with Open and Close. Not checked on the Pi. |
| R2.47 | **The dock's right-click menu opens far above the app** (Aqeel, 2026-11-30, photo: Chromium's Open / Unpin from dock, about a dock's height too high). **Likely cause, from the code:** the menu's surface (`wx-app-menu`, exclusive zone 0) already stops at the top of the dock's reserved strip, and the menu is then placed the reserve's height above that surface's bottom (`above = reserve`, dock_dnd.rs), so the dock's height is counted twice. Home had the same double count and was set to 0 in R2.41; the app menu wasn't. | **Fixed in code 2026-11-30, not built or tried:** the menu now sits on its surface's bottom (`above = 0`, dock_dnd.rs), as Home does since R2.41. |
| R2.48 | **Claude Code opens on its "Bypass Permissions mode" warning** (Aqeel, 2026-11-30, photo). **Cause:** `wx agent launch` adds each agent's no-questions switch (`free`; for Claude Code `--dangerously-skip-permissions`), and since ADR-0022 the agent runs in the real home folder, where that warning hasn't been answered yet. Outside the sandbox, accepting it means the agent runs any command with the user's full rights without asking. | **Decided 2026-11-30 (Aqeel): keep the switch, and accept the warning once.** No code change: Claude Code remembers the answer, so it shows only on the first launch. The trade-off stays: outside the sandbox, the agent runs commands with the user's full rights without asking. |
| R2.49 | **"Delete best folder from desktop" took 2 min 3 s, only listed the desktop, and said Done** (Aqeel, 2026-11-30, photo, Gemma 4 E2B). Three faults: (1) the plan had only `fs.list_directory`, though `fs.delete` exists, so nothing was deleted; (2) the ask bar still said **Done**, as if the request were met; (3) it shows the tool's id (`fs.list_directory`) instead of plain words. **Likely causes, not measured:** a 2B model is too small to write the whole plan from the long planner prompt (every tool's schema plus the step rules), and that prompt's evaluation on the Pi's CPU is most of the 2 minutes (see R2.30; `engine.log` has the timings). | Noted. To look at with the next build: check that a plan does what was asked before calling it done (a read-only plan for a request that changes things says so), plain words for each step, and measure the prompt's cost. **Found 2026-11-30:** `fs.delete` deletes one file and refuses folders, so no tool could delete "best" (a folder) at all; the model planned the one step it could. Direction for the ask bar: [ADR-0023](../decisions/0023-the-ask-bar-decides-before-it-plans.md) (direct commands, a decision model, then the LLM). **Built 2026-11-30, not yet on the Pi:** ADR-0023's three tiers; results name each step ("Done: List a folder") and show what a listing found. Still open: a folder delete, telling a read-only plan apart from a change that was asked for, and measuring the prompt's cost. **Read-only plans, 2026-11-30, in code, not built:** when the request's words ask for a change (delete, move, create, set…) and every step that ran only reads (each tool's effect class as `capd` lists it), the orchestrator says "Nothing was changed: the plan only looked." first, and the ask bar's title reads "Nothing changed" instead of "Done in". A plain word check, not understanding, so it can miss a change asked in other words; a step whose tool isn't listed counts as a change, so it never wrongly claims "only looked". |
| R2.50 | **Chromium is laggy, and the whole system slows while it's open** (Aqeel, 2026-11-30). **Not known yet; the image sets no Chromium flags** (desktop-setup.sh only sets it as the default browser). Possible causes, none checked: Chromium drawing on the CPU because it blocks the Pi 5's V3D GPU (`chrome://gpu` shows it), running through XWayland instead of native Wayland (`chrome://gpu`, "Ozone platform"), memory pressure on the Pi's RAM with swap or zram on the SD card, or the compositor's blur and shadows redrawn under a busy window. | Noted. To check on the Pi before changing anything: `chrome://gpu`, `free -h` and `top` with Chromium open; then the fix (flags in `/etc/chromium`, or memory settings) goes in the image. **`chrome://gpu` (Aqeel, 2026-11-30):** the GPU is in use: compositing, rasterisation, canvas, WebGL and WebGPU are hardware accelerated on V3D 7.1 through ANGLE's OpenGL (Mesa 26.2.7), so software drawing is ruled out. Video decode and encode are software only, as expected on a Pi 5 (no H.264 hardware), so video pages will load the CPU. Vulkan, Graphite and the display compositor (DRDC) are off; the command line passes `--render-node-override=/dev/dri/renderD128`. Further down: display type ANGLE_OPENGL (`gl=egl-angle,angle=opengl`), OpenGL ES 3.0 through ANGLE on V3D's ES 3.1; the page doesn't show the Ozone platform. **`free -h` (Aqeel, 2026-11-30):** 7.9 GiB, 1.6 GiB used, 6.3 GiB available, 41 MiB of swap in use: memory is ruled out. Still to check: XWayland or not (`hyprctl clients`, the window's `xwayland:` line), and which process takes the CPU while it lags (`top`). **2026-11-30:** nothing to fix blind; still waiting on `hyprctl clients` (XWayland or not) and `top`. **Still laggy on run 46334526768** (Aqeel, 2026-11-30), and it uses a lot of memory. |
| R2.51 | **An app installed from the Store shows in All apps only after Open is clicked in the Store** (Aqeel, 2026-11-30). **Not known yet.** Home reads every app's entry each time it opens (`apps::installed()`, including Flatpak's export folders), so it isn't a list kept from before the install. Possible causes, none checked: the Store says Installed before Flatpak has written the app's entry into its export folder; or the entry is written somewhere Home doesn't read and only lands where it does when the app first runs; or the entry's icon or `TryExec` makes Home skip it until then. | Noted. To check on the Pi: right after an install, `ls ~/.local/share/flatpak/exports/share/applications /var/lib/flatpak/exports/share/applications`, then again after Open. **2026-11-30:** nothing to fix blind; still waiting on the `ls` above. |
| R2.52 | **The Agents popover says "waiting on you" when an agent isn't, and stopping one is almost impossible** (Aqeel, 2026-11-30, photo: two Antigravity sessions "waiting on you · 10 min" and "· 7 min", only Open). **Causes, from the code:** (1) the state is a guess from the screen (session.rs `state()`): five quiet seconds count as waiting, so an agent sitting idle at its prompt reads as needing you; only the bell is a real sign. (2) The row's one button follows that guess (ui/shell/agents.slint): Stop while working, Open while waiting, Undo when done. An idle agent has no Stop, and a working one flips between Stop and Open as its output starts and stops, so the button moves under the pointer. Aqeel: the popover's UX needs improving. | **Approved by Aqeel 2026-11-30 and built in code, not built or tried:** `wx session` calls a quiet session idle, and only the bell makes it waiting; the popover shows Working, Idle (neutral), Needs you (amber, counted) and Done; a click on the row opens it; an × Stop on every live row, with Open beside it only for Needs you. Not done: reading an agent's own notice (Claude Code's notification hook). The proposal was: states Working, Idle (neutral, not amber), Needs you (only the bell, or the agent's own notice where it has one, such as Claude Code's notification hook) and Done; the amber count only for Needs you; a click on the row opens it; Stop always on the row (an × or a ⋯ menu), never swapped with Open. |
| R2.53 | **Firefox gets Wixzel's title bar on top of its own tab bar** (Aqeel, 2026-11-30, photo: a "Mozilla Firefox" bar with Wixzel's buttons above Firefox's tabs). **Not a Chromium-only rule:** the bar is left off any window that says it draws its own (hyprbars-tiles.patch, `drawsOwnTitleBar`), but the check reads only one way of saying it: the xdg-decoration protocol, which Chromium and Electron use. **Likely cause, not checked:** Firefox is a GTK 3 app, and GTK 3 never uses xdg-decoration; it says it draws its own title bar through the older KDE server-decoration protocol (`org_kde_kwin_server_decoration`), which Hyprland also serves and the check doesn't read. Other GTK 3 apps with their own title bars would show the same. | Noted. Fix with the next build: the check also reads the KDE protocol's mode (another Hyprland build and pin move); to confirm first, `hyprctl clients` for Firefox and `WAYLAND_DEBUG=1 firefox 2>&1 \| grep -i decoration`. **Confirmed on the Pi (Aqeel, 2026-11-30, Flathub Firefox 161, `WAYLAND_DEBUG=1`):** both protocols are offered, and Firefox binds only `org_kde_kwin_server_decoration_manager`, never `zxdg_decoration_manager_v1`. So the fix is the one above: the check also reads the KDE protocol's mode. **Fixed in code 2026-11-30, not built:** `drawsOwnTitleBar` also reads the KDE protocol's requested mode (client means no bar of ours), through its private list as the xdg one is read. The patch wasn't dry-run (no hyprland-plugins source here). Needs a Hyprland workflow run and the image's pin moved to it. |
| R2.54 | **In Firefox the pointer hits things above where it is** (Aqeel, 2026-11-30, photos: the search box's tooltip and Trip.com's hover show with the pointer well below them). Clicks land on what's above the pointer. **Likely cause, not checked: this image's Hyprland change (1b09ca7, R2.28).** Apps are now told they aren't maximised, so GTK apps such as Firefox draw their own shadow, around the window, and say where the window really starts inside it (xdg geometry). The patch now draws the window from that point, and its note assumes input already used the same offset (`CViewHitTester`); if input applies it twice, or not at all, the pointer is off by the shadow's width, as here. Chromium draws no such shadow, so it wasn't seen there. It may also tie in with R2.53 (Firefox also gets Wixzel's bar). | Noted. To check on the Pi: whether the offset is only up and down or also sideways, and whether it goes away with Firefox maximised (no shadow then). Fix in the Hyprland patch, with a test window that has a shadow, in the combined build. **Cause found 2026-11-30 (Hyprland 0.57.2 source, `ViewHitTester.cpp`):** the patch's note was wrong. `surfaceLocalAt` adds the xdg geometry's offset, but `windowSurfaceAt`, which finds the surface and point under the pointer, doesn't; since 1b09ca7 draws the window from that offset, hovers and clicks land above and left of the pointer by the shadow's width. **Fixed in code, not built:** hyprland-xdg-states.patch adds the offset there too (not for a surface with its own viewport, which isn't shifted when drawn). The hunk was written from the fetched source and not dry-run. Needs a Hyprland workflow run and the pin moved. |
| R2.55 | **Clicking inside Terminal doesn't give it the keyboard** (Aqeel, 2026-11-30, photo: foot with a hollow cursor); it takes the keyboard only after its title bar is dragged. **Not known yet.** Focus moves on a click (desktop.lua, `follow_mouse = 2`), and that setting hasn't changed. Possibly the same fault as R2.54: if this image's Hyprland places clicks off from where the window is drawn, a click inside the window may land outside it (on the desktop), while the title bar, drawn by Hyprland itself, still works. | Noted. To check on the Pi: whether it started with this image, and whether a click near the window's middle works where one near its edge doesn't. **Not explained by R2.54's cause:** foot asks for our title bar and draws no shadow, so its geometry offset is 0. Still needs the Pi checks; worth trying again once R2.54's fix is on the Pi. **Still there with R2.54's fix** (Aqeel, 2026-11-30, run 46334526768): in Terminal, Claude Code's first-run questions ignored the arrow keys after clicks inside the window and on its title bar; after dragging the window by its title bar, the keys worked. So a click on the title bar doesn't move focus either, only a drag does. **Cause, from Hyprland 0.57.2's source (not seen on the Pi):** a click moves the keyboard only when it's in a different window from the focused one (`processMouseDownNormal`; hyprbars' bar click has the same test). When a layer surface takes the keyboard (the desktop's on-demand layer when it's clicked, a menu) the window stays the focused one, so clicks in it change nothing; a drag ends through a path that refocuses. **Fix built (2026-11-30), not tried on the Pi:** `hyprland-click-focus.patch` and the hyprbars patch also refocus when the keyboard is with another app; an exclusive layer (Home, lock screen) still keeps it. Needs a new wx-hyprland build. |
| R2.56 | **The ask bar fails with Claude Haiku through OpenRouter** (Aqeel, 2026-11-30, photo): "the model service refused (502): openrouter answered 400 … invalid_request_error … Simplify your tool schemas or reduce the number of strict tools", with the provider's raw JSON on screen. **Cause, from the code and the message:** the orchestrator asks for the plan as strict structured output (orchestrator lib.rs, `response_format` json_schema with `"strict": true` and `plan_schema(tools)`: every tool's input plus the `$step`, `$concat`, `$item` and `for_each` forms). Anthropic's structured outputs refuse a schema that large or nested; local llama.cpp takes it as a grammar, so it was never seen with a local model. Second fault: the error shows the provider's raw JSON instead of plain words. | Noted. Fix with the next build: for cloud models, ask for plain JSON (or a much smaller schema) and rely on the plan check the orchestrator already does before anything runs (model output is never run unchecked); one plain sentence for a provider's refusal, with the details in the log. **Built 2026-11-30, not yet on the Pi:** a 400 that names the schema is asked once more as plain JSON (`json_object`), the plan checked the same way; the refusal shown is the provider's own sentence, never its JSON. Common requests skip the LLM altogether now ([ADR-0023](../decisions/0023-the-ask-bar-decides-before-it-plans.md)). |
| R2.57 | **A right-click on another dock app does nothing while a menu is open** (Aqeel, 2026-11-30): the first app's menu stays, and the second app's never shows. R2.47's fix itself works (the menu opens just above the app). **Cause, from the code:** the menu's surface stops at the dock's reserve, so the dock still gets the second right-click, and `wire_menu` (dock_dnd.rs) ignored it while a menu was open ("one at a time"). | **Fixed in code 2026-11-30, not built or tried:** a right-click on any dock app closes the open menu (its `wx-shell app-menu` process is stopped, and nothing it was showing is done) and opens that app's. A test checks that stopping a menu ends it with no row picked. |
| R2.58 | **The Agents widget on the desktop doesn't work** (Aqeel, 2026-11-30, run 46334526768). It shows nothing (Aqeel, 2026-11-30), while agents run. **Likely cause, from the code, not checked:** the widget reads only capd's timeline (`wx timeline --json`, `read_agents` in desktop.rs): requests run through `wx do` and their done steps. Agents started from the dock or a Terminal (Claude Code, Antigravity), which the Agents popover lists from `wx` sessions, never reach it, so it can say "All quiet" while they run. | Noted. To check on the Pi: what it shows while an agent runs, and what `wx timeline --json` and `wx ps` print. **A blank card** (Aqeel, 2026-11-30): not even its "Agents" heading is drawn, so the timeline-only data above can't be the whole fault (the heading draws with no data); the card itself isn't drawing its contents. To check next: the clock and device cards beside it, and wx-shell's log (`journalctl --user -b | grep wx-shell`). **Built (2026-11-30), not tried on the Pi:** the card now also shows agents started from the dock or a Terminal (`wx session list`): one working or waiting, and finished ones in the list (unit test). **Why the card drew blank, heading and all, is still not known**: nothing in the code explains it; this build doesn't claim to fix that part. |
| R2.59 | **Firefox's own title bar has no minimise or maximise button** (Aqeel, 2026-11-30, run 46334526768); R2.53 is fixed (only Firefox's own bar shows now). **Likely cause, not checked:** Firefox comes from the Store, as a Flatpak, so it can't see the image's `/etc/gtk-3.0/settings.ini` (`gtk-decoration-layout=:minimize,maximize,close`), and it reads the host's button layout through the desktop portal's Settings, which our portals (`xdg-desktop-portal-wlr` and Hyprland's, no `-gtk`) don't serve; GTK's own default then shows only Close. | Noted. To check on the Pi: `flatpak info org.mozilla.firefox`, and whether `gtk-decoration-layout` set in Firefox's own Flatpak override (`flatpak override --user --env=…` or its `~/.var/app/org.mozilla.firefox/config/gtk-3.0/settings.ini`) brings the buttons back. **Built (2026-11-30), not tried on the Pi:** a global Flatpak override (`/var/lib/flatpak/overrides/global`, and the account's own from /etc/skel) lets every Flatpak read `~/.config/gtk-3.0` and `gtk-4.0` read-only, where `wx-shell theme` writes the button layout and style; `check.sh` checks it. Unverified that Firefox's GTK picks it up there. |
| R2.60 | **Firefox and Chromium sometimes don't redraw small parts of their windows** (Aqeel, 2026-11-30, run 46334526768): bits of the UI show stale until something else redraws them. **Not known yet.** Possibly damage tracking in the compositor (Hyprland 0.57.2 with our patches) or the browsers' GPU drawing on V3D; not seen in other apps so far. | Noted. To check on the Pi: whether it happens with `debug:damage_tracking = 0` in Hyprland (redraws everything; if it goes away, it's damage), and whether other windows (Terminal, Files) ever do it. **Likely cause, from our own patch (not seen on the Pi):** `hyprland-xdg-states.patch` draws an app's window from its xdg geometry, shifted up and left by the shadow the app draws (Firefox, Chromium), but Hyprland still placed the app's damage at the unshifted spot, so the part it redrew wasn't repainted where it shows. Apps with no shadow (foot) have no shift, which fits only the browsers doing it. **Fix built (2026-11-30), not tried on the Pi:** `hyprland-geometry-damage.patch` shifts the main surface's damage and its subsurfaces' place the same way. Needs a new wx-hyprland build. |
| R2.61 | **"Delete the new folder from desktop" said "Done in 7 s" and the folder is still there** (Aqeel, 2026-11-30, photo, run 46334526768). The card: "Done: List a folder", "New Folder/", "Done: Move to the Trash (0 times)". Two faults: (1) the trash step repeats over the listing (`for_each`) and matched no entry, so it ran 0 times. **Likely cause, not checked:** its `where` filter compares names exactly, and the request said "new folder" while the folder is "New Folder" (case), or the filter named the folder with its trailing `/`. The plan itself is in the log, to read before changing anything. (2) It still said **Done**: R2.49's "Nothing changed" check only looks at which tools ran, and a change tool that ran 0 times counts as a change. | Noted. Fix with the next build: a step that repeated 0 times changes nothing (so the card says "Nothing changed", and names what didn't match), and name matching in `where` ignores case and a trailing `/`. To check on the Pi first: the plan (`wx timeline --json`, the request's items). |
| R2.62 | **Drag-selecting in Files draws the box far from the pointer** (Aqeel, 2026-11-30, photo, run 46334526768): the rubber band shows well below the pointer, on the Desktop folder (one item). Clicks on files land right (Aqeel), so the compositor isn't at fault. **Cause, from the code:** in `ui/files/files.slint` the folder's TouchArea has no `x`/`y`, so Slint centres it in the Flickable's content; it's `max(flick.height, content-height)` tall, so in a folder with few files (content shorter than the window) it sits above the content's top by half the difference, and every `mouse-y` it reports is that much too large. The band is drawn at those values in the content's own coordinates, so it lands lower by half the empty space: hundreds of pixels for a one-item folder. The same values go to `band-moved`, so the band also picks the wrong files. | Noted. Fix with the next build: the TouchArea at `x: 0; y: 0`. |
| R2.63 | **Super+V rearranges windows instead of only starting voice** (Aqeel, 2026-11-30, run 46334526768). **Cause, from the code:** a new account's `~/.config/hypr/hyprland.lua` is Hyprland's own example config with Wixzel's `desktop.lua` appended (`image/desktop-setup.sh`), and the example keeps its own key bindings; its Super+V toggles the window between floating and tiled, so one press does both. Super+V for voice was always provisional (m4-agents.md: "the key is Aqeel's call"). | Noted. **Decided (Aqeel, 2026-11-30): voice moves to Super+D** (free in both configs). Fix with the next build: the binding, `voice-key.sh`, and every place that names the key (Settings → Voice, docs). Also worth doing whatever the key: drop the example's own bindings that clash with Wixzel's. **Built (2026-11-30), not tried on the Pi:** Super+D in `desktop.lua`, Settings › Voice, `check.sh` and the docs; `desktop-setup.sh` deletes the example's Super+V, M, E, R, P, J, S, Shift+S, arrow, workspace-number and wheel bindings from a new account's copy (keeps Super+Q, Super+C, the mouse drag/resize and media keys) and fails the build if they're still there. An account made before this image keeps the old keys (R2.66 note). |
| R2.64 | **Right-clicking a window's title bar should open a menu** (Aqeel, 2026-11-30): today it does nothing. Not planned anywhere yet. Wixzel's title bars are drawn by Hyprland itself (the hyprbars plugin, `packaging/hyprland/hyprbars-tiles.patch`), so the menu needs the plugin to report the right-click and the window, and the shell to show the menu, the way the dock's menu works (`wx-shell app-menu`, R2.34). Which rows it has is a design call (for example Minimise, Maximise or Restore, Keep on top, Close). | Noted. To design first (rows, and where the menu opens), with Aqeel. **Built (2026-11-30) with proposed rows, not tried on the Pi; rows to confirm with Aqeel:** a right-click on the bar focuses and raises the window and runs `wx-shell window-menu ADDRESS X Y` (hyprbars patch, `menu_cmd`), which opens the dock's menu surface at the pointer: Minimise, Maximise or Restore, Full screen or Leave full screen, a line, Close. "Keep on top", first proposed, is left out: Hyprland has no keep-above for a floating window. Needs a new wx-hyprland build. |
| R2.65 | **Snap windows by dragging them to a screen edge, and with keys; more window keys, like Omarchy's** (Aqeel, 2026-11-30). Wixzel's windows float and never tile (desktop.lua, `wixzel-float`), and Hyprland has no edge-snapping for floating windows, so snapping by drag needs our own code: a change to our Hyprland (a drag that ends at the left or right edge fills that half, at the top fills the screen, with a preview while dragging), or a helper watching Hyprland's events. Snapping by key needs only bindings. Omarchy's keys are made for tiling and some clash with ours (Super+L locks, Super+Space asks, Super+H minimises), so they're a reference, not a copy. | Noted. **Key set agreed (Aqeel, 2026-11-30):** Super+←/→ snap to the left/right half; Super+↑ maximise; Super+↓ restore, then minimise; Super+W close; Super+F full screen; Super+Shift+←/→ move the window to the other monitor; Super+1–4 go to desktop 1–4 and Super+Shift+1–4 send the window there (only once Wixzel shows more than one desktop; left out until then); Super+K show all keys; Super+Esc power menu; Super+left-drag move and Super+right-drag resize from anywhere in a window. Unchanged: Super (Home), Super+Space (ask bar), Super+D (voice, R2.63), Super+L (lock), Super+H (minimise), Super+Enter (Terminal), Alt+Tab, Print and Super+Shift+S. Also agreed: snapping by drag to the left/right edge (half) and top (full screen), with a preview, as a change to our Hyprland. Hyprland's example bindings that clash are dropped (with R2.63). **Keys built (2026-11-30), not tried on the Pi:** Super+←/→/↑/↓ run `wx-shell snap` (new, Rust, unit-tested: halves of the area above the dock with the 40 px title bar and 10 px gaps; ↓ puts back the place saved before the first snap, else un-maximises, else minimises); Super+W, Super+F, Super+Shift+←/→ (`hl.dsp.window.move({ monitor = "l" })`, read from Hyprland 0.57.2's source, untried), Super+K (`wx-settings keyboard`), Super+Esc (`wx-shell home --quick`). Super+drag and Super+right-drag were already the example's. **Drag-to-edge built (2026-11-30), not tried on the Pi:** a title-bar drag that ends with the pointer at a screen's left or right edge runs `wx-shell snap left|right`, at the top edge `wx-shell snap up` (hyprbars patch, `snap_cmd`); an edge shared with another screen doesn't snap. **Preview built (2026-11-30, for build 135), not tried on the Pi:** while the dragged title bar waits at an edge, a frosted plate the size of the half (with its title bar) or of the whole free area shows where the window will go, and goes when the pointer leaves the edge or the drag ends. The hyprbars patch runs `wx-shell snap preview left|right|up|none` when the edge under the pointer changes; the preview is a see-through layer over the screen that takes no clicks (`wx-platform` `set_no_input`), only the newest one stays (a pid file in `$XDG_RUNTIME_DIR/wixzel`), and one left behind goes after 30 s. Unit tests: the plate's place, the pid file. **Not on the Pi in 135 (Aqeel, 2026-11-30: "drag preview is not working"). Cause, from the code:** every wx-hyprland build was release 1 of Hyprland's own version, so the updater, which installs only packages whose name, version and release changed (`wx-sys` `stage`), skipped the new one; the Pi kept the old title bars. **Fixed:** each wx-hyprland build is now released under CI's run number (`packaging/hyprland/package.sh`), so the next update installs it. **Build 136: the preview showed only for Terminal (Aqeel, 2026-11-30: "its only working for terminal app"). Cause:** Files, Settings and Store draw their own header (ADR-0016) and move their window by asking Hyprland (`xdg_toplevel.move`), so hyprbars, which has no bar on them, never saw the drag; the same goes for snapping when such a drag ends. **Fixed in the hyprbars patch:** it also listens to Hyprland's own drag events and gives app-started drags (the ones that hold the pointer exclusively) the same preview and snap. Not built or tried on the Pi. Super+drag (Hyprland's own move) doesn't snap. Needs a new wx-hyprland build. |
| R2.66 | **Settings should have a page for keyboard shortcuts** (Aqeel, 2026-11-30); there's none today, and none was planned (m4-settings.md). | Noted. **Decided (Aqeel, 2026-11-30): a Keyboard page, first as a list, then editable.** Step 1: every shortcut, grouped (Windows, Snapping, Desktop, Voice, Screenshots), with search, from the same source as Super+K's list (R2.65). Step 2: change a shortcut by pressing the new keys, a warning on a clash before it's kept, and Reset to default; written to the user's Hyprland config and reloaded. Goes in m4-settings.md before it's built. **Step 1 built (2026-11-30), not tried on the Pi:** Settings › Keyboard after Default apps, groups Wixzel, Windows, Screenshots, found by search; a unit test checks every listed key is bound in desktop.lua (m4-settings.md, "Keyboard, in detail"). Step 2 not built. |
| R2.67 | **The desktop's right-click menu on a file or folder is missing the basics** (Aqeel, 2026-11-30, build 129: "It's not even showing the basic things in context menu"). A folder shows only Ask about this file, Open, Open in Terminal and Move to Trash; Rename, Copy, Cut, Paste, Duplicate, Get info and Open with are missing. **Cause, from the code:** the desktop's menu (`crates/wx-shell/src/desktop_menu.rs`) is still its v0, which showed only rows that worked then ("the rest of the approved menus … come with the pieces they need"). The approved file menu (direction A, `ui/previews/context-menu-preview.slint`) has Open with, Cut, Copy, Paste, Rename and Share, and Files already does rename, copy, cut and paste, with the shared clipboard in `wx-platform` (ADR-0018). The background menu also has no Paste. | **Fixed in code 2026-11-30, not built or tried on the Pi:** a file or folder's menu now has Open, Open with (the apps Files offers), Open in Terminal, Cut, Copy, Duplicate, Rename and Move to Trash; the background menu has Paste. Copy, Cut and Paste use the system clipboard (`wx-platform`), so files go between the desktop, Files and other apps; Paste after Copy, and Duplicate, copy under a new name ("notes 2.txt") into a free cell. Rename turns the name under the icon into a field, as in Files (Enter keeps it, Esc or a click elsewhere drops it), with Files' rules for names, and the file keeps its cell. The keys the menu shows now work on the selected tile: Enter, Delete, F2, Ctrl+C, X and V (before, only Esc did). Tests: duplicating on the desktop, and a renamed file keeping its cell. **Paste into a folder (2026-11-30, for build 135), not tried on the Pi:** a folder's menu has Paste into folder, enabled when the clipboard holds files; they're copied (or moved, after Cut) into the folder, under a new name if one is taken, with the same toasts as a drop; cut files already in that folder are left alone. **Not done:** Get info (a draft card, `ui/previews/get-info-preview.slint`, waits for Aqeel's approval), Share (needs a share sheet). |
| R2.68 | **No way back from Full screen** (Aqeel, build 134): after Full screen from the window's right-click menu (R2.64) the title bar is gone, and with it the menu and every button. | **Fixed in code 2026-11-30, not built or tried on the Pi:** the menu's Full screen also starts `wx-shell full-screen-bar ADDRESS`, a strip across the top of the screen (overlay layer) that takes the pointer only on its top 2 px. The pointer reaching the top edge slides down a 40 px bar like the title bar: the window's title, a **Leave full screen** button and Close; double-click leaves full screen, right-click opens the window's menu. It slides back up 0.4 s after the pointer leaves, and quits when the window leaves full screen (any way) or closes. New `wx_platform::set_input_top` changes a layer's input region while it runs. Super+F now goes the same way (`wx-shell full-screen-bar --toggle`, on the focused window), so it gets the bar too. **Not covered:** an app's own full screen (a video, Chromium's F11) gets no bar; Super+F still brings it back. |
| R2.69 | **The window menu doesn't open on our own apps** (Aqeel, build 134: Settings, Files, Store). **Cause:** our apps draw their own frame (ADR-0016) and ask for client-side decorations, so hyprbars draws no bar on them, and its right-click (R2.64) never happens. | **Fixed in code 2026-11-30, not built or tried on the Pi:** a right-click on an app's header strip (`MoveArea`, where dragging moves the window) calls `wx_platform::window_menu`, which runs `wx-shell window-menu --pid PID`: it finds the app's window by its process (the focused one if it has several) and opens the same menu at the pointer (`hyprctl cursorpos`, less the monitor's corner). Files, Settings and Store. Unit test: finding the window by pid. |
| R2.70 | **Settings › Updates sometimes says "Couldn't check for updates"** (Aqeel, 2026-11-30, build 135, photo), with `https://api.github.com/repos/wixzel/wixzel-os/releases?per_page=30: HTTP …` cut off. **Likely cause, not proven on the Pi (the code is unit-tested; the status code was cut off in the photo):** GitHub allows 60 API requests an hour from one internet connection without an account, and every check asked for the release list, then the manifest and signature, then each RPM, all through the API; a Mac on the same connection had already used 12 that hour. | **Fixed in code 2026-11-30, not tried on the Pi:** `wx-update-fetch` keeps the release list with its ETag, so a check that finds nothing new is a 304, which GitHub doesn't count against the limit; without a token, the manifest, signature and RPMs come from the releases' own github.com download links, which aren't API requests; and when the limit is reached it says so, with how many minutes until it lifts, instead of a bare HTTP status. With a token (a private fork) it still uses the API. Tests: the limit message, the download links. |
| R2.71 | **Signing in to the Claude app with Google stopped working** (Aqeel, 2026-11-30, build 136, photos): the Google page ends on "Finish sign-in in the Claude app", and Open Claude does nothing; `claude://test` typed in Chromium searches Google. The Chromium window shows in the dock under Claude. **Cause, confirmed on the Pi:** the Claude app is an Electron app, and Electron sets `CHROME_DESKTOP` to the app's own entry. When Chromium isn't open yet, the Chromium that the app starts for the sign-in inherits it, takes itself for the Claude app (its window is named as Claude, so the dock groups it there) and, being the `claude://` handler by its own reckoning, won't pass the link on. `xdg-open claude://test` from Terminal opens the app, and with Chromium opened first the sign-in works (Aqeel, 2026-11-30). It worked before because Chromium was already open. | **Fixed in code 2026-11-30, not built or tried on the Pi:** at each login, `/usr/libexec/wixzel/browser-entry` copies **every installed browser's** app entry (any entry that opens https links, from Fedora's packages or the Store's Flatpaks) into `~/.local/share/applications` with each `Exec` started as `env -u CHROME_DESKTOP …`, so whichever browser is the default (Aqeel asked: "what if i change default browser"), the one an app starts is itself. Only Chromium-based browsers (Chromium, Chrome, Brave, Edge, Vivaldi) read the variable; for others, such as Firefox, the copy changes nothing. A copy whose browser was removed goes at the next login; a copy the user made themselves is left alone (ours carry `X-Wixzel-Browser-Entry`). Checked on sample entries: Chromium and a Flatpak Firefox copied, a second run changes nothing, a removed browser's copy goes, a user's own copy untouched; `image/check.sh` checks the script and its call. Until then: open Chromium before signing in. |


## Fixed in code (2026-11-28), not yet seen on the Pi

| Issue | Fix |
|---|---|
| §1 Close tile's red spills | The patch clips the rounded edge tile through `renderRect`'s own damage region. Hyprland 0.57's `renderRectWithDamageInternal` sets a scissor for each damage rect, which replaced ours. |
| §2, §2a, §2e Resize, maximise, drag jump | The image used Hyprland's example config: dwindle tiling, `resize_on_border = false`. Windows now float, centred (`wixzel-float` rule), with border resizing. Maximise and drag act on floating windows. |
| §2b, new Minimise works once; the dock restored every minimised window | On `window.active`, a window in `special:minimized` moves back to the current workspace. The hidden workspace closes, and the window is focused and raised. |
| New: focus followed the pointer | `input.follow_mouse = 2`: focus moves on a click. |
| New: no Alt+Tab | `wx-shell switch` (Aqeel asked for it built, 2026-11-28): a panel in the middle of the screen with each open window's app icon, last used first, and the picked window's title under the row. Alt+Tab again moves on, Alt+Shift+Tab back, letting go of Alt brings the window forward (a minimised one too), Esc closes it, a click picks. Windows and their order come from `hyprctl clients -j`; a later Alt+Tab reaches the open switcher through `$XDG_RUNTIME_DIR/wixzel/switch.sock`. At most 12 windows. |
| §2j No Trash to open | Files has a Trash place (Aqeel asked for it built, 2026-11-28): everything in the home trash and each drive's `.Trash-$uid`, newest first. Right-click: Restore (back where it was, its folder made again if needed, beside a new file of the same name rather than over it), Open, Delete permanently (Del). A bar says how many items there are, with Empty Trash. Delete permanently and Empty act at once, with a toast and no undo. |
| §2d Theme cards did nothing | The click area was a zero-height third row of `ThemeCard`'s layout. It's now inside the card. Settings also ends "Match the time of day". |
| §2f Context menu stayed open | `ContextMenu` closes when its window loses keyboard focus. A click on the dock, which never takes focus, still doesn't close the desktop's menu. |
| §2g USB not mounted | Removable now means HOTPLUG, RM or TRAN=usb (on the disk or the partition). There's a test with the Pi's own lsblk output. |
| §2h No menu on empty space | Files has a folder menu: Paste, New folder (Ctrl+Shift+N), Open in Terminal. |
| §2i Log out logged back in | The login screen is built (2026-11-29): greetd on tty1 runs `wx-shell login` (the approved `LoginScreen`). The welcome's autologin is greetd's `[initial_session]`, which runs once per boot, so Log out and later boots show the login screen, never the text login. Not yet seen on the Pi. |
| §3 Jagged icons | Slint's `svg` feature is on, and every app swaps each `Icons` image for its SVG at start (`ui/icons/icons.rs`, generated by `size.sh`). The software renderer draws each at its exact size. |

Fixed in code since (2026-11-28, not pushed yet):

| Issue | Fix |
|---|---|
| One-window and many-window apps (Aqeel: "make sure Wixzel OS is compatible") | The shell reads `SingleMainWindow=true` (or `X-GNOME-SingleWindow`) from an app's desktop file. Starting such an app from Home, the ask bar or the desktop while it runs focuses its window (found with `hyprctl clients -j`). Other apps start again and decide for themselves: Chromium opens a new window, a single-instance app focuses its own. The dock always brings a running app's window forward. Settings' desktop file says `SingleMainWindow=true`. |
| Settings opened more than once (several windows from Home) | wx-settings holds a lock (`$XDG_RUNTIME_DIR/wixzel/settings.lock`). A second launch hands its page to the open window (`settings-page`, checked every 400 ms) and asks Hyprland to focus it (`class:^wixzel-settings$`). That focus also brings it back if it's minimised. |

Not done yet:

**Needs output from the Pi before it can be fixed:**

- **§2c pointer lag and refresh rate.** Hyprland's `highres` (our default)
  already picks the highest refresh rate at the highest resolution
  (`Monitor.cpp`, best 3 modes sorted by size then rate). Staying at 60 Hz
  means one of two things:
  - The monitor offers no faster 2560×1440 mode over this HDMI link.
  - Settings saved a 60 Hz mode in `~/.config/wixzel/display`, which
    overrides the default.

  **Pi output (2026-11-28):** both this and §5 have one cause. The Pi reads
  **no EDID at all** from the monitor: `/sys/class/drm/card1-HDMI-A-1/edid` is
  0 bytes while the port is connected, `hyprctl monitors` shows no make or
  model, a 0 × 0 mm size and only the fallback modes (1024×768 and below).
  2560×1440@60 runs only because it was saved in `~/.config/wixzel/display`
  (with scale 1.25). Without an EDID the system doesn't know the monitor's
  rates and can't tell that it takes sound.
- **§5 "No sound device".** The panel shows this when
  `wpctl get-volume @DEFAULT_AUDIO_SINK@` fails, that is, when PipeWire has no
  default output.
  - The Pi 5 has no analogue jack; its only sound is HDMI.
  - **Pi output (2026-11-28):** the kernel has both HDMI sound cards
    (`vc4hdmi0`, `vc4hdmi1`) and WirePlumber sees them as two "Built-in Audio"
    devices, but there's no sink, only "Dummy Output". The Pi's HDMI driver
    sends sound only to a monitor whose EDID says it takes sound, and this one
    gave no EDID. PipeWire, WirePlumber and pipewire-pulse are all running.
  - **Next:** an EDID is a cable, adapter or port matter first. Try another
    micro-HDMI cable (a direct one, no adapter or switch), the other HDMI port,
    and the monitor's other input, and check the EDID size again. If the EDID
    comes through, the monitor's real modes (and 120 Hz, if it has it) and
    HDMI sound should both appear without any change in Wixzel. If no cable
    gives one, the fallback is an EDID file loaded at boot.
  - **Aqeel chose the EDID file (2026-11-28). Fixed in code:**
    `wixzel-edid-fallback.service` at boot, and a udev rule on hotplug, run
    `/usr/libexec/wixzel/edid-fallback`: for a connected HDMI port that sent
    no EDID (a port that sends one is left alone), it writes
    `/usr/lib/firmware/edid/wixzel-fallback.bin` to the kernel's debugfs
    `edid_override` and re-probes the port. The file (256 bytes, checked by a
    wx-settings test) names itself "WXZ Monitor", lists only safe 60 Hz modes
    (2560×1440 reduced blanking, 1920×1080, 1680×1050, 1600×900, 1280×1024,
    1280×720 and the VGA ones) and says it takes HDMI sound (LPCM stereo; HDMI
    and HDMI Forum blocks, up to 600 MHz). Settings treats it as undescribed:
    "Monitor", the common sizes, and 144/120/100/75 Hz offered with the
    "Keep" countdown. Hyprland's `highres` still picks 2560×1440 at 60 Hz.
  - **Limits:** the override stays until reboot, so another monitor plugged
    into that port in the same boot gets the fallback too. If the monitor has
    no speakers, the sound output it adds plays to nothing. Whether vc4
    applies the override for sound as well as modes is to be seen on the Pi.

**Not a bug:**

- **The user journal.** Logs are kept in memory by design
  (`Storage=volatile`, architecture §4.18). journald writes per-user journal
  files only with persistent storage, so `journalctl --user` finds none.
- A user service's lines are in the system journal:
  `journalctl _SYSTEMD_USER_UNIT=wixzel-automount.service`. The first user is
  in wheel, which can read it.

**Needs Aqeel's look or design before building:**

- §5 Dark and Do not disturb tiles: when off, they use `bg-muted`, as designed.
  If they should stand out more from the panel, that's a design change.
- §2j Trash and the Alt+Tab switcher were built without screens approved
  first (Aqeel asked for them built). Both need his look on the Pi. Open
  questions: whether Empty Trash should have an undo (it deletes at once
  now), and whether Trash belongs on the desktop or in the dock too.
- A Wixzel login screen (after Log out, and on later boots).
- §4 logo: check on the Pi with the next image.

## 1. Window buttons: the close tile's red fill spills out (critical)

- **What's seen:** with the pointer on close, the red fill also covers the
  maximise tile. It runs past the bar into the top of the window, and down the
  window's right edge. The maximise icon stays dark on red. (Photo of 2026-11-28.)
- **Where:** `packaging/hyprland/hyprbars-tiles.patch`, `CHyprBar::renderTiles`.
  The edge tile draws a larger rounded rect (2R wider on the inner side and
  2R taller) and relies on `g_pHyprOpenGL->scissor(ctx, box)` to clip it to the
  tile.
- **Suspected cause:** the clip isn't applied. Hyprland's `renderRect` probably
  sets its own scissor for each damage rect, which replaces ours. Needs
  confirming against the Hyprland source wx-hyprland builds from. Then clip a
  supported way: pass the tile's region as the rect's damage, or draw the
  corner without an oversized rect.

## 2. Windows can't be resized

- **What's seen:** windows can't be resized (Aqeel, 2026-11-28).
- **Not yet investigated.** Things to check:
  - Hyprland's `resize_on_border` and the border grab area in the generated
    theme (`design/generated/hyprland-theme-*.lua`).
  - Whether the hyprbars bar (`bar_part_of_window`,
    `bar_precedence_over_border`) takes the top edge.
  - A mouse binding for resizing.
  - Whether the window is maximised or tiled. Tiled windows resize differently
    from floating ones.

## 2a. Maximise and restore don't work at all

- **What's seen:** clicking the maximise button does nothing (Aqeel,
  2026-11-28).
- **Where:** the tile runs `tile_maximise_cmd` from the generated theme:
  `hyprctl dispatch 'hl.dsp.window.fullscreen({ mode = "maximized" })'`.
  Double-clicking the title bar runs the same command.
- **Not yet investigated.** Things to check:
  - Whether wx-hyprland's `hyprctl dispatch` accepts this Lua form.
  - Whether it acts on the clicked window or only the active one.
  - Whether the click reaches the tile at all: `tileAt` and `doButtonPress`
    in the patch.
  - Run the command by hand on the Pi and read its output.

## 2b. Minimise works only once

- **What's seen:** minimise works the first time, then stops working (Aqeel,
  2026-11-28).
- **Where:** `tile_minimise_cmd`, which moves the window to
  `special:minimized` (`follow = false`). The dock brings the window back.
- **Not yet investigated.** Suspected causes:
  - The way the dock restores the window leaves it in a state where the next
    move does nothing. For example, it's still counted as in
    `special:minimized`, or the special workspace is left open.
  - The hover or press state in the patch gets stuck after the window comes
    back.
- Check the window's workspace with `hyprctl clients` before and after a
  restore.

## 2c. The mouse pointer lags at high resolutions

- **What's seen:** the pointer lags on higher screen resolutions, such as the
  2560×1440 monitor (Aqeel, 2026-11-28).
- **Not yet investigated.** Suspected causes:
  - **Software cursor.** If Hyprland falls back to drawing the cursor itself
    (`cursor:no_hardware_cursors`, or the Pi's KMS driver refusing a hardware
    cursor plane), every pointer move costs a composite of the screen. Check
    the Hyprland log and the cursor settings in the image.
  - **Big redraws on hover.** Slint's software renderer in wx-shell, wx-settings
    and the other apps repaints on pointer moves (hover states). If the
    damage is large, or the whole surface at 2560×1440, each move costs a
    CPU frame.
  - **hyprbars.** The patch damages the whole bar whenever the hovered tile
    changes (`onMouseMove`, `damageEntire`).
- **Aqeel's comparison (2026-11-28):**
  - 2560×1440 looks much clearer and crisper than 1920×1080, so it stays the
    default for this monitor.
  - The pointer still feels laggy, and Aqeel suspects it's running at 60 Hz
    when the monitor may support up to 120 Hz.
  - Check which modes the monitor offers and what's in use (`hyprctl monitors`
    shows the current mode and `availableModes`).
  - Check whether Settings' refresh-rate list offers more than 60 Hz.
  - The Pi 5's HDMI can drive 2560×1440 at 120 Hz in bandwidth terms (below
    4K60). Whether this monitor and cable do needs trying.
  - If a higher rate works, the display default (and the welcome setup's mode
    choice) should pick the highest rate at the best resolution.
- **Fixed in code (2026-11-28, untested on the Pi):** the MSI monitor gave no
  EDID on the Pi, so Settings treated 2560×1440 as a size the monitor didn't
  list and offered only 60 Hz there. For a monitor that didn't describe
  itself, Settings now offers 144, 120, 100, 75 and 60 Hz at such a size. A
  new size still starts at 60 Hz, and any rate the monitor didn't list goes
  through the "Keep this resolution?" countdown, so a blank screen reverts by
  itself. To try: Settings → Display → Refresh rate → 120 Hz, then Keep if the
  picture holds.
- **To measure:** compare 1920×1080 and 2560×1440 with no windows open, then
  over a Slint app, then over a title bar. Watch CPU and GPU use with `top`
  and the Hyprland debug overlay.

## 2d. Settings › Appearance: choosing a theme doesn't work

- **What's seen:** choosing a theme in Settings › Appearance does nothing.
  Wallpapers work (Aqeel, 2026-11-28).
- **Where:** `wx-settings` (`crates/wx-settings/src/main.rs`,
  `on_theme_chosen`) runs `wx-shell theme light|dark`. Only if that fails to
  start does it store the choice itself.
- **Suspects, not yet checked:**
  - **The dock's time-of-day switch.** If `~/.config/wixzel/theme-auto` exists
    (set by "Match the time of day" in quick settings), the dock's
    `follow_time_of_day` puts the theme back on the next clock tick.
    `wx-settings` doesn't remove that file. Quick settings' `set_theme` does.
  - Whether `wx-shell theme` runs under the name Settings uses (PATH in the
    session) and what it prints.
  - Whether the running apps and the shell reload on the change
    (`theme::follow`).
- **To check on the Pi:** whether `~/.config/wixzel/theme-auto` exists, then
  run `wx-shell theme dark` by hand.

## 2e. Dragging a window by its title bar makes it jump up

- **What's seen:** when you press, hold and drag a window's title bar, the window
  jumps up by about half its height (Aqeel, 2026-11-28).
- **Where:** hyprbars starts the move (its drag code, which the patch doesn't
  change). The bar is drawn as part of the window (`bar_part_of_window`,
  `bar_precedence_over_border`).
- **Suspects, not yet checked:**
  - **The window is tiled.** Dragging a tiled window makes it float, and
    Hyprland may place the floating window centred on the pointer. That
    would look like a jump of half its height.
  - **The bar's height isn't counted** when hyprbars works out where the
    pointer grabbed the window.
  - **The window starts the drag maximised** and restores to its old size
    around the pointer.
- **To check:** drag a window that is already floating, and one that is tiled,
  and compare. Read `hyprctl clients` (floating, at, size) before and after.
- **Related:** §2 (resizing) and §2a (maximise). The window rules and layout
  (tiled or floating by default) are worth settling once for all three.

## 2f. Clicking outside a context menu doesn't close it

- **What's seen:** clicking outside a context menu leaves it open (Aqeel,
  2026-11-28).
- **Where:** `ui/components/context-menu.slint`. `ContextMenu` is drawn inside
  its app's own surface (not a separate popup). It closes on a click through a
  TouchArea that covers the `ContextMenu` element while it's open ("Clicking
  anywhere outside the menu closes it"). It also closes on Escape.
- **Suspected cause, not yet checked:** that TouchArea only sees clicks on the
  same Wayland surface. A click on another surface goes to that surface, and
  the menu never hears about it. Such clicks include:
  - another window or the dock, for the desktop's menu;
  - the desktop or the dock, for a menu in Files or Settings.

  Also check whether the `ContextMenu` element covers the whole window where
  it's used (desktop.slint `cm`, files.slint, settings app.slint), because a
  click outside the element but inside the window would also be missed.
- **Possible fixes, to weigh later:**
  - Close when the surface loses keyboard focus or the pointer.
  - For the desktop layer, use a real popup with a grab (`xdg_popup`) so the
    compositor reports clicks elsewhere.
- **To check:** which menu it was (desktop, Files or Settings), and whether a
  click elsewhere in the same window closes it.

## 2g. A plugged-in USB drive doesn't show in Files

- **What's seen:** a USB drive plugged into the Pi doesn't show in Files
  (Aqeel, 2026-11-28).
- **How it's meant to work:**
  - `wixzel-automount.service`, a user service enabled by the user preset, runs
    `wx-files --automount`.
  - That polls `/proc/partitions`, lists drives with `lsblk`, and mounts new ones
    with `udisksctl mount --no-user-interaction`.
  - Files then lists the mounts under `/run/media/$USER/…` or `/media/…`, read
    from mountinfo (`crates/wx-files/src/drives.rs`).
- **Suspects, not yet checked:**
  1. **The service isn't running.** The preset might not have applied (as
     happened with the keyring socket), or the service fails at start.
  2. **udisks refuses to mount without asking.** polkit lets only an *active
     local* session mount without a password. If logind doesn't see our
     session as active on seat0, `--no-user-interaction` makes it fail. There's
     no polkit agent yet to ask instead.
  3. **The filesystem isn't supported.** exFAT or NTFS sticks need the
     kernel's drivers, or udisks's support for them, in the image.
  4. **`to_mount` skips the drive.** For example, HOTPLUG isn't 1 for this
     drive, or the filesystem is on the whole disk with no partition.
  5. **Files doesn't refresh.** The drive is mounted, but the sidebar only reads
     mountinfo at start or on a timer.
- **Found (Aqeel's output, 2026-11-28): the cause is suspect 4.**
  - The service is active and running.
  - `lsblk` shows the stick as `/dev/sda` with `/dev/sda1` vfat, HOTPLUG **0**,
    not mounted.
  - The Pi's own SD card (`mmcblk0`, holding `/`) reports HOTPLUG **1**.
  - So the HOTPLUG flag says the opposite of what we want on the Pi, and
    `to_mount` skips the stick.
  - **Fix direction:**
    - Decide "removable" from something reliable: lsblk's `TRAN` (usb), `RM`,
      or udisks's `HintAuto`/`HintSystem`.
    - Never touch the disk that holds `/` or `/boot/firmware`.
    - Add a test with this exact lsblk output.
  - The user journal has no files (`journalctl --user` found none), so the
    service's messages aren't kept. Worth checking separately (§5).
- **To check on the Pi:**
  - `systemctl --user status wixzel-automount`
  - `journalctl --user -u wixzel-automount`
  - `lsblk -rnpo PATH,PKNAME,HOTPLUG,FSTYPE,MOUNTPOINT`
  - `loginctl show-session $XDG_SESSION_ID -p Active -p Seat -p Remote`
  - `udisksctl mount -b /dev/sdX1` by hand.

## 2h. Files: right-clicking empty space shows no menu, so there's nowhere to paste

- **What's seen** (Aqeel, 2026-11-28):
  - Right-clicking a file or folder shows its menu. Copy on the Videos
    folder worked.
  - Right-clicking the empty space around the items shows nothing.
  - So there's no Paste (and no New folder) for the copied folder.
- **Where:** `ui/files/files.slint`. The menu opens from each item's TouchArea
  (`root.menu(...)` around line 143). Check whether the grid or list
  background has its own right-click TouchArea for a folder menu (Paste, New
  folder, Sort, Open in terminal…) and whether the Rust side fills it.
- **Ctrl+V pastes (checked by Aqeel, 2026-11-28).** Copy and paste work; only
  the empty-space menu is missing.
- **Not yet checked:** whether a background menu was designed (the context-menu
  preview and the Files designs) and only not wired, or never built.

## 2i. Log out logs you straight back in

- **What's seen:** Log out turns the monitor off, then it comes back on the
  same desktop, still logged in (Aqeel, 2026-11-28).
- **Cause (found in the code):**
  - Log out ends the session (`loginctl terminate-session`, `home.rs`
    `on_log_out`). That part works.
  - Then tty1's login restarts. The welcome setup wrote a one-boot autologin
    for the new user (`/run/systemd/system/getty@tty1.service.d/wixzel-welcome.conf`,
    `crates/wx-welcome/src/lib.rs` `AUTOLOGIN`).
  - So agetty logs the same user in again, and `/etc/profile.d/wixzel-desktop.sh`
    starts Hyprland.
  - After a reboot (no autologin), Log out would instead leave the Linux text
    login on tty1, which must never show (§4.10).
- **What's missing:** a Wixzel login screen (greeter) for Log out, and for
  boots after the first, to return to. The lock screen isn't built either.
  - **Short-term option:** take the autologin out once the desktop has
    started, so Log out at least stops.
  - **Real fix:** a greeter. This needs a design, approved before it's built.
- **Built (2026-11-29):** the design was approved 2026-11-28 (direction A).
  greetd replaces getty on tty1 and runs `wx-shell login`; see the table at
  the top. Aqeel also saw the text login on a normal boot ("it shows the CLI
  login instead"), the same missing piece.

## 2j. Files: there's no Trash to open

- **Checked by Aqeel (2026-11-28):** copy, paste and delete work in Files.
- **What's there:**
  - Delete already moves items to the freedesktop Trash, it doesn't erase
    them: `ops::trash` puts them in `~/.local/share/Trash`, or `.Trash-$uid`
    on another drive.
  - The toast and Ctrl+Z undo the last move to the Trash.
- **Built 2026-11-28:** see the table at the top. Not checked on the Pi.
- **What was missing** (Aqeel: "we need to implement trash"):
  - A Trash place in the sidebar that lists what's in it.
  - Restore, to its original place, from the `.trashinfo`.
  - Delete forever, and Empty Trash.
  - Possibly a Trash item on the desktop or in the dock, with a full or empty
    icon.
  - This needs a design approved before it's built: where it sits, and how
    emptying works (no confirm step, per Aqeel's no-friction rule, so likely
    an undo toast or a short delay).

## 2k. Chromium and Claude: two title bars, and a lone round close button

- **What's seen:** in Chromium and the Claude app, our title bar (title,
  minimise, maximise, close) sits above the app's own tab strip or toolbar,
  which has a second, round close button and no minimise or maximise (Pi
  screenshot, 2026-11-28).
- **Cause:** Chromium and Electron apps draw their own title bar and window
  buttons. Which buttons they draw comes from GTK's `gtk-decoration-layout`
  (unset, GTK's default is `menu:close`); how they look comes from GTK's
  `titlebutton` style (GTK's built-in look: round) and the icon theme's
  `window-*-symbolic` icons. hyprbars added our bar above theirs.
- **Aqeel's direction (2026-11-28):** like macOS, where such apps draw no
  system title bar but keep the system's buttons: hide our bar on these
  windows and have their buttons be ours.
- **Fixed in code:**
  - **Our bar hides** on a window that draws its own title bar: one that asked
    xdg-decoration for client-side decorations, or an X11 window that asked
    for no frame (`hyprbars-tiles.patch`). The `hyprbars:no_bar` rule still
    wins when set.
  - **Their buttons are ours:** `gtk-decoration-layout=:minimize,maximize,close`
    (`/etc/gtk-*/settings.ini`, and the per-user files `wx-shell theme`
    writes at each login); our tile style, generated from the tokens
    (`design/generated/gtk-window-buttons-{light,dark}.css`, loaded from
    `~/.config/gtk-3.0/gtk.css`, which `wx-shell theme` points at the current
    theme and which keeps anything else the user wrote there); and the icon
    theme's window icons are now the tiles' Phosphor bold ones.
- **To check:** a new login, then Chromium and Claude: no bar of ours, and
  their own minimise, maximise and close as square tiles with our icons,
  close red on hover. Not yet known: whether Chromium and Claude ask for
  client-side decorations (if not, our bar stays), and whether Chromium's
  "Classic" theme uses GTK's style for these buttons (its "GTK" theme does).

## 2l. Found in the Pi's logs (2026-11-28, read by a Claude session on the Pi)

- **The portals never start. Fixed in code.** `xdg-desktop-portal` requires
  `graphical-session.target`, which nothing started, so each start failed
  ("Dependency failed"). Apps had no portal file chooser or screen sharing.
  Hyprland now imports the display into the user manager, then restarts
  `wixzel-session.target`, which binds `graphical-session.target` (systemd
  refuses to start that one by hand). Restarted, not started, so a login
  after Log out doesn't keep a session with the old display.
- **Pointer and keyboard lag, measured.** libinput logged "event processing
  lagging behind by 21–26 ms, your system is too slow" for the mouse (a
  1000 Hz Razer) and 64 ms once for the keyboard: Hyprland's main loop
  stalls, not the cursor (hardware cursor in use). At the time the Claude app
  used about 34 % CPU plus 15 % for its GPU process, and Hyprland 10 %. The
  saved display is 2560×1440 at **scale 1.25**: a fractional scale makes
  Hyprland scale every window each frame. To try: scale 1 (Settings →
  Display), then see whether the lag and the libinput warnings go.
- **Keyring prompt.** `gkr-pam` couldn't unlock the login keyring at
  login (an autologin has no password to unlock it with), so when Chromium
  or Claude stored a secret, gnome-keyring asked for a password and made a
  "Default" keyring. Aqeel saw the prompt. It will ask again at each login.
  The fix belongs with the Wixzel login screen (its password unlocks the
  keyring): needs a design.
- **Third-party apps showed Wixzel glyphs, not their own icons.** The dock
  and All apps drew a glyph for the app's category (Claude got the generic
  window or the command key, Chromium the globe). **Aqeel's decision
  (2026-11-28): third-party apps show their proper icons, in the dock, All
  apps and everywhere else.** Fixed in code: `wx-shell` reads each app's
  `Icon=` and finds it in the `hicolor` theme (scalable SVG first, then its
  biggest PNG, kept at most 128 px) or `pixmaps` (`app_icons.rs`), and the
  dock, Home's pinned row and All apps, Home's results and the ask bar draw it
  in colour, filling the tile, with no tinted tile behind it. Wixzel's own
  apps (Terminal, Files, Settings) keep their glyph tiles; an app with no
  icon found keeps its glyph. A window no installed app owns tries its app
  ID as the icon name. To check: PNG icons are scaled by Slint's software
  renderer and may look soft; SVG ones are drawn at size.
- **Chromium opened from Claude takes Claude's identity.** Claude sets
  `CHROME_DESKTOP=com.anthropic.Claude.desktop`, which its children inherit;
  a Chromium started from it (a link it opens) reports app ID
  `com.anthropic.Claude`, so the dock files it under Claude. Not fixed.
- **Chromium dumped core once** (SIGTRAP, 10:23, no stack in `coredumpctl`).
  Not reproduced; watch for it.
- **Bluetooth runs without its patch file** (`BCM4345C0.hcd` isn't in the
  image; the controller is powered, pairing untested). Fetching it means a
  download; ask first. Wi-Fi works with the generic `brcmfmac43455-sdio.bin`.

## 3. Phosphor icons look jagged (welcome screen, dock, quick settings)

- **What's seen:**
  - The eye and lock icons in initial setup.
  - The dock icons and the quick-settings icons.
  - Still jagged after the 24 px fix (2112d98).
- **Known cause:**
  - Slint rasterises each SVG once, at build time, at the SVG's own size (now
    24 px).
  - The software renderer then scales that picture to the Icon's size with one
    bilinear sample per pixel.
  - Icons are mostly drawn at 14–18 px, so thin strokes alias.
  - Counts of Icon sizes in the .slint files: 16 px ×16, 14 px ×14, 15 px ×12,
    20 px ×8, 17 px ×7, 12 px ×6, 22 px ×5, 18 px ×3, 19 px ×2. 27 Icons have no
    size and default to 18 px.
- **Options (not decided):**
  - **Rasterise each icon at the exact size it's drawn.** For example, an icon
    struct that holds an image per size, from which `Icon` picks by `size`. This
    touches about 343 `Icons.` uses in Slint and 56 in Rust.
  - **Turn on Slint's `svg` feature and render at the target size at run
    time.** Slint keeps no cache, so it would re-render on every draw. Fonts
    would also have to be embedded differently.
  - **Rasterise the base set at 16 px**, the most common size, and accept mild
    resampling at other sizes.

## 4. Logo on the welcome screen

- 03ac9f3 draws a copy at twice the logo's height (the earlier copy was chosen
  by logical height and looked worse).
- **Not yet checked on the Pi.** CI run 46130312357 was building the image.

## 5. Smaller things seen in the photos

- **Quick settings says "No sound device".** Check what `wpctl` reports on the
  Pi (`status.rs`, `volume` and `sinks`).
- **The Dark and Do not disturb tiles look white**, not muted, when they're off.
  Check `QuickTile`'s off fill in `ui/shell/status-panel.slint`.

- **The user journal keeps nothing.** `journalctl --user -u wixzel-automount`
  says "No journal files were found". Check journald's storage settings for
  user journals in the image, so per-user service logs survive for debugging.

## Working on the Pi

- The dock and the status pill.
- The quick settings panel and its Wi-Fi state.
- Show and hide on the password field.

## Still to test on the Pi (from what this image has)

**Desktop and dock**
- Desktop: right-click menu; icons for `~/Desktop` files; widgets (clock,
  agents, this device, note); wallpaper change from Settings (works).
- Dock: pinned and running apps; clicking a running app focuses it; restoring
  a minimised window; badges; the status pill's agent line.
- Quick settings: Wi-Fi list and joining a network (password entry); Bluetooth
  list; volume slider and mute; Dark tile; Do not disturb (and its timed
  options); "Match the time of day".
- Clock panel: calendar (today, month change); notifications listed and
  dismissed. Send one with `notify-send "Test" "Hello"`, then check the red dot
  and the app badge.
- Workspaces, if shown.

**Home, ask bar and voice**
- Super opens Home; search and launch apps; suggestions; running agents and
  stopping one.
- Power menu: Sleep, Restart, Log out, Shut down. Log out is new: it should
  return to the login screen, not a black screen.
- Super+Space opens the ask bar: typing, submitting, picking a result.
- Holding the Wixzel mark starts voice: the overlay, the level, the transcript.

**Windows**
- Super-key and keyboard window controls: close, move between workspaces,
  fullscreen.
- Focused and unfocused title bars (title colour, icon colour).
- Light and dark title bars after a theme switch.
- Cursors: link, text, busy, move, resize, grab and not allowed, all from the
  Wixzel set (no Adwaita anywhere).

**Apps**
- Settings: every page opens. Wi-Fi; display (2560×1440, keeping the new mode
  or reverting); sound; about. Do the drop-downs (resolution and refresh rate)
  close on a pick?
- Files: sidebar places; grid and list; opening a file with its default app;
  plugging in a USB drive (mounts and shows in the sidebar); copy, rename,
  delete; search.
- Third-party apps: Chromium opens links (`xdg-open`); a sign-in callback (the
  Claude app's "Continue with Google"); a GTK app looks right; saved logins
  (gnome-keyring) survive a reboot; sound out and microphone in.

**System**
- First boot: welcome setup end to end (Wi-Fi, account, password); reboot
  straight to the desktop.
- Sleep and wake; restart; shut down.
- Idle CPU and memory with the desktop up (the budgets in architecture §4.14).
  Note the pointer lag here too (§2c).
- 1920×1080 against 2560×1440 for sharpness and speed.

**Not in this image** (don't test yet): notification pop-ups, the polkit
password prompt, the lock screen, the boot screen.
