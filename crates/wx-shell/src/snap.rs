//! `wx-shell snap left|right|up|down`: the window keys (m4-pi-issues R2.65).
//! Super+←/→ fill the left or right half of the screen above the dock,
//! Super+↑ maximises, Super+↓ restores (a maximised window, or one snapped
//! to a half, goes back to where it was) and otherwise minimises. Dragging a
//! window's title bar to a screen edge runs the same command (hyprbars).
//!
//! Wixzel's windows float (desktop.lua), so a half is just a position and a
//! size. What a window was before it snapped is kept in
//! `$XDG_RUNTIME_DIR/wixzel/snap`, one line per window.
//!
//! While a dragged title bar waits at an edge, `wx-shell snap preview
//! left|right|up` shows where the window will go, and `preview none` takes
//! it away ([`preview`]).

use std::process::Command;

use serde_json::Value;

/// The title bar above each window (tokens: titlebar-height) and the gap
/// kept round a snapped window (window-gap-outer).
const BAR: i64 = 40;
const GAP: i64 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Rect {
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side {
    Left,
    Right,
}

/// Where the screen's free area is: the monitor in logical pixels, less
/// what the dock and other bars reserve ([left, top, right, bottom]).
pub(crate) fn area(monitor: &Value) -> Option<Rect> {
    let scale = monitor["scale"].as_f64().filter(|s| *s > 0.0)?;
    let (mut w, mut h) = (monitor["width"].as_f64()?, monitor["height"].as_f64()?);
    // A monitor turned a quarter (transform 1, 3, 5, 7) swaps its sides.
    if monitor["transform"].as_i64().unwrap_or(0) % 2 == 1 {
        std::mem::swap(&mut w, &mut h);
    }
    let r: Vec<i64> = monitor["reserved"]
        .as_array()
        .map(|a| a.iter().map(|v| v.as_i64().unwrap_or(0)).collect())
        .unwrap_or_default();
    let get = |i: usize| r.get(i).copied().unwrap_or(0).max(0);
    let x = monitor["x"].as_i64()? + get(0);
    let y = monitor["y"].as_i64()? + get(1);
    let w = (w / scale).round() as i64 - get(0) - get(2);
    let h = (h / scale).round() as i64 - get(1) - get(3);
    (w > 0 && h > 0).then_some(Rect { x, y, w, h })
}

/// A half of `a`, for the window's own surface: its title bar sits above
/// it, and a gap is kept round the whole window and between the halves.
pub(crate) fn half(a: Rect, side: Side) -> Rect {
    let w = (a.w - 3 * GAP) / 2;
    let x = match side {
        Side::Left => a.x + GAP,
        Side::Right => a.x + a.w - GAP - w,
    };
    Rect {
        x,
        y: a.y + GAP + BAR,
        w,
        h: a.h - 2 * GAP - BAR,
    }
}

/// Whether a window at `now` is maximised: Wixzel's maximise (Hyprland
/// patch hyprland-xdg-states.patch) is a resize to the free area less the
/// title bar, not Hyprland's fullscreen mode, so `hyprctl` reports
/// `fullscreen: 0` and the size tells.
pub(crate) fn fills(a: Rect, now: Rect) -> bool {
    let near = |x: i64, y: i64| (x - y).abs() <= 4;
    near(now.x, a.x) && near(now.y, a.y + BAR) && near(now.w, a.w) && near(now.h, a.h - BAR)
}

/// The saved places, as `address x y w h` lines.
fn parse_saved(text: &str) -> Vec<(String, Rect)> {
    text.lines()
        .filter_map(|l| {
            let mut p = l.split_whitespace();
            let a = p.next()?.to_owned();
            let n: Vec<i64> = p.filter_map(|v| v.parse().ok()).collect();
            match n[..] {
                [x, y, w, h] if w > 0 && h > 0 => Some((a, Rect { x, y, w, h })),
                _ => None,
            }
        })
        .collect()
}

fn format_saved(saved: &[(String, Rect)]) -> String {
    saved
        .iter()
        .map(|(a, r)| format!("{a} {} {} {} {}\n", r.x, r.y, r.w, r.h))
        .collect()
}

fn saved_path() -> std::path::PathBuf {
    let run = std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_else(|| "/tmp".into());
    std::path::Path::new(&run).join("wixzel/snap")
}

fn load() -> Vec<(String, Rect)> {
    std::fs::read_to_string(saved_path())
        .map(|t| parse_saved(&t))
        .unwrap_or_default()
}

fn store(saved: &[(String, Rect)]) {
    let p = saved_path();
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(p, format_saved(saved));
}

pub(crate) fn hyprctl_json(what: &str) -> Value {
    Command::new("hyprctl")
        .args([what, "-j"])
        .output()
        .ok()
        .and_then(|o| serde_json::from_slice(&o.stdout).ok())
        .unwrap_or(Value::Null)
}

pub(crate) fn dispatch(lua: &str) {
    let _ = Command::new("hyprctl").args(["dispatch", lua]).status();
}

/// The window at `address`, moved and sized to `r` (its surface, not its
/// title bar).
fn place(address: &str, r: Rect) -> [String; 2] {
    let a = address.replace(['"', '\\'], "");
    [
        format!(
            "hl.dsp.window.resize({{ x = {}, y = {}, window = \"address:{a}\" }})",
            r.w, r.h
        ),
        format!(
            "hl.dsp.window.move({{ x = {}, y = {}, window = \"address:{a}\" }})",
            r.x, r.y
        ),
    ]
}

pub(crate) fn run(args: &[String]) -> crate::Result<()> {
    let how = args.first().map(String::as_str).unwrap_or("");
    if how == "preview" {
        return preview(args.get(1).map(String::as_str).unwrap_or("none"));
    }
    let win = hyprctl_json("activewindow");
    let Some(address) = win["address"].as_str().map(str::to_owned) else {
        return Ok(()); // no window in front: nothing to snap
    };
    // A minimised window lives in a hidden workspace; leave it there.
    if win["workspace"]["name"]
        .as_str()
        .is_some_and(|n| n.starts_with("special:"))
    {
        return Ok(());
    }
    let full = win["fullscreen"].as_i64().unwrap_or(0);
    let now = Rect {
        x: win["at"][0].as_i64().unwrap_or(0),
        y: win["at"][1].as_i64().unwrap_or(0),
        w: win["size"][0].as_i64().unwrap_or(0),
        h: win["size"][1].as_i64().unwrap_or(0),
    };
    let monitors = hyprctl_json("monitors");
    let id = win["monitor"].as_i64();
    let Some(a) = monitors
        .as_array()
        .and_then(|ms| ms.iter().find(|m| m["id"].as_i64() == id))
        .and_then(area)
    else {
        return Ok(());
    };
    let maxed = full == 0 && fills(a, now);
    let mut saved = load();
    let was = saved.iter().position(|(a, _)| *a == address);
    match how {
        "left" | "right" => {
            if full != 0 {
                dispatch(&unfullscreen(full));
            }
            // Keep where it was before its first snap, so ↓ can go back.
            if was.is_none() && full == 0 && !maxed && now.w > 0 && now.h > 0 {
                saved.push((address.clone(), now));
                store(&saved);
            }
            let side = if how == "left" {
                Side::Left
            } else {
                Side::Right
            };
            for cmd in place(&address, half(a, side)) {
                dispatch(&cmd);
            }
        }
        // Wixzel's maximise toggles, so only when it isn't maximised yet.
        "up" if full == 0 && !maxed => dispatch(MAXIMISE),
        "up" => {}
        "down" => {
            if full != 0 {
                dispatch(&unfullscreen(full));
            } else if maxed {
                dispatch(MAXIMISE); // back to the size it had
            } else if let Some(i) = was {
                let (_, r) = saved.remove(i);
                store(&saved);
                for cmd in place(&address, r) {
                    dispatch(&cmd);
                }
            } else {
                // What the title bar's minimise does (desktop.lua).
                dispatch(
                    r#"hl.dsp.window.move({ workspace = "special:minimized", follow = false })"#,
                );
            }
        }
        other => {
            return Err(format!("snap: unknown {other:?}; use left, right, up or down").into());
        }
    }
    Ok(())
}

/// Where the preview for `side` goes on a monitor whose free area is `a`,
/// from the monitor's top left corner (`mx`, `my`): the window's half with
/// its title bar, or the whole free area for maximise.
pub(crate) fn preview_rect(a: Rect, mx: i64, my: i64, side: &str) -> Option<Rect> {
    let r = match side {
        "left" | "right" => {
            let h = half(
                a,
                if side == "left" {
                    Side::Left
                } else {
                    Side::Right
                },
            );
            Rect {
                y: h.y - BAR,
                h: h.h + BAR,
                ..h
            }
        }
        "up" => a,
        _ => return None,
    };
    Some(Rect {
        x: r.x - mx,
        y: r.y - my,
        ..r
    })
}

fn preview_path() -> std::path::PathBuf {
    saved_path().with_file_name("snap-preview")
}

/// When this process started, in clock ticks since boot (/proc/self/stat
/// field 22): the order hyprbars started the previews in, which the order
/// they get to write their file may not keep.
fn started() -> u64 {
    std::fs::read_to_string("/proc/self/stat")
        .ok()
        .and_then(|s| {
            let rest = s.rsplit_once(')')?.1.to_owned();
            rest.split_whitespace().nth(19)?.parse().ok()
        })
        .unwrap_or(0)
}

/// Whose preview the file names: `"PID TICKS"`, or `"none TICKS"`.
fn parse_owner(text: &str) -> Option<(String, u64)> {
    let mut p = text.split_whitespace();
    let who = p.next()?.to_owned();
    Some((who, p.next()?.parse().ok()?))
}

/// `wx-shell snap preview SIDE`: a see-through surface over the screen that
/// takes no clicks, with a plate where the window will go (m4-pi-issues
/// R2.65). Only the newest preview stays: each writes its pid to
/// `$XDG_RUNTIME_DIR/wixzel/snap-preview`, and goes once someone else has.
/// `none` only writes the file. A preview left behind goes after 30 s.
fn preview(side: &str) -> crate::Result<()> {
    let path = preview_path();
    let me = started();
    // A later start already wrote the file: this one is out of date.
    if let Some((_, t)) = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| parse_owner(&t))
        && t > me
    {
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let who = if side == "none" {
        "none".to_owned()
    } else {
        std::process::id().to_string()
    };
    let mine = format!("{who} {me}\n");
    std::fs::write(&path, &mine)?;
    if side == "none" {
        return Ok(());
    }

    let monitors = hyprctl_json("monitors");
    let Some((m, a)) = monitors
        .as_array()
        .and_then(|ms| ms.iter().find(|m| m["focused"].as_bool() == Some(true)))
        .and_then(|m| Some((m, area(m)?)))
    else {
        return Ok(());
    };
    let (mx, my) = (m["x"].as_i64().unwrap_or(0), m["y"].as_i64().unwrap_or(0));
    let Some(r) = preview_rect(a, mx, my, side) else {
        return Err(format!("snap preview: unknown {side:?}; use left, right, up or none").into());
    };

    use slint::{ComponentHandle, Timer, TimerMode};
    use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};
    use std::time::{Duration, Instant};

    let win = crate::layer::install()?;
    let ui = crate::SnapPreview::new()?;
    ui.set_dark(crate::dark());
    ui.set_to_x(r.x as f32);
    ui.set_to_y(r.y as f32);
    ui.set_to_w(r.w as f32);
    ui.set_to_h(r.h as f32);
    // Shown a frame after the surface is up, so the plate grows in.
    let grow = Timer::default();
    {
        let w = ui.as_weak();
        grow.start(
            TimerMode::SingleShot,
            Duration::from_millis(16),
            move || {
                if let Some(u) = w.upgrade() {
                    u.set_shown(true);
                }
            },
        );
    }
    let watch = Timer::default();
    let since = Instant::now();
    watch.start(TimerMode::Repeated, Duration::from_millis(150), move || {
        let still = std::fs::read_to_string(&path).is_ok_and(|t| t == mine);
        if !still || since.elapsed() > Duration::from_secs(30) {
            crate::layer::quit();
        }
    });
    crate::layer::set_no_input();
    ui.show()?;
    crate::layer::run(
        win,
        crate::layer::Placement {
            namespace: "wx-snap-preview",
            layer: Layer::Top,
            anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
            width: 0,
            height: 0,
            // The whole monitor, the dock's reserve too, so the plate's
            // place is from the monitor's corner.
            exclusive_zone: -1,
            keyboard: KeyboardInteractivity::None,
            input_height: 0,
        },
    )?;
    Ok(())
}

/// Wixzel's maximise, as the title bar's button does it: maximised mode on a
/// floating window is the patch's toggle.
const MAXIMISE: &str = r#"hl.dsp.window.fullscreen({ mode = "maximized", action = "toggle" })"#;

/// Leave maximised (1) or full screen (2).
fn unfullscreen(full: i64) -> String {
    let mode = if full == 1 { "maximized" } else { "fullscreen" };
    format!(r#"hl.dsp.window.fullscreen({{ mode = "{mode}", action = "unset" }})"#)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_free_area_leaves_out_the_dock() {
        let m = json!({ "id": 0, "x": 0, "y": 0, "width": 2560, "height": 1440,
                        "scale": 1.0, "transform": 0, "reserved": [0, 0, 0, 96] });
        assert_eq!(
            area(&m),
            Some(Rect {
                x: 0,
                y: 0,
                w: 2560,
                h: 1344
            })
        );
        let scaled = json!({ "x": 1920, "y": 0, "width": 3840, "height": 2160,
                             "scale": 2.0, "reserved": [0, 0, 0, 96] });
        assert_eq!(
            area(&scaled),
            Some(Rect {
                x: 1920,
                y: 0,
                w: 1920,
                h: 984
            })
        );
        let turned = json!({ "x": 0, "y": 0, "width": 1920, "height": 1080,
                             "scale": 1.0, "transform": 1, "reserved": [] });
        assert_eq!(
            area(&turned),
            Some(Rect {
                x: 0,
                y: 0,
                w: 1080,
                h: 1920
            })
        );
        assert_eq!(area(&json!({ "scale": 0.0 })), None);
    }

    #[test]
    fn halves_leave_room_for_the_title_bar_and_gaps() {
        let a = Rect {
            x: 0,
            y: 0,
            w: 2560,
            h: 1344,
        };
        let l = half(a, Side::Left);
        let r = half(a, Side::Right);
        assert_eq!(
            l,
            Rect {
                x: 10,
                y: 50,
                w: 1265,
                h: 1284
            }
        );
        assert_eq!(r.w, l.w);
        assert_eq!(r.x + r.w, a.w - GAP);
        assert_eq!(r.x - (l.x + l.w), GAP, "one gap between the halves");
        assert_eq!(l.y - BAR, GAP, "the title bar starts one gap down");
    }

    #[test]
    fn a_maximised_window_is_known_by_its_size() {
        let a = Rect {
            x: 0,
            y: 0,
            w: 2560,
            h: 1344,
        };
        assert!(fills(
            a,
            Rect {
                x: 0,
                y: 40,
                w: 2560,
                h: 1304
            }
        ));
        assert!(
            fills(
                a,
                Rect {
                    x: 1,
                    y: 41,
                    w: 2558,
                    h: 1302
                }
            ),
            "a border's worth off"
        );
        assert!(!fills(a, half(a, Side::Left)));
        assert!(!fills(
            a,
            Rect {
                x: 0,
                y: 40,
                w: 2000,
                h: 1304
            }
        ));
    }

    #[test]
    fn saved_places_read_back_and_skip_nonsense() {
        let s = vec![
            (
                "0xa".to_owned(),
                Rect {
                    x: 5,
                    y: 6,
                    w: 700,
                    h: 500,
                },
            ),
            (
                "0xb".to_owned(),
                Rect {
                    x: -20,
                    y: 0,
                    w: 1,
                    h: 1,
                },
            ),
        ];
        assert_eq!(parse_saved(&format_saved(&s)), s);
        assert!(parse_saved("0xc 1 2 0 5\nbroken\n0xd 1 2 x 4\n").is_empty());
    }

    #[test]
    fn the_preview_covers_the_half_and_its_title_bar() {
        let a = Rect {
            x: 1920,
            y: 0,
            w: 2560,
            h: 1344,
        };
        let l = preview_rect(a, 1920, 0, "left").unwrap();
        let h = half(a, Side::Left);
        assert_eq!(l.x, h.x - 1920, "from the monitor's corner");
        assert_eq!((l.y, l.h), (GAP, h.h + BAR));
        let r = preview_rect(a, 1920, 0, "right").unwrap();
        assert_eq!(r.x + r.w, a.w - GAP);
        assert_eq!(
            preview_rect(a, 1920, 0, "up"),
            Some(Rect {
                x: 0,
                y: 0,
                w: 2560,
                h: 1344
            })
        );
        assert_eq!(preview_rect(a, 1920, 0, "down"), None);
    }

    #[test]
    fn the_preview_file_names_its_owner_and_start() {
        assert_eq!(parse_owner("412 9001\n"), Some(("412".into(), 9001)));
        assert_eq!(parse_owner("none 7"), Some(("none".into(), 7)));
        assert_eq!(parse_owner("412"), None);
        assert_eq!(parse_owner(""), None);
    }

    #[test]
    fn a_window_is_named_by_its_address_only() {
        let [size, at] = place(
            "0x5\"); os.exit(",
            Rect {
                x: 1,
                y: 2,
                w: 3,
                h: 4,
            },
        );
        assert!(size.contains("x = 3, y = 4") && size.contains("address:0x5); os.exit("));
        assert!(at.contains("x = 1, y = 2"));
        assert!(!size.contains('\\') && size.matches('"').count() == 2);
    }
}
