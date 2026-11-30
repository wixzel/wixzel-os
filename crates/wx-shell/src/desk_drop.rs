//! Drag and drop on the desktop (ADR-0018), the parts that don't need a
//! screen:
//! - files dropped from other apps land in ~/Desktop: moved from the same
//!   drive, copied from another (or when the drag asked for a copy), never
//!   over a file that's there ("name 2"), and each can be undone
//! - the cell under the pointer, and the cells several dropped files take
//! - which tiles the rubber band touches
//! - whether a window is under the pointer (a tile held still over a window
//!   is dragged out to it)

use std::{
    io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

use serde_json::Value;

use crate::desktop::Cell;

/// One file put on the desktop by a drop, kept for Undo.
#[derive(Clone, Debug, PartialEq)]
pub struct Landed {
    pub from: PathBuf,
    pub to: PathBuf,
    /// Moved (Undo moves it back) rather than copied (Undo removes the copy).
    pub moved: bool,
}

impl Landed {
    pub fn name(&self) -> String {
        self.to
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// Put things back as they were: a moved file goes home (unless
    /// something new took its place), a copy is removed.
    pub fn undo(&self) -> io::Result<()> {
        if self.moved {
            if exists(&self.from) {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "something else is there now",
                ));
            }
            move_to(&self.to, &self.from)
        } else {
            remove_tree(&self.to)
        }
    }
}

/// Exists, counting a broken link as there.
fn exists(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok()
}

/// A name in `dir` that isn't taken: `name`, else "base 2.ext", "base 3.ext"…
pub fn free_name(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !exists(&first) {
        return first;
    }
    let (base, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    (2..)
        .map(|n| dir.join(format!("{base} {n}{ext}")))
        .find(|p| !exists(p))
        .unwrap_or(first)
}

/// Whether `p` is on the same drive as `dir`.
pub fn same_drive(p: &Path, dir: &Path) -> bool {
    match (std::fs::symlink_metadata(p), std::fs::metadata(dir)) {
        (Ok(a), Ok(b)) => a.dev() == b.dev(),
        _ => false,
    }
}

/// `inner` is `outer` or inside it.
fn inside(inner: &Path, outer: &Path) -> bool {
    match (inner.canonicalize(), outer.canonicalize()) {
        (Ok(i), Ok(o)) => i.starts_with(o),
        _ => false,
    }
}

/// Rename without replacing anything (RENAME_NOREPLACE where the drive has
/// it, else a check first).
fn rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    match renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
        Ok(()) => Ok(()),
        Err(e) if e == rustix::io::Errno::INVAL || e == rustix::io::Errno::NOSYS => {
            if exists(to) {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "that name is taken",
                ));
            }
            std::fs::rename(from, to)
        }
        Err(e) => Err(e.into()),
    }
}

/// Move `from` to exactly `to`: a rename on one drive; across drives a copy,
/// then the original goes once the copy is whole.
fn move_to(from: &Path, to: &Path) -> io::Result<()> {
    match rename_noreplace(from, to) {
        Err(e) if e.raw_os_error() == Some(rustix::io::Errno::XDEV.raw_os_error()) => {
            if let Err(e) = copy_tree(from, to) {
                let _ = remove_tree(to);
                return Err(e);
            }
            remove_tree(from)
        }
        r => r,
    }
}

fn copy_tree(src: &Path, to: &Path) -> io::Result<()> {
    let meta = std::fs::symlink_metadata(src)?;
    if meta.file_type().is_symlink() {
        std::os::unix::fs::symlink(std::fs::read_link(src)?, to)
    } else if meta.is_dir() {
        std::fs::create_dir(to)?;
        for e in std::fs::read_dir(src)? {
            let e = e?;
            copy_tree(&e.path(), &to.join(e.file_name()))?;
        }
        std::fs::set_permissions(to, meta.permissions())
    } else {
        // create_new: never replaces a file that raced in.
        let mut out = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(to)?;
        io::copy(&mut std::fs::File::open(src)?, &mut out)?;
        std::fs::set_permissions(to, meta.permissions())
    }
}

fn remove_tree(p: &Path) -> io::Result<()> {
    match std::fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => std::fs::remove_dir_all(p),
        Ok(_) => std::fs::remove_file(p),
        Err(e) => Err(e),
    }
}

/// Put `src` into `dir` under a free name: moved when it's on the same
/// drive, copied when it's on another or `copy` is asked for. A folder
/// can't go into itself.
pub fn land(src: &Path, dir: &Path, copy: bool) -> io::Result<Landed> {
    let name = src
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no name"))?;
    if std::fs::symlink_metadata(src)?.is_dir() && inside(dir, src) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a folder can't go into itself",
        ));
    }
    let moved = !copy && same_drive(src, dir);
    loop {
        let to = free_name(dir, &name);
        let done = if moved {
            rename_noreplace(src, &to)
        } else {
            copy_tree(src, &to).inspect_err(|_| {
                let _ = remove_tree(&to);
            })
        };
        match done {
            Ok(()) => {
                return Ok(Landed {
                    from: src.to_path_buf(),
                    to,
                    moved,
                });
            }
            // Something took the name between the check and the move.
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
}

/// The cell under the pointer at (`x`, `y`): the grid starts at (`ox`,
/// `oy`), each cell is `cw` × `ch`, and the grid is `cols` × `rows`.
pub fn drop_cell(x: f32, y: f32, grid: (f32, f32, f32, f32), cols: i32, rows: i32) -> Cell {
    let (ox, oy, cw, ch) = grid;
    let at = |p: f32, o: f32, size: f32, n: i32| {
        if size <= 0.0 || n <= 0 {
            return 0;
        }
        (((p - o) / size).floor() as i32).clamp(0, n - 1)
    };
    Cell {
        col: at(x, ox, cw, cols),
        row: at(y, oy, ch, rows),
    }
}

/// The cells `n` dropped files take: the first at `start` if it's free,
/// then the free cells after it, down each column and on to the next, as
/// the grid fills; wrapping to the top left if it runs out. Fewer than `n`
/// when the grid is full. `others` are the tiles already there (col, row,
/// w, h).
pub fn land_cells(
    n: usize,
    start: Cell,
    others: &[(i32, i32, i32, i32)],
    cols: i32,
    rows: i32,
) -> Vec<Cell> {
    let mut taken: Vec<(i32, i32, i32, i32)> = others.to_vec();
    let mut out = Vec::new();
    if cols <= 0 || rows <= 0 {
        return out;
    }
    let total = cols * rows;
    let first = start.col.clamp(0, cols - 1) * rows + start.row.clamp(0, rows - 1);
    for k in 0..total {
        if out.len() == n {
            break;
        }
        let i = (first + k) % total;
        let c = Cell {
            col: i / rows,
            row: i % rows,
        };
        let free = taken.iter().all(|&(tc, tr, tw, th)| {
            c.col < tc || tc + tw <= c.col || c.row < tr || tr + th <= c.row
        });
        if free {
            taken.push((c.col, c.row, 1, 1));
            out.push(c);
        }
    }
    out
}

/// The rubber band from (x0, y0) to (x1, y1), either way round, as left,
/// top, width, height.
pub fn band_rect(x0: f32, y0: f32, x1: f32, y1: f32) -> (f32, f32, f32, f32) {
    (x0.min(x1), y0.min(y1), (x1 - x0).abs(), (y1 - y0).abs())
}

/// Which tiles the band touches. `tiles` are their rectangles (x, y, w, h),
/// None for those it can't pick (widgets).
pub fn band_hits(band: (f32, f32, f32, f32), tiles: &[Option<(f32, f32, f32, f32)>]) -> Vec<bool> {
    let (bx, by, bw, bh) = band;
    tiles
        .iter()
        .map(|t| {
            t.is_some_and(|(x, y, w, h)| bx < x + w && x < bx + bw && by < y + h && y < by + bh)
        })
        .collect()
}

/// Whether a window is under the screen point (`x`, `y`), from `hyprctl -j
/// clients` and `hyprctl -j monitors`: a mapped, shown window on a
/// workspace some monitor is showing.
pub fn window_under(clients: &str, monitors: &str, x: f64, y: f64) -> bool {
    let shown: Vec<i64> = serde_json::from_str::<Value>(monitors)
        .ok()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|m| m["activeWorkspace"]["id"].as_i64())
        .collect();
    let Ok(Value::Array(list)) = serde_json::from_str::<Value>(clients) else {
        return false;
    };
    list.iter().any(|c| {
        let num = |v: &Value, k: usize| v.get(k).and_then(Value::as_f64);
        let (Some(wx), Some(wy), Some(w), Some(h)) = (
            num(&c["at"], 0),
            num(&c["at"], 1),
            num(&c["size"], 0),
            num(&c["size"], 1),
        ) else {
            return false;
        };
        c["mapped"].as_bool() != Some(false)
            && c["hidden"].as_bool() != Some(true)
            && c["workspace"]["id"]
                .as_i64()
                .is_some_and(|id| shown.contains(&id))
            && x >= wx
            && x < wx + w
            && y >= wy
            && y < wy + h
    })
}

/// Whether a window is under the pointer now (Hyprland only; false
/// elsewhere).
pub fn window_under_pointer() -> bool {
    let run = |args: &[&str]| {
        std::process::Command::new("hyprctl")
            .args(args)
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
    };
    let (Some(pos), Some(clients), Some(monitors)) = (
        run(&["-j", "cursorpos"]),
        run(&["-j", "clients"]),
        run(&["-j", "monitors"]),
    ) else {
        return false;
    };
    let Ok(p) = serde_json::from_str::<Value>(&pos) else {
        return false;
    };
    match (p["x"].as_f64(), p["y"].as_f64()) {
        (Some(x), Some(y)) => window_under(&clients, &monitors, x, y),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("wx-desk-drop-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_drop_moves_on_one_drive_and_never_overwrites() {
        let d = tmp("move");
        let (src, desk) = (d.join("src"), d.join("Desktop"));
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&desk).unwrap();
        std::fs::write(src.join("plan.md"), "new").unwrap();
        std::fs::write(desk.join("plan.md"), "old").unwrap();
        let l = land(&src.join("plan.md"), &desk, false).unwrap();
        assert!(l.moved);
        assert_eq!(l.to, desk.join("plan 2.md"));
        assert_eq!(
            std::fs::read_to_string(desk.join("plan.md")).unwrap(),
            "old"
        );
        assert!(!src.join("plan.md").exists());
        // Undo moves it back.
        l.undo().unwrap();
        assert_eq!(std::fs::read_to_string(src.join("plan.md")).unwrap(), "new");
        assert!(!desk.join("plan 2.md").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_copy_keeps_the_original_and_undo_removes_only_the_copy() {
        let d = tmp("copy");
        let (src, desk) = (d.join("src"), d.join("Desktop"));
        std::fs::create_dir_all(src.join("photos/2026")).unwrap();
        std::fs::create_dir_all(&desk).unwrap();
        std::fs::write(src.join("photos/2026/a.jpg"), "jpg").unwrap();
        let l = land(&src.join("photos"), &desk, true).unwrap();
        assert!(!l.moved);
        assert_eq!(l.name(), "photos");
        assert_eq!(
            std::fs::read_to_string(desk.join("photos/2026/a.jpg")).unwrap(),
            "jpg"
        );
        assert!(src.join("photos/2026/a.jpg").exists());
        l.undo().unwrap();
        assert!(!desk.join("photos").exists());
        assert!(src.join("photos/2026/a.jpg").exists());
        // A folder can't go into itself.
        assert!(land(&src, &src.join("photos"), false).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn duplicating_on_the_desktop_copies_under_a_new_name() {
        // Duplicate, and Paste after Copy (m4-pi-issues R2.67).
        let d = tmp("dup");
        let desk = d.join("Desktop");
        std::fs::create_dir_all(desk.join("Plans")).unwrap();
        std::fs::write(desk.join("Plans/a.md"), "a").unwrap();
        std::fs::write(desk.join("notes.txt"), "n").unwrap();
        let f = land(&desk.join("notes.txt"), &desk, true).unwrap();
        assert_eq!(f.to, desk.join("notes 2.txt"));
        assert_eq!(
            std::fs::read_to_string(desk.join("notes.txt")).unwrap(),
            "n"
        );
        let p = land(&desk.join("Plans"), &desk, true).unwrap();
        assert_eq!(p.to, desk.join("Plans 2"));
        assert_eq!(
            std::fs::read_to_string(desk.join("Plans 2/a.md")).unwrap(),
            "a"
        );
        assert!(desk.join("Plans/a.md").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn undo_never_overwrites_what_came_back() {
        let d = tmp("undo");
        std::fs::write(d.join("a.txt"), "1").unwrap();
        std::fs::create_dir_all(d.join("Desktop")).unwrap();
        let l = land(&d.join("a.txt"), &d.join("Desktop"), false).unwrap();
        std::fs::write(d.join("a.txt"), "someone else's").unwrap();
        assert!(l.undo().is_err());
        assert!(d.join("Desktop/a.txt").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn free_names_count_up() {
        let d = tmp("names");
        assert_eq!(free_name(&d, "x.tar.gz"), d.join("x.tar.gz"));
        std::fs::write(d.join("x.tar.gz"), "").unwrap();
        assert_eq!(free_name(&d, "x.tar.gz"), d.join("x.tar 2.gz"));
        std::fs::write(d.join(".bashrc"), "").unwrap();
        assert_eq!(free_name(&d, ".bashrc"), d.join(".bashrc 2"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_drop_cell_is_under_the_pointer_and_on_the_grid() {
        let g = (50.0, 24.0, 100.0, 120.0);
        assert_eq!(drop_cell(55.0, 30.0, g, 10, 5), Cell { col: 0, row: 0 });
        assert_eq!(drop_cell(260.0, 280.0, g, 10, 5), Cell { col: 2, row: 2 });
        // Off the grid: the nearest cell on it.
        assert_eq!(drop_cell(-40.0, 9000.0, g, 10, 5), Cell { col: 0, row: 4 });
        assert_eq!(drop_cell(9000.0, 0.0, g, 10, 5), Cell { col: 9, row: 0 });
        assert_eq!(
            drop_cell(10.0, 10.0, (0.0, 0.0, 0.0, 120.0), 0, 0),
            Cell { col: 0, row: 0 }
        );
    }

    #[test]
    fn dropped_files_fill_free_cells_from_the_drop() {
        // A 3 × 3 grid: a file at (1, 1), a widget over column 2.
        let others = [(1, 1, 1, 1), (2, 0, 1, 3)];
        let cells = land_cells(3, Cell { col: 1, row: 0 }, &others, 3, 3);
        assert_eq!(
            cells,
            vec![
                Cell { col: 1, row: 0 },
                Cell { col: 1, row: 2 },
                // Column 2 is the widget's: round to the top left.
                Cell { col: 0, row: 0 },
            ]
        );
        // A full grid takes what fits.
        assert_eq!(
            land_cells(9, Cell { col: 0, row: 0 }, &others, 3, 3).len(),
            5
        );
        assert!(land_cells(1, Cell { col: 0, row: 0 }, &[], 0, 3).is_empty());
    }

    #[test]
    fn the_band_picks_what_it_touches() {
        let tiles = [
            Some((0.0, 0.0, 92.0, 116.0)),
            Some((100.0, 0.0, 92.0, 116.0)),
            None,
            Some((0.0, 120.0, 92.0, 116.0)),
        ];
        // Dragged up and to the left, over the first two.
        let band = band_rect(150.0, 50.0, 40.0, 10.0);
        assert_eq!(band, (40.0, 10.0, 110.0, 40.0));
        assert_eq!(band_hits(band, &tiles), vec![true, true, false, false]);
        // Just short of a tile's edge doesn't count.
        assert_eq!(
            band_hits(band_rect(93.0, 0.0, 99.0, 300.0), &tiles),
            vec![false, false, false, false]
        );
        assert_eq!(
            band_hits(band_rect(10.0, 110.0, 20.0, 130.0), &tiles),
            vec![true, false, false, true]
        );
    }

    #[test]
    fn a_window_is_under_the_pointer_only_on_a_shown_workspace() {
        let clients = r#"[
            {"at": [100, 50], "size": [800, 600], "mapped": true, "hidden": false, "workspace": {"id": 1}},
            {"at": [1000, 50], "size": [400, 400], "mapped": true, "hidden": false, "workspace": {"id": 2}},
            {"at": [0, 700], "size": [300, 100], "mapped": true, "hidden": true, "workspace": {"id": 1}}
        ]"#;
        let monitors = r#"[{"activeWorkspace": {"id": 1}}]"#;
        assert!(window_under(clients, monitors, 500.0, 300.0));
        assert!(!window_under(clients, monitors, 50.0, 300.0));
        // On a workspace no monitor shows, or minimised.
        assert!(!window_under(clients, monitors, 1100.0, 100.0));
        assert!(!window_under(clients, monitors, 10.0, 750.0));
        assert!(!window_under("not json", monitors, 500.0, 300.0));
    }
}
