//! The main display (docs/milestones/m4-settings.md, "More than one
//! display"): the dock, the desktop, the ask bar and Home open on the
//! display Settings saved as the main one (`main CONNECTOR` in
//! `~/.config/wixzel/display`), instead of wherever the compositor puts a
//! new surface. Nothing saved, or the main one unplugged: the compositor
//! chooses, as before.

use std::{cell::RefCell, path::PathBuf};

use smithay_client_toolkit::{
    output::{OutputHandler, OutputState},
    reexports::client::{Connection, QueueHandle, globals::GlobalList, protocol::wl_output},
};

/// The surfaces that open on the main display.
const ON_MAIN: &[&str] = &[
    "wx-dock",
    "wx-desktop",
    "wx-ask",
    "wx-home",
    "wx-status",
    "wx-app-menu",
    "wx-toast",
];

/// Of those, the ones that stay open. Placed elsewhere because the main
/// display was unplugged, they end when it comes back, and the session
/// starts them again on it (desktop.lua).
const COME_BACK: &[&str] = &["wx-dock", "wx-desktop"];

thread_local! {
    /// The main display this surface is waiting for, if it isn't on it.
    static WAITING_FOR: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// The main display's connector in the saved file's text (the last
/// `main` line, as Settings reads it).
pub(crate) fn main_name(text: &str) -> Option<String> {
    text.lines().rev().find_map(|l| {
        let mut f = l.split_whitespace();
        match (f.next(), f.next(), f.next()) {
            (Some("main"), Some(o), None) if connector(o) => Some(o.to_owned()),
            _ => None,
        }
    })
}

/// Connector names as the kernel makes them: `HDMI-A-1`, `DP-2`, `eDP-1`.
fn connector(s: &str) -> bool {
    !s.is_empty() && s.len() <= 32 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

fn saved_file() -> PathBuf {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config")
        });
    config.join("wixzel/display")
}

/// The output a surface named `namespace` should open on, if it's one that
/// goes on the main display and that display is connected.
pub(crate) fn output_for(
    conn: &Connection,
    globals: &GlobalList,
    namespace: &str,
) -> Option<wl_output::WlOutput> {
    if !ON_MAIN.contains(&namespace) {
        return None;
    }
    let name = main_name(&std::fs::read_to_string(saved_file()).ok()?)?;
    let found = output_named(conn, globals, &name);
    if found.is_none() && COME_BACK.contains(&namespace) {
        WAITING_FOR.with(|w| *w.borrow_mut() = Some(name));
    }
    found
}

/// Whether an output just connected is the main display this surface is
/// waiting for.
pub(crate) fn awaited(name: Option<&str>) -> bool {
    WAITING_FOR.with(|w| name.is_some() && w.borrow().as_deref() == name)
}

/// Reads the outputs' names on a queue of its own, before the surface
/// exists (a layer surface's output is set when it's made).
struct Probe {
    outputs: OutputState,
}

impl OutputHandler for Probe {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

smithay_client_toolkit::delegate_dispatch2!(Probe);

fn output_named(
    conn: &Connection,
    globals: &GlobalList,
    name: &str,
) -> Option<wl_output::WlOutput> {
    let mut queue = conn.new_event_queue::<Probe>();
    let qh = queue.handle();
    let mut probe = Probe {
        outputs: OutputState::new(globals, &qh),
    };
    // The names come in the outputs' first events (wl_output 4, or the
    // xdg-output ones asked for after those).
    for _ in 0..2 {
        queue.roundtrip(&mut probe).ok()?;
    }
    let outputs = &probe.outputs;
    outputs
        .outputs()
        .find(|o| outputs.info(o).and_then(|i| i.name).as_deref() == Some(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_main_display_from_the_saved_file() {
        let text = "# Written by Settings\nmain eDP-1\nmirror off\neDP-1 2256x1504@60 1.5\n";
        assert_eq!(main_name(text).as_deref(), Some("eDP-1"));
        assert_eq!(main_name("HDMI-A-1 2560x1440@60 1.25\n"), None);
        assert_eq!(main_name("main $(rm -rf)\nmain a b\n"), None);
        assert_eq!(
            main_name("main DP-1\nmain HDMI-A-1\n").as_deref(),
            Some("HDMI-A-1")
        );
    }

    #[test]
    fn only_the_shell_s_own_parts_go_on_the_main_display() {
        for n in ["wx-dock", "wx-desktop", "wx-ask", "wx-home"] {
            assert!(ON_MAIN.contains(&n), "{n}");
        }
        // These follow the window or the pointer, wherever it is.
        for n in [
            "wx-snap-preview",
            "wx-switch",
            "wx-window-menu",
            "wx-login",
            "wx-voice",
        ] {
            assert!(!ON_MAIN.contains(&n), "{n}");
        }
        assert!(COME_BACK.iter().all(|n| ON_MAIN.contains(n)));
    }

    #[test]
    fn waits_only_for_the_display_named() {
        assert!(!awaited(Some("eDP-1")));
        WAITING_FOR.with(|w| *w.borrow_mut() = Some("HDMI-A-1".into()));
        assert!(awaited(Some("HDMI-A-1")));
        assert!(!awaited(Some("eDP-1")));
        assert!(!awaited(None));
    }
}
