//! The apps pinned in the dock and Home (ADR-0018): a list of desktop file
//! IDs in ~/.config/wixzel/pins.json, in the order they show. A missing or
//! unreadable file means today's defaults (`apps::PINNED`), and the first
//! change writes it.
//!
//! Pins change by dragging: along the dock to reorder, from Home onto the
//! dock to pin, and off the dock to unpin (with Undo). The dock and Home
//! read the file again when it changes, so a change made by one shows in
//! the other.
//!
//! `{ "version": 1, "pins": ["foot.desktop", "org.wixzel.Files.desktop"] }`

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

/// ~/.config/wixzel/pins.json.
pub(crate) fn path() -> PathBuf {
    let home = std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from);
    home.join(".config/wixzel/pins.json")
}

/// Today's pins, before anything was changed: the first ID of each default.
pub(crate) fn defaults() -> Vec<String> {
    crate::apps::PINNED
        .iter()
        .filter_map(|ids| ids.first().map(|s| s.to_string()))
        .collect()
}

/// The pins in `path`, or the defaults when it's missing or unreadable.
pub(crate) fn load(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| parse(&t))
        .unwrap_or_else(defaults)
}

/// The pins in a pins.json, or None if it isn't one. IDs that can't be
/// desktop file IDs, and repeats, are dropped.
pub(crate) fn parse(text: &str) -> Option<Vec<String>> {
    let v: Value = serde_json::from_str(text).ok()?;
    let list = v["pins"].as_array()?;
    let mut out: Vec<String> = Vec::new();
    for id in list.iter().filter_map(Value::as_str) {
        if is_id(id) && !out.iter().any(|o| o == id) {
            out.push(id.to_string());
        }
    }
    Some(out)
}

/// A desktop file ID: a file name ending in .desktop, nothing that walks out
/// of a folder.
fn is_id(id: &str) -> bool {
    id.ends_with(".desktop")
        && id.len() > ".desktop".len()
        && id.len() < 256
        && !id.contains('/')
        && !id.starts_with('.')
}

/// Write `pins` to `path`, all at once (a temporary file, then a rename).
pub(crate) fn save(path: &Path, pins: &[String]) -> std::io::Result<()> {
    let text =
        serde_json::to_string_pretty(&json!({ "version": 1, "pins": pins })).unwrap_or_default();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text + "\n")?;
    std::fs::rename(&tmp, path)
}

/// `id` pinned at `at` (clamped to the end); a pin already there moves.
pub(crate) fn insert(pins: &[String], id: &str, at: usize) -> Vec<String> {
    let mut out: Vec<String> = pins.iter().filter(|p| *p != id).cloned().collect();
    let at = at.min(out.len());
    out.insert(at, id.to_string());
    out
}

/// The pin at `from` moved to `to`, `to` counted in the list without it.
pub(crate) fn reorder(pins: &[String], from: usize, to: usize) -> Vec<String> {
    match pins.get(from) {
        Some(id) => insert(pins, &id.clone(), to),
        None => pins.to_vec(),
    }
}

/// `id` unpinned, and where it was (for Undo).
pub(crate) fn remove(pins: &[String], id: &str) -> (Vec<String>, Option<usize>) {
    let at = pins.iter().position(|p| p == id);
    (pins.iter().filter(|p| *p != id).cloned().collect(), at)
}

/// What an app dragged from Home carries: `pin:<desktop file ID>`.
pub(crate) fn item(id: &str) -> String {
    format!("pin:{id}")
}

/// The desktop file ID in an item dragged from Home, if it is one.
pub(crate) fn from_item(s: &str) -> Option<&str> {
    s.trim().strip_prefix("pin:").filter(|id| is_id(id))
}

/// The file's pins after a change to what's shown. The dock and Home show
/// only the pins that are installed (`before`); a change to those keeps the
/// rest of the file's pins (`all`), at the end, so they come back if the
/// app is installed again.
pub(crate) fn with_hidden(after: Vec<String>, before: &[String], all: &[String]) -> Vec<String> {
    let mut out = after;
    for id in all {
        if !before.contains(id) && !out.contains(id) {
            out.push(id.clone());
        }
    }
    out
}

/// Save a change to the shown pins (`before` → `after`) to `path`, keeping
/// the file's pins that aren't shown.
pub(crate) fn save_shown(
    path: &Path,
    before: &[String],
    after: Vec<String>,
) -> std::io::Result<()> {
    let all = load(path);
    save(path, &with_hidden(after, before, &all))
}

/// Where a pin dragged along the dock, or an app dragged onto it, would go:
/// the pointer at `x`, the first app's left edge at `first`, one app every
/// `pitch` (its width and the gap after it), `n` pins. Over the left half of
/// a pin puts it before that pin.
pub(crate) fn slot_at(x: f32, first: f32, pitch: f32, n: usize) -> usize {
    if pitch <= 0.0 {
        return n;
    }
    let k = ((x - first + pitch / 2.0) / pitch).floor();
    if k <= 0.0 { 0 } else { (k as usize).min(n) }
}

/// The app under the pointer at `x`, for files held over the dock: one of
/// `n` apps `width` wide, each `pitch` after the last; None in the gaps and
/// past the ends.
pub(crate) fn app_at(x: f32, first: f32, pitch: f32, width: f32, n: usize) -> Option<usize> {
    if pitch <= 0.0 || x < first {
        return None;
    }
    let k = ((x - first) / pitch).floor() as usize;
    let into = x - first - k as f32 * pitch;
    (k < n && into <= width).then_some(k)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_missing_or_broken_file_means_the_defaults() {
        let dir = std::env::temp_dir().join(format!("wx-pins-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = dir.join("pins.json");
        assert_eq!(load(&p), defaults());
        assert_eq!(defaults()[0], "foot.desktop");
        assert!(defaults().contains(&"chromium-browser.desktop".to_string()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&p, "not json").unwrap();
        assert_eq!(load(&p), defaults());
        // Unpinning everything is kept, not mistaken for no file.
        save(&p, &[]).unwrap();
        assert!(load(&p).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pins_round_trip_and_odd_ids_are_dropped() {
        let dir = std::env::temp_dir().join(format!("wx-pins-rt-{}", std::process::id()));
        let p = dir.join("deeper/pins.json");
        let pins = v(&["org.wixzel.Files.desktop", "foot.desktop"]);
        save(&p, &pins).unwrap();
        assert_eq!(load(&p), pins);
        assert!(!p.with_extension("json.tmp").exists());
        assert_eq!(
            parse(
                r#"{"pins": ["a.desktop", "a.desktop", "../x.desktop", 3, ".desktop", "b.txt", "c.desktop"]}"#
            ),
            Some(v(&["a.desktop", "c.desktop"]))
        );
        assert_eq!(parse(r#"{"version": 1}"#), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pins_move_insert_and_come_off() {
        let p = v(&["a.desktop", "b.desktop", "c.desktop", "d.desktop"]);
        // b to the end, then back to the front.
        assert_eq!(
            reorder(&p, 1, 3),
            v(&["a.desktop", "c.desktop", "d.desktop", "b.desktop"])
        );
        assert_eq!(
            reorder(&p, 1, 0),
            v(&["b.desktop", "a.desktop", "c.desktop", "d.desktop"])
        );
        assert_eq!(reorder(&p, 1, 1), p);
        assert_eq!(reorder(&p, 9, 0), p);
        // Pinning one that's there moves it; past the end goes last.
        assert_eq!(
            insert(&p, "d.desktop", 0),
            v(&["d.desktop", "a.desktop", "b.desktop", "c.desktop"])
        );
        assert_eq!(insert(&p, "e.desktop", 99)[4], "e.desktop");
        let (rest, at) = remove(&p, "c.desktop");
        assert_eq!(rest, v(&["a.desktop", "b.desktop", "d.desktop"]));
        assert_eq!(at, Some(2));
        // Undo puts it back where it was.
        assert_eq!(insert(&rest, "c.desktop", 2), p);
        assert_eq!(remove(&p, "z.desktop").1, None);
    }

    #[test]
    fn hidden_pins_are_kept_at_the_end() {
        let all = v(&["a.desktop", "gone.desktop", "b.desktop"]);
        let shown = v(&["a.desktop", "b.desktop"]);
        assert_eq!(
            with_hidden(reorder(&shown, 1, 0), &shown, &all),
            v(&["b.desktop", "a.desktop", "gone.desktop"])
        );
        // Unpinned stays unpinned.
        assert_eq!(
            with_hidden(remove(&shown, "a.desktop").0, &shown, &all),
            v(&["b.desktop", "gone.desktop"])
        );
    }

    #[test]
    fn a_reorder_is_saved_with_the_hidden_pins() {
        let dir = std::env::temp_dir().join(format!("wx-pins-shown-{}", std::process::id()));
        let p = dir.join("pins.json");
        save(&p, &v(&["a.desktop", "gone.desktop", "b.desktop"])).unwrap();
        let shown = v(&["a.desktop", "b.desktop"]);
        save_shown(&p, &shown, reorder(&shown, 0, 1)).unwrap();
        assert_eq!(load(&p), v(&["b.desktop", "a.desktop", "gone.desktop"]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn items_from_home_name_a_desktop_file() {
        assert_eq!(from_item(&item("foot.desktop")), Some("foot.desktop"));
        assert_eq!(from_item("pin:../../x"), None);
        assert_eq!(from_item("file:/tmp/a"), None);
    }

    #[test]
    fn the_slot_under_the_pointer() {
        // Apps 48 wide, 8 apart, the first at 100.
        let (first, pitch) = (100.0, 56.0);
        assert_eq!(slot_at(0.0, first, pitch, 4), 0);
        assert_eq!(slot_at(110.0, first, pitch, 4), 0);
        // Past the middle of the first: after it.
        assert_eq!(slot_at(130.0, first, pitch, 4), 1);
        assert_eq!(slot_at(100.0 + 2.0 * 56.0 + 10.0, first, pitch, 4), 2);
        assert_eq!(slot_at(2000.0, first, pitch, 4), 4);
        assert_eq!(slot_at(500.0, first, 0.0, 4), 4);

        assert_eq!(app_at(99.0, first, pitch, 48.0, 4), None);
        assert_eq!(app_at(100.0, first, pitch, 48.0, 4), Some(0));
        assert_eq!(app_at(150.0, first, pitch, 48.0, 4), None);
        assert_eq!(app_at(160.0, first, pitch, 48.0, 4), Some(1));
        assert_eq!(
            app_at(100.0 + 4.0 * 56.0 + 1.0, first, pitch, 48.0, 4),
            None
        );
    }
}
