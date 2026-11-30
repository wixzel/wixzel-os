//! Drag and drop on the dock (ADR-0018):
//! - a pin dragged along the dock opens a gap where it would land, and
//!   letting go there reorders the pins
//! - a pin dragged up off the dock unpins it, with Undo (`wx-shell
//!   unpinned`, a toast just above the dock)
//! - an app dragged from Home opens a gap too, and dropping it pins it there
//! - files held over an app light it ("Open in X"), and dropping opens them
//!   with that app
//!
//! A pin dragged along the dock is a drag inside this surface, like the
//! desktop's tiles. Apps from Home and files from Files or the desktop come
//! from other processes, through the platform's drag and drop.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    time::{Duration, SystemTime},
};

use slint::{ComponentHandle, Timer, TimerMode};
use wx_platform::data::{self, Action, DragEvent, Kind, Payload};

use crate::{
    Dock, app_menu,
    apps::{self, App, DockEntry},
    pins,
    windows::{Watcher, Win},
};

/// What the dock shows, shared by its timers and handlers.
pub(crate) struct Shared {
    /// The installed apps, read at login and again when pins.json changes
    /// or an app nobody knew of is dropped (one installed since, from the
    /// Store: Home reads them fresh each time it opens).
    installed: RefCell<Rc<Vec<App>>>,
    pub pinned: RefCell<Vec<App>>,
    pub entries: RefCell<Vec<DockEntry>>,
    /// The last window list, so a change to the pins can be shown at once.
    pub wins: RefCell<Vec<Win>>,
    pub counts: Rc<RefCell<HashMap<String, i32>>>,
    /// pins.json's time when last read.
    stamp: Cell<Option<SystemTime>>,
    /// The first app's left edge and the step between apps when a drag
    /// started: the bar re-centres as a gap opens, and the slots are worked
    /// out from where things were.
    first: Cell<f32>,
    pitch: Cell<f32>,
    /// What's being dragged over the dock from elsewhere.
    over: Cell<Option<Kind>>,
}

impl Shared {
    pub(crate) fn new(
        installed: Rc<Vec<App>>,
        counts: Rc<RefCell<HashMap<String, i32>>>,
    ) -> Rc<Shared> {
        let pinned = apps::pinned(&installed);
        let entries = apps::dock_entries(&pinned, &installed, &[]);
        Rc::new(Shared {
            installed: RefCell::new(installed),
            pinned: RefCell::new(pinned),
            entries: RefCell::new(entries),
            wins: RefCell::default(),
            counts,
            stamp: Cell::new(stamp()),
            first: Cell::new(0.0),
            pitch: Cell::new(56.0),
            over: Cell::new(None),
        })
    }

    /// The pins as pins.json names them, in the order shown.
    fn shown(&self) -> Vec<String> {
        self.pinned.borrow().iter().map(apps::pin_id).collect()
    }

    /// Show the entries again, from the pins and the last window list.
    pub(crate) fn rebuild(&self, d: &Dock) {
        let next = self.next();
        self.present(d, next);
    }

    /// The same, at once: no app grows in or shrinks away.
    fn rebuild_now(&self, d: &Dock) {
        let next = self.next();
        self.apply(d, next);
    }

    fn next(&self) -> Vec<DockEntry> {
        apps::dock_entries(
            &self.pinned.borrow(),
            &self.installed.borrow(),
            &self.wins.borrow(),
        )
    }

    fn apply(&self, d: &Dock, next: Vec<DockEntry>) {
        crate::show_apps(d, &next, &self.counts.borrow());
        d.set_pins(self.pinned.borrow().len() as i32);
        *self.entries.borrow_mut() = next;
    }

    /// Show `next`, animating one app joining or leaving the dock
    /// (docs/design/dock-motion.md). One leaving shrinks away first, still
    /// in the list; the dock calls `left` when it's gone, and that shows
    /// the list as it is by then.
    fn present(&self, d: &Dock, next: Vec<DockEntry>) {
        if d.get_leaving() >= 0 {
            return;
        }
        let old: Vec<String> = self.entries.borrow().iter().map(key).collect();
        let new: Vec<String> = next.iter().map(key).collect();
        match one_change(&old, &new) {
            Change::Left(k) => d.set_leaving(k as i32),
            Change::Joined(k) => {
                // Small and faded at once, then grown in: the reset waits a
                // few frames so the small state is drawn first.
                d.set_snap(true);
                d.set_arriving(k as i32);
                self.apply(d, next);
                let w = d.as_weak();
                Timer::single_shot(Duration::from_millis(60), move || {
                    if let Some(d) = w.upgrade() {
                        d.set_snap(false);
                        d.set_arriving(-1);
                    }
                });
            }
            Change::Other => self.apply(d, next),
        }
    }

    /// A new window list: show it if it changed what the dock shows.
    pub(crate) fn windows(&self, d: &Dock, wins: Vec<Win>) {
        let next = apps::dock_entries(&self.pinned.borrow(), &self.installed.borrow(), &wins);
        *self.wins.borrow_mut() = wins;
        // Not while a pin is held (letting go shows it): new rows would
        // take the press away from it.
        if d.get_lifted() >= 0 {
            return;
        }
        if *self.entries.borrow() != next {
            self.present(d, next);
        }
    }

    /// Read pins.json again if it changed (Undo in the toast, or by hand).
    fn reload(&self, d: &Dock) {
        let now = stamp();
        if now == self.stamp.get() {
            return;
        }
        self.stamp.set(now);
        // A pin may name an app installed since login.
        *self.installed.borrow_mut() = Rc::new(apps::installed());
        *self.pinned.borrow_mut() = apps::pinned(&self.installed.borrow());
        // Not while a pin is held: the rows are under the pointer.
        if d.get_lifted() < 0 {
            self.rebuild(d);
        }
    }

    /// The installed app `id` names (its desktop file ID or pin ID),
    /// reading the apps again if it's one installed since they were read.
    pub(crate) fn find(&self, id: &str) -> Option<App> {
        let is = |a: &&App| a.id == id || apps::pin_id(a) == id;
        if let Some(a) = self.installed.borrow().iter().find(is) {
            return Some(a.clone());
        }
        let now = Rc::new(apps::installed());
        let found = now.iter().find(is).cloned();
        if found.is_some() {
            *self.installed.borrow_mut() = now;
        }
        found
    }

    /// Save a change to the shown pins, keeping the file's other pins.
    fn save(&self, d: &Dock, after: Vec<String>) {
        self.save_as(d, after, true);
    }

    /// The same; `animate` false shows it at once (a pin dragged off the
    /// dock has already left the row).
    fn save_as(&self, d: &Dock, after: Vec<String>, animate: bool) {
        let before = self.shown();
        if let Err(e) = pins::save_shown(&pins::path(), &before, after) {
            eprintln!("wx-shell: couldn't save the pins: {e}");
        }
        self.stamp.set(stamp());
        *self.pinned.borrow_mut() = apps::pinned(&self.installed.borrow());
        if animate {
            self.rebuild(d);
        } else {
            self.rebuild_now(d);
        }
    }
}

/// What tells one dock entry from another across rebuilds.
fn key(e: &DockEntry) -> String {
    format!(
        "{}|{}",
        apps::pin_id(&e.app),
        e.window_id.as_deref().unwrap_or("")
    )
}

/// How the dock's list changed: one entry joined at `k` of the new list, or
/// left from `k` of the old one, with the rest as they were.
#[derive(Debug, PartialEq, Eq)]
enum Change {
    Joined(usize),
    Left(usize),
    Other,
}

fn one_change(old: &[String], new: &[String]) -> Change {
    // The one place where the longer list has an entry the shorter doesn't.
    fn extra(long: &[String], short: &[String]) -> Option<usize> {
        if long.len() != short.len() + 1 {
            return None;
        }
        let k = long
            .iter()
            .zip(short)
            .position(|(a, b)| a != b)
            .unwrap_or(short.len());
        (long[k + 1..] == short[k..]).then_some(k)
    }
    if let Some(k) = extra(new, old) {
        Change::Joined(k)
    } else if let Some(k) = extra(old, new) {
        Change::Left(k)
    } else {
        Change::Other
    }
}

fn stamp() -> Option<SystemTime> {
    std::fs::metadata(pins::path())
        .and_then(|m| m.modified())
        .ok()
}

/// Wire the dock's drags. Returns the timer that follows pins.json.
pub(crate) fn wire(dock: &Dock, sh: &Rc<Shared>) -> Timer {
    dock.set_pins(sh.pinned.borrow().len() as i32);

    // An app that was leaving has shrunk away: take it off, at once, from
    // the list as it is now.
    dock.on_left({
        let (w, sh) = (dock.as_weak(), sh.clone());
        move || {
            let Some(d) = w.upgrade() else { return };
            d.set_snap(true);
            d.set_leaving(-1);
            sh.rebuild_now(&d);
            let w = d.as_weak();
            Timer::single_shot(Duration::from_millis(60), move || {
                if let Some(d) = w.upgrade() {
                    d.set_snap(false);
                }
            });
        }
    });

    // A pin, dragged along the dock or off it.
    dock.on_pin_lifted({
        let (w, sh) = (dock.as_weak(), sh.clone());
        move |i| {
            let Some(d) = w.upgrade() else { return };
            sh.first.set(d.get_apps_x());
            sh.pitch.set(d.get_apps_pitch());
            d.set_lifted(i);
            d.set_drop_gap(i);
        }
    });
    dock.on_pin_dragged({
        let (w, sh) = (dock.as_weak(), sh.clone());
        move |_, x, y| {
            let Some(d) = w.upgrade() else { return };
            let n = sh.pinned.borrow().len();
            let gap = if off_dock(&d, y) {
                -1
            } else {
                pins::slot_at(x, sh.first.get(), sh.pitch.get(), n) as i32
            };
            if d.get_drop_gap() != gap {
                d.set_drop_gap(gap);
            }
        }
    });
    dock.on_pin_let_go({
        let (w, sh) = (dock.as_weak(), sh.clone());
        move |i, x, y| {
            let Some(d) = w.upgrade() else { return };
            d.set_lifted(-1);
            d.set_drop_gap(-1);
            let shown = sh.shown();
            let from = i as usize;
            let Some(id) = shown.get(from).cloned() else {
                return sh.rebuild(&d);
            };
            if off_dock(&d, y) {
                let name = sh
                    .pinned
                    .borrow()
                    .get(from)
                    .map(|a| a.name.clone())
                    .unwrap_or_default();
                let (after, at) = pins::remove(&shown, &id);
                sh.save_as(&d, after, false);
                let at = at.unwrap_or(from).to_string();
                crate::me(&["unpinned", "--id", &id, "--at", &at, "--name", &name]);
                return;
            }
            let slot = pins::slot_at(x, sh.first.get(), sh.pitch.get(), shown.len());
            // The slot counts the pin itself; where it goes counts without.
            let to = if slot > from { slot - 1 } else { slot };
            if to == from {
                return sh.rebuild(&d);
            }
            sh.save(&d, pins::reorder(&shown, from, to));
        }
    });

    // Apps from Home and files from anywhere, held over the dock.
    data::on_drag({
        let (w, sh) = (dock.as_weak(), sh.clone());
        move |e| {
            let Some(d) = w.upgrade() else { return };
            match e {
                DragEvent::Enter { kind, x, .. } => {
                    sh.first.set(d.get_apps_x());
                    sh.pitch.set(d.get_apps_pitch());
                    sh.over.set(Some(kind));
                    over(&d, &sh, x);
                }
                DragEvent::Motion { x, .. } => over(&d, &sh, x),
                DragEvent::Leave => clear(&d, &sh),
                DragEvent::Drop { payload, x, .. } => {
                    dropped(&d, &sh, payload, x);
                    clear(&d, &sh);
                }
                DragEvent::Done { .. } => {}
            }
        }
    });

    let t = Timer::default();
    let (w, sh) = (dock.as_weak(), sh.clone());
    t.start(TimerMode::Repeated, Duration::from_millis(500), move || {
        if let Some(d) = w.upgrade() {
            sh.reload(&d);
        }
    });
    t
}

/// An app's menu that's open, and the app.
type OpenMenu = (app_menu::Menu, DockEntry);

/// Right-click on an app: its menu (`wx-shell app-menu`), and what the row
/// picked does. Returns the timer that waits for the pick.
pub(crate) fn wire_menu(dock: &Dock, sh: &Rc<Shared>, watcher: Option<Rc<Watcher>>) -> Timer {
    // The menu open now, and the app it's for: one at a time.
    let open: Rc<RefCell<Option<OpenMenu>>> = Rc::default();
    dock.on_app_menu({
        let (w, sh, open) = (dock.as_weak(), sh.clone(), open.clone());
        move |i, x| {
            let Some(d) = w.upgrade() else { return };
            if d.get_lifted() >= 0 {
                return;
            }
            // The menu's surface stops at the dock, so a right-click on
            // another app reaches the dock while a menu is open: that app's
            // menu replaces it, with nothing picked in the old one (R2.57).
            if let Some((old, _)) = open.borrow_mut().take() {
                old.close();
            }
            let Some(entry) = sh.entries.borrow().get(i as usize).cloned() else {
                return;
            };
            let windows = sh.wins.borrow().iter().filter(|w| shows(&entry, w)).count();
            let installed = entry.window_id.is_none() && !entry.app.argv.is_empty();
            let facts = app_menu::Facts {
                can_open: installed,
                can_pin: installed,
                pinned: sh.shown().contains(&apps::pin_id(&entry.app)),
                windows,
            };
            // Its lower edge where every dock popover ends: the bar's
            // reserve, one bar margin above the Frost bar
            // (Desktop.popover-bottom). The menu's surface (exclusive zone
            // 0) already stops at that reserve, so the menu sits on its
            // bottom: adding the reserve again put it a dock too high
            // (R2.47), as Home was before R2.41.
            let above = 0.0;
            if let Some(menu) = app_menu::open(facts, x, above) {
                *open.borrow_mut() = Some((menu, entry));
            }
        }
    });
    let t = Timer::default();
    let (w, sh) = (dock.as_weak(), sh.clone());
    t.start(TimerMode::Repeated, Duration::from_millis(60), move || {
        let picked = match open.borrow().as_ref().map(|(m, _)| m.try_picked()) {
            Some(Ok(id)) => id,
            Some(Err(std::sync::mpsc::TryRecvError::Empty)) | None => return,
            Some(Err(std::sync::mpsc::TryRecvError::Disconnected)) => String::new(),
        };
        let Some((_, entry)) = open.borrow_mut().take() else {
            return;
        };
        let Some(d) = w.upgrade() else { return };
        let id = apps::pin_id(&entry.app);
        match picked.as_str() {
            "open" => entry.app.launch(),
            "pin" => {
                let shown = sh.shown();
                sh.save(&d, pins::insert(&shown, &id, shown.len()));
            }
            "unpin" => {
                let (after, at) = pins::remove(&sh.shown(), &id);
                sh.save(&d, after);
                let at = at.unwrap_or(0).to_string();
                crate::me(&[
                    "unpinned",
                    "--id",
                    &id,
                    "--at",
                    &at,
                    "--name",
                    &entry.app.name,
                ]);
            }
            "close" => {
                if let Some(wt) = &watcher {
                    wt.close(|w| shows(&entry, w));
                }
            }
            _ => {}
        }
    });
    t
}

/// Whether the dock shows window `w` under `entry`'s icon.
fn shows(entry: &DockEntry, w: &Win) -> bool {
    match &entry.window_id {
        Some(id) => *id == apps::group_id(&w.app_id),
        None => entry.app.owns(&w.app_id),
    }
}

/// Above the bar, by more than a nudge: letting go there unpins.
fn off_dock(d: &Dock, y: f32) -> bool {
    y < d.get_headroom() - 16.0
}

/// Something from elsewhere moved over the dock at `x`.
fn over(d: &Dock, sh: &Shared, x: f32) {
    match sh.over.get() {
        Some(Kind::Items) => {
            let n = sh.pinned.borrow().len();
            let gap = pins::slot_at(x, sh.first.get(), sh.pitch.get(), n) as i32;
            if d.get_drop_gap() != gap {
                d.set_drop_gap(gap);
            }
            data::set_drop_action(Action::Copy);
        }
        Some(Kind::Files) => {
            let app = app_under(d, sh, x);
            d.set_drop_app(app.map_or(-1, |k| k as i32));
            data::set_drop_action(if app.is_some() {
                Action::Copy
            } else {
                Action::None
            });
        }
        _ => data::set_drop_action(Action::None),
    }
}

/// The app at `x` that can open files: an installed one (a window no app
/// owns has nothing to start).
fn app_under(d: &Dock, sh: &Shared, x: f32) -> Option<usize> {
    let entries = sh.entries.borrow();
    let width = sh.pitch.get() - 8.0;
    let k = pins::app_at(x, d.get_apps_x(), sh.pitch.get(), width, entries.len())?;
    (!entries[k].app.argv.is_empty()).then_some(k)
}

fn clear(d: &Dock, sh: &Shared) {
    sh.over.set(None);
    d.set_drop_gap(-1);
    d.set_drop_app(-1);
}

fn dropped(d: &Dock, sh: &Shared, payload: Payload, x: f32) {
    match payload {
        Payload::Items(s) => {
            let Some(id) = pins::from_item(&s) else {
                return;
            };
            // Only an app that's here: the item came from another process.
            let Some(app) = sh.find(id) else {
                eprintln!("wx-shell: {id} was dropped on the dock, but it isn't installed");
                return;
            };
            let shown = sh.shown();
            let slot = pins::slot_at(x, sh.first.get(), sh.pitch.get(), shown.len());
            sh.save(d, pins::insert(&shown, &apps::pin_id(&app), slot));
        }
        Payload::Files { paths, .. } => {
            let Some(k) = app_under(d, sh, x) else {
                return;
            };
            let app = sh.entries.borrow()[k].app.clone();
            app.open_with(&paths);
        }
        Payload::Text(_) => {}
    }
}

/// `wx-shell unpinned --id ID --at N --name NAME`: "Unpinned NAME" with
/// Undo, just above the dock, for the toast's few seconds. Undo pins it
/// back where it was; the dock sees pins.json change.
pub(crate) fn unpinned(args: &[String]) -> crate::Result<()> {
    use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};
    let flag = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let id = flag("--id").ok_or("unpinned needs --id")?;
    let at: usize = flag("--at").and_then(|a| a.parse().ok()).unwrap_or(0);
    let name = flag("--name").unwrap_or_else(|| id.trim_end_matches(".desktop").to_string());

    let window = crate::layer::install()?;
    let ui = crate::ToastWindow::new()?;
    ui.set_dark(crate::dark());
    ui.set_text(format!("Unpinned {name}").into());
    ui.set_action("Undo".into());
    ui.on_acted(move || {
        let path = pins::path();
        let now = pins::load(&path);
        if let Err(e) = pins::save(&path, &pins::insert(&now, &id, at)) {
            eprintln!("wx-shell: couldn't pin it back: {e}");
        }
        crate::layer::quit();
    });
    ui.on_dismissed(crate::layer::quit);
    ui.show()?;
    crate::layer::run(
        window,
        crate::layer::Placement {
            namespace: "wx-toast",
            layer: Layer::Overlay,
            anchor: Anchor::BOTTOM,
            width: 560,
            height: 64,
            // Zero: it sits above the dock's reserve, not over it.
            exclusive_zone: 0,
            keyboard: KeyboardInteractivity::None,
            // Only the toast's own height takes clicks.
            input_height: 56,
        },
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn one_app_joining_or_leaving_is_found_and_more_is_not() {
        let old = v(&["term", "files", "web"]);
        assert_eq!(
            one_change(&old, &v(&["term", "files", "web", "vlc"])),
            Change::Joined(3)
        );
        assert_eq!(
            one_change(&old, &v(&["term", "vlc", "files", "web"])),
            Change::Joined(1)
        );
        assert_eq!(
            one_change(&old, &v(&["vlc", "term", "files", "web"])),
            Change::Joined(0)
        );
        assert_eq!(one_change(&old, &v(&["term", "web"])), Change::Left(1));
        assert_eq!(one_change(&old, &v(&["files", "web"])), Change::Left(0));
        assert_eq!(one_change(&old, &v(&["term", "files"])), Change::Left(2));
        // Nothing, a move, two at once, or one in and one out: shown at once.
        assert_eq!(one_change(&old, &old), Change::Other);
        assert_eq!(
            one_change(&old, &v(&["files", "term", "web"])),
            Change::Other
        );
        assert_eq!(
            one_change(&old, &v(&["term", "files", "web", "a", "b"])),
            Change::Other
        );
        assert_eq!(one_change(&old, &v(&["term", "web", "vlc"])), Change::Other);
        assert_eq!(one_change(&[], &v(&["term"])), Change::Joined(0));
        assert_eq!(one_change(&v(&["term"]), &[]), Change::Left(0));
    }
}
