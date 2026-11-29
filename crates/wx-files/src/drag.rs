//! The window's side of selecting, dragging and dropping, and the clipboard
//! (ADR-0018). The rules are in the library (`pick`, `drop`, tested); this
//! keeps the window and the platform's data device in step with them.
//!
//! - The selection: the window draws a cursor and a flag per item; presses,
//!   clicks, Ctrl A and the rubber band come here and go back as both.
//! - Dragging out: the selected files, as `text/uri-list` (Ctrl held: the
//!   files stay put, a copy).
//! - Dropping in: on a folder tile or row, a place or drive in the sidebar,
//!   or the folder on show. Same drive moves, another drive copies; the
//!   Trash takes anything; text becomes a file.
//! - Moves and copies run on a worker, then the toast says what was done,
//!   with Undo (Ctrl Z too). Nothing asks first.

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
    sync::mpsc::{Receiver, channel},
    time::{Duration, SystemTime},
};

use slint::{ComponentHandle, Model, ModelRc, Timer, TimerMode, VecModel};
use wx_files::{
    drives,
    drop::{self as rules, How, Target},
    format,
    ops::{self, Entry, Trashed},
    pick::{Layout, Pick, Rect, Sidebar},
    places::{self, Kind},
};
use wx_platform::data::{self, Action, DragEvent, Payload};

use crate::{At, FilesWindow, Grid, State, ToastAct, folder, load, load_keeping, toast};

/// What Undo puts back.
#[derive(Clone, Debug)]
pub enum Undo {
    Trash(Vec<Trashed>),
    /// Moved: where each is now, and where it was.
    Moved(Vec<(PathBuf, PathBuf)>),
    /// Copies made (or text saved): undoing moves them to the Trash.
    Made(Vec<PathBuf>),
}

/// A move, copy or trash finished on the worker.
struct Finished {
    how: How,
    place: String,
    /// (where it was, where it is now) for each that worked.
    done: Vec<(PathBuf, PathBuf)>,
    trashed: Vec<Trashed>,
    errs: Vec<String>,
}

#[derive(Default)]
pub struct Dnd {
    /// Where a Shift-click range starts.
    anchor: Option<usize>,
    /// What was selected when the rubber band started with Ctrl held.
    band_base: Vec<usize>,
    /// What's being dragged over the window, read on enter (None: it
    /// couldn't be read, or it isn't files or text).
    over: Option<Payload>,
    jobs: Vec<Receiver<Finished>>,
    /// Picks up finished jobs while any run.
    poll: Timer,
}

// The selection.

fn pick_now(ui: &FilesWindow, dnd: &Dnd, n: usize) -> Pick {
    let mut flags: Vec<bool> = ui.get_picked().iter().collect();
    flags.resize(n, false);
    Pick {
        cursor: usize::try_from(ui.get_selected()).ok().filter(|&i| i < n),
        flags,
        anchor: dnd.anchor,
    }
}

fn show(ui: &FilesWindow, dnd: &mut Dnd, p: &Pick) {
    ui.set_selected(p.cursor.map_or(-1, |i| i as i32));
    // Only flags that say more than the cursor does.
    let flags = if p.flags.iter().any(|&f| f) {
        p.flags.clone()
    } else {
        Vec::new()
    };
    ui.set_picked(ModelRc::new(VecModel::from(flags)));
    dnd.anchor = p.anchor;
}

/// Select these items (after a reload): one is the cursor alone, more are
/// flagged too.
pub fn show_pick(ui: &FilesWindow, dnd: &mut Dnd, n: usize, sel: &[usize]) {
    let mut p = Pick {
        flags: vec![false; n],
        ..Pick::default()
    };
    match sel {
        [] => {}
        [one] => {
            p.cursor = Some(*one);
            p.anchor = Some(*one);
        }
        many => p.band(n, &[], many),
    }
    show(ui, dnd, &p);
}

/// Change the selection with `f`, given the item count.
fn change(st: &Rc<RefCell<State>>, f: impl FnOnce(&mut Pick, usize)) {
    let mut s = st.borrow_mut();
    let Some(ui) = s.ui.upgrade() else { return };
    let n = s.shown.len();
    let mut p = pick_now(&ui, &s.dnd, n);
    f(&mut p, n);
    show(&ui, &mut s.dnd, &p);
}

/// Everything selected.
pub fn selected(st: &Rc<RefCell<State>>) -> Vec<Entry> {
    let s = st.borrow();
    let Some(ui) = s.ui.upgrade() else {
        return Vec::new();
    };
    pick_now(&ui, &s.dnd, s.shown.len())
        .items()
        .into_iter()
        .filter_map(|i| s.shown.get(i).cloned())
        .collect()
}

pub fn select_all(st: &Rc<RefCell<State>>) {
    change(st, |p, n| p.all(n));
}

/// A right-click on item `i`: the menu is for the selection if it's in it.
pub fn menu_pick(st: &Rc<RefCell<State>>, i: usize) {
    change(st, |p, n| {
        if i < n {
            p.menu(i)
        }
    });
}

fn layout(ui: &FilesWindow) -> Layout {
    let g = ui.global::<Grid>();
    Layout {
        list: ui.get_list_view(),
        cols: ui.get_cols().max(1) as usize,
        tile_w: ui.get_tile_w(),
        tile_h: g.get_tile_h(),
        gap: g.get_gap(),
        row_h: g.get_row_h(),
        width: ui.get_content_w(),
    }
}

// The clipboard.

/// Ctrl C and Ctrl X: the selected files on the system clipboard. A cut
/// stays faded here until it's pasted.
pub fn copy(st: &Rc<RefCell<State>>, cut: bool) {
    let paths: Vec<PathBuf> = selected(st).into_iter().map(|e| e.path).collect();
    if paths.is_empty() {
        return;
    }
    st.borrow_mut().cut = if cut { paths.clone() } else { Vec::new() };
    data::copy(Payload::Files { paths, cut });
    let keep: Vec<String> = selected(st).into_iter().map(|e| e.name).collect();
    crate::filter(st, &keep);
}

/// Ctrl V: files from any app (copied, or moved if they were cut), or
/// text, saved as a new file.
pub fn paste(st: &Rc<RefCell<State>>) {
    let (dir, name) = {
        let s = st.borrow();
        let name = s.ui.upgrade().map(|u| u.get_folder_name().to_string());
        (
            folder(&s.at).map(Path::to_path_buf),
            name.unwrap_or_default(),
        )
    };
    let Some(dir) = dir else {
        toast(st, "Open a folder to paste into", ToastAct::None);
        return;
    };
    match data::paste() {
        Some(Payload::Files { paths, cut }) => {
            if cut {
                st.borrow_mut().cut.clear();
            }
            let how = if cut { How::Move } else { How::Copy };
            run(st, how, paths, Target::Folder(dir), name);
        }
        Some(Payload::Text(t)) => save_text(st, &dir, &t),
        _ => {}
    }
}

/// Delete: the selection to the Trash.
pub fn trash(st: &Rc<RefCell<State>>) {
    let paths: Vec<PathBuf> = selected(st).into_iter().map(|e| e.path).collect();
    if !paths.is_empty() {
        run(st, How::Trash, paths, Target::Trash, "Trash".into());
    }
}

/// Text dropped or pasted on a folder: a new file named after its first
/// words.
fn save_text(st: &Rc<RefCell<State>>, dir: &Path, text: &str) {
    let to = ops::free_name(dir, &rules::text_name(text));
    let made = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&to)
        .and_then(|mut f| std::io::Write::write_all(&mut f, text.as_bytes()));
    match made {
        Ok(()) => {
            let name = file_name(&to);
            if folder(&st.borrow().at) == Some(dir) {
                load(st, Some(&name));
            }
            let undo = Undo::Made(vec![to]);
            st.borrow_mut().last = Some(undo.clone());
            toast(
                st,
                &format!("Saved the text as {name}"),
                ToastAct::Undo(undo),
            );
        }
        Err(e) => toast(st, &format!("Couldn't save the text: {e}"), ToastAct::None),
    }
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

// Moving, copying and trashing, on a worker.

fn run(st: &Rc<RefCell<State>>, how: How, items: Vec<PathBuf>, to: Target, place: String) {
    let when = format::iso(SystemTime::now(), st.borrow().offset);
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let mut f = Finished {
            how,
            place,
            done: Vec::new(),
            trashed: Vec::new(),
            errs: Vec::new(),
        };
        for src in items {
            let r = match (&to, how) {
                (_, How::Trash) | (Target::Trash, _) => ops::trash(&src, &ops::home_trash(), &when)
                    .map(|t| {
                        f.trashed.push(t);
                    }),
                (Target::Folder(dir), How::Move) => {
                    ops::move_into(&src, dir).map(|n| f.done.push((src.clone(), n)))
                }
                (Target::Folder(dir), How::Copy) => {
                    ops::copy_into(&src, dir).map(|n| f.done.push((src.clone(), n)))
                }
            };
            if let Err(e) = r {
                f.errs.push(format!("{}: {e}", file_name(&src)));
            }
        }
        let _ = tx.send(f);
    });
    let mut s = st.borrow_mut();
    s.dnd.jobs.push(rx);
    if !s.dnd.poll.running() {
        let st = st.clone();
        s.dnd
            .poll
            .start(TimerMode::Repeated, Duration::from_millis(50), move || {
                poll(&st)
            });
    }
}

fn poll(st: &Rc<RefCell<State>>) {
    let finished: Vec<Finished> = {
        let mut s = st.borrow_mut();
        let mut out = Vec::new();
        s.dnd.jobs.retain(|rx| match rx.try_recv() {
            Ok(f) => {
                out.push(f);
                false
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => true,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => false,
        });
        if s.dnd.jobs.is_empty() {
            s.dnd.poll.stop();
        }
        out
    };
    for f in finished {
        finished_job(st, f);
    }
}

fn finished_job(st: &Rc<RefCell<State>>, f: Finished) {
    // What landed in the folder on show is selected.
    let here = folder(&st.borrow().at).map(Path::to_path_buf);
    let landed: Vec<String> = f
        .done
        .iter()
        .filter(|(_, to)| to.parent().map(Path::to_path_buf) == here)
        .map(|(_, to)| file_name(to))
        .collect();
    if landed.is_empty() {
        load(st, None);
    } else {
        load_keeping(st, &landed);
    }
    let (names, undo): (Vec<String>, Undo) = match f.how {
        How::Trash => (
            f.trashed.iter().map(Trashed::name).collect(),
            Undo::Trash(f.trashed),
        ),
        How::Move => (
            f.done.iter().map(|(from, _)| file_name(from)).collect(),
            Undo::Moved(f.done.into_iter().map(|(from, to)| (to, from)).collect()),
        ),
        How::Copy => (
            f.done.iter().map(|(from, _)| file_name(from)).collect(),
            Undo::Made(f.done.into_iter().map(|(_, to)| to).collect()),
        ),
    };
    if names.is_empty() {
        let why = f.errs.first().cloned().unwrap_or_default();
        let verb = match f.how {
            How::Move => "move",
            How::Copy => "copy",
            How::Trash => "move to the Trash",
        };
        toast(st, &format!("Couldn't {verb} {why}"), ToastAct::None);
        return;
    }
    let mut text = rules::done(f.how, &names, &f.place);
    match f.errs.len() {
        0 => {}
        1 => text.push_str(", but 1 item couldn't be"),
        n => text.push_str(&format!(", but {n} items couldn't be")),
    }
    st.borrow_mut().last = Some(undo.clone());
    toast(st, &text, ToastAct::Undo(undo));
}

/// Ctrl Z, or Undo on the toast.
pub fn undo(st: &Rc<RefCell<State>>) {
    let u = st.borrow_mut().last.take();
    let Some(u) = u else { return };
    let mut back: Vec<PathBuf> = Vec::new();
    let mut err = None;
    match u {
        Undo::Trash(ts) => {
            for t in ts {
                match t.undo() {
                    Ok(()) => back.push(t.from.clone()),
                    Err(e) => err = Some(e),
                }
            }
        }
        Undo::Moved(moves) => {
            for (now, was) in moves {
                // Back under its old name, or a free one if that's taken.
                let r = ops::rename_noreplace(&now, &was).or_else(|_| {
                    let dir = was.parent().unwrap_or(Path::new("/"));
                    ops::move_into(&now, dir).map(|_| ())
                });
                match r {
                    Ok(()) => back.push(was),
                    Err(e) => err = Some(e),
                }
            }
        }
        Undo::Made(made) => {
            let when = format::iso(SystemTime::now(), st.borrow().offset);
            for p in made {
                if let Err(e) = ops::trash(&p, &ops::home_trash(), &when) {
                    err = Some(e);
                }
            }
        }
    }
    let here = folder(&st.borrow().at).map(Path::to_path_buf);
    let names: Vec<String> = back
        .iter()
        .filter(|p| p.parent().map(Path::to_path_buf) == here)
        .map(|p| file_name(p))
        .collect();
    load_keeping(st, &names);
    if let Some(e) = err {
        toast(
            st,
            &format!("Couldn't put it all back: {e}"),
            ToastAct::None,
        );
    }
}

// Drops.

/// What's lit while something is held over the window.
#[derive(Clone, Copy, PartialEq)]
enum Lit {
    Item(usize),
    Place(usize),
    Here,
}

/// Where something let go at (x, y) would land, its name, and what's lit.
fn target_at(st: &Rc<RefCell<State>>, x: f32, y: f32) -> Option<(Target, String, Lit)> {
    let s = st.borrow();
    let ui = s.ui.upgrade()?;
    let g = ui.global::<Grid>();
    let places = places::sidebar();
    let side = Sidebar {
        width: g.get_sidebar(),
        top: ui.get_sidebar_top(),
        places: places.len(),
        devices: 1 + s.drives.len(),
    };
    if let Some(row) = side.at(x, y) {
        if let Some((kind, label, path)) = places.get(row) {
            return match kind {
                Kind::Recent => None,
                Kind::Trash => Some((Target::Trash, "Trash".into(), Lit::Place(row))),
                _ => Some((
                    Target::Folder(path.clone()),
                    label.to_string(),
                    Lit::Place(row),
                )),
            };
        }
        let j = row - places.len();
        return if j == 0 {
            Some((
                Target::Folder(PathBuf::from("/")),
                "This Pi".into(),
                Lit::Place(row),
            ))
        } else {
            let d = s.drives.get(j - 1)?;
            Some((
                Target::Folder(d.mount.clone()),
                d.name.clone(),
                Lit::Place(row),
            ))
        };
    }
    if x < g.get_sidebar() {
        return None;
    }
    // A folder in the folder on show.
    let fx = x - g.get_sidebar() - g.get_pad();
    let fy = y - ui.get_top() + ui.get_scroll_y();
    if let Some(i) = layout(&ui).at(fx, fy, s.shown.len())
        && let Some(e) = s.shown.get(i).filter(|e| e.dir)
        && s.at != At::Trash
    {
        return Some((Target::Folder(e.path.clone()), e.name.clone(), Lit::Item(i)));
    }
    let dir = folder(&s.at)?;
    Some((
        Target::Folder(dir.to_path_buf()),
        ui.get_folder_name().to_string(),
        Lit::Here,
    ))
}

/// What dropping `p` on `t` does, by the rules (None: nothing).
fn how_for(st: &Rc<RefCell<State>>, p: Option<&Payload>, t: &Target) -> Option<How> {
    match p {
        Some(Payload::Files { paths, .. }) => {
            let ds = st.borrow().drives.clone();
            rules::decide(
                paths,
                t,
                |q| drives::drive_of(q, &ds).map(|d| d.mount.clone()),
                None,
            )
        }
        Some(Payload::Text(_)) => matches!(t, Target::Folder(_)).then_some(How::Copy),
        // Files that couldn't be read before the drop: a copy, the safe
        // choice for things from another app.
        None => matches!(t, Target::Folder(_)).then_some(How::Copy),
        Some(Payload::Items(_)) => None,
    }
}

/// The target and what it does; a folder that is itself being dragged
/// gives way to the folder on show.
fn aim(st: &Rc<RefCell<State>>, x: f32, y: f32) -> Option<(Target, String, Lit, How)> {
    let over = st.borrow().dnd.over.clone();
    let (t, label, lit) = target_at(st, x, y)?;
    if let Some(how) = how_for(st, over.as_ref(), &t) {
        return Some((t, label, lit, how));
    }
    if let Lit::Item(_) = lit {
        let s = st.borrow();
        let ui = s.ui.upgrade()?;
        let dir = Target::Folder(folder(&s.at)?.to_path_buf());
        let label = ui.get_folder_name().to_string();
        drop(s);
        let how = how_for(st, over.as_ref(), &dir)?;
        return Some((dir, label, Lit::Here, how));
    }
    None
}

fn light(st: &Rc<RefCell<State>>, aimed: Option<&(Target, String, Lit, How)>) {
    let over = st.borrow().dnd.over.clone();
    let Some(ui) = st.borrow().ui.upgrade() else {
        return;
    };
    let lit = aimed.map(|a| a.2);
    ui.set_drop_item(match lit {
        Some(Lit::Item(i)) => i as i32,
        _ => -1,
    });
    ui.set_drop_place(match lit {
        Some(Lit::Place(i)) => i as i32,
        _ => -1,
    });
    ui.set_drop_here(lit == Some(Lit::Here));
    let line = match (aimed, &over) {
        (Some((_, label, _, how)), Some(Payload::Files { paths, .. })) => {
            let names: Vec<String> = paths.iter().map(|p| file_name(p)).collect();
            rules::line(*how, &names, label)
        }
        (Some((_, label, _, _)), Some(Payload::Text(_))) => format!("Save the text in {label}"),
        (Some((_, label, _, _)), _) => format!("Copy to {label}"),
        (None, _) => String::new(),
    };
    ui.set_drop_line(line.into());
    data::set_drop_action(match aimed.map(|a| a.3) {
        Some(How::Move | How::Trash) => Action::Move,
        Some(How::Copy) => Action::Copy,
        None => Action::None,
    });
}

fn dropped(st: &Rc<RefCell<State>>, payload: Payload, agreed: Action, x: f32, y: f32) {
    st.borrow_mut().dnd.over = Some(payload.clone());
    let aimed = aim(st, x, y);
    light(st, None);
    st.borrow_mut().dnd.over = None;
    let Some((t, label, _, how)) = aimed else {
        return;
    };
    match payload {
        Payload::Files { paths, .. } => {
            // A source that only lets its files be copied gets a copy.
            let how = match (how, agreed) {
                (How::Move, Action::Copy) => How::Copy,
                (h, _) => h,
            };
            run(st, how, paths, t, label);
        }
        Payload::Text(text) => {
            if let Target::Folder(dir) = t {
                save_text(st, &dir, &text);
            }
        }
        Payload::Items(_) => {}
    }
}

fn drag_event(st: &Rc<RefCell<State>>, e: DragEvent) {
    match e {
        DragEvent::Enter { kind, x, y } => {
            let over = match kind {
                data::Kind::Items => None,
                _ => data::drag_payload(),
            };
            let items = kind == data::Kind::Items;
            st.borrow_mut().dnd.over = over;
            let aimed = if items { None } else { aim(st, x, y) };
            light(st, aimed.as_ref());
        }
        DragEvent::Motion { x, y } => {
            let items = matches!(st.borrow().dnd.over, Some(Payload::Items(_)));
            let aimed = if items { None } else { aim(st, x, y) };
            light(st, aimed.as_ref());
        }
        DragEvent::Leave => {
            st.borrow_mut().dnd.over = None;
            light(st, None);
        }
        DragEvent::Drop {
            payload,
            action,
            x,
            y,
        } => dropped(st, payload, action, x, y),
        // A drag from here ended: whatever took it moved or copied it
        // itself. A move shows up when the folder is read again.
        DragEvent::Done { action } => {
            if action == Action::Move {
                load(st, None);
            }
        }
    }
}

// Wiring.

pub fn wire(ui: &FilesWindow, st: &Rc<RefCell<State>>) {
    let s = st.clone();
    ui.on_item_pressed(move |i, ctrl, shift| {
        change(&s, |p, n| p.press(i as usize, n, ctrl, shift));
    });
    let s = st.clone();
    ui.on_item_clicked(move |i, ctrl, shift| {
        change(&s, |p, n| {
            if (i as usize) < n {
                p.click(i as usize, ctrl, shift)
            }
        });
    });
    let s = st.clone();
    ui.on_drag_out(move |i, ctrl| {
        if s.borrow().at == At::Trash {
            return;
        }
        // Dragging an item that isn't selected drags it alone.
        change(&s, |p, n| {
            if (i as usize) < n && !p.has(i as usize) {
                p.press(i as usize, n, false, false)
            }
        });
        let paths: Vec<PathBuf> = selected(&s).into_iter().map(|e| e.path).collect();
        if !paths.is_empty() {
            data::start_drag(Payload::Files { paths, cut: false }, ctrl);
        }
    });
    let s = st.clone();
    ui.on_band_start(move |ctrl| {
        let base = if ctrl {
            let s2 = s.borrow();
            s2.ui
                .upgrade()
                .map(|ui| pick_now(&ui, &s2.dnd, s2.shown.len()).items())
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        s.borrow_mut().dnd.band_base = base;
    });
    let s = st.clone();
    ui.on_band_moved(move |x, y, w, h| {
        let (hits, base) = {
            let st = s.borrow();
            let Some(ui) = st.ui.upgrade() else { return };
            let band = Rect { x, y, w, h };
            (
                layout(&ui).hits(band, st.shown.len()),
                st.dnd.band_base.clone(),
            )
        };
        change(&s, |p, n| p.band(n, &base, &hits));
    });
    let s = st.clone();
    ui.on_band_end(move || s.borrow_mut().dnd.band_base.clear());

    let s = st.clone();
    data::on_drag(move |e| drag_event(&s, e));
}
