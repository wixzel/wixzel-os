# 0017. The Frost texture comes from Hyprland's cached wallpaper blur

- **Status:** Proposed
- **Date:** 2026-11-28

## Context
[ADR-0016](0016-frost-design-system.md) makes each window's frame (in our apps, the sidebar) out of the wallpaper as it would look behind that window, heavily blurred, under a veil and a fine grain. It must be a **static texture**: blurred once when the wallpaper changes, sampled at the window's position, and cheap to update when a window moves. Until now the sidebars used the flat `frame` tint as a stand-in.

An app can't do this alone. A Wayland client doesn't know where its window is on the screen, so it can't cut the right part of a blurred wallpaper. The compositor has to draw it.

Hyprland 0.57.2, which we already build (`packaging/hyprland`), almost does this. With `decoration:blur:new_optimizations` (on by default) it blurs the wallpaper and bottom layers once into a per-monitor framebuffer and reuses it for every frame until those layers change. With `xray`, a see-through window shows that cached blur instead of a live blur of the windows below it. Each frame then costs one texture lookup under each see-through window, and no blur passes. The blur shader also adds grain (`decoration:blur:noise`) while it blurs, so the grain is baked into the cache too.

There's one catch. The cache covers the bottom layer, where `wx-shell desktop` draws the desktop's files and widgets. Any change there (a hover, the clock widget) would redo the blur on every frame of that change. The frost would also show blurred desktop icons.

## Decision
- **The compositor draws the frost.** Hyprland's cached blur is the Frost texture, with these settings: `blur.enabled = true`, `new_optimizations = true`, `xray = true` (every see-through window shows the wallpaper's frost, never the windows below it), `noise` for the grain, and `size` and `passes` heavy enough to read as frost. The strength is tuned on the Pi. `crates/design` generates these settings from `design/tokens.json`, like the rest of the Hyprland theme.
- **A small patch** (`packaging/hyprland/hyprland-frost-wallpaper.patch`) makes the cache come from the **background layer only**. The pre-blur moves to just after the wallpaper is drawn, and bottom-layer commits no longer mark the cache dirty. The cache is then redone only when the wallpaper, the monitor or the blur settings change.
- **Our apps are see-through where the frame is.** A new `Frost` global in `ui/components/frame.slint` switches it. When it's on, the window's background is transparent, the sidebar is the `frost-veil` colour over the compositor's frost, and the content pane is opaque `bg`. When it's off, the sidebar keeps the flat `frame` tint. The app turns Frost on only under Hyprland (`frost_drawn()` in each app's window backend), and `WX_FROST=0` turns it off.
- **The veil is 78%:** `frost-veil` is light `#F0F5FCC7` and dark `#080809C7`. Aqeel chose it from the previews (2026-11-28) over a thinner veil that let more of the wallpaper's colour through. It replaces the veil values in ADR-0016 (64% light, 58% dark).
- **The bar and Ask** can use the same texture with a layer rule (`xray`) when live blur is too slow for the Pi, which is the fallback ADR-0016 already names. That choice is left to the Pi measurements.
- **Third-party apps** are unchanged. Their windows are opaque, so nothing shows through. An app that is see-through by its own choice (a translucent terminal) gets the same frost.

## Consequences
- The look in `design/directions/final/` becomes real in Settings and Files without any per-frame blur. Moving a window moves only the sample position.
- **Unmeasured cost:** the blur runs once for each wallpaper and monitor change, and each see-through window adds a full-window texture draw. The budget (§4.14: 60 fps for shell and compositor animations) must be checked on the Pi 5 before this counts as done. If it misses, the effects tier switches Frost off and the flat tint returns, so nothing breaks.
- The Pi image uses a pinned wx-hyprland run (`ci.yml`), so the frost shows there only after the hyprland workflow rebuilds with the patch and that run is pinned.
- We carry one more Hyprland patch. It touches only where the pre-blur is placed and two dirty checks.
- A wallpaper that animates would redo the blur on every frame. Wallpapers stay still images (swaybg).
- Previews: `ui/previews/frost.slint`, rendered to `ui/previews/frost/`. The texture in them comes from a browser blur, not Hyprland's, so the strength and grain are close but not exact.

## Alternatives considered
- **The app samples a pre-blurred wallpaper file.** This needs the window's screen position, which Wayland doesn't give clients. A private protocol for it would be more work than the compositor patch, and every move would need an app redraw.
- **Live blur behind every window.** It's the standard Hyprland effect, but it blurs on every frame. That's too heavy for the Pi, and it shows the windows behind as well, which ADR-0016 rules out.
- **A Hyprland plugin that draws its own texture.** This would duplicate what the cached blur already does, with more code to keep in step with Hyprland releases.
