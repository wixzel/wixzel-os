//! `wx-shell window-menu ADDRESS X Y`: a window's menu, from a right-click on
//! its title bar (m4-pi-issues R2.64). The title bar plugin (hyprbars, our
//! patch's menu_cmd) runs it with the window's address and the pointer's
//! place on the window's screen; the menu opens there, in the dock menu's
//! surface (`AppMenuWindow`), and acts on the window by its address.
//!
//! Rows: Minimise, Maximise (Restore when maximised), Full screen (Leave
//! full screen), and Close after a line.

use std::time::Duration;

use slint::{ComponentHandle, ModelRc, Timer, TimerMode, VecModel};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

use crate::{
    MenuItem, MenuKind,
    snap::{self, Rect},
};

/// What the menu knows about the window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct State {
    pub maximised: bool,
    pub full_screen: bool,
}

/// The rows, as (id, label).
pub(crate) fn rows(s: State) -> Vec<(&'static str, &'static str)> {
    vec![
        ("minimise", "Minimise"),
        ("maximise", if s.maximised { "Restore" } else { "Maximise" }),
        (
            "full",
            if s.full_screen {
                "Leave full screen"
            } else {
                "Full screen"
            },
        ),
        ("close", "Close"),
    ]
}

/// A window address as Hyprland prints it (`0x` and hex digits), or None:
/// it goes into a Lua expression for `hyprctl dispatch`.
pub(crate) fn address(a: &str) -> Option<&str> {
    let hex = a.strip_prefix("0x")?;
    (!hex.is_empty() && hex.len() <= 16 && hex.bytes().all(|b| b.is_ascii_hexdigit())).then_some(a)
}

/// The `hyprctl dispatch` expression for a row, on the window at `a`.
pub(crate) fn action(id: &str, a: &str, s: State) -> Option<String> {
    let w = format!("window = \"address:{a}\"");
    Some(match id {
        "minimise" => format!(
            "hl.dsp.window.move({{ workspace = \"special:minimized\", follow = false, {w} }})"
        ),
        // Wixzel's maximise toggles (hyprland-xdg-states.patch).
        "maximise" => format!(
            "hl.dsp.window.fullscreen({{ mode = \"maximized\", action = \"toggle\", {w} }})"
        ),
        "full" => format!(
            "hl.dsp.window.fullscreen({{ mode = \"fullscreen\", action = \"{}\", {w} }})",
            if s.full_screen { "unset" } else { "set" }
        ),
        "close" => format!("hl.dsp.window.close({{ {w} }})"),
        _ => return None,
    })
}

/// The window's state, from `hyprctl clients -j` and `monitors -j`.
fn state_of(a: &str) -> State {
    let clients = snap::hyprctl_json("clients");
    let Some(c) = clients
        .as_array()
        .and_then(|cs| cs.iter().find(|c| c["address"].as_str() == Some(a)))
    else {
        return State::default();
    };
    let full = c["fullscreen"].as_i64().unwrap_or(0);
    let now = Rect {
        x: c["at"][0].as_i64().unwrap_or(0),
        y: c["at"][1].as_i64().unwrap_or(0),
        w: c["size"][0].as_i64().unwrap_or(0),
        h: c["size"][1].as_i64().unwrap_or(0),
    };
    let id = c["monitor"].as_i64();
    let monitors = snap::hyprctl_json("monitors");
    let area = monitors
        .as_array()
        .and_then(|ms| ms.iter().find(|m| m["id"].as_i64() == id))
        .and_then(snap::area);
    State {
        maximised: full == 1 || (full == 0 && area.is_some_and(|ar| snap::fills(ar, now))),
        full_screen: full == 2,
    }
}

fn items(icons: &crate::Icons<'_>, rows: &[(&'static str, &'static str)]) -> Vec<MenuItem> {
    let mut out = Vec::new();
    for (id, label) in rows {
        if *id == "close" {
            out.push(MenuItem {
                kind: MenuKind::Separator,
                ..Default::default()
            });
        }
        let icon = match *id {
            "minimise" => icons.get_minus_bold(),
            "maximise" => icons.get_square_bold(),
            "full" => icons.get_app_window(),
            _ => icons.get_x(),
        };
        out.push(MenuItem {
            kind: MenuKind::Action,
            id: (*id).into(),
            label: (*label).into(),
            icon,
            ..Default::default()
        });
    }
    out
}

/// Which of `clients` (`hyprctl clients -j`) belongs to process `pid`: the
/// focused one if it has several windows, else the first. Our own apps draw
/// their own frame, so they ask for their menu by pid (`--pid`).
pub(crate) fn window_of_pid(clients: &serde_json::Value, pid: i64) -> Option<String> {
    let mine: Vec<_> = clients
        .as_array()?
        .iter()
        .filter(|c| c["pid"].as_i64() == Some(pid))
        .collect();
    let c = mine
        .iter()
        .find(|c| c["focusHistoryID"].as_i64() == Some(0))
        .or(mine.first())?;
    address(c["address"].as_str()?).map(str::to_owned)
}

/// The pointer on the monitor it's on, as hyprbars gives it: `cursorpos`
/// less the monitor's top-left corner.
pub(crate) fn pointer_on_monitor() -> (f32, f32) {
    let at = snap::hyprctl_json("cursorpos");
    let (px, py) = (
        at["x"].as_f64().unwrap_or(0.0),
        at["y"].as_f64().unwrap_or(0.0),
    );
    let monitors = snap::hyprctl_json("monitors");
    let corner = monitors.as_array().and_then(|ms| {
        ms.iter().find_map(|m| {
            let (x, y) = (m["x"].as_f64()?, m["y"].as_f64()?);
            let s = m["scale"].as_f64().filter(|s| *s > 0.0).unwrap_or(1.0);
            let (w, h) = (m["width"].as_f64()? / s, m["height"].as_f64()? / s);
            (px >= x && px < x + w && py >= y && py < y + h).then_some((x, y))
        })
    });
    let (x, y) = corner.unwrap_or((0.0, 0.0));
    ((px - x).max(0.0) as f32, (py - y).max(0.0) as f32)
}

pub(crate) fn run(args: &[String]) -> crate::Result<()> {
    let num = |i: usize| {
        args.get(i)
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite() && *v >= 0.0)
            .unwrap_or(0.0)
    };
    let (a, x, y) = if args.first().map(String::as_str) == Some("--pid") {
        let pid = args.get(1).and_then(|p| p.parse::<i64>().ok());
        let Some(a) = pid.and_then(|p| window_of_pid(&snap::hyprctl_json("clients"), p)) else {
            return Err("window-menu: no window of that process".into());
        };
        let (x, y) = pointer_on_monitor();
        (a, x, y)
    } else {
        let Some(a) = args.first().and_then(|a| address(a)).map(str::to_owned) else {
            return Err(
                "window-menu: give the window's address (0x...), then x and y; or --pid PID".into(),
            );
        };
        (a, num(1), num(2))
    };
    let st = state_of(&a);
    let rows = rows(st);

    let window = crate::layer::install()?;
    let ui = crate::AppMenuWindow::new()?;
    wx_exact_icons!(ui.global::<crate::Icons>());
    ui.set_dark(crate::dark());
    ui.set_items(ModelRc::new(VecModel::from(items(
        &ui.global::<crate::Icons>(),
        &rows,
    ))));
    ui.set_at_x(x);
    ui.set_at_y(y);
    ui.on_activated(move |id| {
        if let Some(lua) = action(id.as_str(), &a, st) {
            snap::dispatch(&lua);
            // In full screen the title bar is gone: the bar at the top edge
            // brings it back, with a way out (full_screen_bar).
            if id.as_str() == "full" && !st.full_screen {
                crate::full_screen_bar::spawn(&a);
            }
        }
    });
    ui.on_closed(crate::layer::quit);
    ui.show()?;
    // Once the surface is configured, as the dock's menu does.
    let opener = Timer::default();
    let w = ui.as_weak();
    opener.start(
        TimerMode::SingleShot,
        Duration::from_millis(16),
        move || {
            if let Some(u) = w.upgrade() {
                u.invoke_show();
            }
        },
    );
    crate::layer::run(
        window,
        crate::layer::Placement {
            namespace: "wx-window-menu",
            layer: Layer::Overlay,
            anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
            width: 0,
            height: 0,
            exclusive_zone: 0,
            // The menu's arrows, Enter and Esc.
            keyboard: KeyboardInteractivity::Exclusive,
            input_height: 0,
        },
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_hyprland_address_is_taken() {
        assert_eq!(address("0x55d1c0a3f2b0"), Some("0x55d1c0a3f2b0"));
        for bad in ["", "0x", "55d1", "0x55\" })", "0xzz", "0x12345678901234567"] {
            assert_eq!(address(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn our_apps_find_their_window_by_pid() {
        let clients = serde_json::json!([
            { "address": "0x1", "pid": 7, "focusHistoryID": 3 },
            { "address": "0x2", "pid": 9, "focusHistoryID": 2 },
            { "address": "0x3", "pid": 7, "focusHistoryID": 0 },
        ]);
        // Its focused window, when it has several.
        assert_eq!(window_of_pid(&clients, 7).as_deref(), Some("0x3"));
        assert_eq!(window_of_pid(&clients, 9).as_deref(), Some("0x2"));
        assert_eq!(window_of_pid(&clients, 4), None);
    }

    #[test]
    fn rows_follow_the_window() {
        let plain = rows(State::default());
        let ids: Vec<_> = plain.iter().map(|r| r.0).collect();
        assert_eq!(ids, ["minimise", "maximise", "full", "close"]);
        assert_eq!(plain[1].1, "Maximise");
        let maxed = rows(State {
            maximised: true,
            full_screen: true,
        });
        assert_eq!(maxed[1].1, "Restore");
        assert_eq!(maxed[2].1, "Leave full screen");
    }

    #[test]
    fn each_row_acts_on_that_window() {
        let s = State::default();
        for id in ["minimise", "maximise", "full", "close"] {
            let lua = action(id, "0xab", s).unwrap();
            assert!(lua.contains(r#"window = "address:0xab""#), "{lua}");
        }
        assert!(
            action("full", "0xab", s)
                .unwrap()
                .contains(r#"action = "set""#)
        );
        let full = State {
            full_screen: true,
            ..s
        };
        assert!(
            action("full", "0xab", full)
                .unwrap()
                .contains(r#"action = "unset""#)
        );
        assert_eq!(action("rm -rf", "0xab", s), None);
    }
}
