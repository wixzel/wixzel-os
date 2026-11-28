//! `wx-shell switch [next|prev]`: the Alt+Tab switcher (ui/shell/switcher.slint).
//!
//! Hyprland binds Alt+Tab and Alt+Shift+Tab to this. The first run opens
//! the switcher on the window used before this one (or, for prev, the
//! oldest); while it's open Hyprland still takes Alt+Tab and runs us again,
//! and that run tells the open switcher to move on through a socket in the
//! runtime folder, then exits. Letting go of Alt brings the picked window
//! forward, a minimised one included (desktop.lua's window.active hook
//! puts it back); a quick Alt+Tab that's let go before the switcher has the
//! keyboard does the same at once. The windows and their order come from
//! `hyprctl clients -j` (focusHistoryID: 0 is the window in front).

use std::{
    cell::Cell,
    io::{Read, Write},
    os::unix::net::{UnixListener, UnixStream},
    path::PathBuf,
    process::Command,
    rc::Rc,
    time::{Duration, Instant},
};

use slint::{ComponentHandle, ModelRc, Timer, TimerMode, VecModel};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

use crate::{Icons, SwitchItem, SwitcherWindow, apps, home, layer};

/// One window, as the switcher lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Client {
    pub address: String,
    pub class: String,
    pub title: String,
}

/// The windows in `hyprctl clients -j` output, the last used first. Only
/// mapped windows; minimised ones (in special:minimized) are kept.
pub(crate) fn parse_clients(json: &str) -> Vec<Client> {
    let Ok(serde_json::Value::Array(all)) = serde_json::from_str::<serde_json::Value>(json) else {
        return Vec::new();
    };
    let mut v: Vec<(i64, Client)> = all
        .iter()
        .filter(|c| c["mapped"].as_bool().unwrap_or(false))
        .filter_map(|c| {
            let address = c["address"].as_str()?.to_string();
            let class = c["class"].as_str().unwrap_or_default().to_string();
            let title = c["title"].as_str().unwrap_or_default().to_string();
            if class.is_empty() && title.is_empty() {
                return None;
            }
            let order = c["focusHistoryID"].as_i64().unwrap_or(i64::MAX);
            // -1: never focused; after the rest.
            let order = if order < 0 { i64::MAX } else { order };
            Some((
                order,
                Client {
                    address,
                    class,
                    title,
                },
            ))
        })
        .collect();
    v.sort_by_key(|(o, _)| *o);
    v.into_iter().map(|(_, c)| c).collect()
}

fn socket() -> PathBuf {
    home::runtime_dir().join("switch.sock")
}

/// Where the pick starts: the window before the front one (next), or the
/// last one (prev).
pub(crate) fn first_pick(n: usize, next: bool) -> usize {
    match (n, next) {
        (0 | 1, _) => 0,
        (_, true) => 1,
        (n, false) => n - 1,
    }
}

/// At most this many windows are shown (the last used ones).
const MAX: usize = 12;

pub(crate) fn run(args: &[String]) -> crate::Result<()> {
    let next = args.first().map(String::as_str) != Some("prev");
    // A switcher is open: tell it to move on.
    if let Ok(mut s) = UnixStream::connect(socket()) {
        let _ = s.write_all(if next { b"next\n" } else { b"prev\n" });
        return Ok(());
    }
    // Listen first, so a quick second Alt+Tab finds this one.
    let _ = std::fs::create_dir_all(home::runtime_dir());
    let _ = std::fs::remove_file(socket());
    let listener = UnixListener::bind(socket())?;
    listener.set_nonblocking(true)?;

    let out = Command::new("hyprctl").args(["clients", "-j"]).output()?;
    let mut wins = parse_clients(&String::from_utf8_lossy(&out.stdout));
    wins.truncate(MAX);
    if wins.len() < 2 {
        let _ = std::fs::remove_file(socket());
        // Nothing to switch between: bring the one window forward, if any.
        if let Some(w) = wins.first() {
            focus(w);
        }
        return Ok(());
    }

    let window = layer::install()?;
    let ui = SwitcherWindow::new()?;
    wx_exact_icons!(ui.global::<Icons>());
    ui.set_dark(crate::dark());
    let installed = apps::installed();
    // The tiles, now and again once the surface's scale is known (or
    // changes): apps' own icons are scaled to the pixels they take.
    let show = {
        let (ui, wins) = (ui.as_weak(), wins.clone());
        move || {
            let Some(ui) = ui.upgrade() else { return };
            let icons = ui.global::<Icons>();
            let items: Vec<SwitchItem> = wins
                .iter()
                .map(|w| {
                    let (app, _) = apps::for_window(&installed, &w.class, &w.title);
                    // SwitchTile's own-icon size in switcher.slint.
                    let (icon, own) = apps::image(&icons, &app, 64);
                    SwitchItem {
                        icon,
                        own,
                        ink: app.ink(),
                        name: app.name.as_str().into(),
                        title: w.title.as_str().into(),
                    }
                })
                .collect();
            ui.set_items(ModelRc::new(VecModel::from(items)));
        }
    };
    show();
    layer::on_scale(move |_| show());
    ui.set_selected(first_pick(wins.len(), next) as i32);

    // What to bring forward once the surface is gone; None: nothing (Esc).
    let chosen: Rc<Cell<Option<usize>>> = Rc::default();
    let done = {
        let chosen = chosen.clone();
        move |i: Option<usize>| {
            chosen.set(i);
            layer::quit();
        }
    };
    let d = done.clone();
    ui.on_picked(move |i| d(usize::try_from(i).ok()));
    let d = done.clone();
    ui.on_cancelled(move || d(None));

    // Alt let go: pick. The first word on modifiers comes when the surface
    // gets the keyboard; if none comes, the pick is made after a second so a
    // switcher that never got the keyboard doesn't stay up.
    let heard = Rc::new(Cell::new(false));
    let (w, d, h) = (ui.as_weak(), done.clone(), heard.clone());
    layer::on_alt(move |alt| {
        h.set(true);
        if !alt && let Some(u) = w.upgrade() {
            d(usize::try_from(u.get_selected()).ok());
        }
    });

    // Moves from later runs, and the safety pick.
    let started = Instant::now();
    let timer = Timer::default();
    let (w, d) = (ui.as_weak(), done.clone());
    timer.start(TimerMode::Repeated, Duration::from_millis(10), move || {
        let Some(u) = w.upgrade() else { return };
        while let Ok((mut s, _)) = listener.accept() {
            let _ = s.set_read_timeout(Some(Duration::from_millis(50)));
            let mut buf = [0u8; 16];
            let n = s.read(&mut buf).unwrap_or(0);
            match &buf[..n] {
                b"prev\n" => u.invoke_step(-1),
                _ => u.invoke_step(1),
            }
        }
        if !heard.get() && started.elapsed() > Duration::from_secs(1) {
            heard.set(true);
            d(usize::try_from(u.get_selected()).ok());
        }
    });

    let (pw, ph) = (ui.get_surface_w(), ui.get_surface_h());
    ui.show()?;
    let r = layer::run(
        window,
        layer::Placement {
            namespace: "wx-switch",
            layer: Layer::Overlay,
            // No edges: the compositor puts it in the middle of the screen.
            anchor: Anchor::empty(),
            width: pw.ceil() as u32,
            height: ph.ceil() as u32,
            exclusive_zone: -1,
            keyboard: KeyboardInteractivity::Exclusive,
            input_height: 0,
        },
    );
    let _ = std::fs::remove_file(socket());
    drop(timer);
    if let Some(w) = chosen.get().and_then(|i| wins.get(i)) {
        focus(w);
    }
    r
}

/// Bring a window forward and raise it, as a click on it would. The raise
/// names the window, so it lands on the pick even if the focus was refused.
/// (`bring_to_top` raises whichever window has focus: the old one, when the
/// switcher still held the keyboard, R2.20.)
fn focus(w: &Client) {
    for cmd in dispatches(&w.address) {
        let _ = Command::new("hyprctl").args(["dispatch", &cmd]).status();
    }
}

/// The hyprctl dispatches that focus and raise the window at `address`.
fn dispatches(address: &str) -> [String; 2] {
    let a = address.replace(['"', '\\'], "");
    [
        format!("hl.dsp.focus({{ window = \"address:{a}\" }})"),
        format!("hl.dsp.window.alter_zorder({{ mode = \"top\", window = \"address:{a}\" }})"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_mapped_windows_last_used_first() {
        let json = r#"[
            {"address":"0xa","mapped":true,"class":"foot","title":"~","focusHistoryID":2,"workspace":{"id":1,"name":"1"}},
            {"address":"0xb","mapped":true,"class":"chromium","title":"News","focusHistoryID":0,"workspace":{"id":1,"name":"1"}},
            {"address":"0xc","mapped":false,"class":"ghost","title":"","focusHistoryID":1,"workspace":{"id":-1,"name":""}},
            {"address":"0xd","mapped":true,"class":"org.wixzel.Files","title":"Home","focusHistoryID":1,"workspace":{"id":-98,"name":"special:minimized"}},
            {"address":"0xe","mapped":true,"class":"","title":"","focusHistoryID":3,"workspace":{"id":1,"name":"1"}}
        ]"#;
        let v = parse_clients(json);
        let a: Vec<&str> = v.iter().map(|c| c.address.as_str()).collect();
        assert_eq!(a, ["0xb", "0xd", "0xa"]);
        assert_eq!(v[1].class, "org.wixzel.Files");
        assert!(parse_clients("not json").is_empty());
    }

    #[test]
    fn starts_on_the_window_before_or_the_last() {
        assert_eq!(first_pick(3, true), 1);
        assert_eq!(first_pick(3, false), 2);
        assert_eq!(first_pick(2, false), 1);
        assert_eq!(first_pick(1, true), 0);
    }

    #[test]
    fn focuses_and_raises_the_pick_by_address() {
        let [f, r] = dispatches("0xb");
        assert_eq!(f, r#"hl.dsp.focus({ window = "address:0xb" })"#);
        assert_eq!(
            r,
            r#"hl.dsp.window.alter_zorder({ mode = "top", window = "address:0xb" })"#
        );
        // A quote can't end the Lua string early.
        let [f, _] = dispatches("0x\"b\\");
        assert_eq!(f, r#"hl.dsp.focus({ window = "address:0xb" })"#);
    }
}
