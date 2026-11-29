//! Right-click menus on apps (R2.34): an app in the dock, and an app in
//! Home's All apps. Both show the rows that fit what they know of the app.
//!
//! The dock is too short to hold a menu, so its menu is a surface of its own,
//! `wx-shell app-menu`, which prints the id of the row picked (nothing when
//! it's closed without a pick) and the dock acts on it. Home's menu is drawn
//! inside Home.

use std::{
    io::{Read, Write},
    process::{Command, Stdio},
    sync::mpsc::{Receiver, channel},
    time::Duration,
};

use slint::{ComponentHandle, ModelRc, Timer, TimerMode, VecModel};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

use crate::{MenuItem, MenuKind};

/// What a menu knows about the app it's for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Facts {
    /// It has a program to start (a window no installed app owns has none).
    pub can_open: bool,
    /// It's an installed app, so it can be pinned.
    pub can_pin: bool,
    pub pinned: bool,
    /// How many windows it has open.
    pub windows: usize,
}

/// A row: what it does (the id the menu hands back) and what it says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Row {
    pub id: &'static str,
    pub label: String,
}

fn row(id: &'static str, label: impl Into<String>) -> Row {
    Row {
        id,
        label: label.into(),
    }
}

/// The rows for an app: Open (New window while it has one), Pin to dock or
/// Unpin from dock, and Close for its windows.
pub(crate) fn rows(f: Facts) -> Vec<Row> {
    let mut r = Vec::new();
    if f.can_open {
        r.push(row(
            "open",
            if f.windows > 0 { "New window" } else { "Open" },
        ));
    }
    if f.can_pin {
        r.push(if f.pinned {
            row("unpin", "Unpin from dock")
        } else {
            row("pin", "Pin to dock")
        });
    }
    match f.windows {
        0 => {}
        1 => r.push(row("close", "Close window")),
        n => r.push(row("close", format!("Close {n} windows"))),
    }
    r
}

/// The rows as the context menu's items, with a line before Close.
pub(crate) fn items(icons: &crate::Icons<'_>, rows: &[Row]) -> Vec<MenuItem> {
    let mut out = Vec::new();
    for r in rows {
        if r.id == "close" && !out.is_empty() {
            out.push(MenuItem {
                kind: MenuKind::Separator,
                ..Default::default()
            });
        }
        let icon = match r.id {
            "open" => icons.get_app_window(),
            "close" => icons.get_x(),
            _ => icons.get_push_pin(),
        };
        out.push(MenuItem {
            kind: MenuKind::Action,
            id: r.id.into(),
            label: r.label.as_str().into(),
            icon,
            ..Default::default()
        });
    }
    out
}

/// `wx-shell app-menu`'s arguments: the facts, the app's left edge from the
/// screen's left, and how far above the screen's bottom the menu stops.
fn args(f: Facts, x: f32, above: f32) -> Vec<String> {
    let mut a = vec![
        "--x".to_owned(),
        format!("{x}"),
        "--above".to_owned(),
        format!("{above}"),
        "--windows".to_owned(),
        f.windows.to_string(),
    ];
    for (on, flag) in [
        (f.can_open, "--can-open"),
        (f.can_pin, "--can-pin"),
        (f.pinned, "--pinned"),
    ] {
        if on {
            a.push(flag.to_owned());
        }
    }
    a
}

fn parse(args: &[String]) -> (Facts, f32, f32) {
    let has = |name: &str| args.iter().any(|a| a == name);
    let num = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite() && *v >= 0.0)
    };
    let facts = Facts {
        can_open: has("--can-open"),
        can_pin: has("--can-pin"),
        pinned: has("--pinned"),
        windows: num("--windows").map_or(0, |n| n as usize),
    };
    (
        facts,
        num("--x").unwrap_or(0.0),
        num("--above").unwrap_or(0.0),
    )
}

/// `wx-shell app-menu …`: show the menu, print the row picked, and close.
pub(crate) fn run(args: &[String]) -> crate::Result<()> {
    let (facts, x, above) = parse(args);
    let rows = rows(facts);
    if rows.is_empty() {
        return Ok(());
    }
    let window = crate::layer::install()?;
    let ui = crate::AppMenuWindow::new()?;
    wx_exact_icons!(ui.global::<crate::Icons>());
    ui.set_dark(crate::dark());
    let menu = items(&ui.global::<crate::Icons>(), &rows);
    ui.set_items(ModelRc::new(VecModel::from(menu)));
    ui.set_at_x(x);
    ui.set_above(above);
    ui.on_activated(|id| {
        let mut out = std::io::stdout();
        let _ = writeln!(out, "{id}");
        let _ = out.flush();
    });
    ui.on_closed(crate::layer::quit);
    ui.show()?;
    // Once the surface is configured, so the menu opens from its bottom.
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
            namespace: "wx-app-menu",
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

/// Open the dock's menu for an app. The row picked (empty when none) comes
/// back on the receiver once the menu closes.
pub(crate) fn open(f: Facts, x: f32, above: f32) -> Option<Receiver<String>> {
    let me = std::env::current_exe().ok()?;
    let mut child = Command::new(me)
        .arg("app-menu")
        .args(args(f, x, above))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| eprintln!("wx-shell: couldn't open the app's menu: {e}"))
        .ok()?;
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let mut picked = String::new();
        if let Some(mut out) = child.stdout.take() {
            let _ = out.read_to_string(&mut picked);
        }
        let _ = child.wait();
        let _ = tx.send(picked.trim().to_owned());
    });
    Some(rx)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(f: Facts) -> Vec<&'static str> {
        rows(f).iter().map(|r| r.id).collect()
    }

    #[test]
    fn rows_fit_what_is_known() {
        let pinned_shut = Facts {
            can_open: true,
            can_pin: true,
            pinned: true,
            windows: 0,
        };
        assert_eq!(ids(pinned_shut), ["open", "unpin"]);
        assert_eq!(rows(pinned_shut)[0].label, "Open");
        assert_eq!(rows(pinned_shut)[1].label, "Unpin from dock");

        let open_unpinned = Facts {
            pinned: false,
            windows: 3,
            ..pinned_shut
        };
        assert_eq!(ids(open_unpinned), ["open", "pin", "close"]);
        let r = rows(open_unpinned);
        assert_eq!(r[0].label, "New window");
        assert_eq!(r[1].label, "Pin to dock");
        assert_eq!(r[2].label, "Close 3 windows");

        // A window no installed app owns: only closing it.
        let stray = Facts {
            windows: 1,
            ..Facts::default()
        };
        assert_eq!(rows(stray), vec![row("close", "Close window")]);
        assert!(rows(Facts::default()).is_empty());
    }

    #[test]
    fn the_menu_reads_back_what_the_dock_sent() {
        let f = Facts {
            can_open: true,
            can_pin: true,
            pinned: false,
            windows: 2,
        };
        assert_eq!(parse(&args(f, 412.5, 70.0)), (f, 412.5, 70.0));
        assert_eq!(
            parse(&args(Facts::default(), 0.0, 0.0)),
            (Facts::default(), 0.0, 0.0)
        );
        // Nonsense numbers fall back rather than placing it off screen.
        let bad: Vec<String> = ["--x", "-5", "--above", "NaN", "--windows", "x"]
            .map(String::from)
            .to_vec();
        assert_eq!(parse(&bad), (Facts::default(), 0.0, 0.0));
    }
}
