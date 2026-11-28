//! wx-settings: Wixzel Settings (docs/milestones/m4-settings.md).
//!
//!   wx-settings [page]   open on a page: wifi, bluetooth, display, sound,
//!                        appearance, voice, agents, permissions, activity,
//!                        context, apps, updates, about (display by default)
//!
//! A normal window, drawn in software on the shell's own Slint backend. It
//! changes the system with the tools the system uses: hyprctl (through
//! ~/.config/wixzel/display), nmcli and `wx-shell theme`.
//!
//! Environment (development and tests):
//!   WX_THEME=dark               draw dark (otherwise the stored choice)
//!   WX_NMCLI=path               the nmcli to use
//!   WX_MONITORS_JSON=file       monitors as `hyprctl monitors -j` prints them,
//!                               instead of asking Hyprland

// Shared with the shell; Settings opens a window, not a layer surface, so
// the layer half goes unused here.
// Icons drawn from their SVG at the exact size shown (generated).
#[macro_use]
#[path = "../../../ui/icons/icons.rs"]
mod exact_icons;
#[path = "../../wx-shell/src/layer.rs"]
#[allow(dead_code)]
mod layer;
#[path = "../../wx-shell/src/theme.rs"]
#[allow(dead_code)]
mod theme;

use std::{
    cell::RefCell,
    path::PathBuf,
    process::{Command, Stdio},
    rc::Rc,
    sync::mpsc,
    time::Duration,
};

use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel};
use wx_settings::{Mode, Monitor, SCALES, Saved};
use wx_welcome::Wifi;

slint::include_modules!();

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const PAGES: &[&str] = &[
    "wifi",
    "bluetooth",
    "display",
    "sound",
    "appearance",
    "voice",
    "agents",
    "permissions",
    "activity",
    "context",
    "apps",
    "updates",
    "about",
];
const WIFI_PAGE: i32 = 0;
const DISPLAY_PAGE: i32 = 2;
/// Wi-Fi card states (app.slint `wifi-state`).
const LOOKING: i32 = 0;
const LISTED: i32 = 1;
const PROBLEM: i32 = 2;
const MAX_NETWORKS: usize = 12;
const RESCAN: Duration = Duration::from_secs(10);
/// How long a size the monitor didn't offer stays without "Keep".
const KEEP_SECONDS: i32 = 15;

fn main() {
    if let Err(e) = run() {
        eprintln!("wx-settings: {e}");
        std::process::exit(1);
    }
}

/// Answers from work done off the UI thread.
enum Done {
    Networks(std::result::Result<(bool, Vec<Wifi>, String, bool), String>),
    Joined(std::result::Result<(), String>),
}

fn run() -> Result<()> {
    let page = std::env::args()
        .nth(1)
        .and_then(|a| PAGES.iter().position(|p| *p == a))
        .map_or(DISPLAY_PAGE, |i| i as i32);

    // One Settings window. Opened again (from Home, the dock, a panel), it
    // hands the page asked for to the window already open and brings that
    // forward, instead of opening another (several opened, on the Pi).
    let Some(_only) = only_window() else {
        return Ok(());
    };

    let window = layer::install()?;
    let ui = SettingsApp::new()?;
    wx_exact_icons!(ui.global::<Icons>());
    ui.set_dark(theme::current().is_dark());
    let _follow = theme::follow(ui.as_weak(), |ui: &SettingsApp, dark| ui.set_dark(dark));
    ui.set_page(page);

    let (name, initial) = account();
    ui.set_user_name(name.into());
    ui.set_user_initial(initial.into());
    about(&ui);

    // Display
    let display = Rc::new(RefCell::new(DisplayState::default()));
    display_wire(&ui, &display);
    display_refresh(&ui, &display);

    // Wi-Fi
    let networks: Rc<RefCell<Vec<Wifi>>> = Rc::default();
    let (tx, rx) = mpsc::channel::<Done>();
    wifi_wire(&ui, &networks, &tx);
    ui.set_wifi_state(LOOKING);
    scan(tx.clone());

    // Appearance
    ui.set_wallpaper(current_wallpaper());
    ui.on_theme_chosen(|dark| {
        let word = if dark { "dark" } else { "light" };
        // A choice made here ends "Match the time of day" (quick settings),
        // or the dock would switch it back on the next hour.
        let _ = std::fs::remove_file(theme::config_dir().join("wixzel/theme-auto"));
        // `wx-shell theme` stores the choice and updates what's running;
        // this window follows the stored choice like the dock does.
        if let Err(e) = Command::new("wx-shell")
            .args(["theme", word])
            .stdin(Stdio::null())
            .status()
        {
            eprintln!("wx-settings: wx-shell theme: {e}");
            let _ = theme::store(
                &theme::config_dir(),
                if dark {
                    theme::Theme::Dark
                } else {
                    theme::Theme::Light
                },
            );
        }
    });
    {
        let w = ui.as_weak();
        ui.on_wallpaper_chosen(move |i| {
            let Some(ui) = w.upgrade() else { return };
            if let Some(file) = WALLPAPERS.get(i as usize) {
                match set_wallpaper(file) {
                    Ok(()) => ui.set_wallpaper(i),
                    Err(e) => eprintln!("wx-settings: wallpaper: {e}"),
                }
            }
        });
    }

    // Pages read what they show when they're opened.
    {
        let w = ui.as_weak();
        let display = display.clone();
        let tx = tx.clone();
        ui.on_page_opened(move |p| {
            let Some(ui) = w.upgrade() else { return };
            match p {
                WIFI_PAGE => scan(tx.clone()),
                DISPLAY_PAGE => display_refresh(&ui, &display),
                _ => {}
            }
        });
    }

    // Background answers, and the Wi-Fi rescan while the page is open.
    let poll = Timer::default();
    {
        let w = ui.as_weak();
        let networks = networks.clone();
        let tx = tx.clone();
        let since = Rc::new(RefCell::new(std::time::Instant::now()));
        poll.start(TimerMode::Repeated, Duration::from_millis(200), move || {
            let Some(ui) = w.upgrade() else { return };
            while let Ok(done) = rx.try_recv() {
                match done {
                    Done::Networks(Ok((on, list, detail, wired))) => {
                        ui.set_wifi_on(on);
                        ui.set_wired(wired);
                        ui.set_connected_detail(detail.into());
                        show_networks(&ui, &networks, list);
                        ui.set_wifi_state(LISTED);
                    }
                    Done::Networks(Err(problem)) => {
                        ui.set_wifi_problem(problem.into());
                        ui.set_wifi_state(PROBLEM);
                    }
                    Done::Joined(r) => {
                        ui.set_joining(false);
                        match r {
                            Ok(()) => {
                                ui.set_wifi_open(-1);
                                ui.set_wifi_password("".into());
                                ui.set_wifi_error("".into());
                            }
                            Err(e) => ui.set_wifi_error(e.into()),
                        }
                        scan(tx.clone());
                    }
                }
            }
            let mut s = since.borrow_mut();
            if ui.get_page() == WIFI_PAGE && !ui.get_joining() && s.elapsed() >= RESCAN {
                *s = std::time::Instant::now();
                scan(tx.clone());
            }
        });
    }

    // A page asked for by a later launch (see only_window).
    let asked = Timer::default();
    {
        let w = ui.as_weak();
        asked.start(TimerMode::Repeated, Duration::from_millis(400), move || {
            let f = runtime_dir().join("settings-page");
            if let Ok(word) = std::fs::read_to_string(&f) {
                let _ = std::fs::remove_file(&f);
                if let (Some(ui), Some(i)) =
                    (w.upgrade(), PAGES.iter().position(|p| *p == word.trim()))
                {
                    ui.set_page(i as i32);
                }
            }
        });
    }

    layer::run_window(
        window,
        layer::WindowSpec {
            title: "Settings",
            app_id: "wixzel-settings",
            width: 1200,
            height: 860,
            min_width: 760,
            min_height: 520,
        },
    )?;
    drop(ui);
    Ok(())
}

// ---------------------------------------------------------------- one window

fn runtime_dir() -> PathBuf {
    let base = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
    base.join("wixzel")
}

/// The lock that makes this the only Settings window, held while it runs.
/// None when another is already open: then the page asked for goes to that
/// one (it checks settings-page), and Hyprland brings it forward (and back
/// from minimised, desktop.lua).
fn only_window() -> Option<std::fs::File> {
    let dir = runtime_dir();
    let _ = std::fs::create_dir_all(&dir);
    let Ok(lock) = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("settings.lock"))
    else {
        // No runtime folder to lock in: open anyway.
        return std::fs::File::open("/dev/null").ok();
    };
    if rustix::fs::flock(&lock, rustix::fs::FlockOperation::NonBlockingLockExclusive).is_ok() {
        let _ = std::fs::remove_file(dir.join("settings-page"));
        return Some(lock);
    }
    if let Some(page) = std::env::args().nth(1) {
        let _ = std::fs::write(dir.join("settings-page"), page);
    }
    let _ = Command::new("hyprctl")
        .args([
            "dispatch",
            r#"hl.dsp.focus({ window = "class:^wixzel-settings$" })"#,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    None
}

// ---------------------------------------------------------------- account

/// The account's full name (or login) and its first letter.
fn account() -> (String, String) {
    let uid = rustix::process::getuid().as_raw();
    let text = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    let name = wx_settings::account_name(&text, uid).unwrap_or_else(|| "You".into());
    let initial = name
        .chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_default();
    (name, initial)
}

// ---------------------------------------------------------------- about

fn about(ui: &SettingsApp) {
    let read = |p: &str| std::fs::read_to_string(p).unwrap_or_default();
    let (name, version) = wx_settings::os_version(&read("/etc/os-release"));
    let version = if version.is_empty() {
        name
    } else {
        format!("{name} {version}")
    };
    ui.set_version(version.into());
    let model = wx_settings::device_model(&read("/proc/device-tree/model"));
    let mem = wx_settings::mem_total(&read("/proc/meminfo")).map(wx_settings::mem_label);
    let device = match (model.is_empty(), mem) {
        (false, Some(m)) => format!("{model} · {m}"),
        (false, None) => model,
        (true, Some(m)) => format!("{m} of memory"),
        (true, None) => "This computer".into(),
    };
    ui.set_device(device.into());
    ui.set_processor(wx_settings::processor(&read("/proc/cpuinfo")).into());
    ui.set_host(read("/proc/sys/kernel/hostname").trim().into());
    if let Ok(s) = rustix::fs::statvfs("/") {
        let total = s.f_blocks * s.f_frsize;
        let used = total.saturating_sub(s.f_bavail * s.f_frsize);
        ui.set_storage(
            format!(
                "{} of {} used",
                wx_settings::gb(used),
                wx_settings::gb(total)
            )
            .into(),
        );
        ui.set_storage_used(if total > 0 {
            used as f32 / total as f32
        } else {
            0.0
        });
    }
    ui.set_agents(ModelRc::new(VecModel::from(
        wx_welcome::AGENTS
            .iter()
            .map(|a| AgentLine {
                name: a.name.into(),
                about: format!("{} · {}", a.vendor, a.about).into(),
            })
            .collect::<Vec<_>>(),
    )));
}

// ---------------------------------------------------------------- display

#[derive(Default)]
struct DisplayState {
    monitor: Option<Monitor>,
    /// Sizes in the list, as shown.
    sizes: Vec<(u32, u32)>,
    /// Rates for the current size.
    rates: Vec<u32>,
    /// The saved file before a size the monitor didn't offer, while "Keep"
    /// is being asked, and the countdown.
    before: Option<String>,
    countdown: Option<Timer>,
    /// What was last asked for, to tell whether Hyprland took it.
    asked: Option<Mode>,
}

fn display_file() -> PathBuf {
    theme::config_dir().join("wixzel/display")
}

fn hyprland() -> bool {
    std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some()
}

fn monitors() -> Vec<Monitor> {
    let json = match std::env::var_os("WX_MONITORS_JSON") {
        Some(f) => std::fs::read_to_string(f).unwrap_or_default(),
        None => Command::new("hyprctl")
            .args(["monitors", "-j"])
            .stdin(Stdio::null())
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default(),
    };
    wx_settings::parse_monitors(&json)
}

/// Read the monitor and show it.
fn display_refresh(ui: &SettingsApp, state: &Rc<RefCell<DisplayState>>) {
    let mut s = state.borrow_mut();
    let Some(m) = monitors().into_iter().next() else {
        s.monitor = None;
        ui.set_monitor_found(false);
        return;
    };
    // Asked for a size and Hyprland showed another: say so, and go back.
    if let Some(asked) = s.asked.take()
        && (asked.w, asked.h) != (m.mode.w, m.mode.h)
    {
        ui.set_display_error(
            format!(
                "This monitor didn't take {}. It's back to {}.",
                asked.size_label(),
                m.mode.size_label()
            )
            .into(),
        );
        if let Some(before) = s.before.take() {
            let _ = write_display(&before);
        }
        s.countdown = None;
        ui.set_keep_asked(false);
    }
    ui.set_monitor_found(true);
    ui.set_monitor(m.label().into());
    let detail = match m.inches() {
        Some(i) => format!("{i}\" · {}", m.connector()),
        None => m.connector(),
    };
    ui.set_monitor_detail(detail.into());
    ui.set_monitor_note(if m.undescribed() {
        "This monitor didn't say what it can show; common sizes are listed too".into()
    } else {
        SharedString::new()
    });
    let best = m.best();
    s.sizes = m.sizes();
    ui.set_size_items(ModelRc::new(VecModel::from(
        s.sizes
            .iter()
            .enumerate()
            .map(|(i, &(w, h))| {
                let mut label = format!("{w} × {h}");
                if Some((w, h)) == best {
                    label.push_str(" (best)");
                }
                radio(format!("size:{i}"), label, (w, h) == (m.mode.w, m.mode.h))
            })
            .collect::<Vec<_>>(),
    )));
    let mut size = m.mode.size_label();
    if Some((m.mode.w, m.mode.h)) == best {
        size.push_str(" (best)");
    }
    ui.set_size_label(size.into());
    s.rates = m.rates(m.mode.w, m.mode.h);
    ui.set_rate_items(ModelRc::new(VecModel::from(
        s.rates
            .iter()
            .enumerate()
            .map(|(i, hz)| radio(format!("rate:{i}"), format!("{hz} Hz"), *hz == m.mode.hz))
            .collect::<Vec<_>>(),
    )));
    ui.set_rate_label(format!("{} Hz", m.mode.hz).into());
    // The segment nearest the scale in use, and a note when it isn't exact.
    let idx = SCALES
        .iter()
        .enumerate()
        .min_by(|a, b| (a.1 - m.scale).abs().total_cmp(&(b.1 - m.scale).abs()))
        .map_or(0, |(i, _)| i);
    ui.set_scale_index(idx as i32);
    ui.set_scale_note(scale_note(SCALES[idx], m.scale).into());
    s.monitor = Some(m);
}

fn scale_note(wanted: f64, actual: f64) -> String {
    if (wanted - actual).abs() < 0.001 {
        String::new()
    } else {
        format!(
            "Shown at {}: the nearest size this screen takes",
            wx_settings::percent(actual)
        )
    }
}

fn radio(id: String, label: String, checked: bool) -> MenuItem {
    MenuItem {
        kind: MenuKind::Radio,
        id: id.into(),
        label: label.into(),
        checked,
        ..Default::default()
    }
}

fn write_display(text: &str) -> std::io::Result<()> {
    let p = display_file();
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = p.with_extension(format!("tmp{}", std::process::id()));
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, &p)?;
    if hyprland() {
        let o = Command::new("hyprctl")
            .arg("reload")
            .stdin(Stdio::null())
            .output()?;
        if !o.status.success() {
            return Err(std::io::Error::other(
                String::from_utf8_lossy(&o.stderr).trim().to_owned(),
            ));
        }
    }
    Ok(())
}

/// Save a mode and scale for the monitor, and apply them.
fn display_apply(ui: &SettingsApp, state: &Rc<RefCell<DisplayState>>, mode: Mode, scale: f64) {
    let output = match &state.borrow().monitor {
        Some(m) => m.name.clone(),
        None => return,
    };
    let old = std::fs::read_to_string(display_file()).unwrap_or_default();
    let new = wx_settings::with_saved(
        &old,
        &Saved {
            output,
            mode,
            scale,
        },
    );
    ui.set_display_error("".into());
    if let Err(e) = write_display(&new) {
        ui.set_display_error(format!("Couldn't change the display: {e}").into());
        return;
    }
    // Under Hyprland, check the monitor took it. Without it (tests), the
    // file is what's shown.
    if hyprland() {
        state.borrow_mut().asked = Some(mode);
    }
    // Give Hyprland a moment, then show what it did.
    let w = ui.as_weak();
    let state = state.clone();
    Timer::single_shot(
        Duration::from_millis(if hyprland() { 1200 } else { 0 }),
        move || {
            if let Some(ui) = w.upgrade() {
                display_refresh(&ui, &state);
            }
        },
    );
}

fn display_wire(ui: &SettingsApp, state: &Rc<RefCell<DisplayState>>) {
    {
        let w = ui.as_weak();
        let state = state.clone();
        ui.on_menu_picked(move |id| {
            let Some(ui) = w.upgrade() else { return };
            let (kind, i) = match id.split_once(':') {
                Some((k, i)) => (k.to_owned(), i.parse::<usize>().unwrap_or(usize::MAX)),
                None => return,
            };
            let (mode, offered, scale) = {
                let s = state.borrow();
                let Some(m) = &s.monitor else { return };
                let want = SCALES[(ui.get_scale_index().max(0) as usize).min(SCALES.len() - 1)];
                match kind.as_str() {
                    "size" => {
                        let Some(&(w, h)) = s.sizes.get(i) else {
                            return;
                        };
                        let hz = m.start_rate(w, h);
                        (
                            Mode { w, h, hz },
                            m.offers(w, h),
                            wx_settings::clean_scale(w, h, want),
                        )
                    }
                    "rate" => {
                        let Some(&hz) = s.rates.get(i) else { return };
                        let (w, h) = (m.mode.w, m.mode.h);
                        // A rate it didn't offer may show nothing: ask "Keep".
                        (Mode { w, h, hz }, m.offers_rate(w, h, hz), m.scale)
                    }
                    _ => return,
                }
            };
            let before = std::fs::read_to_string(display_file()).unwrap_or_default();
            display_apply(&ui, &state, mode, scale);
            if !offered {
                ask_keep(&ui, &state, before);
            }
        });
    }
    {
        let w = ui.as_weak();
        let state = state.clone();
        ui.on_scale_chosen(move |i| {
            let Some(ui) = w.upgrade() else { return };
            let mode = match &state.borrow().monitor {
                Some(m) => m.mode,
                None => return,
            };
            let want = SCALES[(i.max(0) as usize).min(SCALES.len() - 1)];
            let scale = wx_settings::clean_scale(mode.w, mode.h, want);
            ui.set_scale_note(scale_note(want, scale).into());
            display_apply(&ui, &state, mode, scale);
        });
    }
    {
        let w = ui.as_weak();
        let state = state.clone();
        ui.on_keep_display(move || {
            let mut s = state.borrow_mut();
            s.before = None;
            s.countdown = None;
            if let Some(ui) = w.upgrade() {
                ui.set_keep_asked(false);
            }
        });
    }
    {
        let w = ui.as_weak();
        let state = state.clone();
        ui.on_revert_display(move || {
            if let Some(ui) = w.upgrade() {
                revert(&ui, &state);
            }
        });
    }
}

/// A size the monitor didn't offer may show nothing: keep it only if
/// "Keep" is pressed within [`KEEP_SECONDS`].
fn ask_keep(ui: &SettingsApp, state: &Rc<RefCell<DisplayState>>, before: String) {
    ui.set_keep_seconds(KEEP_SECONDS);
    ui.set_keep_asked(true);
    let timer = Timer::default();
    let w = ui.as_weak();
    let st = state.clone();
    timer.start(TimerMode::Repeated, Duration::from_secs(1), move || {
        let Some(ui) = w.upgrade() else { return };
        let left = ui.get_keep_seconds() - 1;
        if left <= 0 {
            revert(&ui, &st);
        } else {
            ui.set_keep_seconds(left);
        }
    });
    let mut s = state.borrow_mut();
    // Only the first unoffered size counts as "before".
    if s.before.is_none() {
        s.before = Some(before);
    }
    s.countdown = Some(timer);
}

fn revert(ui: &SettingsApp, state: &Rc<RefCell<DisplayState>>) {
    ui.set_keep_asked(false);
    let before = {
        let mut s = state.borrow_mut();
        s.countdown = None;
        s.asked = None;
        s.before.take()
    };
    if let Some(text) = before
        && let Err(e) = write_display(&text)
    {
        ui.set_display_error(format!("Couldn't go back: {e}").into());
    }
    let w = ui.as_weak();
    let state = state.clone();
    Timer::single_shot(
        Duration::from_millis(if hyprland() { 1200 } else { 0 }),
        move || {
            if let Some(ui) = w.upgrade() {
                display_refresh(&ui, &state);
            }
        },
    );
}

// ---------------------------------------------------------------- wi-fi

fn show_networks(ui: &SettingsApp, networks: &Rc<RefCell<Vec<Wifi>>>, list: Vec<Wifi>) {
    // Keep an open password row on the same network when the list changes.
    let open = ui.get_wifi_open();
    if open >= 0 {
        let name = networks.borrow().get(open as usize).map(|w| w.ssid.clone());
        let at = name.and_then(|n| list.iter().position(|w| w.ssid == n));
        ui.set_wifi_open(at.map_or(-1, |i| i as i32));
    }
    let rows: Vec<WifiNet> = list
        .iter()
        .map(|w| WifiNet {
            name: w.ssid.as_str().into(),
            strength: w.strength,
            secure: w.secure,
            connected: w.connected,
        })
        .collect();
    *networks.borrow_mut() = list;
    ui.set_networks(ModelRc::new(VecModel::from(rows)));
}

fn wifi_wire(ui: &SettingsApp, networks: &Rc<RefCell<Vec<Wifi>>>, tx: &mpsc::Sender<Done>) {
    {
        let w = ui.as_weak();
        let tx = tx.clone();
        ui.on_wifi_toggled(move |on| {
            let Some(ui) = w.upgrade() else { return };
            ui.set_wifi_error("".into());
            ui.set_wifi_on(on);
            ui.set_wifi_state(LOOKING);
            let tx = tx.clone();
            std::thread::spawn(move || {
                if let Err(e) = nmcli(&["radio", "wifi", if on { "on" } else { "off" }]) {
                    let _ = tx.send(Done::Joined(Err(format!(
                        "Couldn't turn Wi-Fi {}: {}.",
                        if on { "on" } else { "off" },
                        wx_welcome::first_line(&e)
                    ))));
                    return;
                }
                if on {
                    std::thread::sleep(Duration::from_secs(2));
                }
                let _ = tx.send(Done::Networks(look()));
            });
        });
    }
    {
        let w = ui.as_weak();
        let networks = networks.clone();
        let tx = tx.clone();
        ui.on_wifi_join(move |i, password| {
            let Some(ui) = w.upgrade() else { return };
            let Some(net) = networks.borrow().get(i as usize).cloned() else {
                return;
            };
            if net.secure && password.is_empty() {
                ui.set_wifi_error("Type the network's password.".into());
                return;
            }
            join(&ui, &tx, net.ssid, password.to_string(), net.secure, false);
        });
    }
    {
        let w = ui.as_weak();
        let tx = tx.clone();
        ui.on_wifi_join_other(move |name, password| {
            let Some(ui) = w.upgrade() else { return };
            let name = name.trim().to_owned();
            if name.is_empty() {
                ui.set_wifi_error("Type the network's name.".into());
                return;
            }
            let secure = !password.is_empty();
            join(&ui, &tx, name, password.to_string(), secure, true);
        });
    }
    {
        let w = ui.as_weak();
        let networks = networks.clone();
        let tx = tx.clone();
        ui.on_wifi_forget(move |i| {
            let Some(ui) = w.upgrade() else { return };
            let Some(net) = networks.borrow().get(i as usize).cloned() else {
                return;
            };
            ui.set_wifi_error("".into());
            let tx = tx.clone();
            std::thread::spawn(move || {
                let r = nmcli(&["connection", "delete", "id", &net.ssid])
                    .map(|_| ())
                    .map_err(|e| {
                        format!(
                            "Couldn't forget {}: {}.",
                            net.ssid,
                            wx_welcome::first_line(&e)
                        )
                    });
                let _ = tx.send(Done::Joined(r));
            });
        });
    }
}

fn join(
    ui: &SettingsApp,
    tx: &mpsc::Sender<Done>,
    ssid: String,
    password: String,
    secure: bool,
    hidden: bool,
) {
    ui.set_joining(true);
    ui.set_wifi_error("".into());
    let tx = tx.clone();
    std::thread::spawn(move || {
        let mut args = vec!["device", "wifi", "connect", ssid.as_str()];
        if secure {
            args.extend(["password", password.as_str()]);
        }
        if hidden {
            args.extend(["hidden", "yes"]);
        }
        let r = nmcli(&args)
            .map(|_| ())
            .map_err(|e| wx_welcome::wifi_error(&ssid, &e));
        let _ = tx.send(Done::Joined(r));
    });
}

fn scan(tx: mpsc::Sender<Done>) {
    std::thread::spawn(move || {
        let _ = tx.send(Done::Networks(look()));
    });
}

/// Wi-Fi on or off, the networks, the connected one's details, and whether
/// a cable is connected; or why there's no list.
fn look() -> std::result::Result<(bool, Vec<Wifi>, String, bool), String> {
    let devices = nmcli(&["-t", "-f", "DEVICE,TYPE,STATE", "device"])
        .map_err(|e| format!("Wi-Fi isn't available: {}.", wx_welcome::first_line(&e)))?;
    let wired =
        wx_welcome::parse_wired(&nmcli(&["-t", "-f", "TYPE,STATE", "device"]).unwrap_or_default());
    if nmcli(&["radio", "wifi"]).is_ok_and(|r| r.trim() == "disabled") {
        return Ok((false, Vec::new(), String::new(), wired));
    }
    let dev = wx_welcome::wifi_readiness(&devices)?;
    let out = nmcli(&[
        "-t",
        "-f",
        "IN-USE,SSID,SIGNAL,SECURITY",
        "device",
        "wifi",
        "list",
    ])
    .map_err(|e| {
        format!(
            "Couldn't look for networks: {}.",
            wx_welcome::first_line(&e)
        )
    })?;
    let list = wx_welcome::parse_wifi_list(&out, MAX_NETWORKS);
    let detail = match list.first().filter(|w| w.connected) {
        Some(w) => {
            let ip = nmcli(&["-t", "-f", "IP4.ADDRESS", "device", "show", &dev])
                .ok()
                .and_then(|o| wx_settings::first_ip(&o));
            wx_settings::connected_detail(w.strength, ip.as_deref())
        }
        None => String::new(),
    };
    Ok((true, list, detail, wired))
}

/// Runs nmcli; Ok(stdout) or Err(stderr).
fn nmcli(args: &[&str]) -> std::result::Result<String, String> {
    let program = std::env::var("WX_NMCLI").unwrap_or_else(|_| "nmcli".into());
    let out = Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("nmcli couldn't run ({e})"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).into_owned())
    }
}

// ---------------------------------------------------------------- wallpaper

/// The shipped wallpapers, in app.slint's order (`Thumbs`).
const WALLPAPERS: &[&str] = &[
    "pastel-sea",
    "lilac-peaks",
    "blue-ridges",
    "golden-fog",
    "haze-valley",
    "white-sands",
    "dusk-shore",
    "pink-dune",
];

fn wallpaper_file() -> PathBuf {
    theme::config_dir().join("wixzel/wallpaper")
}

/// Which shipped wallpaper is chosen; pastel sea when none is (the
/// desktop's default), -1 for anything else.
fn current_wallpaper() -> i32 {
    let word = std::fs::read_to_string(wallpaper_file()).unwrap_or_default();
    let word = word.trim();
    let word = if word.is_empty() { WALLPAPERS[0] } else { word };
    WALLPAPERS
        .iter()
        .position(|w| *w == word)
        .map_or(-1, |i| i as i32)
}

/// Store the choice (the desktop config starts swaybg with it at login) and
/// swap the running wallpaper.
fn set_wallpaper(name: &str) -> std::io::Result<()> {
    let p = wallpaper_file();
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(&p, format!("{name}\n"))?;
    if !hyprland() {
        return Ok(());
    }
    // Start the new one first, then stop the old ones, so there's no gap.
    let old = own_pids("swaybg");
    let image = format!("/usr/share/backgrounds/wixzel/{name}.jpg");
    {
        use std::os::unix::process::CommandExt;
        Command::new("swaybg")
            .args(["-m", "fill", "-i", &image])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()?;
    }
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(500));
        for pid in old {
            if let Some(p) = rustix::process::Pid::from_raw(pid) {
                let _ = rustix::process::kill_process(p, rustix::process::Signal::TERM);
            }
        }
    });
    Ok(())
}

/// This user's processes named `comm`, from /proc.
fn own_pids(comm: &str) -> Vec<i32> {
    use std::os::unix::fs::MetadataExt;
    let me = rustix::process::getuid().as_raw();
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    dir.flatten()
        .filter_map(|e| {
            let pid: i32 = e.file_name().to_str()?.parse().ok()?;
            let owner = e.metadata().ok()?.uid();
            let c = std::fs::read_to_string(e.path().join("comm")).ok()?;
            (owner == me && c.trim_end() == comm).then_some(pid)
        })
        .collect()
}
