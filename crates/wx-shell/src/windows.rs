//! The open windows, for the dock: wlr-foreign-toplevel-management, which
//! Hyprland and Sway both offer, on a thread with its own Wayland
//! connection. The dock reads snapshots from a channel on its timer (the
//! layer platform has no event-loop proxy) and asks for a window to be
//! brought forward through `Watcher::activate`.

use std::sync::{
    Arc, Mutex,
    mpsc::{Receiver, channel},
};

use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_registry, wl_seat},
};
use wayland_protocols_wlr::foreign_toplevel::v1::client::{
    zwlr_foreign_toplevel_handle_v1::{self as handle, ZwlrForeignToplevelHandleV1 as Handle},
    zwlr_foreign_toplevel_manager_v1::{self as manager, ZwlrForeignToplevelManagerV1 as Manager},
};

/// One open window.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Win {
    pub app_id: String,
    pub title: String,
    pub activated: bool,
}

struct Shared {
    conn: Connection,
    seat: Option<wl_seat::WlSeat>,
    /// In the order they opened.
    wins: Vec<(Handle, Win)>,
}

pub(crate) struct Watcher {
    shared: Arc<Mutex<Shared>>,
    rx: Receiver<Vec<Win>>,
}

impl Watcher {
    /// Start watching, or None when the compositor doesn't list windows.
    pub(crate) fn start() -> Option<Watcher> {
        let conn = Connection::connect_to_env().ok()?;
        let (globals, mut queue) = registry_queue_init::<State>(&conn).ok()?;
        let qh = queue.handle();
        let mgr: Manager = globals.bind(&qh, 1..=3, ()).ok()?;
        let seat: Option<wl_seat::WlSeat> = globals.bind(&qh, 1..=1, ()).ok();
        let (tx, rx) = channel();
        let shared = Arc::new(Mutex::new(Shared {
            conn: conn.clone(),
            seat,
            wins: Vec::new(),
        }));
        let mut state = State {
            shared: shared.clone(),
            pending: Vec::new(),
            tx,
            _mgr: mgr,
        };
        std::thread::spawn(move || while queue.blocking_dispatch(&mut state).is_ok() {});
        Some(Watcher { shared, rx })
    }

    /// The newest list, if it changed since the last call.
    pub(crate) fn latest(&self) -> Option<Vec<Win>> {
        self.rx.try_iter().last()
    }

    /// Bring forward the first window `pick` accepts (the newest one when
    /// `newest`).
    pub(crate) fn activate(&self, newest: bool, pick: impl Fn(&Win) -> bool) {
        let Ok(s) = self.shared.lock() else { return };
        let Some(seat) = &s.seat else { return };
        let found = if newest {
            s.wins.iter().rfind(|(_, w)| pick(w))
        } else {
            s.wins.iter().find(|(_, w)| pick(w))
        };
        if let Some((h, _)) = found {
            h.activate(seat);
            let _ = s.conn.flush();
        }
    }

    /// Whether a window `pick` accepts is open.
    pub(crate) fn has(&self, pick: impl Fn(&Win) -> bool) -> bool {
        self.shared
            .lock()
            .is_ok_and(|s| s.wins.iter().any(|(_, w)| pick(w)))
    }

    /// Ask every window `pick` accepts to close (the app may ask first, to
    /// save its work).
    pub(crate) fn close(&self, pick: impl Fn(&Win) -> bool) {
        let Ok(s) = self.shared.lock() else { return };
        for (h, _) in s.wins.iter().filter(|(_, w)| pick(w)) {
            h.close();
        }
        let _ = s.conn.flush();
    }
}

struct State {
    shared: Arc<Mutex<Shared>>,
    /// Windows announced but not yet `done`.
    pending: Vec<(Handle, Win)>,
    tx: std::sync::mpsc::Sender<Vec<Win>>,
    _mgr: Manager,
}

impl State {
    fn publish(&self) {
        if let Ok(s) = self.shared.lock() {
            let _ = self
                .tx
                .send(s.wins.iter().map(|(_, w)| w.clone()).collect());
        }
    }

    /// The window's current details: pending if it's being described,
    /// else the shown copy.
    fn edit(&mut self, h: &Handle, f: impl FnOnce(&mut Win)) {
        if let Some((_, w)) = self.pending.iter_mut().find(|(p, _)| p == h) {
            f(w);
            return;
        }
        let mut w = self
            .shared
            .lock()
            .ok()
            .and_then(|s| s.wins.iter().find(|(p, _)| p == h).map(|(_, w)| w.clone()))
            .unwrap_or_default();
        f(&mut w);
        self.pending.push((h.clone(), w));
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for State {
    fn event(
        _: &mut Self,
        _: &wl_seat::WlSeat,
        _: wl_seat::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<Manager, ()> for State {
    fn event(
        state: &mut Self,
        _: &Manager,
        event: manager::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let manager::Event::Toplevel { toplevel } = event {
            state.pending.push((toplevel, Win::default()));
        }
    }

    wayland_client::event_created_child!(State, Manager, [
        manager::EVT_TOPLEVEL_OPCODE => (Handle, ()),
    ]);
}

impl Dispatch<Handle, ()> for State {
    fn event(
        state: &mut Self,
        h: &Handle,
        event: handle::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            handle::Event::AppId { app_id } => state.edit(h, |w| w.app_id = app_id),
            handle::Event::Title { title } => state.edit(h, |w| w.title = title),
            handle::Event::State { state: s } => {
                let on = activated(&s);
                state.edit(h, |w| w.activated = on);
            }
            handle::Event::Done => {
                if let Some(i) = state.pending.iter().position(|(p, _)| p == h) {
                    let (h, w) = state.pending.remove(i);
                    if let Ok(mut s) = state.shared.lock() {
                        match s.wins.iter_mut().find(|(p, _)| *p == h) {
                            Some(slot) => slot.1 = w,
                            None => s.wins.push((h, w)),
                        }
                    }
                    state.publish();
                }
            }
            handle::Event::Closed => {
                state.pending.retain(|(p, _)| p != h);
                if let Ok(mut s) = state.shared.lock() {
                    s.wins.retain(|(p, _)| p != h);
                }
                if h.version() >= 1 {
                    h.destroy();
                }
                state.publish();
            }
            _ => {}
        }
    }
}

/// The state array is native-endian u32s; 2 is "activated".
fn activated(bytes: &[u8]) -> bool {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .any(|c| u32::from_ne_bytes(*c) == handle::State::Activated as u32)
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_the_activated_state() {
        let arr = |v: &[u32]| v.iter().flat_map(|x| x.to_ne_bytes()).collect::<Vec<u8>>();
        assert!(super::activated(&arr(&[0, 2])));
        assert!(!super::activated(&arr(&[0, 1, 3])));
        assert!(!super::activated(&[]));
    }
}
