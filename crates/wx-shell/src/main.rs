//! wx-shell: the Wixzel desktop's dock, on a layer surface at the bottom of
//! the screen. The ask bar and the voice pill come next, as their own surfaces.
//!
//! Environment:
//!   WX_THEME=dark     dark theme (light is the default)

mod layer;

use std::{
    process::{Command, Stdio},
    rc::Rc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use slint::{ComponentHandle, ModelRc, Timer, TimerMode, VecModel};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

slint::include_modules!();

fn main() {
    if let Err(e) = run() {
        eprintln!("wx-shell: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let window = layer::install()?;
    let dock = Dock::new()?;
    dock.set_dark(std::env::var("WX_THEME").is_ok_and(|t| t == "dark"));
    dock.set_state(bar_state());

    // Terminal is the only app in v0.
    dock.on_app_clicked(|i| {
        if i == 0 {
            spawn("foot");
        }
    });
    // The ask bar is the next surface to build; until then the button says so.
    dock.on_ask_clicked(|| eprintln!("wx-shell: the ask bar isn't built yet"));

    // Keep the clock right: update now, then on each minute boundary.
    let clock = Rc::new(Timer::default());
    schedule_clock(dock.as_weak(), clock.clone());

    let reserve = dock.get_reserve().round() as u32;
    // The surface needs a size before Slint lays out; show() maps it.
    dock.show()?;
    layer::run(
        window,
        layer::Placement {
            namespace: "wx-dock",
            layer: Layer::Top,
            anchor: Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
            width: 0,
            height: reserve,
            exclusive_zone: reserve as i32,
            keyboard: KeyboardInteractivity::None,
        },
    )?;
    Ok(())
}

fn bar_state() -> BarState {
    let (clock, date) = now();
    BarState {
        clock: clock.into(),
        date: date.into(),
        workspaces: ModelRc::new(VecModel::from(vec![1])),
        active: 1,
        // Status is placeholder until NetworkManager, PipeWire and `wx ps`
        // are wired in; the values are the design's.
        wifi: 3,
        wifi_name: "".into(),
        volume: 0.6,
        muted: false,
        battery: -1.0,
        charging: false,
        mic_live: false,
        agents_busy: 0,
    }
}

fn schedule_clock(dock: slint::Weak<Dock>, timer: Rc<Timer>) {
    if let Some(d) = dock.upgrade() {
        let mut s = d.get_state();
        let (clock, date) = now();
        s.clock = clock.into();
        s.date = date.into();
        d.set_state(s);
    }
    // Time zones are whole minutes, so UTC's second-of-minute is local's too.
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let wait = Duration::from_secs(60 - secs % 60) + Duration::from_millis(50);
    let t = timer.clone();
    timer.start(TimerMode::SingleShot, wait, move || schedule_clock(dock.clone(), t.clone()));
}

/// The local time and date, from `date` once a minute; this avoids pulling a
/// time-zone library into the shell.
fn now() -> (String, String) {
    let out = Command::new("date").arg("+%H:%M|%a %-d %b").output();
    let text = out.ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
    match text.split_once('|') {
        Some((c, d)) => (c.to_string(), d.to_string()),
        None => (String::new(), String::new()),
    }
}

fn spawn(program: &str) {
    match Command::new(program).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
        // Reap it when it exits, so no zombie is left behind.
        Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
        Err(e) => eprintln!("wx-shell: couldn't start {program}: {e}"),
    }
}
