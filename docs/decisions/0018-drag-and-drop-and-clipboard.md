# 0018. Drag and drop and the clipboard work across the whole system

- **Status:** Accepted (Aqeel approved the previews, 2026-11-29)
- **Date:** 2026-11-29

## Context
Aqeel wants drag and drop everywhere: drag to select, drag to move or copy, and drag between windows and apps (2026-11-29). He also wants copy and paste to work across apps, since it uses the same Wayland plumbing.

None of this exists yet:
- **Files** selects one item at a time. It has no rubber band and can't drag items. Its copy, cut and paste keep one path inside the process (`State.clip`).
- **The only drags** stay inside one process: arranging tiles on the desktop grid, dragging a widget out of the picker, and moving a window by its frame.
- **No app speaks `wl_data_device`.** Slint text fields copy and paste only within their own app. The only system clipboard use is `wx agent`, which runs `wl-copy`.
- **Dock and Home pins** are a fixed list in code (`PINNED`), so they can't be reordered.

Every Wixzel app runs on our own Slint platform: smithay-client-toolkit 0.21 and the software renderer, with no winit. A Wayland drag or clipboard offer therefore has to come from our platform code. Slint's own `DragArea` and `DropArea` reach other windows only through `i-slint-core`'s internal `start_drag` and `process_drag_event` hooks.

Foot and Chromium already speak `wl_data_device`, and Hyprland passes drags between windows without any configuration.

## Decision

### One platform, one data device
- **A shared platform crate.** The Wayland platform in `crates/wx-shell/src/layer.rs` moves to `crates/wx-platform`, and the shell, Files and Settings all use it. The copy in `crates/wx-files/src/window.rs` goes.
- **Data devices in the platform.** The platform binds smithay-client-toolkit's `DataDeviceManagerState` (drag and drop, and the Ctrl C/V clipboard) `PrimarySelectionManagerState` (select, then middle-click to paste) comes later: until then Slint keeps that selection inside each app.
- **Text clipboard.** The platform implements Slint's `set_clipboard_text` and `clipboard_text`. Every Slint text field then copies and pastes with any app.
- **Our own gestures, not Slint's elements.** A drag starts with `dnd::start(items, icon)`, which calls `start_drag` with the press serial.
  - The drag image is a small Slint component, drawn on its own surface.
  - While a drag is over one of our windows, the platform feeds its motion to Slint as pointer moves and sets a `Dnd` global (`active`, `kind`, `count`, and the item under the pointer). Targets light up with `has-hover`.
  - On a drop, the `Dnd.dropped` callback runs and Rust reads the offer.
  - This avoids `i-slint-core`'s internal APIs.
- **Mime types:**

  | Content | Offered as |
  |---|---|
  | Files | `text/uri-list`, with paths percent-encoded the way Files already does (`ops::encode` moves into the platform) |
  | Text | `text/plain;charset=utf-8`, `UTF8_STRING`, `TEXT`, `text/plain` |
  | Cut or copy, for files | `x-special/gnome-copied-files` ("cut" or "copy", then the URIs), which other file managers read too |
  | Pins and desktop tiles | `application/x-wixzel-items`, a small payload only our apps read |

  Files are also offered as plain text (their paths), so a terminal gets the paths. A cut stays a cut for apps that read `x-special/gnome-copied-files`; any other app sees a plain copy.
- **Built so far (2026-11-29):**
  - `crates/wx-platform/src/data.rs` (what apps call: `copy`, `paste`, `start_drag`, `on_drag`, `set_drop_action`, and `drag_payload`, which reads a drag before it's dropped so a target can say whether letting go moves or copies) and `data_surface.rs` (the Wayland side).
  - Files: the selection, the rubber band, dragging out, drops on folders, the sidebar and the folder on show, text drops, and the system clipboard (`crates/wx-files/src/drag.rs`; the rules in `pick.rs` and `drop.rs`). The frame's own `DragArea`, which moves the window, is now `MoveArea`.
  - The shell (steps 4–6): the desktop takes dropped files, drags file tiles out and has the rubber band and Ctrl-click; pins live in `pins.json` and move by dragging on the dock and in Home's pinned row; Home's apps drag onto the dock; files dropped on a dock app open in it; Ask attaches dropped files and text. A drop on the desktop or Ask answers *Copy* to the source and does the move itself, so a source never deletes anything after a drop there.
  - Not built yet: the drag image's own surface (until then the compositor shows only the pointer), the middle-click selection, and Ctrl or Shift held during a drag (only Ctrl held when the drag starts counts: a copy). Copies and moves show no progress bar yet; the toast comes when they're done.

### What a drop does
- **Files, between folders:**
  - A drop on the same drive moves. A drop on another drive copies.
  - Ctrl forces a copy, and Shift forces a move.
  - This follows Files' existing rules: nothing is overwritten (a taken name becomes "name 2"), and a folder can't go into itself.
- **Files, into another app:** the app gets the paths and decides for itself. Chromium uploads, foot types the path. Nothing on disk changes.
- **Files, from another app:** a file drop copies into the folder. Text or an image dropped from a browser becomes a new file named after its first words, or after the image's name.
- **Desktop:** dropped files move into `~/Desktop` and appear at the cell where they were dropped. Dragging a file tile off the desktop is a normal file drag. Arranging tiles within the grid works as before.
- **Dock and Home:**
  - Dragging a pin reorders the pins. Pins live in `~/.config/wixzel/pins.json`, seeded with today's defaults.
  - Dragging an app from Home onto the dock pins it. Home covers the dock, so it lets the pointer through while the drag lasts (`data::start_drag_through`, an empty input region), or the drag never reaches the dock (m4-pi-issues.md R2.33).
  - Dragging a pin off the dock unpins it.
  - Dropping a file on a dock app opens the file in that app.
- **Ask:** dropped files or text are attached to the request as chips. A path dropped there reaches an agent only through the existing grant flow, so a drop never widens what an agent can touch.
- **Agent windows** are terminals, and foot already pastes a dropped path. Nothing extra is needed.
- **Undo, no confirm step:** every move or copy made by a drop shows the existing toast with Undo, and Ctrl Z works too. Unpinning has Undo as well.

### Selecting by dragging
- **Files and the desktop get a selection set.**
  - A click selects one item. Ctrl-click toggles an item, Shift-click selects a range, and Ctrl A selects all.
  - Pressing on empty space and dragging draws a rectangle that selects everything it touches. Holding Ctrl adds to the current selection.
- **A long press on empty desktop space** still opens edit mode.

### The clipboard and agents
- **Unchanged:** agents read the clipboard only with a grant (architecture §4.15). The platform serves the clipboard to apps; it gives agents no new path to it.

## Alternatives considered
- **Slint's `DragArea` and `DropArea`.** They're fine inside one window, but between windows they need `i-slint-core`'s internal hooks. That would pin us harder to one Slint version, and it would still need all the Wayland work.
- **Shelling out to `wl-copy` and `wl-paste`.** This can't do drag and drop, starts a process for every copy, and can't say what a paste offers before reading it.
- **The portal's `FileTransfer`.** Only sandboxed Flatpak apps need it, and we don't ship the GTK portal. Plain `text/uri-list` covers foot, Chromium and our apps.

## Consequences
- **Files and copy-paste work like a modern desktop.** Files drag between our windows, Chromium and foot. Copy and paste works between any two apps. Pins can be arranged.
- **One shared crate.** Every app's input code now lives in one place, so a bug there hits every app. The refactor lands first and on its own, with no behaviour change.
- **Text can't be dragged out of a field yet.** Slint 1.19's `TextInput` has no gesture for it. Dropping text into a field and copying it both work. Dragging text out is listed as Later until Slint or our own field supports it.
- **Previews first.** The new screens are previewed in Frost before they're built: the rubber band, the drag image, drop highlights, the gap when reordering pins, and Ask with a dropped file. Aqeel approved them on 2026-11-29 (`ui/previews/dnd/`, rendered by `dev/render-dnd-previews.sh`).
- **To check on the Pi:**
  - drags between Files and Chromium, and between Files and foot
  - dropping on the desktop
  - reordering dock pins
  - copying in Settings and pasting in Chromium
  - the drag image keeping up with the pointer at 60 fps
