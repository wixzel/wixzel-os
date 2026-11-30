//! `wx-shell desktop`: apps, ~/Desktop and widgets on a grid (m4-toolkit.md,
//! "The desktop"). Where each thing sits is kept in
//! ~/.config/wixzel/desktop.json, a protected location no agent can see.
//!
//! Direction A, approved 2026-11-28, with arranging (approved the same day):
//! press and drag moves anything; edit mode (long press, or Edit desktop in
//! the menu) removes apps and widgets and resizes widgets a cell at a time;
//! the widget picker adds one by a click or a drag.
//!
//! Drag and drop (ADR-0018, `dnd` below): files dropped from other apps
//! land in ~/Desktop at the cell under the pointer; a file tile carried past
//! the screen's edge, or held still over a window, is dragged out to other
//! apps; a drag on empty space draws the rubber band, and Ctrl-click picks
//! tiles one by one.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    process::Command,
    rc::Rc,
    sync::mpsc::{Receiver, channel},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde_json::{Value, json};
use slint::{ComponentHandle, Model, ModelRc, SharedString, Timer, TimerMode, VecModel};

use crate::{
    AgentRow, DeskData, DesktopWindow, Icons, IconsLarge, PickerItem, Tile,
    desk_drop::{self, Landed},
    desktop_menu as menu,
};
use wx_platform::data::{self, Action, DragEvent, Kind, Payload};

/// One thing on the desktop, before it becomes a Slint tile.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// "app:Terminal", "widget:clock", "file:notes.txt"
    pub id: String,
    pub w: i32,
    pub h: i32,
}

/// A saved cell for an item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub col: i32,
    pub row: i32,
}

/// The apps v0 has, and the command that starts each.
const APPS: &[(&str, &str)] = &[("Terminal", "foot")];

/// Widgets on a new desktop: clock, agents and this device down the right.
const DEFAULT_WIDGETS: &[(&str, i32, i32)] = &[("clock", 3, 1), ("agents", 3, 2), ("device", 3, 2)];

fn widget_size(kind: &str) -> (i32, i32) {
    match kind {
        "clock" => (3, 1),
        _ => (3, 2),
    }
}

/// Places every item on a `cols` × `rows` grid. Saved cells are kept when
/// they fit and are free; everything else takes the first free space, column
/// by column from the top left. Returns the cells, and the ids that had no
/// saved cell (they get saved, so they stay put).
pub fn place(
    items: &[Item],
    saved: &HashMap<String, Cell>,
    cols: i32,
    rows: i32,
) -> (HashMap<String, Cell>, Vec<String>) {
    let mut taken = vec![false; (cols.max(0) * rows.max(0)) as usize];
    let mut out = HashMap::new();
    let mut fresh = Vec::new();
    let fits = |taken: &[bool], c: Cell, w: i32, h: i32| {
        c.col >= 0
            && c.row >= 0
            && c.col + w <= cols
            && c.row + h <= rows
            && (c.row..c.row + h)
                .all(|r| (c.col..c.col + w).all(|k| !taken[(r * cols + k) as usize]))
    };
    let take = |taken: &mut [bool], c: Cell, w: i32, h: i32| {
        for r in c.row..c.row + h {
            for k in c.col..c.col + w {
                taken[(r * cols + k) as usize] = true;
            }
        }
    };
    let mut later = Vec::new();
    for it in items {
        match saved.get(&it.id) {
            Some(&c) if fits(&taken, c, it.w, it.h) => {
                take(&mut taken, c, it.w, it.h);
                out.insert(it.id.clone(), c);
            }
            Some(_) => later.push((it, false)),
            None => later.push((it, true)),
        }
    }
    for (it, is_new) in later {
        let spot = (0..cols)
            .flat_map(|col| (0..rows).map(move |row| Cell { col, row }))
            .find(|&c| fits(&taken, c, it.w, it.h));
        if let Some(c) = spot {
            take(&mut taken, c, it.w, it.h);
            out.insert(it.id.clone(), c);
            if is_new {
                fresh.push(it.id.clone());
            }
        }
        // No room: it isn't shown until there is.
    }
    (out, fresh)
}

/// ~/Desktop.
pub(crate) fn desktop_dir() -> PathBuf {
    home().join("Desktop")
}

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

fn layout_path() -> PathBuf {
    home().join(".config/wixzel/desktop.json")
}

/// What desktop.json keeps: where each thing sits, the size of widgets that
/// were resized, and apps taken off the desktop.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    pub cells: HashMap<String, Cell>,
    pub sizes: HashMap<String, (i32, i32)>,
    pub hidden: Vec<String>,
    /// False before the first save: a new desktop gets the default widgets.
    pub exists: bool,
}

fn load_layout(path: &Path) -> Layout {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Layout::default();
    };
    let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    let mut out = Layout {
        exists: true,
        ..Layout::default()
    };
    for e in v["items"].as_array().into_iter().flatten() {
        let Some(id) = e["id"].as_str() else { continue };
        let num = |k: &str| e[k].as_i64().and_then(|n| i32::try_from(n).ok());
        if let (Some(col), Some(row)) = (num("col"), num("row")) {
            out.cells.insert(id.to_string(), Cell { col, row });
        }
        if let (Some(w), Some(h)) = (num("w"), num("h")) {
            out.sizes.insert(id.to_string(), (w, h));
        }
    }
    out.hidden = v["hidden"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|h| h.as_str().map(String::from))
        .collect();
    out
}

fn save_layout(path: &Path, l: &Layout) {
    let mut ids: Vec<&String> = l.cells.keys().collect();
    ids.sort();
    let items: Vec<Value> = ids
        .iter()
        .map(|id| {
            let c = l.cells[*id];
            match l.sizes.get(*id) {
                Some((w, h)) => json!({ "id": id, "col": c.col, "row": c.row, "w": w, "h": h }),
                None => json!({ "id": id, "col": c.col, "row": c.row }),
            }
        })
        .collect();
    let mut hidden = l.hidden.clone();
    hidden.sort();
    hidden.dedup();
    let text =
        serde_json::to_string_pretty(&json!({ "version": 1, "items": items, "hidden": hidden }))
            .unwrap_or_default();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, text + "\n").is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

/// The sizes a widget may be resized to, in cells.
fn size_ok(kind: &str, w: i32, h: i32) -> bool {
    match kind {
        "clock" => (2..=6).contains(&w) && (1..=2).contains(&h),
        _ => (2..=6).contains(&w) && (2..=4).contains(&h),
    }
}

/// Whether a `w` × `h` thing fits at (`col`, `row`) on a `cols` × `rows` grid
/// without covering any of `others` (col, row, w, h).
fn fits(
    others: &[(i32, i32, i32, i32)],
    col: i32,
    row: i32,
    w: i32,
    h: i32,
    cols: i32,
    rows: i32,
) -> bool {
    col >= 0
        && row >= 0
        && w > 0
        && h > 0
        && col + w <= cols
        && row + h <= rows
        && others
            .iter()
            .all(|&(c, r, ow, oh)| col + w <= c || c + ow <= col || row + h <= r || r + oh <= row)
}

/// The first free space for a `w` × `h` thing, column by column from the top left.
fn first_free(
    others: &[(i32, i32, i32, i32)],
    w: i32,
    h: i32,
    cols: i32,
    rows: i32,
) -> Option<Cell> {
    (0..cols)
        .flat_map(|col| (0..rows).map(move |row| Cell { col, row }))
        .find(|c| fits(others, c.col, c.row, w, h, cols, rows))
}

/// What's in ~/Desktop: visible names, sorted, folders marked.
pub(crate) fn desktop_files(dir: &Path) -> Vec<(String, bool)> {
    let mut out: Vec<(String, bool)> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(Result::ok)
                .filter_map(|e| {
                    let name = e.file_name().to_string_lossy().into_owned();
                    (!name.starts_with('.'))
                        .then(|| (name, e.file_type().is_ok_and(|t| t.is_dir())))
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort_by_key(|(n, _)| n.to_lowercase());
    out
}

/// The kind of a file, for its icon.
pub(crate) fn file_kind(name: &str, dir: bool) -> &'static str {
    if dir {
        return "folder";
    }
    let ext = name
        .rsplit_once('.')
        .map(|(_, e)| e.to_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "heic" => "image",
        "pdf" => "pdf",
        "txt" | "md" | "rtf" | "csv" | "json" | "log" => "text",
        "zip" | "tar" | "gz" | "xz" | "7z" => "zip",
        "mp3" | "flac" | "ogg" | "wav" | "m4a" => "music",
        _ => "file",
    }
}

struct State {
    ui: slint::Weak<DesktopWindow>,
    layout: PathBuf,
    desk: PathBuf,
    /// Everything shown last time (files, grid, desktop.json), to skip
    /// rebuilding when nothing changed.
    shown: (Vec<(String, bool)>, i32, i32, String),
    /// What each tile index opens, and its id in desktop.json.
    opens: Vec<Open>,
    ids: Vec<String>,
    /// The tiles on screen; changed in place while resizing.
    tiles: Rc<VecModel<Tile>>,
    /// A widget being dragged out of the picker: its tile index and id.
    pending: Option<(usize, String)>,
    /// A widget is being resized: don't rebuild under the pointer.
    resizing: bool,
    /// Rebuild on the next refresh even if nothing seems to have changed.
    dirty: bool,
    agents: Option<Receiver<Agents>>,
    agents_last: Agents,
    tick: u32,
    /// Photo thumbnails, decoded off the UI thread.
    thumbs: crate::thumbs::Thumbs,
    /// The picked tiles (Ctrl-click and the rubber band), one flag each.
    picked: Rc<VecModel<bool>>,
    /// What was picked when the band started with Ctrl held: it adds to it.
    band_base: Option<Vec<bool>>,
    /// Files dropped from elsewhere, being moved or copied in off the UI
    /// thread: the answer, and the cell each was dropped for.
    landing: Vec<Landing>,
}

/// A drop's files being put on the desktop: each one's outcome, once
/// they're all done, and the cells they were dropped for.
type Landing = (Receiver<Vec<Result<Landed, String>>>, Vec<Cell>, Dest);

/// Where files landed, for the toast: "the Desktop" and "on the Desktop",
/// or a folder's name and "in" it.
#[derive(Clone)]
struct Dest {
    to: String,
    on: String,
}

impl Dest {
    fn desktop() -> Dest {
        Dest {
            to: "the Desktop".into(),
            on: "on the Desktop".into(),
        }
    }

    fn folder(dir: &Path) -> Dest {
        let name = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        Dest {
            on: format!("in {name}"),
            to: name,
        }
    }
}

/// Move or copy `paths` into `dir` on a worker thread (see
/// [`desk_drop::land`]); the answer comes back on the receiver.
fn land_all(
    paths: Vec<PathBuf>,
    dir: PathBuf,
    copy: bool,
) -> Receiver<Vec<Result<Landed, String>>> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let done: Vec<Result<Landed, String>> = paths
            .iter()
            .map(|p| {
                desk_drop::land(p, &dir, copy).map_err(|e| {
                    let name = p.file_name().map(|n| n.to_string_lossy().into_owned());
                    format!("{}: {e}", name.unwrap_or_default())
                })
            })
            .collect();
        let _ = tx.send(done);
    });
    rx
}

/// What the toast's Undo puts back.
enum Undo {
    Trash(menu::Trashed),
    Drop(Vec<Landed>),
}

/// The widgets v0 offers: kind, title, what it shows, and its icon.
const WIDGETS: &[(&str, &str, &str)] = &[
    ("clock", "Clock", "The time and the date, large."),
    (
        "agents",
        "Agents",
        "What agents are doing now and what they just did.",
    ),
    (
        "device",
        "This device",
        "Storage, memory and the local model.",
    ),
    ("note", "Note", "A few lines to remember. Click to type."),
];

fn note_path() -> PathBuf {
    home().join(".config/wixzel/note.txt")
}

/// The other tiles' rectangles, for fit checks: everything but `skip`.
fn rects(model: &VecModel<Tile>, skip: usize) -> Vec<(i32, i32, i32, i32)> {
    (0..model.row_count())
        .filter(|&k| k != skip)
        .filter_map(|k| model.row_data(k))
        .map(|t| (t.col, t.row, t.w, t.h))
        .collect()
}

#[derive(Clone)]
enum Open {
    App(&'static str),
    Folder(PathBuf),
    File(PathBuf),
    Nothing,
}

#[derive(Clone, Default)]
struct Agents {
    working: String,
    detail: String,
    done: Vec<(String, u64)>,
}

pub fn run() -> crate::Result<()> {
    use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};
    let window = crate::layer::install()?;
    let ui = DesktopWindow::new()?;
    wx_exact_icons!(ui.global::<Icons>());
    ui.set_dark(crate::dark());
    let _theme = crate::theme::follow(ui.as_weak(), |u, dark| u.set_dark(dark));
    let st = Rc::new(std::cell::RefCell::new(State {
        ui: ui.as_weak(),
        layout: layout_path(),
        desk: desktop_dir(),
        shown: (Vec::new(), 0, 0, String::new()),
        opens: Vec::new(),
        ids: Vec::new(),
        tiles: Rc::new(VecModel::default()),
        pending: None,
        resizing: false,
        dirty: false,
        agents: None,
        agents_last: Agents::default(),
        tick: 0,
        thumbs: crate::thumbs::Thumbs::new(),
        picked: Rc::new(VecModel::default()),
        band_base: None,
        landing: Vec::new(),
    }));
    ui.set_picked(ModelRc::from(st.borrow().picked.clone()));

    ui.on_clicked({
        let (ui, st) = (ui.as_weak(), st.clone());
        move |i| {
            if let Some(u) = ui.upgrade() {
                u.set_selected(i);
            }
            unpick(&st.borrow());
        }
    });
    ui.on_background_clicked({
        let (ui, st) = (ui.as_weak(), st.clone());
        move || {
            if let Some(u) = ui.upgrade() {
                u.set_selected(-1);
            }
            unpick(&st.borrow());
        }
    });
    ui.on_opened({
        let st = st.clone();
        move |i| {
            let open = st
                .borrow()
                .opens
                .get(i as usize)
                .cloned()
                .unwrap_or(Open::Nothing);
            open_it(&open);
        }
    });

    // Right-click: the menu for what's under the pointer.
    let ctx: Rc<std::cell::RefCell<MenuCtx>> = Rc::default();
    ui.on_menu_requested({
        let (ui, st, ctx) = (ui.as_weak(), st.clone(), ctx.clone());
        move |i, x, y| {
            let Some(u) = ui.upgrade() else { return };
            let t = target_of(&st.borrow(), i);
            u.set_selected(i);
            let with = match &t {
                menu::Target::Path(p) => open_with_apps(p),
                _ => Vec::new(),
            };
            let can_paste = data::clipboard_kind() == Some(Kind::Files);
            let rows = menu::items(&u, &t, can_paste, &with);
            *ctx.borrow_mut() = MenuCtx {
                target: t,
                tile: i,
                at: (x, y),
                with,
            };
            if !rows.is_empty() {
                u.set_menu(ModelRc::new(VecModel::from(rows)));
                u.invoke_show_menu(x, y);
            }
        }
    });
    // The menu closes when the pointer leaves the desktop for a window, the
    // dock or the bar (m4-pi-issues R2.2): a click there never reaches us,
    // and the dock takes no keyboard, so losing focus alone missed it. A
    // short pause lets the pointer brush past an edge and come back.
    let leave = Rc::new(Timer::default());
    crate::layer::on_pointer({
        let (ui, leave) = (ui.as_weak(), leave.clone());
        move |on| {
            if on {
                leave.stop();
                return;
            }
            let ui = ui.clone();
            leave.start(
                TimerMode::SingleShot,
                Duration::from_millis(300),
                move || {
                    if let Some(u) = ui.upgrade() {
                        u.invoke_close_menu();
                    }
                },
            );
        }
    });
    let trashed: Rc<std::cell::RefCell<Option<Undo>>> = Rc::default();
    ui.on_menu_activated({
        let (ui, st, ctx, trashed) = (ui.as_weak(), st.clone(), ctx.clone(), trashed.clone());
        move |id| {
            let Some(u) = ui.upgrade() else { return };
            let c = ctx.borrow().clone();
            act(&u, &st, &trashed, &id, &c);
        }
    });
    // Keys on the selected tile, the same as its menu's rows (R2.67).
    ui.on_key_action({
        let (ui, st, trashed) = (ui.as_weak(), st.clone(), trashed.clone());
        move |id| {
            let Some(u) = ui.upgrade() else { return };
            let i = u.get_selected();
            // Ctrl+V pastes on the desktop, whatever is selected.
            let target = if id == "paste" {
                menu::Target::Desktop
            } else {
                target_of(&st.borrow(), i)
            };
            let on_tile = matches!(target, menu::Target::Path(_) | menu::Target::App(_));
            // Paste goes on the desktop; the rest need a tile.
            if id != "paste" && !on_tile {
                return;
            }
            if matches!(target, menu::Target::App(_)) && id != "open" {
                return;
            }
            let c = MenuCtx {
                target,
                tile: i,
                at: (-1.0, -1.0),
                with: Vec::new(),
            };
            act(&u, &st, &trashed, &id, &c);
        }
    });
    // Rename: the field under the icon was accepted.
    ui.on_rename_done({
        let (ui, st) = (ui.as_weak(), st.clone());
        move |i, name| {
            let Some(u) = ui.upgrade() else { return };
            u.set_renaming(-1);
            let target = target_of(&st.borrow(), i);
            if let menu::Target::Path(p) = target {
                rename(&u, &st, &p, &name);
            }
            refresh(&st);
        }
    });
    ui.on_toast_acted({
        let (st, trashed) = (st.clone(), trashed.clone());
        move || {
            match trashed.borrow_mut().take() {
                Some(Undo::Trash(gone)) => {
                    if let Err(e) = gone.undo() {
                        eprintln!("wx-shell: couldn't put it back: {e}");
                    }
                }
                Some(Undo::Drop(landed)) => {
                    // Last in, first back.
                    for l in landed.iter().rev() {
                        if let Err(e) = l.undo() {
                            eprintln!("wx-shell: couldn't put {} back: {e}", l.name());
                        }
                    }
                }
                None => {}
            }
            refresh(&st);
        }
    });

    arrange(&ui, &st);
    let _landing = dnd(&ui, &st, &trashed);

    // Files, the grid's size and the widgets: now, then every 2 s. The
    // clock's minute is checked at the same time, so one timer does it all.
    refresh(&st);
    let timer = Rc::new(Timer::default());
    {
        let st = st.clone();
        timer.start(TimerMode::Repeated, Duration::from_secs(2), move || {
            refresh(&st)
        });
    }

    ui.show()?;
    crate::layer::run(
        window,
        crate::layer::Placement {
            namespace: "wx-desktop",
            layer: Layer::Bottom,
            anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
            width: 0,
            height: 0,
            // Stop where the dock's reserve starts.
            exclusive_zone: 0,
            // The keyboard only when clicked, for the menu's arrows and Esc.
            keyboard: KeyboardInteractivity::OnDemand,
            input_height: 0,
        },
    )?;
    drop(timer);
    Ok(())
}

type Shared = Rc<std::cell::RefCell<State>>;

/// Moving, resizing, removing and adding things. Each change goes straight
/// into desktop.json and the desktop redraws from it.
fn arrange(ui: &DesktopWindow, st: &Shared) {
    ui.set_tiles(ModelRc::from(st.borrow().tiles.clone()));

    ui.on_can_place({
        let (ui, st) = (ui.as_weak(), st.clone());
        move |i, col, row, w, h| {
            let Some(u) = ui.upgrade() else { return false };
            let s = st.borrow();
            let Some(t) = s.tiles.row_data(i as usize) else {
                return false;
            };
            let resized = t.w != w || t.h != h;
            if resized && (t.kind != "widget" || !size_ok(&t.widget, w, h)) {
                return false;
            }
            fits(
                &rects(&s.tiles, i as usize),
                col,
                row,
                w,
                h,
                u.get_cols(),
                u.get_rows(),
            )
        }
    });
    ui.on_dropped({
        let (ui, st) = (ui.as_weak(), st.clone());
        move |i, col, row| {
            // Let go, so the rebuild below isn't held off.
            if let Some(u) = ui.upgrade() {
                u.set_moving(-1);
            }
            let mut s = st.borrow_mut();
            let i = i as usize;
            let id = match s.pending.take() {
                Some((k, id)) if k == i => id,
                _ => match s.ids.get(i) {
                    Some(id) => id.clone(),
                    None => return,
                },
            };
            // Put it there at once; the rebuild from desktop.json follows.
            if let Some(mut t) = s.tiles.row_data(i) {
                t.col = col;
                t.row = row;
                s.tiles.set_row_data(i, t);
            }
            let mut l = load_layout(&s.layout);
            l.cells.insert(id, Cell { col, row });
            save_layout(&s.layout, &l);
            s.dirty = true;
            drop(s);
            refresh(&st);
        }
    });
    ui.on_drag_cancelled({
        let st = st.clone();
        move |i| {
            let mut s = st.borrow_mut();
            // A widget carried out of the picker and let go nowhere free.
            if matches!(&s.pending, Some((k, _)) if *k == i as usize) {
                s.pending = None;
                s.tiles.remove(i as usize);
            }
        }
    });
    ui.on_resized({
        let st = st.clone();
        move |i, col, row, w, h| {
            let mut s = st.borrow_mut();
            if let Some(mut t) = s.tiles.row_data(i as usize) {
                (t.col, t.row, t.w, t.h) = (col, row, w, h);
                s.tiles.set_row_data(i as usize, t);
                s.resizing = true;
            }
        }
    });
    ui.on_resize_done({
        let st = st.clone();
        move |i| {
            let mut s = st.borrow_mut();
            if !std::mem::take(&mut s.resizing) {
                return;
            }
            let (Some(t), Some(id)) =
                (s.tiles.row_data(i as usize), s.ids.get(i as usize).cloned())
            else {
                return;
            };
            let mut l = load_layout(&s.layout);
            l.cells.insert(
                id.clone(),
                Cell {
                    col: t.col,
                    row: t.row,
                },
            );
            l.sizes.insert(id, (t.w, t.h));
            save_layout(&s.layout, &l);
            s.dirty = true;
            drop(s);
            refresh(&st);
        }
    });
    // Apps leave the desktop but stay in Home; widgets go.
    ui.on_removed({
        let (ui, st) = (ui.as_weak(), st.clone());
        move |i| {
            let mut s = st.borrow_mut();
            let Some(id) = s.ids.get(i as usize).cloned() else {
                return;
            };
            let mut l = load_layout(&s.layout);
            if id.starts_with("app:") {
                l.hidden.push(id);
            } else if id.starts_with("widget:") {
                l.cells.remove(&id);
                l.sizes.remove(&id);
            } else {
                return;
            }
            save_layout(&s.layout, &l);
            s.dirty = true;
            drop(s);
            if let Some(u) = ui.upgrade() {
                u.set_resizing(-1);
            }
            refresh(&st);
        }
    });
    ui.on_picker_picked({
        let (ui, st) = (ui.as_weak(), st.clone());
        move |kind| {
            let Some(u) = ui.upgrade() else { return };
            let mut s = st.borrow_mut();
            let (w, h) = widget_size(&kind);
            match first_free(
                &rects(&s.tiles, usize::MAX),
                w,
                h,
                u.get_cols(),
                u.get_rows(),
            ) {
                Some(c) => {
                    let mut l = load_layout(&s.layout);
                    l.cells.insert(format!("widget:{kind}"), c);
                    save_layout(&s.layout, &l);
                    s.dirty = true;
                    drop(s);
                    refresh(&st);
                }
                None => {
                    u.set_toast_text(
                        "There's no room for it. Move or remove something first.".into(),
                    );
                    u.set_toast_action("".into());
                    u.invoke_show_toast();
                }
            }
        }
    });
    ui.on_picker_new({
        let st = st.clone();
        move |kind| {
            let mut s = st.borrow_mut();
            let (w, h) = widget_size(&kind);
            s.tiles.push(Tile {
                kind: "widget".into(),
                widget: kind.clone(),
                w,
                h,
                ..Tile::default()
            });
            let i = s.tiles.row_count() - 1;
            s.pending = Some((i, format!("widget:{kind}")));
            i as i32
        }
    });
    ui.on_note_edited(|text| {
        let p = note_path();
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(e) = std::fs::write(&p, text.as_str()) {
            eprintln!("wx-shell: couldn't save the note: {e}");
        }
    });
}

/// Nothing picked.
fn unpick(s: &State) {
    let n = s.picked.row_count();
    if (0..n).any(|k| s.picked.row_data(k) == Some(true)) {
        s.picked.set_vec(vec![false; n]);
    }
}

/// The paths a drag out of the desktop carries, starting from tile `i`:
/// it and every picked file or folder (the one clicked counts too).
fn drag_paths(s: &State, ui: &DesktopWindow, i: usize) -> Vec<PathBuf> {
    let sel = ui.get_selected();
    let path = |k: usize| match s.opens.get(k) {
        Some(Open::File(p) | Open::Folder(p)) => Some(p.clone()),
        _ => None,
    };
    let mut out: Vec<PathBuf> = path(i).into_iter().collect();
    if out.is_empty() {
        return out;
    }
    for k in 0..s.opens.len() {
        let picked = s.picked.row_data(k) == Some(true) || k as i32 == sel;
        if k != i
            && picked
            && let Some(p) = path(k)
        {
            out.push(p);
        }
    }
    out
}

/// What a menu or a key acts on: the target, its tile (-1 for the desktop),
/// where the menu opened (negative for a key) and Open with's apps.
#[derive(Clone)]
struct MenuCtx {
    target: menu::Target,
    tile: i32,
    at: (f32, f32),
    with: Vec<wx_files::apps::App>,
}

impl Default for MenuCtx {
    fn default() -> Self {
        MenuCtx {
            target: menu::Target::Desktop,
            tile: -1,
            at: (-1.0, -1.0),
            with: Vec::new(),
        }
    }
}

/// What tile `i` is, for its menu (-1: the desktop itself).
fn target_of(s: &State, i: i32) -> menu::Target {
    if i < 0 {
        return menu::Target::Desktop;
    }
    match s.opens.get(i as usize) {
        Some(Open::App(cmd)) => menu::Target::App(cmd),
        Some(Open::Folder(p) | Open::File(p)) => menu::Target::Path(p.clone()),
        _ => menu::Target::Widget,
    }
}

/// The apps Open with offers for `p`, as Files offers them (a folder's
/// list leaves out Files, which Open already is).
fn open_with_apps(p: &Path) -> Vec<wx_files::apps::App> {
    use wx_files::apps;
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let dir = p.is_dir();
    let mut with = apps::apps_for(&apps::Dirs::from_env(), apps::mime(&name, dir));
    with.retain(|a| a.id != "org.wixzel.Files.desktop" || !dir);
    with.truncate(12);
    with
}

/// A toast with no Undo.
fn say(u: &DesktopWindow, text: &str) {
    u.set_toast_text(text.into());
    u.set_toast_action("".into());
    u.invoke_show_toast();
}

/// Do a menu row, or the key for it, on what `c` names.
fn act(
    u: &DesktopWindow,
    st: &Shared,
    undo: &Rc<std::cell::RefCell<Option<Undo>>>,
    id: &str,
    c: &MenuCtx,
) {
    let path = match &c.target {
        menu::Target::Path(p) => Some(p.clone()),
        _ => None,
    };
    match id {
        "edit" => {
            u.invoke_edit();
            return;
        }
        // The tile and the other picked ones, as Files puts them on the
        // clipboard; a cut is moved when it's pasted.
        "copy" | "cut" => {
            if c.tile >= 0 {
                let paths = drag_paths(&st.borrow(), u, c.tile as usize);
                if !paths.is_empty() {
                    data::copy(Payload::Files {
                        paths,
                        cut: id == "cut",
                    });
                }
            }
            return;
        }
        // Files from any app: at the cell the menu opened on, or the first
        // free one for Ctrl+V.
        "paste" => {
            let Some(Payload::Files { paths, cut }) = data::paste() else {
                return;
            };
            // On a folder: into it, with nothing placed on the grid.
            if let Some(dir) = path.filter(|p| p.is_dir()) {
                let paths: Vec<PathBuf> = paths
                    .into_iter()
                    .filter(|p| !(cut && p.parent() == Some(dir.as_path())))
                    .collect();
                if !paths.is_empty() {
                    let rx = land_all(paths, dir.clone(), !cut);
                    st.borrow_mut()
                        .landing
                        .push((rx, Vec::new(), Dest::folder(&dir)));
                }
                return;
            }
            let start = if c.at.0 >= 0.0 {
                desk_drop::drop_cell(c.at.0, c.at.1, grid(u), u.get_cols(), u.get_rows())
            } else {
                Cell { col: 0, row: 0 }
            };
            put(u, st, paths, start, !cut);
            return;
        }
        // A copy named "… 2", in the next free cell after the original.
        "duplicate" => {
            if let Some(p) = path {
                let t = st.borrow().tiles.row_data(c.tile.max(0) as usize);
                let start = t.map_or(Cell { col: 0, row: 0 }, |t| Cell {
                    col: t.col,
                    row: t.row,
                });
                put(u, st, vec![p], start, true);
            }
            return;
        }
        "rename" => {
            if path.is_some() {
                u.set_renaming(c.tile);
            }
            return;
        }
        _ => {}
    }
    if let (Some(n), Some(p)) = (id.strip_prefix("with:"), &path) {
        if let Some(app) = n.parse::<usize>().ok().and_then(|n| c.with.get(n))
            && let Err(e) = wx_files::apps::open_with(app, p)
        {
            say(u, &format!("{} didn't start: {e}", app.name));
        }
        return;
    }
    let desk = st.borrow().desk.clone();
    if let Some(gone) = menu::act(id, &c.target, &desk) {
        u.set_toast_text(format!("Moved {} to the Trash", gone.name()).into());
        u.set_toast_action("Undo".into());
        u.invoke_show_toast();
        u.set_selected(-1);
        *undo.borrow_mut() = Some(Undo::Trash(gone));
    }
    refresh(st);
}

/// Rename `p` to `name` (Files' rules: no taken name, no `/`), keeping its
/// place on the grid.
fn rename(u: &DesktopWindow, st: &Shared, p: &Path, name: &str) {
    let old = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if name == old {
        return;
    }
    match wx_files::ops::rename(p, name) {
        Ok(_) => {
            let mut s = st.borrow_mut();
            let mut l = load_layout(&s.layout);
            keep_cell(&mut l, &old, name);
            save_layout(&s.layout, &l);
            s.dirty = true;
        }
        Err(e) => say(u, &e.to_string()),
    }
}

/// A renamed file keeps its cell.
fn keep_cell(l: &mut Layout, old: &str, new: &str) {
    if let Some(c) = l.cells.remove(&format!("file:{old}")) {
        l.cells.insert(format!("file:{new}"), c);
    }
}

/// The grid's corner and cell size, for the drop and band maths.
fn grid(ui: &DesktopWindow) -> (f32, f32, f32, f32) {
    (
        ui.get_grid_x(),
        ui.get_grid_y(),
        ui.get_cell_w(),
        ui.get_cell_h(),
    )
}

/// Tile `i` goes out to other apps as a drag of its file (and the other
/// picked ones). The compositor has the pointer from here.
fn drag_out(ui: &DesktopWindow, st: &Shared, i: i32) {
    let paths = drag_paths(&st.borrow(), ui, i as usize);
    if paths.is_empty() {
        return;
    }
    ui.set_gone(true);
    // Back to its cell while it's away; the desktop shows what's left when
    // the drag ends.
    ui.set_moving(-1);
    data::start_drag(Payload::Files { paths, cut: false }, false);
}

/// Drag and drop and picking (ADR-0018). Returns the timer that picks up
/// files landing from a drop.
fn dnd(ui: &DesktopWindow, st: &Shared, undo: &Rc<std::cell::RefCell<Option<Undo>>>) -> Timer {
    ui.on_drag_out({
        let (ui, st) = (ui.as_weak(), st.clone());
        move |i| {
            if let Some(u) = ui.upgrade() {
                drag_out(&u, &st, i);
            }
        }
    });
    // Held still over a window: only Hyprland can say where windows are.
    ui.on_held_still({
        let (ui, st) = (ui.as_weak(), st.clone());
        move |i| {
            if let Some(u) = ui.upgrade()
                && desk_drop::window_under_pointer()
            {
                drag_out(&u, &st, i);
            }
        }
    });
    ui.on_toggled({
        let (ui, st) = (ui.as_weak(), st.clone());
        move |i| {
            let Some(u) = ui.upgrade() else { return };
            let s = st.borrow();
            let i = i as usize;
            if s.picked.row_count() < s.tiles.row_count() {
                s.picked.set_vec(vec![false; s.tiles.row_count()]);
            }
            // The one already clicked joins the picks.
            let sel = u.get_selected();
            if sel >= 0 && sel as usize != i {
                s.picked.set_row_data(sel as usize, true);
            }
            u.set_selected(-1);
            let now = s.picked.row_data(i).unwrap_or(false);
            s.picked.set_row_data(i, !now);
        }
    });
    ui.on_band_moved({
        let (ui, st) = (ui.as_weak(), st.clone());
        move |x0, y0, x1, y1, ctrl| {
            let Some(u) = ui.upgrade() else { return };
            let mut s = st.borrow_mut();
            let (ox, oy, cw, ch) = grid(&u);
            let band = desk_drop::band_rect(x0, y0, x1, y1);
            if !u.get_band() {
                u.set_band(true);
                u.set_selected(-1);
                let base: Vec<bool> = (0..s.picked.row_count())
                    .map(|k| s.picked.row_data(k) == Some(true))
                    .collect();
                s.band_base = ctrl.then_some(base);
            }
            u.set_band_x(band.0);
            u.set_band_y(band.1);
            u.set_band_w(band.2);
            u.set_band_h(band.3);
            // Icons are drawn 92 × 116 from their cell's corner (4 px in);
            // widgets aren't picked.
            let rects: Vec<Option<(f32, f32, f32, f32)>> = (0..s.tiles.row_count())
                .filter_map(|k| s.tiles.row_data(k))
                .map(|t| {
                    (t.kind != "widget").then_some({
                        (
                            ox + t.col as f32 * cw + 4.0,
                            oy + t.row as f32 * ch,
                            92.0,
                            116.0,
                        )
                    })
                })
                .collect();
            let mut hits = desk_drop::band_hits(band, &rects);
            if let Some(base) = &s.band_base {
                for (h, b) in hits.iter_mut().zip(base) {
                    *h |= *b;
                }
            }
            let now: Vec<bool> = (0..s.picked.row_count())
                .map(|k| s.picked.row_data(k) == Some(true))
                .collect();
            if now != hits {
                s.picked.set_vec(hits);
            }
        }
    });
    ui.on_band_done({
        let (ui, st) = (ui.as_weak(), st.clone());
        move || {
            if let Some(u) = ui.upgrade() {
                u.set_band(false);
            }
            st.borrow_mut().band_base = None;
        }
    });

    // Drags from other apps (and a tile coming back), over the desktop.
    data::on_drag({
        let (ui, st) = (ui.as_weak(), st.clone());
        move |e| {
            let Some(u) = ui.upgrade() else { return };
            let at = |x: f32, y: f32| {
                let c = desk_drop::drop_cell(x, y, grid(&u), u.get_cols(), u.get_rows());
                u.set_drop_col(c.col);
                u.set_drop_row(c.row);
            };
            match e {
                DragEvent::Enter { kind, x, y } => {
                    if kind == Kind::Files {
                        u.set_drop_in(1);
                        at(x, y);
                        // A copy as far as the source knows: the desktop
                        // moves or copies the files itself (by drive), so
                        // the source never deletes anything.
                        data::set_drop_action(Action::Copy);
                    } else {
                        data::set_drop_action(Action::None);
                    }
                }
                DragEvent::Motion { x, y } => {
                    if u.get_drop_in() > 0 {
                        at(x, y);
                    }
                }
                DragEvent::Leave => u.set_drop_in(0),
                DragEvent::Drop { payload, x, y, .. } => {
                    u.set_drop_in(0);
                    if let Payload::Files { paths, .. } = payload {
                        take_drop(&u, &st, paths, x, y);
                    }
                }
                // A drag out of here ended: show what's left.
                DragEvent::Done { .. } => {
                    st.borrow_mut().dirty = true;
                    refresh(&st);
                }
            }
        }
    });

    let t = Timer::default();
    let (ui, st, undo) = (ui.as_weak(), st.clone(), undo.clone());
    t.start(TimerMode::Repeated, Duration::from_millis(100), move || {
        let Some(u) = ui.upgrade() else { return };
        landed(&u, &st, &undo);
    });
    t
}

/// Files dropped at (`x`, `y`): they land from the cell under the pointer.
fn take_drop(ui: &DesktopWindow, st: &Shared, paths: Vec<PathBuf>, x: f32, y: f32) {
    let start = desk_drop::drop_cell(x, y, grid(ui), ui.get_cols(), ui.get_rows());
    put(ui, st, paths, start, false);
}

/// Put `paths` on the desktop from cell `start`. Tiles of ~/Desktop coming
/// back just move there, unless `copy` (Paste after Copy, Duplicate), when
/// they're copied under a new name; anything else is moved or copied in off
/// the UI thread, and `landed` places it.
fn put(ui: &DesktopWindow, st: &Shared, paths: Vec<PathBuf>, start: Cell, copy: bool) {
    let mut s = st.borrow_mut();
    let (cols, rows) = (ui.get_cols(), ui.get_rows());
    let desk = s.desk.clone();
    let ours = |p: &PathBuf| !copy && p.parent().is_some_and(|d| d == desk);
    // The dropped tiles' own cells are free for them.
    let own: HashSet<String> = paths
        .iter()
        .filter(|p| ours(p))
        .filter_map(|p| p.file_name())
        .map(|n| format!("file:{}", n.to_string_lossy()))
        .collect();
    let others: Vec<(i32, i32, i32, i32)> = (0..s.tiles.row_count())
        .filter(|&k| s.ids.get(k).is_none_or(|id| !own.contains(id)))
        .filter_map(|k| s.tiles.row_data(k))
        .map(|t| (t.col, t.row, t.w, t.h))
        .collect();
    let cells = desk_drop::land_cells(paths.len(), start, &others, cols, rows);
    let mut l = load_layout(&s.layout);
    let mut from_elsewhere = Vec::new();
    let mut their_cells = Vec::new();
    for (k, p) in paths.into_iter().enumerate() {
        let cell = cells.get(k).copied();
        if ours(&p) {
            if let (Some(c), Some(n)) = (cell, p.file_name()) {
                l.cells.insert(format!("file:{}", n.to_string_lossy()), c);
            }
        } else if let Some(c) = cell {
            from_elsewhere.push(p);
            their_cells.push(c);
        } else {
            // No room on the grid: it still goes into ~/Desktop.
            from_elsewhere.push(p);
            their_cells.push(Cell { col: -1, row: -1 });
        }
    }
    save_layout(&s.layout, &l);
    s.dirty = true;
    if !from_elsewhere.is_empty() {
        let rx = land_all(from_elsewhere, desk, copy);
        s.landing.push((rx, their_cells, Dest::desktop()));
    }
    drop(s);
    refresh(st);
}

/// Files from a drop have landed: put each at its cell, and say what
/// happened, with Undo.
fn landed(ui: &DesktopWindow, st: &Shared, undo: &Rc<std::cell::RefCell<Option<Undo>>>) {
    let mut s = st.borrow_mut();
    let mut answer = None;
    for (k, (rx, _, _)) in s.landing.iter().enumerate() {
        match rx.try_recv() {
            Ok(done) => answer = Some((k, done)),
            // Its thread ended without an answer.
            Err(std::sync::mpsc::TryRecvError::Disconnected) => answer = Some((k, Vec::new())),
            Err(std::sync::mpsc::TryRecvError::Empty) => continue,
        }
        break;
    }
    let Some((k, done)) = answer else { return };
    let (_, cells, into) = s.landing.remove(k);
    let mut l = load_layout(&s.layout);
    let mut ok = Vec::new();
    let mut failed = Vec::new();
    // A folder's files have no cells: they're not on the grid.
    let cells = cells
        .into_iter()
        .chain(std::iter::repeat(Cell { col: -1, row: -1 }));
    for (r, c) in done.into_iter().zip(cells) {
        match r {
            Ok(landed) => {
                if c.col >= 0 {
                    l.cells.insert(format!("file:{}", landed.name()), c);
                }
                ok.push(landed);
            }
            Err(e) => failed.push(e),
        }
    }
    save_layout(&s.layout, &l);
    s.dirty = true;
    drop(s);
    refresh(st);
    let text = match (&failed[..], &ok[..]) {
        ([e, ..], _) => format!("Couldn't put {e}"),
        ([], [one]) if one.moved => format!("Moved {} to {}", one.name(), into.to),
        ([], [one]) => format!("Copied {} to {}", one.name(), into.to),
        ([], all) if all.iter().all(|x| x.moved) => {
            format!("Moved {} items to {}", all.len(), into.to)
        }
        ([], all) if all.iter().all(|x| !x.moved) => {
            format!("Copied {} items to {}", all.len(), into.to)
        }
        ([], all) => format!("Put {} items {}", all.len(), into.on),
    };
    if !ok.is_empty() || !failed.is_empty() {
        ui.set_toast_text(text.into());
        ui.set_toast_action(if ok.is_empty() { "" } else { "Undo" }.into());
        ui.invoke_show_toast();
    }
    if !ok.is_empty() {
        *undo.borrow_mut() = Some(Undo::Drop(ok));
    }
}

fn open_it(open: &Open) {
    match open {
        Open::App(cmd) => crate::spawn(cmd),
        Open::Folder(p) => crate::apps::open_folder(p),
        Open::File(p) => {
            if Path::new("/usr/bin/xdg-open").is_file() {
                crate::spawn_args("xdg-open", &[&p.display().to_string()]);
            }
        }
        Open::Nothing => {}
    }
}

fn refresh(st: &Rc<std::cell::RefCell<State>>) {
    let mut s = st.borrow_mut();
    let Some(ui) = s.ui.upgrade() else { return };
    s.tick = s.tick.wrapping_add(1);

    // Agents: ask in the background every 10 s, show the answer when it's in.
    if let Some(Ok(a)) = s.agents.as_ref().map(Receiver::try_recv) {
        s.agents_last = a;
        s.agents = None;
    }
    if s.agents.is_none() && s.tick % 5 == 1 {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(read_agents());
        });
        s.agents = Some(rx);
    }
    ui.set_data(desk_data(&s.agents_last, &home()));
    // Thumbnails at the size the tile is drawn, for the scale now.
    if s.thumbs.set_scale(crate::layer::scale()) {
        s.dirty = true;
    }
    // A thumbnail came in: show it on the next rebuild (this one).
    if s.thumbs.collect() {
        s.dirty = true;
    }

    let (cols, rows) = (ui.get_cols(), ui.get_rows());
    // Not while something is held or resized: the tiles are under the pointer.
    // Nor while a name is being typed: the field would be rebuilt.
    if cols <= 0 || rows <= 0 || ui.get_moving() >= 0 || s.resizing || ui.get_renaming() >= 0 {
        return;
    }
    let files = desktop_files(&s.desk);
    let text = std::fs::read_to_string(&s.layout).unwrap_or_default();
    let key = (files.clone(), cols, rows, text);
    if key == s.shown && !s.dirty {
        return;
    }
    s.dirty = false;
    let loaded = load_layout(&s.layout);
    let mut saved = loaded.clone();
    let mut widgets: Vec<String> = saved
        .cells
        .keys()
        .filter(|k| k.starts_with("widget:"))
        .cloned()
        .collect();
    widgets.sort();

    // Widgets: the saved ones, or the defaults on a new desktop.
    let mut items: Vec<Item> = Vec::new();
    if !saved.exists {
        for (i, (kind, w, _)) in DEFAULT_WIDGETS.iter().enumerate() {
            let id = format!("widget:{kind}");
            // Down the right-hand side.
            let row = DEFAULT_WIDGETS[..i].iter().map(|d| d.2).sum::<i32>();
            saved.cells.insert(id.clone(), Cell { col: cols - w, row });
            widgets.push(id);
        }
        saved.exists = true;
    }
    for id in &widgets {
        let kind = id
            .trim_start_matches("widget:")
            .split('#')
            .next()
            .unwrap_or("");
        let (w, h) = saved
            .sizes
            .get(id)
            .copied()
            .filter(|&(w, h)| size_ok(kind, w, h))
            .unwrap_or_else(|| widget_size(kind));
        items.push(Item {
            id: id.clone(),
            w,
            h,
        });
    }
    for (name, _) in APPS {
        let id = format!("app:{name}");
        if !saved.hidden.contains(&id) {
            items.push(Item { id, w: 1, h: 1 });
        }
    }
    for (name, _) in &files {
        items.push(Item {
            id: format!("file:{name}"),
            w: 1,
            h: 1,
        });
    }
    let (cells, fresh) = place(&items, &saved.cells, cols, rows);

    // Save new arrivals, and forget files that are gone; keep saved places of
    // things that just don't fit right now.
    let present: HashSet<&str> = items.iter().map(|i| i.id.as_str()).collect();
    saved.cells.retain(|id, _| present.contains(id.as_str()));
    saved.sizes.retain(|id, _| present.contains(id.as_str()));
    for id in &fresh {
        saved.cells.insert(id.clone(), cells[id]);
    }
    if saved != loaded {
        save_layout(&s.layout, &saved);
    }

    // Frost's drawn icons (ADR-0016) for our apps and files, in colour; the
    // 64 px line set (ui/icons/size.sh) for anything without one.
    let icons = ui.global::<IconsLarge>();
    let drawn = ui.global::<Icons>();
    let mut tiles = Vec::new();
    let mut opens = Vec::new();
    let mut ids = Vec::new();
    let mut pictures = Vec::new();
    for it in &items {
        let Some(c) = cells.get(&it.id) else { continue };
        ids.push(it.id.clone());
        let (kind, rest) = it.id.split_once(':').unwrap_or(("", ""));
        let mut t = Tile {
            col: c.col,
            row: c.row,
            w: it.w,
            h: it.h,
            ..Tile::default()
        };
        let open = match kind {
            "widget" => {
                t.kind = "widget".into();
                t.widget = rest.split('#').next().unwrap_or("").into();
                Open::Nothing
            }
            "app" => {
                t.kind = "app".into();
                t.name = rest.into();
                match rest {
                    "Terminal" => {
                        t.own = true;
                        t.icon = drawn.get_app_terminal();
                    }
                    _ => {
                        t.ink = true;
                        t.icon = icons.get_terminal_window();
                    }
                }
                APPS.iter()
                    .find(|(n, _)| *n == rest)
                    .map_or(Open::Nothing, |(_, cmd)| Open::App(cmd))
            }
            _ => {
                let dir = files.iter().any(|(n, d)| n == rest && *d);
                let fk = file_kind(rest, dir);
                t.kind = if dir { "folder".into() } else { "file".into() };
                t.name = rest.into();
                t.own = true;
                t.icon = match fk {
                    "folder" => drawn.get_doc_folder(),
                    "image" => drawn.get_doc_image(),
                    "pdf" => drawn.get_doc_pdf(),
                    "text" => drawn.get_doc_text(),
                    "zip" => drawn.get_doc_zip(),
                    "music" => drawn.get_doc_music(),
                    _ => drawn.get_doc_file(),
                };
                let p = s.desk.join(rest);
                if !dir && crate::thumbs::readable(rest) {
                    pictures.push(p.clone());
                    if let Some(img) = s.thumbs.get(&p) {
                        t.kind = "photo".into();
                        t.thumb = img;
                    }
                }
                if dir { Open::Folder(p) } else { Open::File(p) }
            }
        };
        tiles.push(t);
        opens.push(open);
    }
    s.thumbs.keep_only(&pictures);
    ui.set_selected(-1);
    s.picked.set_vec(vec![false; tiles.len()]);
    s.tiles.set_vec(tiles);
    s.opens = opens;
    s.ids = ids;
    ui.set_picker_items(picker_items(&ui, &s.ids));
    // What was just saved counts as shown, so it isn't rebuilt twice.
    s.shown = (
        key.0,
        key.1,
        key.2,
        std::fs::read_to_string(&s.layout).unwrap_or_default(),
    );
}

/// The widget picker's cards, each marked when it's already on the desktop.
fn picker_items(ui: &DesktopWindow, ids: &[String]) -> ModelRc<PickerItem> {
    let icons = ui.global::<Icons>();
    let items: Vec<PickerItem> = WIDGETS
        .iter()
        .map(|(kind, title, about)| {
            let (w, h) = widget_size(kind);
            PickerItem {
                kind: (*kind).into(),
                title: (*title).into(),
                about: (*about).into(),
                w,
                h,
                icon: match *kind {
                    // Frost's drawn icons (ADR-0016), shown in colour.
                    "clock" => icons.get_mini_activity(),
                    "agents" => icons.get_mini_agent(),
                    "device" => icons.get_mini_drive(),
                    _ => icons.get_mini_text(),
                },
                on_desk: ids.iter().any(|i| i == &format!("widget:{kind}")),
            }
        })
        .collect();
    ModelRc::new(VecModel::from(items))
}

fn desk_data(a: &Agents, home: &Path) -> DeskData {
    let (clock, date) = clock();
    let (disk, disk_fill) = storage();
    let (mem, mem_fill, total) = memory();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let note_text =
        std::fs::read_to_string(home.join(".config/wixzel/note.txt")).unwrap_or_default();
    let note: Vec<SharedString> = note_text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .take(5)
        .map(|l| l.trim().into())
        .collect();
    DeskData {
        clock: clock.into(),
        date: date.into(),
        working: a.working.clone().into(),
        working_detail: a.detail.clone().into(),
        done: ModelRc::new(VecModel::from(
            a.done
                .iter()
                .take(3)
                .map(|(what, ts)| AgentRow {
                    what: what.into(),
                    when: ago(now, *ts).into(),
                })
                .collect::<Vec<_>>(),
        )),
        storage: disk.into(),
        storage_fill: disk_fill,
        memory: mem.into(),
        memory_fill: mem_fill,
        device: device_name(total).into(),
        model: SharedString::new(),
        note: ModelRc::new(VecModel::from(if note.is_empty() {
            vec!["Nothing here yet".into()]
        } else {
            note
        })),
        note_text: note_text.into(),
    }
}

/// "11:42" and "Friday, 27 November", from `date` (no time-zone library).
fn clock() -> (String, String) {
    let out = Command::new("date").arg("+%H:%M|%A, %-d %B").output();
    let text = out
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    match text.split_once('|') {
        Some((c, d)) => (c.to_string(), d.to_string()),
        None => (String::new(), String::new()),
    }
}

fn gb(bytes: u64) -> String {
    let g = bytes as f64 / 1e9;
    if g >= 10.0 {
        format!("{g:.0} GB")
    } else {
        format!("{g:.1} GB")
    }
}

/// Used and total on `/`.
fn storage() -> (String, f32) {
    match rustix::fs::statvfs("/") {
        Ok(v) => {
            let total = v.f_blocks * v.f_frsize;
            let free = v.f_bavail * v.f_frsize;
            let used = total.saturating_sub(free);
            let fill = if total > 0 {
                used as f32 / total as f32
            } else {
                0.0
            };
            (
                format!("{} of {}", gb(used).trim_end_matches(" GB"), gb(total)),
                fill,
            )
        }
        Err(_) => (String::new(), 0.0),
    }
}

/// Used and total memory, from /proc/meminfo; and the total in bytes.
fn memory() -> (String, f32, u64) {
    let text = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let kb = |key: &str| -> u64 {
        text.lines()
            .find(|l| l.starts_with(key))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|n| n.parse().ok())
            .unwrap_or(0)
            * 1024
    };
    let (total, avail) = (kb("MemTotal:"), kb("MemAvailable:"));
    let used = total.saturating_sub(avail);
    let fill = if total > 0 {
        used as f32 / total as f32
    } else {
        0.0
    };
    (
        format!("{} of {}", gb(used).trim_end_matches(" GB"), gb(total)),
        fill,
        total,
    )
}

/// "Pi 5 · 8 GB" on a Raspberry Pi; the memory alone elsewhere.
fn device_name(total: u64) -> String {
    let model = std::fs::read_to_string("/proc/device-tree/model").unwrap_or_default();
    let model = model.trim_end_matches('\0');
    let ram = format!("{} GB", ((total as f64) / 1e9).round());
    match model
        .strip_prefix("Raspberry Pi ")
        .and_then(|m| m.split_whitespace().next())
    {
        Some(n) => format!("Pi {n} · {ram}"),
        None => ram,
    }
}

pub(crate) fn ago(now: u64, ts: u64) -> String {
    let s = now.saturating_sub(ts);
    match s {
        0..=59 => "just now".into(),
        60..=3599 => format!("{} min ago", s / 60),
        3600..=86_399 => format!("{} h ago", s / 3600),
        _ => format!("{} d ago", s / 86_400),
    }
}

/// What agents are doing, from capd's timeline (`wx timeline --json`), in
/// the timeline's own words.
fn read_agents() -> Agents {
    let wx = crate::request::wx_path();
    let out = Command::new(wx).args(["timeline", "--json"]).output();
    let Ok(out) = out else {
        return Agents::default();
    };
    let v: Value = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
    let a = agents_from(&v);
    // And the agents started from the dock or a Terminal (Claude Code and
    // the like), which never reach the timeline (m4-pi-issues R2.58).
    with_sessions(a, &crate::agents::sessions().unwrap_or_default())
}

/// The card's agents with the running sessions added: one working or
/// waiting is shown when no request is, and finished ones join the list.
fn with_sessions(mut a: Agents, sessions: &[crate::agents::Session]) -> Agents {
    use crate::agents::State;
    if a.working.is_empty() {
        let live = sessions
            .iter()
            .filter(|s| matches!(s.state, State::Waiting | State::Working))
            .max_by_key(|s| (s.state == State::Waiting, s.started));
        if let Some(s) = live {
            a.working = s.shown_name().to_string();
            a.detail = match (s.state, s.task.is_empty()) {
                (State::Waiting, _) => "Waiting for you".to_string(),
                (_, false) => s.task.clone(),
                _ => "Working".to_string(),
            };
        }
    }
    for s in sessions.iter().filter(|s| s.state == State::Done) {
        let end = if s.ended > 0 { s.ended } else { s.last_output };
        if end > 0 {
            a.done
                .push((format!("{} finished", s.shown_name()), end / 1000));
        }
    }
    a.done.sort_by_key(|d| std::cmp::Reverse(d.1));
    a
}

fn agents_from(v: &Value) -> Agents {
    let mut a = Agents::default();
    if v["tampered"].as_bool() == Some(true) {
        return a;
    }
    let tasks = v["tasks"].as_array().cloned().unwrap_or_default();
    if let Some(t) = tasks.iter().rev().find(|t| t["state"] == "running") {
        a.working = t["request"]
            .as_str()
            .or(t["about"].as_str())
            .unwrap_or("")
            .to_string();
        a.detail = t["items"]
            .as_array()
            .and_then(|i| i.last())
            .and_then(|i| i["text"].as_str())
            .unwrap_or("Working")
            .to_string();
    }
    let mut done: Vec<(String, u64)> = tasks
        .iter()
        .flat_map(|t| t["items"].as_array().cloned().unwrap_or_default())
        .filter(|i| matches!(i["kind"].as_str(), Some("done" | "plan")))
        .filter_map(|i| {
            Some((
                i["text"].as_str()?.to_string(),
                i["until"].as_u64().or(i["ts"].as_u64())?,
            ))
        })
        .collect();
    done.sort_by_key(|d| std::cmp::Reverse(d.1));
    a.done = done;
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_renamed_file_keeps_its_cell() {
        let mut l = Layout::default();
        l.cells.insert("file:a.txt".into(), Cell { col: 3, row: 2 });
        l.cells.insert("file:b.txt".into(), Cell { col: 0, row: 0 });
        keep_cell(&mut l, "a.txt", "notes.txt");
        assert_eq!(
            l.cells.get("file:notes.txt"),
            Some(&Cell { col: 3, row: 2 })
        );
        assert!(!l.cells.contains_key("file:a.txt"));
        assert_eq!(l.cells.get("file:b.txt"), Some(&Cell { col: 0, row: 0 }));
    }

    fn item(id: &str, w: i32, h: i32) -> Item {
        Item {
            id: id.into(),
            w,
            h,
        }
    }

    #[test]
    fn saved_cells_are_kept_and_new_items_fill_the_first_free_space() {
        let items = [
            item("widget:clock", 3, 1),
            item("app:Terminal", 1, 1),
            item("file:a.txt", 1, 1),
            item("file:b.txt", 1, 1),
        ];
        let saved = HashMap::from([
            ("widget:clock".to_string(), Cell { col: 12, row: 0 }),
            ("app:Terminal".to_string(), Cell { col: 0, row: 0 }),
        ]);
        let (cells, fresh) = place(&items, &saved, 15, 6);
        assert_eq!(cells["widget:clock"], Cell { col: 12, row: 0 });
        assert_eq!(cells["app:Terminal"], Cell { col: 0, row: 0 });
        assert_eq!(
            cells["file:a.txt"],
            Cell { col: 0, row: 1 },
            "column by column from the top left"
        );
        assert_eq!(cells["file:b.txt"], Cell { col: 0, row: 2 });
        assert_eq!(
            fresh,
            vec!["file:a.txt".to_string(), "file:b.txt".to_string()]
        );
    }

    #[test]
    fn nothing_overlaps_and_a_cell_off_the_grid_moves_without_being_forgotten() {
        let items = [
            item("widget:agents", 3, 2),
            item("file:x", 1, 1),
            item("file:y", 1, 1),
        ];
        // y was saved inside the widget's space; x beyond a grid that shrank.
        let saved = HashMap::from([
            ("widget:agents".to_string(), Cell { col: 0, row: 0 }),
            ("file:x".to_string(), Cell { col: 20, row: 0 }),
            ("file:y".to_string(), Cell { col: 1, row: 1 }),
        ]);
        let (cells, fresh) = place(&items, &saved, 6, 3);
        let mut used = HashSet::new();
        for it in &items {
            let c = cells[&it.id];
            for r in c.row..c.row + it.h {
                for k in c.col..c.col + it.w {
                    assert!(k < 6 && r < 3, "{} off the grid", it.id);
                    assert!(used.insert((k, r)), "{} overlaps", it.id);
                }
            }
        }
        assert!(fresh.is_empty(), "moved, not new: their saved places stay");
    }

    #[test]
    fn a_full_grid_leaves_things_out_instead_of_overlapping() {
        let items = [item("widget:a", 2, 1), item("file:x", 1, 1)];
        let (cells, _) = place(&items, &HashMap::new(), 2, 1);
        assert!(cells.contains_key("widget:a"));
        assert!(!cells.contains_key("file:x"));
    }

    #[test]
    fn file_kinds_pick_their_icons() {
        assert_eq!(file_kind("march.PDF", false), "pdf");
        assert_eq!(file_kind("beach.jpg", false), "image");
        assert_eq!(file_kind("invoices", true), "folder");
        assert_eq!(file_kind("Makefile", false), "file");
    }

    #[test]
    fn agents_come_from_the_timeline_and_a_tampered_log_shows_nothing() {
        let v = json!({ "tampered": false, "tasks": [
            { "state": "ended", "items": [{ "kind": "done", "text": "Made notes.txt", "ts": 100, "until": 100 }] },
            { "state": "running", "request": "tidy my downloads", "items": [{ "kind": "done", "text": "Moved 3 files", "ts": 200, "until": 210 }] },
        ]});
        let a = agents_from(&v);
        assert_eq!(a.working, "tidy my downloads");
        assert_eq!(a.detail, "Moved 3 files");
        assert_eq!(a.done[0], ("Moved 3 files".to_string(), 210));
        let bad = agents_from(&json!({ "tampered": true, "tasks": v["tasks"] }));
        assert!(bad.working.is_empty() && bad.done.is_empty());
    }

    #[test]
    fn agents_started_outside_wx_do_show_too() {
        use crate::agents::{State, parse_sessions};
        let s = parse_sessions(&json!([
            { "name": "c1", "agent": "claude", "title": "Claude Code", "state": "working",
              "task": "fix the tests", "started": 5000 },
            { "name": "c2", "agent": "codex", "state": "done", "started": 1000, "ended": 300000 },
        ]));
        assert_eq!(s[0].state, State::Working);
        let a = with_sessions(Agents::default(), &s);
        assert_eq!(a.working, "Claude Code");
        assert_eq!(a.detail, "fix the tests");
        assert_eq!(a.done[0], ("codex finished".to_string(), 300));
        // A request through wx do stays the one shown.
        let busy = Agents {
            working: "tidy my downloads".into(),
            ..Agents::default()
        };
        assert_eq!(with_sessions(busy, &s).working, "tidy my downloads");
    }

    #[test]
    fn fits_refuses_overlaps_and_the_edge() {
        let others = [(0, 0, 3, 2), (5, 0, 1, 1)];
        assert!(fits(&others, 3, 0, 2, 2, 8, 4));
        assert!(!fits(&others, 2, 1, 1, 1, 8, 4), "inside the widget");
        assert!(!fits(&others, 4, 0, 2, 1, 8, 4), "over the icon");
        assert!(!fits(&others, 7, 0, 2, 1, 8, 4), "off the right edge");
        assert!(!fits(&others, -1, 0, 1, 1, 8, 4));
        assert_eq!(
            first_free(&others, 1, 1, 8, 4),
            Some(Cell { col: 0, row: 2 })
        );
        assert_eq!(first_free(&others, 9, 1, 8, 4), None);
    }

    #[test]
    fn widgets_resize_within_their_limits() {
        assert!(size_ok("clock", 2, 1) && size_ok("clock", 6, 2));
        assert!(!size_ok("clock", 1, 1) && !size_ok("clock", 3, 3));
        assert!(size_ok("note", 2, 2) && size_ok("note", 4, 4));
        assert!(!size_ok("note", 3, 1) && !size_ok("agents", 7, 2));
    }

    #[test]
    fn the_layout_keeps_cells_sizes_and_hidden_apps() {
        let p = std::env::temp_dir().join(format!("wx-desk-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&p);
        assert!(!load_layout(&p).exists, "no file: a new desktop");
        let mut l = Layout::default();
        l.cells
            .insert("widget:note".into(), Cell { col: 6, row: 0 });
        l.sizes.insert("widget:note".into(), (4, 3));
        l.cells.insert("file:a.txt".into(), Cell { col: 0, row: 1 });
        l.hidden.push("app:Terminal".into());
        save_layout(&p, &l);
        let back = load_layout(&p);
        assert!(back.exists);
        assert_eq!(back.cells, l.cells);
        assert_eq!(back.sizes, l.sizes);
        assert_eq!(back.hidden, l.hidden);
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn times_read_plainly() {
        assert_eq!(ago(1000, 1000), "just now");
        assert_eq!(ago(1000 + 120, 1000), "2 min ago");
        assert_eq!(ago(1000 + 7200, 1000), "2 h ago");
    }
}
