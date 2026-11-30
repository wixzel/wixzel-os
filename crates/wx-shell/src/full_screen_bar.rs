//! `wx-shell full-screen-bar ADDRESS`: the title bar of a window in full
//! screen (Pi build 134). Full screen hides the title bar, so once a window
//! went full screen from its menu there was no way back. This waits as a
//! thin strip along the top edge; the pointer reaching it slides the bar
//! down, with the window's title, Leave full screen and Close, and the
//! window's menu on a right-click. It goes when the window leaves full
//! screen or closes.
//!
//! The window menu's Full screen starts it ([`spawn`]).

use std::{cell::Cell, rc::Rc, time::Duration};

use slint::{ComponentHandle, Timer, TimerMode};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

use crate::{snap, window_menu};

/// How many pixels at the top edge wake the bar.
const STRIP: u32 = 2;
/// The bar's height, as the title bar's (Desktop.titlebar-height).
const HEIGHT: u32 = 40;

/// Start the bar for the window at `address`, as its own process: the
/// menu that asks for it goes away right after.
pub(crate) fn spawn(address: &str) {
    let exe = std::env::current_exe().unwrap_or_else(|_| "wx-shell".into());
    let _ = std::process::Command::new(exe)
        .args(["full-screen-bar", address])
        .spawn();
}

/// The window, if it's still there: (in full screen, title).
pub(crate) fn window(clients: &serde_json::Value, address: &str) -> Option<(bool, String)> {
    let c = clients
        .as_array()?
        .iter()
        .find(|c| c["address"].as_str() == Some(address))?;
    Some((
        c["fullscreen"].as_i64() == Some(2),
        c["title"].as_str().unwrap_or_default().to_owned(),
    ))
}

/// The full-screen expression for the window at `a`: on or off.
fn full_screen(a: &str, on: bool) -> String {
    format!(
        "hl.dsp.window.fullscreen({{ mode = \"fullscreen\", action = \"{}\", window = \"address:{a}\" }})",
        if on { "set" } else { "unset" }
    )
}

pub(crate) fn run(args: &[String]) -> crate::Result<()> {
    // Super+F: the focused window into full screen, with the bar, or out.
    if args.first().map(String::as_str) == Some("--toggle") {
        let active = snap::hyprctl_json("activewindow");
        let Some(a) = active["address"].as_str().and_then(window_menu::address) else {
            return Ok(());
        };
        if active["fullscreen"].as_i64() == Some(2) {
            snap::dispatch(&full_screen(a, false));
            return Ok(());
        }
        snap::dispatch(&full_screen(a, true));
        return run(&[a.to_owned()]);
    }
    let Some(a) = args
        .first()
        .and_then(|a| window_menu::address(a))
        .map(str::to_owned)
    else {
        return Err("full-screen-bar: give the window's address (0x...), or --toggle".into());
    };

    let win = crate::layer::install()?;
    let ui = crate::FullScreenBar::new()?;
    ui.set_dark(crate::dark());
    if let Some((_, title)) = window(&snap::hyprctl_json("clients"), &a) {
        ui.set_window_title(title.into());
    }

    // Leave full screen, and the bar goes with it.
    let leave = {
        let a = a.clone();
        move || {
            snap::dispatch(&full_screen(&a, false));
            crate::layer::quit();
        }
    };
    ui.on_leave(leave);
    {
        let a = a.clone();
        ui.on_close_window(move || {
            snap::dispatch(&format!(
                "hl.dsp.window.close({{ window = \"address:{a}\" }})"
            ));
            crate::layer::quit();
        });
    }
    {
        let a = a.clone();
        ui.on_menu(move || {
            let (x, y) = window_menu::pointer_on_monitor();
            if let Ok(exe) = std::env::current_exe()
                && let Ok(mut menu) = std::process::Command::new(exe)
                    .args(["window-menu", &a, &x.to_string(), &y.to_string()])
                    .spawn()
            {
                // Reaped when it closes, so the bar leaves no zombies.
                std::thread::spawn(move || menu.wait());
            }
        });
    }

    // Shown while the pointer is on the surface; hidden a moment after it
    // leaves, so a quick pass over the edge doesn't flicker it.
    let hide = Rc::new(Timer::default());
    let inside = Rc::new(Cell::new(false));
    {
        let w = ui.as_weak();
        let hide = hide.clone();
        let inside = inside.clone();
        crate::layer::on_pointer(move |on| {
            inside.set(on);
            let Some(u) = w.upgrade() else { return };
            if on {
                hide.stop();
                u.set_shown(true);
                crate::layer::set_input_top(0);
            } else {
                let w = w.clone();
                let inside = inside.clone();
                hide.start(
                    TimerMode::SingleShot,
                    Duration::from_millis(400),
                    move || {
                        if let Some(u) = w.upgrade()
                            && !inside.get()
                        {
                            u.set_shown(false);
                            crate::layer::set_input_top(STRIP);
                        }
                    },
                );
            }
        });
    }

    // Gone with the window's full screen (left by a key, the app or another
    // menu) or the window itself; the title follows the window's.
    let watch = Timer::default();
    {
        let w = ui.as_weak();
        let a = a.clone();
        watch.start(
            TimerMode::Repeated,
            Duration::from_millis(500),
            move || match window(&snap::hyprctl_json("clients"), &a) {
                Some((true, title)) => {
                    if let Some(u) = w.upgrade()
                        && u.get_window_title().as_str() != title
                    {
                        u.set_window_title(title.into());
                    }
                }
                _ => crate::layer::quit(),
            },
        );
    }

    crate::layer::set_input_top(STRIP);
    ui.show()?;
    crate::layer::run(
        win,
        crate::layer::Placement {
            namespace: "wx-full-screen-bar",
            layer: Layer::Overlay,
            anchor: Anchor::TOP | Anchor::LEFT | Anchor::RIGHT,
            width: 0,
            height: HEIGHT,
            exclusive_zone: 0,
            keyboard: KeyboardInteractivity::None,
            input_height: 0,
        },
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bar_follows_its_window() {
        let clients = serde_json::json!([
            { "address": "0xa", "fullscreen": 2, "title": "Video" },
            { "address": "0xb", "fullscreen": 1, "title": "Files" },
        ]);
        assert_eq!(window(&clients, "0xa"), Some((true, "Video".into())));
        // Maximised isn't full screen: the bar goes.
        assert_eq!(window(&clients, "0xb"), Some((false, "Files".into())));
        assert_eq!(window(&clients, "0xc"), None);
    }

    #[test]
    fn full_screen_acts_on_that_window() {
        let on = full_screen("0xab", true);
        assert!(on.contains(r#"action = "set""#), "{on}");
        assert!(on.contains(r#"window = "address:0xab""#), "{on}");
        assert!(full_screen("0xab", false).contains(r#"action = "unset""#));
    }
}
