# 0016. Frost: the Wixzel OS design system

- **Status:** Accepted (Aqeel, 2026-11-28) as the target look. Mockups only so far: tokens and Slint code follow on Aqeel's word.
- **Date:** 2026-11-28

## Context
The M4 shell follows Wixzel UI's web look, set in `design/tokens.json`: near-white neutral surfaces, a black accent, flat cards, Phosphor line icons, and a separate dock and top bar. People who saw it said it looks like "2018 Android". Aqeel's own review was blunter: it still looks like Linux. He named three causes: sidebars made of line icons, flat plain windows, and a bar that reads as a panel.

Architecture §4.10 requires that nobody can tell the OS is built on Linux from the UI alone. The look also has to fit the Pi 5 budget (§4.14): Slint's software renderer at 2560×1440 and scale 1.25, so effects must be cheap.

We mocked up seven directions (A–G) as HTML and rendered them headless at the shell's logical size (2048×1152): the desktop with windows, Ask, Files and Settings, light and dark. Aqeel liked Islands, Mica and Daylight. We blended those into one direction, H, and tuned it over several rounds. He approved it with less rounded corners and a frost texture.

## Decision
Wixzel OS uses the **Frost** design system. The previews are the reference:

- `design/directions/final/frost-{light,dark}-{desktop,ask,files,approval,controls,lock,terminal,agents,launcher}.jpg`
- `design/directions/final/app-icons.jpg`
- Live mockup source: `design/directions/directions.html?d=h` (light) and `?d=i` (dark), with `app-icons.js`.

### Materials
- **Frost frame (Mica-like).** Each window's frame is the wallpaper as it would look behind that window, heavily blurred, then covered with a veil (light `rgba(240,245,252,.64)`, dark `rgba(14,17,24,.58)`) and a fine grain texture. It is a **static texture**: we blur the wallpaper once when it changes, and each frame samples it at the window's position. There is no live blur behind windows.
- **Content pane.** A lighter, nearly opaque pane holds the app's content. It runs flush to the window's top, right and bottom edges, so no frame shows around it as a border. The frost shows only in the sidebar, which is part of the frame.
- **Live blur only on the bar and Ask.** These are the only surfaces with backdrop blur (light veil `rgba(240,245,252,.5)` plus grain). If the Pi can't hold 60 fps with it, they fall back to the same static Frost texture.
- **Grain.** A small tiled noise texture over every frosted surface takes away the plastic look of a flat tint. It's a prebuilt image, never generated per frame.

### Shape
- Corner radii: **window 8, cards and tiles 6, controls 5, bar 10, Ask 10.** These replace the 10/16/20 window and card radii.
- **No title bar.** The window controls sit in the top-right corner of the frame. The app's own header (title, search, actions) shares that row.
- **Window buttons stay as today:** 46×40 tiles flush in the corner, clear at rest, a light grey fill on hover, red (`danger`) on close. The close tile follows the window's corner radius.
- **Selected item:** a tinted row only. No accent rail, left border or other active-state bar anywhere (sidebars, Ask results, lists).
- **Edges do the separating, shadows only lift.** Every window, the bar, Ask and panels get a 1 px mid-tone edge: `rgba(30,50,90,.24)` in light and `rgba(255,255,255,.15)` in dark, clear but not harsh. Shadows are light and tight: windows about `0 6px 20px -8px` at 16% (light) or 38% (dark).

### Bar and Ask
- **One combined glass bar** at the bottom, 64 px tall, floating with a margin. It replaces the separate dock and top bar. In order: app icons (48 px), the Ask field, an agents pill, a status pill, and the clock.
- **Running indicators:** a 4 px dot under each open app, a 14 px bar under the focused one. (First decided: none. Changed by Aqeel on 2026-11-29, after using the dock on the Pi: "Active app dots are not visible in dock. Fix that too.")
- **Ask is a search field** in the bar ("Ask or search", Super Space). When opened, it is one frosted panel: the input on top, a hairline, then the results.
- The agents pill shows the number of running agents with a drawn robot icon. The status pill groups network, sound and battery.

### Icons
- **App icons** are detailed, drawn objects in a Fluent-like style:
  - no tile behind them, no drop shadows, no rounded-square backgrounds;
  - soft gradients, with corner radii no more than 3% of the icon size (matching the Wixzel mark);
  - no cut corners and no polygon shapes;
  - enough detail to read as an object: notebook rings, disc grooves, dial ticks.

  At small sizes they need simplified variants.
- **Sidebars and settings rows** use small drawn colour icons (folder, drive, wifi, palette and so on), not line glyphs. Line icons stay only for tiny inline actions such as back, search and more.
- **Files** shows drawn folder and document icons. A document is a page with a folded corner and a coloured type label (PDF, TXT, ZIP, video).

### Colour and type
- **Accent:** black by default: ink `#111318` in light and near-white `#f2f3f5` in dark, with matching text on it. It drives primary buttons, toggles, sliders, the "on" quick-settings tiles, the text caret and selected-item tints. Blue (`#2f6bff` light, `#6b95ff` dark), orange, purple, green and pink are options.
- **Defaults:** the `pink-dune` wallpaper (warm orange sky over a dark dune), dimmed in dark mode, with the black accent. People can pick another wallpaper and accent in Settings → Appearance. The frost always samples the current wallpaper, so the frames turn warm on this default. Previews: `design/directions/final/` (default), `final/themes/` and `final/black/` (other wallpapers and accents).
- **Dark mode is neutral black,** not blue-grey: content pane `#0d0d0e`, cards `#1b1b1d`, text `#f2f2f3` / `#a2a2a8` / `#6f6f76`. The frost veil, bar, Ask and panels use a near-black veil (`rgba(8,8,9,.72)` on the frame, `rgba(16,16,17,.9)` on panels), so only a faint tint of the wallpaper shows through.
- **Neutrals** turn slightly cool to sit on the frost (light `#f0f5fc`-based veils instead of warm off-white).
- **Type:** Manrope stays. Headings get a bolder hierarchy (page titles 800, section labels 700).

### Rules that still apply
No "AI" labels or sparkle icons; AI actions get plain verbs. No GNOME or KDE styling. `design/tokens.json` stays the single source of truth: Frost changes its values and adds tokens for the materials (veils, grain, Frost texture). It doesn't add a second source.

## Alternatives considered
- **Keep Wixzel UI flat and refine it:** it fails the brief. The flat neutral surfaces are what read as Android and Linux.
- **The other directions:** Daylight, Midnight, Frame, Mica, Tiled, Paper and Islands. Islands, Mica and Daylight each had parts Aqeel liked, and Frost combines them. The others were not chosen.
- **Other dock shapes:** islands (three floating pieces), a full-width edge strip, Ask first and widest, a minimal icon-only bar, a vertical rail and a taller shelf with app names. Previews are in `design/directions/final/docks/` (`directions.html?dock=<name>`). Aqeel kept the combined bar.
- **Live blur behind every window (as on macOS):** too costly on the Pi's software renderer. The static Frost texture looks nearly the same for a fixed wallpaper.
- **Icons on tiles (as on iOS and Android):** rejected by Aqeel because they look like phone launchers. Glyph-only app icons were also rejected.

## Consequences
- `design/tokens.json` needs a new version: accent, cool neutrals, radii and material tokens. That regenerates `ui/tokens.slint`.
- The shell must merge the dock and top bar into one bar. The window frame drops its title strip.
- The wallpaper pipeline must produce a blurred Frost texture whenever the wallpaper changes. Window frames and the content pane must sample it at the window's position, and moving a window has to update it cheaply.
- New icons have to be drawn as SVG and committed to `design/icons`:
  - the app icons;
  - the sidebar and settings mini icons;
  - the file-type icons.

  The mockup versions in `design/directions/app-icons.js` are the starting point.
- Third-party GTK and Qt themes generated from the tokens pick up the new accent and radii automatically. Frost frames come only from our own compositor frame.
- Budget risk: the live blur on the bar and Ask has to be measured on the Pi 5 (§4.14). The static fallback is already specified.
- Honest status: these are HTML mockups rendered in Chrome, not Slint. Nothing has been measured on the Pi yet.
