# Design directions (mockups)

HTML mockups used to choose the Wixzel OS look. Frost (`?d=h` light, `?d=i` dark) was accepted in [ADR-0016](../../docs/decisions/0016-frost-design-system.md). A–G are the directions it was chosen from.

- `directions.html?d=<a..i>&s=<desktop|ask|files>` renders; Frost (`d=h|i`) also has `s=approval|controls|lock|terminal|agents|launcher` from `frost-screens.js`. Each renders one screen at 2048×1152 (the shell's logical size).
- `app-icons.html` shows the app-icon sheet. `app-icons.js` holds the drawn app, mini and file icons. `icons.js` holds the Phosphor glyphs taken from `ui/icons`.
- Frost takes `&w=<wallpaper>` (any name in `../wallpapers`) and `&a=<black|blue|orange|purple|green|pink>`. The default is the pink-dune wallpaper with black.
- `final/` has the approved previews, rendered with headless Chrome. `final/themes/` shows Frost on other wallpapers and accents, and `final/black/` shows the black accent on every wallpaper.

These are mockups only, not Slint and not measured on the Pi.
