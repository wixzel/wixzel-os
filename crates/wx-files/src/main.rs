//! wx-files: the Wixzel Files app (m4-gui-checklist.md §6, direction A).
//!
//! `wx-files [FOLDER | FILE | file://URI]` opens a window on a folder (Home
//! by default; for a file, its folder with it selected). Everything it does
//! to files is in the library (`ops`, `places`, `drives`, `apps`), tested
//! against a temporary folder; this file keeps the window up to date.

// Icons drawn from their SVG at the exact size shown (generated).
#[macro_use]
#[path = "../../../ui/icons/icons.rs"]
mod exact_icons;

// The Slint platform, shared with the shell and Settings (crates/wx-platform).
use wx_platform as window;

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
    sync::mpsc::{Receiver, channel},
    time::{Duration, SystemTime},
};

use slint::{ComponentHandle, Image, ModelRc, SharedString, Timer, TimerMode, VecModel};
use wx_files::{
    agent, apps,
    drives::{self, Drive},
    format,
    ops::{self, Entry, TrashItem, Trashed},
    places::{self, Kind},
};

slint::include_modules!();

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Where the window is.
#[derive(Clone, Debug, PartialEq, Eq)]
enum At {
    Folder(PathBuf),
    Recent,
    /// Every trash: the home one and each drive's.
    Trash,
}

/// What a toast's button does.
enum ToastAct {
    None,
    Undo(Trashed),
}

struct State {
    ui: slint::Weak<FilesWindow>,
    at: At,
    /// Everything in the folder, and what the search leaves (what's drawn).
    all: Vec<Entry>,
    shown: Vec<Entry>,
    /// In the Trash: what each entry in `all` is (found by its path).
    trash: Vec<TrashItem>,
    search: String,
    /// Copy or cut, waiting for Ctrl V: the path, and whether it was cut.
    clip: Option<(PathBuf, bool)>,
    /// The last thing moved to the Trash, for Ctrl Z.
    last_trash: Option<Trashed>,
    toast: ToastAct,
    dirs: apps::Dirs,
    drives: Vec<Drive>,
    offset: i64,
    /// The folder's modified time when it was last read, to spot changes.
    stamp: Option<SystemTime>,
    /// The right-clicked item and the apps its Open with… lists.
    menu_for: Option<PathBuf>,
    menu_apps: Vec<apps::App>,
    ejecting: Option<(String, Receiver<std::result::Result<(), String>>)>,
    dark: bool,
    /// The default agent's title for "Open in <agent>" (None: no default,
    /// or wx couldn't say), and the answer still on its way from wx.
    agent: Option<String>,
    agent_rx: Option<Receiver<Option<String>>>,
}

fn main() -> Result<()> {
    if std::env::args().nth(1).as_deref() == Some("--automount") {
        wx_files::drives::automount();
    }
    let start = std::env::args().nth(1).map(|a| arg_path(&a));
    let platform = window::install_reused()?;
    let ui = FilesWindow::new()?;
    wx_exact_icons!(ui.global::<Icons>());
    let dark = dark_now();
    ui.set_dark(dark);
    ui.set_list_view(view_saved());

    let st = Rc::new(RefCell::new(State {
        ui: ui.as_weak(),
        at: At::Folder(places::home()),
        all: Vec::new(),
        shown: Vec::new(),
        trash: Vec::new(),
        search: String::new(),
        clip: None,
        last_trash: None,
        toast: ToastAct::None,
        dirs: apps::Dirs::from_env(),
        drives: drives::mounted(),
        offset: format::local_offset(),
        stamp: None,
        menu_for: None,
        menu_apps: Vec::new(),
        ejecting: None,
        dark,
        agent: None,
        agent_rx: None,
    }));
    load_agent(&st);

    // Where to start: a folder, or a file's folder with the file selected.
    let mut select = None;
    if let Some(p) = start {
        if p.is_dir() {
            st.borrow_mut().at = At::Folder(p);
        } else if let Some(dir) = p.parent().filter(|d| d.is_dir()) {
            st.borrow_mut().at = At::Folder(dir.to_path_buf());
            select = p.file_name().map(|n| n.to_string_lossy().into_owned());
        }
    }
    sidebar(&st);
    load(&st, select.as_deref());
    wire(&ui, &st);

    // Every 1.5 s: the folder and the drives, for changes made elsewhere;
    // the theme every tick, as the dock does (500 ms there).
    let t = Timer::default();
    let s = st.clone();
    t.start(TimerMode::Repeated, Duration::from_millis(500), move || {
        tick(&s)
    });

    // Its own frame (Frost, ADR-0016): the corner buttons and moving by the
    // toolbar go to the compositor through the window.
    ui.global::<Frost>().set_on(window::frost_drawn());
    ui.on_window_drag(window::begin_move);
    ui.on_window_maximise(window::toggle_maximise);
    ui.on_window_minimise(window::minimise);
    ui.on_window_close(window::quit);
    {
        let weak = ui.as_weak();
        window::on_frame(move |(maximized, focused)| {
            if let Some(ui) = weak.upgrade() {
                ui.set_maximized(maximized);
                ui.set_focused(focused);
            }
        });
    }

    ui.show()?;
    window::run_window(
        platform,
        window::WindowSpec {
            title: "Files",
            app_id: "org.wixzel.Files",
            width: 1000,
            height: 640,
            min_width: 560,
            min_height: 360,
            own_frame: true,
        },
    )?;
    Ok(())
}

/// A path from the command line: a file:// URI or a path.
fn arg_path(a: &str) -> PathBuf {
    match a.strip_prefix("file://") {
        // file://host/path: only the local host is ours.
        Some(rest) => {
            let path = rest.find('/').map_or("", |i| &rest[i..]);
            PathBuf::from(ops::decode(path))
        }
        None => std::path::absolute(a).unwrap_or_else(|_| PathBuf::from(a)),
    }
}

fn config_dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| places::home().join(".config"))
        .join("wixzel")
}

/// The stored light or dark choice (m4-toolkit.md, "Light and dark");
/// `WX_THEME` overrides it.
fn dark_now() -> bool {
    if let Ok(t) = std::env::var("WX_THEME") {
        return t == "dark";
    }
    std::fs::read_to_string(config_dir().join("theme")).is_ok_and(|t| t.trim() == "dark")
}

/// Grid or list, as last left (`~/.config/wixzel/files-view`).
fn view_saved() -> bool {
    std::fs::read_to_string(config_dir().join("files-view")).is_ok_and(|t| t.trim() == "list")
}

fn save_view(list: bool) {
    let d = config_dir();
    let _ = std::fs::create_dir_all(&d);
    let tmp = d.join(".files-view.tmp");
    if std::fs::write(&tmp, if list { "list\n" } else { "grid\n" }).is_ok() {
        let _ = std::fs::rename(&tmp, d.join("files-view"));
    }
}

fn icons(ui: &FilesWindow) -> Icons<'_> {
    ui.global::<Icons>()
}

/// The drawn icon for a place, in colour (Frost, ADR-0016): the sidebar
/// and the drive bar.
fn place_icon(ui: &FilesWindow, k: Kind) -> Image {
    let i = icons(ui);
    match k {
        Kind::Home => i.get_mini_home(),
        Kind::Recent => i.get_mini_activity(),
        Kind::Downloads => i.get_mini_down(),
        Kind::Documents => i.get_mini_docs(),
        Kind::Pictures => i.get_mini_pics(),
        Kind::Desktop => i.get_mini_desktop(),
        Kind::Music => i.get_mini_music(),
        Kind::Videos => i.get_mini_video(),
        Kind::Device => i.get_mini_drive(),
        Kind::Drive => i.get_mini_usb(),
        Kind::Folder => i.get_doc_folder(),
        Kind::Trash => i.get_mini_bin(),
    }
}

/// The line glyph for a place, tinted: an empty folder's picture.
fn place_glyph(ui: &FilesWindow, k: Kind) -> Image {
    let i = icons(ui);
    match k {
        Kind::Home => i.get_house(),
        Kind::Recent => i.get_clock_counter_clockwise(),
        Kind::Downloads => i.get_download_simple(),
        Kind::Documents => i.get_file_text(),
        Kind::Pictures => i.get_image(),
        Kind::Desktop => i.get_desktop(),
        Kind::Music => i.get_music_notes(),
        Kind::Videos => i.get_file_video(),
        Kind::Device => i.get_hard_drive(),
        Kind::Drive => i.get_usb(),
        Kind::Folder => i.get_folder_simple(),
        Kind::Trash => i.get_trash(),
    }
}

/// What a file's icon shows, from its type.
#[derive(Clone, Copy)]
enum Glyph {
    Folder,
    Pdf,
    Zip,
    Picture,
    Music,
    Video,
    Text,
    Other,
}

fn glyph(e: &Entry) -> Glyph {
    if e.dir {
        return Glyph::Folder;
    }
    let m = apps::mime(&e.name, false);
    match m {
        "application/pdf" => Glyph::Pdf,
        "application/zip"
        | "application/gzip"
        | "application/x-xz"
        | "application/x-tar"
        | "application/x-7z-compressed" => Glyph::Zip,
        _ if m.starts_with("image/") => Glyph::Picture,
        _ if m.starts_with("audio/") => Glyph::Music,
        _ if m.starts_with("video/") => Glyph::Video,
        _ if m.starts_with("text/")
            || m == "application/json"
            || m == "application/xml"
            || m == "application/x-shellscript"
            || m.contains("document") =>
        {
            Glyph::Text
        }
        _ => Glyph::Other,
    }
}

/// A file's drawn icon (Frost, ADR-0016): folder, or a page with its type.
/// SVG, so the list's 22 px and the grid's 72 px both come out sharp.
fn file_icon(ui: &FilesWindow, e: &Entry) -> Image {
    let i = icons(ui);
    match glyph(e) {
        Glyph::Folder => i.get_doc_folder(),
        Glyph::Pdf => i.get_doc_pdf(),
        Glyph::Zip => i.get_doc_zip(),
        Glyph::Picture => i.get_doc_image(),
        Glyph::Music => i.get_doc_music(),
        Glyph::Video => i.get_doc_video(),
        Glyph::Text => i.get_doc_text(),
        Glyph::Other => i.get_doc_file(),
    }
}

/// The sidebar's rows, from the places and the drives mounted now.
fn sidebar(st: &Rc<RefCell<State>>) {
    let s = st.borrow();
    let Some(ui) = s.ui.upgrade() else { return };
    let rows: Vec<PlaceRow> = places::sidebar()
        .into_iter()
        .map(|(k, label, _)| PlaceRow {
            label: label.into(),
            icon: place_icon(&ui, k),
            eject: false,
        })
        .collect();
    ui.set_places(ModelRc::new(VecModel::from(rows)));
    let mut devs = vec![PlaceRow {
        label: "This Pi".into(),
        icon: place_icon(&ui, Kind::Device),
        eject: false,
    }];
    devs.extend(s.drives.iter().map(|d| PlaceRow {
        label: d.name.as_str().into(),
        icon: place_icon(&ui, Kind::Drive),
        eject: true,
    }));
    ui.set_devices(ModelRc::new(VecModel::from(devs)));
}

/// The folder `at` is in, if it's a folder.
fn folder(at: &At) -> Option<&Path> {
    match at {
        At::Folder(p) => Some(p),
        At::Recent | At::Trash => None,
    }
}

/// Read the place again and redraw it. Keeps the selection by name, or
/// selects `select`.
fn load(st: &Rc<RefCell<State>>, select: Option<&str>) {
    let keep = {
        let s = st.borrow();
        let Some(ui) = s.ui.upgrade() else { return };
        select.map(str::to_string).or_else(|| {
            usize::try_from(ui.get_selected())
                .ok()
                .and_then(|i| s.shown.get(i))
                .map(|e| e.name.clone())
        })
    };
    {
        let mut s = st.borrow_mut();
        let (all, stamp) = match s.at.clone() {
            At::Folder(p) => (
                ops::list(&p).unwrap_or_default(),
                std::fs::metadata(&p).and_then(|m| m.modified()).ok(),
            ),
            At::Recent => (places::recent(&places::home(), SystemTime::now(), 60), None),
            At::Trash => {
                let items = trash_items(&s.drives);
                let all: Vec<Entry> = items.iter().map(|t| t.entry.clone()).collect();
                s.trash = items;
                (all, trash_stamp(&s.drives))
            }
        };
        if s.at != At::Trash {
            s.trash.clear();
        }
        s.all = all;
        s.stamp = stamp;
    }
    filter(st, keep.as_deref());
    chrome(st);
}

/// Apply the search to what's loaded and draw the items.
fn filter(st: &Rc<RefCell<State>>, keep: Option<&str>) {
    let mut guard = st.borrow_mut();
    let s = &mut *guard;
    let Some(ui) = s.ui.upgrade() else { return };
    let q = s.search.trim().to_lowercase();
    s.shown = s
        .all
        .iter()
        .filter(|e| q.is_empty() || e.name.to_lowercase().contains(&q))
        .cloned()
        .collect();
    let now = SystemTime::now();
    let items: Vec<FileItem> = s
        .shown
        .iter()
        .map(|e| FileItem {
            name: e.name.as_str().into(),
            icon: file_icon(&ui, e),
            icon_large: file_icon(&ui, e),
            folder: e.dir,
            modified: format::modified(e.modified, now, s.offset).into(),
            size: if e.dir {
                format::items(e.items.unwrap_or(0)).into()
            } else {
                format::size(e.size).into()
            },
        })
        .collect();
    ui.set_items(ModelRc::new(VecModel::from(items)));
    let sel = keep
        .and_then(|n| s.shown.iter().position(|e| e.name == n))
        .map_or(-1, |i| i as i32);
    ui.set_selected(sel);
    let cut = match &s.clip {
        Some((p, true)) => s.shown.iter().position(|e| &e.path == p),
        _ => None,
    };
    ui.set_cut_item(cut.map_or(-1, |i| i as i32));

    // The empty state: the place's words, or no matches for the search.
    let kind = match &s.at {
        At::Recent => Kind::Recent,
        At::Trash => Kind::Trash,
        At::Folder(p) if drives::drive_of(p, &s.drives).is_some_and(|d| &d.mount == p) => {
            Kind::Drive
        }
        At::Folder(p) => places::kind_of(p),
    };
    let empty = if !s.shown.is_empty() {
        EmptyState::default()
    } else if !q.is_empty() {
        EmptyState {
            shown: true,
            icon: icons(&ui).get_magnifying_glass(),
            title: format!("No matches for {}", s.search.trim()).into(),
            line: "Try another word, or clear the search.".into(),
        }
    } else {
        let (title, line) = places::empty_words(kind);
        EmptyState {
            shown: true,
            icon: place_glyph(&ui, kind),
            title: title.into(),
            line: line.into(),
        }
    };
    ui.set_empty(empty);
}

/// The path, the sidebar's current row, the search's placeholder and the
/// drive bar, from where the window is.
fn chrome(st: &Rc<RefCell<State>>) {
    let s = st.borrow();
    let Some(ui) = s.ui.upgrade() else { return };
    let places = places::sidebar();
    let n_places = places.len() as i32;
    let (crumbs, current, drive) = match &s.at {
        At::Recent => (vec!["Recent".to_string()], 1, None),
        At::Trash => (
            vec!["Trash".to_string()],
            places
                .iter()
                .position(|(k, _, _)| *k == Kind::Trash)
                .map_or(-1, |i| i as i32),
            None,
        ),
        At::Folder(p) => {
            // The deepest root the folder is under names the start of the
            // path: a drive, Home, or This Pi.
            let home = places::home();
            let (root, root_name, row, drive) = if let Some((i, d)) = s
                .drives
                .iter()
                .enumerate()
                .filter(|(_, d)| p.starts_with(&d.mount))
                .max_by_key(|(_, d)| d.mount.components().count())
            {
                (
                    d.mount.clone(),
                    d.name.clone(),
                    n_places + 1 + i as i32,
                    Some(d.clone()),
                )
            } else if p.starts_with(&home) {
                (home.clone(), "Home".into(), 0, None)
            } else {
                (PathBuf::from("/"), "This Pi".into(), n_places, None)
            };
            let mut crumbs = vec![root_name];
            if let Ok(rest) = p.strip_prefix(&root) {
                crumbs.extend(
                    rest.components()
                        .map(|c| c.as_os_str().to_string_lossy().into_owned()),
                );
            }
            // A place in the sidebar that holds the folder wins over Home.
            let row = places
                .iter()
                .enumerate()
                .skip(2)
                .filter(|(_, (_, _, pp))| {
                    !pp.as_os_str().is_empty() && p.starts_with(pp) && *pp != home
                })
                .max_by_key(|(_, (_, _, pp))| pp.components().count())
                .map_or(row, |(i, _)| i as i32);
            // This Pi shows its own space too, without Eject.
            let pi = (drive.is_none() && row == n_places).then(|| Drive {
                name: "This Pi".into(),
                mount: PathBuf::from("/"),
                source: String::new(),
            });
            (crumbs, row, drive.or(pi))
        }
    };
    ui.set_folder_name(crumbs.last().cloned().unwrap_or_default().into());
    let model: Vec<SharedString> = crumbs.into_iter().map(SharedString::from).collect();
    ui.set_crumbs(ModelRc::new(VecModel::from(model)));
    ui.set_current(current);
    let bar = match drive {
        Some(d) => {
            let (free, total) = drives::space(&d.mount).unwrap_or((0, 0));
            DriveBar {
                shown: true,
                name: d.name.as_str().into(),
                icon: place_icon(
                    &ui,
                    if d.source.is_empty() {
                        Kind::Device
                    } else {
                        Kind::Drive
                    },
                ),
                used: if total > 0 {
                    1.0 - free as f32 / total as f32
                } else {
                    0.0
                },
                free_text: format::free_of(free, total).into(),
                can_eject: !d.source.is_empty(),
            }
        }
        None => DriveBar::default(),
    };
    ui.set_drive(bar);
    let n = s.all.len();
    ui.set_trash_bar(s.at == At::Trash && n > 0);
    ui.set_trash_text(
        if n == 1 {
            "1 item in the Trash".to_string()
        } else {
            format!("{n} items in the Trash")
        }
        .into(),
    );
}

/// Everything in every trash: Home's, then each drive's.
fn trash_items(drives: &[Drive]) -> Vec<TrashItem> {
    let tops: Vec<PathBuf> = drives.iter().map(|d| d.mount.clone()).collect();
    let mut v: Vec<TrashItem> = ops::trashes(&ops::home_trash(), &tops)
        .iter()
        .flat_map(|(t, top)| ops::list_trash(t, top.as_deref()))
        .collect();
    v.sort_by(|a, b| b.deleted.cmp(&a.deleted));
    v
}

/// The newest change to any trash's info folder, to spot things trashed or
/// restored elsewhere.
fn trash_stamp(drives: &[Drive]) -> Option<SystemTime> {
    let tops: Vec<PathBuf> = drives.iter().map(|d| d.mount.clone()).collect();
    ops::trashes(&ops::home_trash(), &tops)
        .iter()
        .filter_map(|(t, _)| {
            std::fs::metadata(t.join("info"))
                .and_then(|m| m.modified())
                .ok()
        })
        .max()
}

/// The trashed thing an entry in the Trash is.
fn trash_item(st: &Rc<RefCell<State>>, e: &Entry) -> Option<TrashItem> {
    st.borrow()
        .trash
        .iter()
        .find(|t| t.entry.path == e.path)
        .cloned()
}

/// The folder a path is in, named as the sidebar would ("Documents").
fn folder_label(p: &Path) -> String {
    let Some(dir) = p.parent() else {
        return String::new();
    };
    if dir == places::home() {
        return "Home".into();
    }
    dir.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "This Pi".into())
}

fn restore(st: &Rc<RefCell<State>>, e: &Entry) {
    let Some(t) = trash_item(st, e) else { return };
    match ops::restore(&t) {
        Ok(to) => {
            load(st, None);
            let name = to
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            toast(
                st,
                &format!("Put {name} back in {}", folder_label(&to)),
                ToastAct::None,
            );
        }
        Err(err) => toast(
            st,
            &format!("Couldn't put {} back: {err}", e.name),
            ToastAct::None,
        ),
    }
}

fn delete_forever(st: &Rc<RefCell<State>>, e: &Entry) {
    let Some(t) = trash_item(st, e) else { return };
    match ops::delete_forever(&t) {
        Ok(()) => {
            load(st, None);
            toast(st, &format!("Deleted {}", e.name), ToastAct::None);
        }
        Err(err) => toast(
            st,
            &format!("Couldn't delete {}: {err}", e.name),
            ToastAct::None,
        ),
    }
}

fn empty_trash(st: &Rc<RefCell<State>>) {
    let tops: Vec<PathBuf> = st.borrow().drives.iter().map(|d| d.mount.clone()).collect();
    let failed: usize = ops::trashes(&ops::home_trash(), &tops)
        .iter()
        .map(|(t, _)| ops::empty_trash(t))
        .sum();
    st.borrow_mut().last_trash = None;
    load(st, None);
    match failed {
        0 => toast(st, "Emptied the Trash", ToastAct::None),
        1 => toast(
            st,
            "Emptied the Trash, but 1 item couldn't be deleted",
            ToastAct::None,
        ),
        n => toast(
            st,
            &format!("Emptied the Trash, but {n} items couldn't be deleted"),
            ToastAct::None,
        ),
    }
}

/// Go to a place: clears the search and the selection.
fn go(st: &Rc<RefCell<State>>, at: At, select: Option<&str>) {
    {
        let mut s = st.borrow_mut();
        s.at = at;
        s.search.clear();
        if let Some(ui) = s.ui.upgrade() {
            ui.set_search("".into());
            ui.set_renaming(-1);
            ui.set_selected(-1);
        }
    }
    load(st, select);
}

fn toast(st: &Rc<RefCell<State>>, text: &str, act: ToastAct) {
    let mut s = st.borrow_mut();
    let Some(ui) = s.ui.upgrade() else { return };
    ui.set_toast_text(text.into());
    ui.set_toast_action(match act {
        ToastAct::Undo(_) => "Undo".into(),
        ToastAct::None => "".into(),
    });
    s.toast = act;
    ui.invoke_show_toast();
}

/// The selected item.
fn selected(st: &Rc<RefCell<State>>) -> Option<Entry> {
    let s = st.borrow();
    let ui = s.ui.upgrade()?;
    usize::try_from(ui.get_selected())
        .ok()
        .and_then(|i| s.shown.get(i).cloned())
}

fn open(st: &Rc<RefCell<State>>, e: &Entry) {
    if e.dir {
        go(st, At::Folder(e.path.clone()), None);
        return;
    }
    let r = apps::open(&st.borrow().dirs, &e.path);
    if let Err(why) = r {
        toast(st, &why, ToastAct::None);
    }
}

fn trash(st: &Rc<RefCell<State>>, e: &Entry) {
    let when = format::iso(SystemTime::now(), st.borrow().offset);
    match ops::trash(&e.path, &ops::home_trash(), &when) {
        Ok(t) => {
            st.borrow_mut().last_trash = Some(t.clone());
            load(st, None);
            toast(
                st,
                &format!("Moved {} to the Trash", t.name()),
                ToastAct::Undo(t),
            );
        }
        Err(err) => toast(
            st,
            &format!("Couldn't move {} to the Trash: {err}", e.name),
            ToastAct::None,
        ),
    }
}

fn undo(st: &Rc<RefCell<State>>) {
    let t = st.borrow_mut().last_trash.take();
    let Some(t) = t else { return };
    match t.undo() {
        Ok(()) => {
            let name = t.name();
            let back_here = t.from.parent().map(Path::to_path_buf);
            if folder(&st.borrow().at).map(Path::to_path_buf) == back_here {
                load(st, Some(&name));
            } else {
                load(st, None);
            }
        }
        Err(e) => toast(st, &format!("Couldn't put it back: {e}"), ToastAct::None),
    }
}

fn paste(st: &Rc<RefCell<State>>) {
    let (clip, dir) = {
        let s = st.borrow();
        (s.clip.clone(), folder(&s.at).map(Path::to_path_buf))
    };
    let Some((src, cut)) = clip else { return };
    let Some(dir) = dir else {
        toast(st, "Open a folder to paste into", ToastAct::None);
        return;
    };
    let r = if cut {
        ops::move_into(&src, &dir)
    } else {
        ops::copy_into(&src, &dir)
    };
    match r {
        Ok(to) => {
            if cut {
                st.borrow_mut().clip = None;
            }
            let name = to.file_name().map(|n| n.to_string_lossy().into_owned());
            load(st, name.as_deref());
        }
        Err(e) => toast(st, &format!("Couldn't paste: {e}"), ToastAct::None),
    }
}

fn command(st: &Rc<RefCell<State>>, cmd: &str) {
    let sel = selected(st);
    if st.borrow().at == At::Trash {
        // In the Trash: Open, Restore, Delete permanently and Empty; nothing
        // is renamed, copied or pasted here.
        match (cmd, sel) {
            ("open", Some(e)) => open(st, &e),
            ("restore", Some(e)) => restore(st, &e),
            ("trash", Some(e)) => delete_forever(st, &e),
            ("empty", _) => empty_trash(st),
            _ => {}
        }
        return;
    }
    match (cmd, sel) {
        ("open", Some(e)) => open(st, &e),
        ("trash", Some(e)) => trash(st, &e),
        ("rename", Some(_)) => {
            if let Some(ui) = st.borrow().ui.upgrade() {
                ui.set_renaming(ui.get_selected());
            }
        }
        ("copy", Some(e)) => {
            st.borrow_mut().clip = Some((e.path, false));
            filter(st, Some(&e.name));
        }
        ("cut", Some(e)) => {
            st.borrow_mut().clip = Some((e.path, true));
            filter(st, Some(&e.name));
        }
        ("paste", _) => paste(st),
        ("new-folder", _) => new_folder(st),
        ("undo", _) => undo(st),
        ("up", _) => {
            let at = st.borrow().at.clone();
            if let At::Folder(p) = at {
                // Up stops at the root the path starts from.
                let home = places::home();
                let stop = p == home
                    || p == Path::new("/")
                    || st.borrow().drives.iter().any(|d| d.mount == p);
                if let (false, Some(parent)) = (stop, p.parent()) {
                    let name = p.file_name().map(|n| n.to_string_lossy().into_owned());
                    go(st, At::Folder(parent.to_path_buf()), name.as_deref());
                }
            }
        }
        _ => {}
    }
}

/// The right-click menu for an item (approved: Open, Open with…, then
/// Rename, Copy, Cut, then Move to Trash in red).
fn menu(st: &Rc<RefCell<State>>, e: &Entry) -> Vec<MenuItem> {
    if st.borrow().at == At::Trash {
        return trash_menu(st);
    }
    let mut s = st.borrow_mut();
    let Some(ui) = s.ui.upgrade() else {
        return Vec::new();
    };
    let i = icons(&ui);
    let row = |id: &str, label: &str, icon: Image, shortcut: &str| MenuItem {
        kind: MenuKind::Action,
        id: id.into(),
        label: label.into(),
        icon,
        shortcut: shortcut.into(),
        ..Default::default()
    };
    let sep = || MenuItem {
        kind: MenuKind::Separator,
        ..Default::default()
    };
    let m = apps::mime(&e.name, e.dir);
    let mut with = apps::apps_for(&s.dirs, m);
    with.retain(|a| a.id != "org.wixzel.Files.desktop" || !e.dir);
    with.truncate(12);
    let mut leaves: Vec<MenuLeaf> = with
        .iter()
        .enumerate()
        .map(|(n, a)| MenuLeaf {
            kind: MenuKind::Action,
            id: format!("with:{n}").into(),
            label: a.name.as_str().into(),
            icon: i.get_app_window(),
            ..Default::default()
        })
        .collect();
    if e.dir && on_path("foot") {
        leaves.push(MenuLeaf {
            kind: MenuKind::Action,
            id: "with:terminal".into(),
            label: "Terminal".into(),
            icon: i.get_terminal_window(),
            ..Default::default()
        });
    }
    if leaves.is_empty() {
        leaves.push(MenuLeaf {
            kind: MenuKind::Action,
            id: "with:none".into(),
            label: "No other apps yet".into(),
            disabled: true,
            ..Default::default()
        });
    }
    s.menu_apps = with;
    s.menu_for = Some(e.path.clone());
    // A folder: the default agent first, in the menu's own-actions group.
    let mut items = Vec::new();
    if e.dir && on_path("wx") {
        items.push(agent_row(&i, s.agent.as_deref()));
        items.push(sep());
    }
    items.extend([
        row("open", "Open", i.get_arrow_square_out(), ""),
        MenuItem {
            kind: MenuKind::Submenu,
            children: ModelRc::new(VecModel::from(leaves)),
            ..row("with", "Open with…", i.get_app_window(), "")
        },
        sep(),
        row("rename", "Rename", i.get_pencil_simple(), "F2"),
        row("copy", "Copy", i.get_copy(), "Ctrl C"),
        row("cut", "Cut", i.get_scissors(), "Ctrl X"),
        sep(),
        MenuItem {
            destructive: true,
            ..row("trash", "Move to Trash", i.get_trash(), "Del")
        },
    ]);
    items
}

/// "Open in <default agent>", with Super A's hint: one of Wixzel's own
/// actions on what was right-clicked, so it's drawn with them (`ai`).
fn agent_row(i: &Icons<'_>, title: Option<&str>) -> MenuItem {
    MenuItem {
        kind: MenuKind::Action,
        id: agent::MENU_ID.into(),
        label: agent::open_label(title).into(),
        icon: i.get_robot(),
        shortcut: agent::SHORTCUT.into(),
        ai: true,
        ..Default::default()
    }
}

/// Asks wx for the default agent's name on a worker thread; the tick picks
/// up the answer. At start, and again each time a menu opens, for the next
/// one (the default can change in Settings or the picker meanwhile).
fn load_agent(st: &Rc<RefCell<State>>) {
    if st.borrow().agent_rx.is_some() || !on_path("wx") {
        return;
    }
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let _ = tx.send(agent::load_default_title());
    });
    st.borrow_mut().agent_rx = Some(rx);
}

/// The right-click menu for something in the Trash: Restore, Open, then
/// Delete permanently in red (no asking first, as with Move to Trash).
fn trash_menu(st: &Rc<RefCell<State>>) -> Vec<MenuItem> {
    let mut s = st.borrow_mut();
    let Some(ui) = s.ui.upgrade() else {
        return Vec::new();
    };
    let i = icons(&ui);
    let row = |id: &str, label: &str, icon: Image, shortcut: &str| MenuItem {
        kind: MenuKind::Action,
        id: id.into(),
        label: label.into(),
        icon,
        shortcut: shortcut.into(),
        ..Default::default()
    };
    s.menu_apps = Vec::new();
    s.menu_for = None;
    vec![
        row("restore", "Restore", i.get_arrow_counter_clockwise(), ""),
        row("open", "Open", i.get_arrow_square_out(), ""),
        MenuItem {
            kind: MenuKind::Separator,
            ..Default::default()
        },
        MenuItem {
            destructive: true,
            ..row("trash", "Delete permanently", i.get_x(), "Del")
        },
    ]
}

/// The right-click menu for the folder itself, on empty space: Paste (what
/// Copy or Cut picked up), New folder, then Open in Terminal. Recent isn't a
/// folder, so it has none.
fn folder_menu(st: &Rc<RefCell<State>>) -> Vec<MenuItem> {
    let mut s = st.borrow_mut();
    let Some(ui) = s.ui.upgrade() else {
        return Vec::new();
    };
    if s.at == At::Trash {
        if s.all.is_empty() {
            return Vec::new();
        }
        return vec![MenuItem {
            kind: MenuKind::Action,
            id: "empty".into(),
            label: "Empty Trash".into(),
            icon: icons(&ui).get_trash(),
            destructive: true,
            ..Default::default()
        }];
    }
    let At::Folder(dir) = s.at.clone() else {
        return Vec::new();
    };
    let i = icons(&ui);
    let row = |id: &str, label: &str, icon: Image, shortcut: &str| MenuItem {
        kind: MenuKind::Action,
        id: id.into(),
        label: label.into(),
        icon,
        shortcut: shortcut.into(),
        ..Default::default()
    };
    let mut items = Vec::new();
    if on_path("wx") {
        items.push(agent_row(&i, s.agent.as_deref()));
        items.push(MenuItem {
            kind: MenuKind::Separator,
            ..Default::default()
        });
    }
    items.extend([
        MenuItem {
            disabled: s.clip.is_none(),
            ..row("paste", "Paste", i.get_clipboard_text(), "Ctrl V")
        },
        row(
            "new-folder",
            "New folder",
            i.get_folder_plus(),
            "Ctrl Shift N",
        ),
    ]);
    if on_path("foot") {
        items.push(MenuItem {
            kind: MenuKind::Separator,
            ..Default::default()
        });
        items.push(row(
            "with:terminal",
            "Open in Terminal",
            i.get_terminal_window(),
            "",
        ));
    }
    s.menu_apps = Vec::new();
    s.menu_for = Some(dir);
    items
}

/// Makes "New folder" (or "New folder 2"…) here, selects it and starts
/// renaming it.
fn new_folder(st: &Rc<RefCell<State>>) {
    let At::Folder(dir) = st.borrow().at.clone() else {
        return;
    };
    let path = ops::free_name(&dir, "New folder");
    match std::fs::create_dir(&path) {
        Ok(()) => {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
            load(st, name.as_deref());
            if let Some(ui) = st.borrow().ui.upgrade() {
                ui.set_renaming(ui.get_selected());
            }
        }
        Err(e) => toast(st, &format!("Couldn't make a folder: {e}"), ToastAct::None),
    }
}

fn on_path(cmd: &str) -> bool {
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).any(|d| d.join(cmd).is_file()))
        .unwrap_or(false)
}

fn menu_activated(st: &Rc<RefCell<State>>, id: &str) {
    if id == agent::MENU_ID {
        let target = st.borrow().menu_for.clone();
        let Some(target) = target else { return };
        if let Err(e) = apps::spawn(&agent::start_command(&target)) {
            toast(st, &format!("The agent didn't start: {e}"), ToastAct::None);
        }
        return;
    }
    if let Some(n) = id.strip_prefix("with:") {
        let (target, app) = {
            let s = st.borrow();
            (
                s.menu_for.clone(),
                n.parse::<usize>()
                    .ok()
                    .and_then(|i| s.menu_apps.get(i).cloned()),
            )
        };
        let Some(target) = target else { return };
        if n == "terminal" {
            let _ = apps::spawn(&[
                "foot".into(),
                "--working-directory".into(),
                target.to_string_lossy().into_owned(),
            ]);
        } else if let Some(app) = app
            && let Err(e) = apps::open_with(&app, &target)
        {
            toast(
                st,
                &format!("{} didn't start: {e}", app.name),
                ToastAct::None,
            );
        }
        return;
    }
    command(st, id);
}

fn wire(ui: &FilesWindow, st: &Rc<RefCell<State>>) {
    let s = st.clone();
    ui.on_place_clicked(move |i| {
        let p = places::sidebar();
        let Some((k, _, path)) = p.get(i as usize) else {
            return;
        };
        let at = match k {
            Kind::Recent => At::Recent,
            Kind::Trash => At::Trash,
            _ => At::Folder(path.clone()),
        };
        go(&s, at, None);
    });
    let s = st.clone();
    ui.on_device_clicked(move |i| {
        let at = match i {
            0 => At::Folder(PathBuf::from("/")),
            n => match s.borrow().drives.get(n as usize - 1) {
                Some(d) => At::Folder(d.mount.clone()),
                None => return,
            },
        };
        go(&s, at, None);
    });
    let s = st.clone();
    ui.on_eject_clicked(move |i| {
        let d = s.borrow().drives.get((i as usize).wrapping_sub(1)).cloned();
        if let Some(d) = d {
            eject(&s, d);
        }
    });
    let s = st.clone();
    ui.on_empty_trash(move || empty_trash(&s));
    let s = st.clone();
    ui.on_drive_eject(move || {
        let d = {
            let st = s.borrow();
            folder(&st.at).and_then(|p| drives::drive_of(p, &st.drives).cloned())
        };
        if let Some(d) = d {
            eject(&s, d);
        }
    });
    let s = st.clone();
    ui.on_crumb_clicked(move |i| {
        let at = s.borrow().at.clone();
        let At::Folder(p) = at else { return };
        let Some(ui) = s.borrow().ui.upgrade() else {
            return;
        };
        // Crumb i is i folders below the root shown first.
        let up = slint::Model::row_count(&ui.get_crumbs()).saturating_sub(1 + i as usize);
        let mut target = p.clone();
        for _ in 0..up {
            if let Some(parent) = target.parent() {
                target = parent.to_path_buf();
            }
        }
        let child = p
            .strip_prefix(&target)
            .ok()
            .and_then(|r| r.components().next())
            .map(|c| c.as_os_str().to_string_lossy().into_owned());
        go(&s, At::Folder(target), child.as_deref());
    });
    let s = st.clone();
    ui.on_opened(move |i| {
        let e = s.borrow().shown.get(i as usize).cloned();
        if let Some(e) = e {
            open(&s, &e);
        }
    });
    let s = st.clone();
    ui.on_menu_requested(move |i, x, y| {
        // Below zero: the folder itself (a right-click on empty space).
        let items = if i < 0 {
            folder_menu(&s)
        } else {
            let e = s.borrow().shown.get(i as usize).cloned();
            let Some(e) = e else { return };
            menu(&s, &e)
        };
        load_agent(&s);
        if items.is_empty() {
            return;
        }
        if let Some(ui) = s.borrow().ui.upgrade() {
            ui.set_menu(ModelRc::new(VecModel::from(items)));
            ui.invoke_show_menu(x, y);
        }
    });
    let s = st.clone();
    ui.on_menu_activated(move |id| menu_activated(&s, &id));
    let s = st.clone();
    ui.on_command(move |c| command(&s, &c));
    let s = st.clone();
    ui.on_search_edited(move |t| {
        s.borrow_mut().search = t.to_string();
        filter(&s, None);
    });
    ui.on_view_changed(save_view);
    let s = st.clone();
    ui.on_rename_done(move |i, name| {
        let e = s.borrow().shown.get(i as usize).cloned();
        let Some(e) = e else { return };
        if name.as_str() == e.name {
            return;
        }
        match ops::rename(&e.path, &name) {
            Ok(_) => load(&s, Some(&name)),
            Err(err) => toast(&s, &err.to_string(), ToastAct::None),
        }
    });
    let s = st.clone();
    ui.on_toast_acted(move || {
        let act = std::mem::replace(&mut s.borrow_mut().toast, ToastAct::None);
        if let ToastAct::Undo(t) = act {
            s.borrow_mut().last_trash = Some(t);
            undo(&s);
        }
    });
}

/// Eject on a worker thread; the tick picks up the answer.
fn eject(st: &Rc<RefCell<State>>, d: Drive) {
    let (tx, rx) = channel();
    let name = d.name.clone();
    std::thread::spawn(move || {
        let _ = tx.send(drives::eject(&d));
    });
    st.borrow_mut().ejecting = Some((name, rx));
}

fn tick(st: &Rc<RefCell<State>>) {
    // The default agent's name, once wx has answered.
    let answer = {
        let s = st.borrow();
        s.agent_rx.as_ref().map(|rx| rx.try_recv())
    };
    match answer {
        Some(Ok(title)) => {
            let mut s = st.borrow_mut();
            s.agent = title;
            s.agent_rx = None;
        }
        // The worker went away without an answer: ask again next time.
        Some(Err(std::sync::mpsc::TryRecvError::Disconnected)) => st.borrow_mut().agent_rx = None,
        _ => {}
    }
    // The theme.
    let dark = dark_now();
    if dark != st.borrow().dark {
        st.borrow_mut().dark = dark;
        if let Some(ui) = st.borrow().ui.upgrade() {
            ui.set_dark(dark);
        }
    }
    // An eject that finished.
    let done = {
        let s = st.borrow();
        s.ejecting
            .as_ref()
            .and_then(|(n, rx)| rx.try_recv().ok().map(|r| (n.clone(), r)))
    };
    if let Some((name, r)) = done {
        st.borrow_mut().ejecting = None;
        match r {
            Ok(()) => toast(st, &format!("You can unplug {name} now"), ToastAct::None),
            Err(e) if e.is_empty() => toast(st, &format!("Couldn't eject {name}"), ToastAct::None),
            Err(e) => toast(st, &format!("Couldn't eject {name}: {e}"), ToastAct::None),
        }
    }
    // Drives plugged in or out.
    let now = drives::mounted();
    if now != st.borrow().drives {
        st.borrow_mut().drives = now;
        sidebar(st);
        // A drive that went away while open: back to Home.
        let gone = {
            let s = st.borrow();
            match &s.at {
                At::Folder(p) => !p.exists(),
                At::Recent | At::Trash => false,
            }
        };
        if gone {
            go(st, At::Folder(places::home()), None);
        } else {
            chrome(st);
        }
    }
    // The folder changed (something added, removed or renamed in it). Not
    // while renaming, so the field isn't taken away mid-typing.
    let (changed, renaming) = {
        let s = st.borrow();
        let renaming = s.ui.upgrade().is_some_and(|u| u.get_renaming() >= 0);
        let changed = match &s.at {
            At::Folder(p) => {
                let m = std::fs::metadata(p).and_then(|m| m.modified()).ok();
                m != s.stamp || m.is_none()
            }
            At::Trash => trash_stamp(&s.drives) != s.stamp,
            At::Recent => false,
        };
        (changed, renaming)
    };
    if changed && !renaming {
        let gone = folder(&st.borrow().at).is_some_and(|p| !p.exists());
        if gone {
            go(st, At::Folder(places::home()), None);
        } else {
            load(st, None);
        }
    }
}
