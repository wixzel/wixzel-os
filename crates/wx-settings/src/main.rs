//! wx-settings: Wixzel Settings (docs/milestones/m4-settings.md).
//!
//!   wx-settings [page [row]]  open on a page: wifi, bluetooth, display,
//!                        sound, appearance, voice, agents, models, permissions,
//!                        activity, context, apps, keyboard, updates, about (display by
//!                        default); a row's title lights it for a moment
//!
//! A normal window, drawn in software on the shell's own Slint backend. It
//! changes the system with the tools the system uses: hyprctl (through
//! ~/.config/wixzel/display), nmcli, bluetoothctl and `wx-shell theme`.
//!
//! Environment (development and tests):
//!   WX_THEME=dark               draw dark (otherwise the stored choice)
//!   WX_NMCLI=path               the nmcli to use
//!   WX_MONITORS_JSON=file       monitors as `hyprctl monitors -j` prints them,
//!                               instead of asking Hyprland

// Icons drawn from their SVG at the exact size shown (generated).
#[macro_use]
#[path = "../../../ui/icons/icons.rs"]
mod exact_icons;
mod bluetooth;
// The Slint platform, shared with the shell (crates/wx-platform).
use wx_platform as layer;
mod pages;
mod sound_page;
mod system_pages;
#[path = "../../wx-shell/src/theme.rs"]
#[allow(dead_code)]
mod theme;

use std::{
    cell::RefCell,
    collections::HashSet,
    path::PathBuf,
    process::{Command, Stdio},
    rc::Rc,
    sync::mpsc,
    time::Duration,
};

use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel};
use wx_settings::{Layout, Mode, Monitor, SCALES, Saved, bt::AgentEvent, search};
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
    "models",
    "permissions",
    "activity",
    "context",
    "apps",
    "keyboard",
    "updates",
    "about",
];
const WIFI_PAGE: i32 = 0;
const BT_PAGE: i32 = 1;
const DISPLAY_PAGE: i32 = 2;
/// Wi-Fi card states (app.slint `wifi-state`).
const LOOKING: i32 = 0;
const LISTED: i32 = 1;
const PROBLEM: i32 = 2;
const MAX_NETWORKS: usize = 12;
const RESCAN: Duration = Duration::from_secs(10);
/// How long a size the monitor didn't offer stays without "Keep".
const KEEP_SECONDS: i32 = 15;
/// After a display change: how long to wait before reading what Hyprland
/// did, and how many more reads before deciding it didn't take.
const CHECK_AFTER: Duration = Duration::from_millis(900);
const CHECK_TRIES: u32 = 3;
/// The Bluetooth lists are read again this often while the page is open.
const BT_RELOOK: Duration = Duration::from_secs(3);
/// A pairing nothing more is heard of is given up after this.
const PAIR_TIMEOUT: Duration = Duration::from_secs(60);
/// The window's size, cut down to fit the screen (R2.5).
const WINDOW: (u32, u32) = (1200, 860);
const WINDOW_MIN: (u32, u32) = (760, 520);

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
    /// Bluetooth: the adapter and the devices.
    Bt(bluetooth::Look),
    /// Bluetooth: what the pairing agent asked or said.
    Agent(AgentEvent),
    /// Bluetooth: an action on a device (its address) finished; and whether
    /// to search again (Bluetooth was just turned on).
    BtAction(Option<String>, std::result::Result<(), String>, bool),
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

    // Bluetooth
    let bt = Rc::new(RefCell::new(BtState::default()));
    bt_wire(&ui, &bt, &tx);

    // Agents, Activity and Context: read from `wx` when opened.
    let pages = Rc::new(pages::Pages::new(&ui));
    pages.opened(page);
    // Permissions, Default apps and Updates: read when opened too.
    let system = Rc::new(system_pages::SystemPages::new(&ui));
    system.opened(page);

    // Sound and Voice: PipeWire and the voice's settings, read when opened.
    let sound = Rc::new(sound_page::SoundPage::new(&ui));
    sound.opened(page);

    // Search in the sidebar: the settings index (wx_settings::search).
    search_wire(&ui);
    // `wx-settings PAGE "ROW"` (Home's settings results): light that row.
    if let Some(lit) = std::env::args().nth(2) {
        ui.invoke_light(lit.into());
    }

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
        let bt = bt.clone();
        let tx = tx.clone();
        let pages = pages.clone();
        let sound = sound.clone();
        let system = system.clone();
        ui.on_page_opened(move |p| {
            let Some(ui) = w.upgrade() else { return };
            pages.opened(p);
            sound.opened(p);
            system.opened(p);
            // Bluetooth searches, and is visible, only while its page is open.
            if p == BT_PAGE {
                bt_open(&ui, &bt, &tx);
            } else {
                bt_close(&ui, &bt, false);
            }
            match p {
                WIFI_PAGE => scan(tx.clone()),
                DISPLAY_PAGE => display_refresh(&ui, &display),
                _ => {}
            }
        });
    }
    if page == BT_PAGE {
        bt_open(&ui, &bt, &tx);
    }

    // Background answers, and the Wi-Fi rescan while the page is open.
    let poll = Timer::default();
    {
        let w = ui.as_weak();
        let networks = networks.clone();
        let bt = bt.clone();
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
                    Done::Bt(look) => {
                        bt.borrow_mut().looking = false;
                        bt_show(&ui, &bt, look);
                    }
                    Done::Agent(e) => bt_agent(&ui, &bt, &tx, e),
                    Done::BtAction(mac, r, rescan) => {
                        {
                            let mut b = bt.borrow_mut();
                            if let Some(mac) = &mac {
                                b.busy.remove(mac);
                            }
                            if rescan && let Some(s) = b.session.as_mut() {
                                s.look_around();
                            }
                        }
                        if let Err(e) = r {
                            ui.set_bt_error(e.into());
                        }
                        bt_look(&ui, &bt, &tx);
                    }
                }
            }
            if ui.get_page() == BT_PAGE {
                let due = bt.borrow().last.is_none_or(|t| t.elapsed() >= BT_RELOOK);
                if due {
                    bt_look(&ui, &bt, &tx);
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
            if let Ok(text) = std::fs::read_to_string(&f) {
                let _ = std::fs::remove_file(&f);
                let mut lines = text.lines();
                let word = lines.next().unwrap_or("").trim();
                let lit = lines.next().unwrap_or("").trim();
                if let (Some(ui), Some(i)) = (w.upgrade(), PAGES.iter().position(|p| *p == word)) {
                    if ui.get_page() != i as i32 || !ui.global::<Search>().get_query().is_empty() {
                        ui.global::<Search>().set_query("".into());
                        ui.set_page(i as i32);
                        ui.invoke_page_opened(i as i32);
                    }
                    if !lit.is_empty() {
                        ui.invoke_light(lit.into());
                    }
                }
            }
        });
    }

    // Its own frame (Frost, ADR-0016): the corner buttons and moving by the
    // header go to the compositor through the window.
    ui.global::<Frost>().set_on(layer::frost_drawn());
    ui.on_window_drag(layer::begin_move);
    ui.on_window_maximise(layer::toggle_maximise);
    ui.on_window_menu(layer::window_menu);
    ui.on_window_minimise(layer::minimise);
    ui.on_window_close(layer::quit);
    {
        let weak = ui.as_weak();
        layer::on_frame(move |(maximized, focused)| {
            if let Some(ui) = weak.upgrade() {
                ui.set_maximized(maximized);
                ui.set_focused(focused);
            }
        });
    }

    // Opened smaller than it wants on a small (or scaled-up) screen, so it
    // never runs off the edge (R2.5).
    let screens = monitors();
    let ((width, height), (min_width, min_height)) =
        wx_settings::fit_window(wx_settings::focused(&screens), WINDOW, WINDOW_MIN);
    let r = layer::run_window(
        window,
        layer::WindowSpec {
            title: "Settings",
            app_id: "wixzel-settings",
            width,
            height,
            min_width,
            min_height,
            own_frame: true,
        },
    );
    // Stop searching and being visible before going, and the input level's
    // recorder.
    bt_close(&ui, &bt, true);
    sound.close();
    drop(ui);
    r?;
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
    // The page, and the row to light on a second line (Home's results).
    if let Some(page) = std::env::args().nth(1) {
        let lit = std::env::args().nth(2).unwrap_or_default();
        let _ = std::fs::write(dir.join("settings-page"), format!("{page}\n{lit}"));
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
}

// ---------------------------------------------------------------- display

#[derive(Default)]
struct DisplayState {
    monitor: Option<Monitor>,
    /// Every display connected, as drawn at the top (left to right).
    all: Vec<Monitor>,
    /// The saved main display and mirroring.
    layout: Layout,
    /// The display clicked, whose settings are shown.
    chosen: Option<String>,
    /// Sizes in the list, as shown.
    sizes: Vec<(u32, u32)>,
    /// Rates for the current size.
    rates: Vec<u32>,
    /// The saved file before a size the monitor didn't offer, while "Keep"
    /// is being asked, and the countdown.
    before: Option<String>,
    countdown: Option<Timer>,
    /// A change being checked against what Hyprland then shows.
    checking: Option<Check>,
    /// Modes this monitor didn't take (this session): not offered again.
    refused: Vec<Mode>,
}

/// A mode asked for and not yet seen running (R2.6: 144 Hz was asked, the
/// monitor stayed at 60 Hz, and Settings still asked "Keep").
struct Check {
    asked: Mode,
    /// The saved file before it, to go back to if it didn't take.
    before: String,
    /// Ask "Keep" once it's running (a mode the monitor didn't offer).
    keep: bool,
    tries: u32,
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
        // "all": a mirrored display isn't in the plain list.
        None => Command::new("hyprctl")
            .args(["monitors", "all", "-j"])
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
    // Every display, left to right as they're placed.
    let mut all = monitors();
    all.sort_by_key(|m| (m.at.0, m.at.1));
    let layout =
        wx_settings::parse_layout(&std::fs::read_to_string(display_file()).unwrap_or_default());
    let main = wx_settings::main_display(&layout, &all).map(|m| m.name.clone());
    // Shown below: the main one when mirrored (the others show its
    // picture); else the one clicked, the one shown before, or the main one.
    let want = if layout.mirror {
        main.clone()
    } else {
        s.chosen
            .clone()
            .or_else(|| s.monitor.as_ref().map(|m| m.name.clone()))
            .or_else(|| main.clone())
    };
    let at = want
        .and_then(|n| all.iter().position(|m| m.name == n))
        .unwrap_or(0);
    show_screens(ui, &all, &layout, main.as_deref(), at);
    s.layout = layout;
    if at >= all.len() {
        s.monitor = None;
        s.all = all;
        ui.set_monitor_found(false);
        return;
    }
    let m = all[at].clone();
    s.all = all;
    ui.set_monitor_found(true);
    ui.set_monitor(display_name(&m, &s.all).into());
    ui.set_monitor_detail(screen_detail(&m).into());
    ui.set_monitor_note(if m.undescribed() {
        "This monitor didn't say what it can show; common sizes are listed too".into()
    } else {
        SharedString::new()
    });
    let best = m.best();
    // What it didn't take isn't offered again; what it runs now always is.
    let refused = s.refused.clone();
    let current = (m.mode.w, m.mode.h);
    s.sizes = m
        .sizes()
        .into_iter()
        .filter(|&(w, h)| {
            (w, h) == current
                || !refused.contains(&Mode {
                    w,
                    h,
                    hz: m.start_rate(w, h),
                })
        })
        .collect();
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
    s.rates = m
        .rates(m.mode.w, m.mode.h)
        .into_iter()
        .filter(|&hz| {
            hz == m.mode.hz
                || !refused.contains(&Mode {
                    w: m.mode.w,
                    h: m.mode.h,
                    hz,
                })
        })
        .collect();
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

/// The displays drawn at the top, the Extend or Mirror choice and the main
/// display's list (m4-settings.md, "More than one display").
fn show_screens(
    ui: &SettingsApp,
    all: &[Monitor],
    layout: &Layout,
    main: Option<&str>,
    chosen: usize,
) {
    // Drawn to scale: by their physical size when every one gave it, else
    // by their logical pixels; 129 px tall at most and 560 px wide together.
    let dims: Vec<(f32, f32)> = if all.iter().all(|m| m.mm.0 > 0 && m.mm.1 > 0) {
        all.iter()
            .map(|m| {
                let (w, h) = (m.mm.0 as f32, m.mm.1 as f32);
                if m.sideways { (h, w) } else { (w, h) }
            })
            .collect()
    } else {
        all.iter()
            .map(|m| {
                let (w, h) = m.logical();
                (w.max(1) as f32, h.max(1) as f32)
            })
            .collect()
    };
    let tallest = dims.iter().map(|d| d.1).fold(1.0, f32::max);
    let wide = dims.iter().map(|d| d.0).sum::<f32>().max(1.0);
    let k = (129.0 / tallest).min(560.0 / wide);
    let screens: Vec<DisplayScreen> = all
        .iter()
        .zip(&dims)
        .enumerate()
        .map(|(i, (m, &(w, h)))| DisplayScreen {
            label: display_name(m, all).into(),
            detail: screen_detail(m).into(),
            main: Some(m.name.as_str()) == main,
            chosen: i == chosen,
            w: (w * k).max(90.0),
            h: (h * k).max(56.0),
        })
        .collect();
    ui.set_display_screens(ModelRc::new(VecModel::from(screens)));
    ui.set_display_mirrored(layout.mirror);
    let main_name = main
        .and_then(|n| all.iter().find(|m| m.name == n))
        .map(|m| display_name(m, all))
        .unwrap_or_default();
    ui.set_main_display(main_name.into());
    ui.set_main_items(ModelRc::new(VecModel::from(
        all.iter()
            .enumerate()
            .map(|(i, m)| {
                radio(
                    format!("main:{i}"),
                    display_name(m, all),
                    Some(m.name.as_str()) == main,
                )
            })
            .collect::<Vec<_>>(),
    )));
    let group = if layout.mirror {
        if all.len() == 2 {
            "Both displays".to_owned()
        } else {
            "All displays".to_owned()
        }
    } else {
        all.get(chosen)
            .map(|m| display_name(m, all))
            .unwrap_or_default()
    };
    ui.set_display_group(group.into());
}

/// Its label, with its connector when another display has the same one
/// (two of the same monitor).
fn display_name(m: &Monitor, all: &[Monitor]) -> String {
    let label = m.label();
    if all.iter().filter(|o| o.label() == label).count() > 1 {
        format!("{label} ({})", m.connector())
    } else {
        label
    }
}

/// "27\" · HDMI 1"; a laptop's own screen only by its size.
fn screen_detail(m: &Monitor) -> String {
    match (m.inches(), m.built_in()) {
        (Some(i), true) => format!("{i}\""),
        (None, true) => String::new(),
        (Some(i), false) => format!("{i}\" · {}", m.connector()),
        (None, false) => m.connector(),
    }
}

/// Ends the dock and the desktop; the session starts them again
/// (desktop.lua), on the main display.
fn restart_shell() {
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return;
    };
    for e in dir.flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|p| p.parse::<u32>().ok()) else {
            continue;
        };
        if std::fs::read(e.path().join("cmdline")).is_ok_and(|c| wx_settings::shell_part(&c)) {
            let _ = Command::new("kill")
                .arg(pid.to_string())
                .stdin(Stdio::null())
                .status();
        }
    }
}

/// Save a change to how the displays are used and apply it.
fn display_layout(
    ui: &SettingsApp,
    state: &Rc<RefCell<DisplayState>>,
    change: impl FnOnce(&mut Layout),
) {
    let (all, saved) = {
        let s = state.borrow();
        (s.all.clone(), s.layout.clone())
    };
    let mut layout = saved.clone();
    // The main one is saved too, so the others are placed beside it.
    if layout.main.is_none() {
        layout.main = wx_settings::main_display(&layout, &all).map(|m| m.name.clone());
    }
    change(&mut layout);
    if layout == saved {
        return;
    }
    let before = std::fs::read_to_string(display_file()).unwrap_or_default();
    ui.set_display_error("".into());
    if let Err(e) = write_display(&wx_settings::with_layout(&before, &layout, &all)) {
        ui.set_display_error(format!("Couldn't change the displays: {e}").into());
        return;
    }
    // The dock and the desktop start again on the new main display.
    if hyprland() && layout.main != saved.main {
        restart_shell();
    }
    state.borrow_mut().chosen = None;
    if hyprland() {
        // Read again once Hyprland has placed them.
        let w = ui.as_weak();
        let state = state.clone();
        Timer::single_shot(CHECK_AFTER, move || {
            if let Some(ui) = w.upgrade() {
                display_refresh(&ui, &state);
            }
        });
    } else {
        display_refresh(ui, state);
    }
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
    wx_settings_core::write_whole(&display_file(), text)?;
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

/// Save a mode and scale for the monitor and apply them; then check the
/// monitor took it, and ask "Keep" (`keep`) only once it's running.
fn display_apply(
    ui: &SettingsApp,
    state: &Rc<RefCell<DisplayState>>,
    mode: Mode,
    scale: f64,
    keep: bool,
) {
    let output = match &state.borrow().monitor {
        Some(m) => m.name.clone(),
        None => return,
    };
    let before = std::fs::read_to_string(display_file()).unwrap_or_default();
    let new = wx_settings::with_saved(
        &before,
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
    // Without Hyprland (tests) there's nothing to check: the file is what's
    // shown.
    if !hyprland() {
        display_refresh(ui, state);
        if keep {
            ask_keep(ui, state, before);
        }
        return;
    }
    state.borrow_mut().checking = Some(Check {
        asked: mode,
        before,
        keep,
        tries: 0,
    });
    check_later(ui, state);
}

fn check_later(ui: &SettingsApp, state: &Rc<RefCell<DisplayState>>) {
    let w = ui.as_weak();
    let state = state.clone();
    Timer::single_shot(CHECK_AFTER, move || {
        if let Some(ui) = w.upgrade() {
            display_check(&ui, &state);
        }
    });
}

/// Read what the monitor runs now. The mode asked for: show it (and ask
/// "Keep"). Something else, still after a few reads: Hyprland or the
/// monitor turned it down, so go back to the saved file before it, say so
/// in plain words, and stop offering it.
fn display_check(ui: &SettingsApp, state: &Rc<RefCell<DisplayState>>) {
    let name = state.borrow().monitor.as_ref().map(|m| m.name.clone());
    let now = monitors()
        .into_iter()
        .find(|m| Some(&m.name) == name.as_ref())
        .map(|m| m.mode);
    let check = {
        let mut s = state.borrow_mut();
        let Some(c) = s.checking.as_mut() else { return };
        let ran = now.is_some_and(|n| wx_settings::took(c.asked, n));
        if !ran && c.tries < CHECK_TRIES {
            c.tries += 1;
            drop(s);
            check_later(ui, state);
            return;
        }
        let Some(c) = s.checking.take() else { return };
        if !ran {
            s.refused.push(c.asked);
        }
        (c, ran)
    };
    match check {
        (c, true) => {
            display_refresh(ui, state);
            if c.keep {
                ask_keep(ui, state, c.before);
            }
        }
        (c, false) => {
            let mut msg = match now {
                Some(n) => wx_settings::refused_message(c.asked, n),
                None => "This monitor can't show that here.".to_owned(),
            };
            if let Err(e) = write_display(&c.before) {
                msg = format!("{msg} Couldn't go back: {e}");
            }
            ui.set_display_error(msg.into());
            let w = ui.as_weak();
            let state = state.clone();
            Timer::single_shot(Duration::from_millis(1200), move || {
                if let Some(ui) = w.upgrade() {
                    display_refresh(&ui, &state);
                }
            });
        }
    }
}

fn display_wire(ui: &SettingsApp, state: &Rc<RefCell<DisplayState>>) {
    {
        let w = ui.as_weak();
        let state = state.clone();
        ui.on_screen_clicked(move |i| {
            let Some(ui) = w.upgrade() else { return };
            let name = state
                .borrow()
                .all
                .get(i.max(0) as usize)
                .map(|m| m.name.clone());
            state.borrow_mut().chosen = name;
            display_refresh(&ui, &state);
        });
    }
    {
        let w = ui.as_weak();
        let state = state.clone();
        ui.on_display_how(move |i| {
            let Some(ui) = w.upgrade() else { return };
            display_layout(&ui, &state, |l| l.mirror = i == 1);
        });
    }
    {
        let w = ui.as_weak();
        let state = state.clone();
        ui.on_menu_picked(move |id| {
            let Some(ui) = w.upgrade() else { return };
            let (kind, i) = match id.split_once(':') {
                Some((k, i)) => (k.to_owned(), i.parse::<usize>().unwrap_or(usize::MAX)),
                None => return,
            };
            if kind == "main" {
                let name = state.borrow().all.get(i).map(|m| m.name.clone());
                if let Some(name) = name {
                    display_layout(&ui, &state, |l| l.main = Some(name));
                }
                return;
            }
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
            // One it didn't offer may show nothing: "Keep" is asked once it
            // runs.
            display_apply(&ui, &state, mode, scale, !offered);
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
            display_apply(&ui, &state, mode, scale, false);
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
        s.checking = None;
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

// ---------------------------------------------------------------- bluetooth

#[derive(Default)]
struct BtState {
    /// bluetoothctl as the pairing agent, searching; while the page is open.
    session: Option<bluetooth::Session>,
    /// What the page shows now.
    look: bluetooth::Look,
    /// Devices with an action under way (their button spins).
    busy: HashSet<String>,
    /// The device being paired from here: its address and name.
    pairing: Option<(String, String)>,
    /// A read of the lists is under way, and when the last one started.
    looking: bool,
    last: Option<std::time::Instant>,
    cache: bluetooth::InfoCache,
}

/// The pairing dialog's kinds (app.slint `bt-pair-kind`).
const PAIR_CONFIRM: i32 = 0;
const PAIR_TYPE: i32 = 1;

fn bt_open(ui: &SettingsApp, bt: &Rc<RefCell<BtState>>, tx: &mpsc::Sender<Done>) {
    {
        let mut b = bt.borrow_mut();
        if b.session.is_none() {
            let tx = tx.clone();
            match bluetooth::Session::start(move |e| {
                let _ = tx.send(Done::Agent(e));
            }) {
                Ok(s) => b.session = Some(s),
                Err(e) => eprintln!("wx-settings: bluetoothctl: {e}"),
            }
        }
    }
    bt_look(ui, bt, tx);
}

/// Leave the page: stop searching and being visible; a pairing under way
/// is left to finish or fail on its own.
fn bt_close(ui: &SettingsApp, bt: &Rc<RefCell<BtState>>, wait: bool) {
    let session = {
        let mut b = bt.borrow_mut();
        b.pairing = None;
        b.busy.clear();
        b.session.take()
    };
    ui.set_bt_pair_open(false);
    if let Some(s) = session {
        s.stop(wait);
    }
}

/// Read the lists again, off the UI thread (one read at a time).
fn bt_look(_ui: &SettingsApp, bt: &Rc<RefCell<BtState>>, tx: &mpsc::Sender<Done>) {
    let cache = {
        let mut b = bt.borrow_mut();
        if b.looking {
            return;
        }
        b.looking = true;
        b.last = Some(std::time::Instant::now());
        b.cache.clone()
    };
    let tx = tx.clone();
    std::thread::spawn(move || {
        let _ = tx.send(Done::Bt(bluetooth::look(&cache)));
    });
}

fn bt_rows(list: &[bluetooth::Dev], busy: &HashSet<String>, mine: bool) -> ModelRc<BtDev> {
    ModelRc::new(VecModel::from(
        list.iter()
            .map(|d| BtDev {
                name: d.name.as_str().into(),
                detail: if mine {
                    wx_settings::bt::mine_detail(d.connected, d.battery).into()
                } else {
                    SharedString::new()
                },
                icon: d.icon,
                connected: d.connected,
                busy: busy.contains(&d.mac),
            })
            .collect::<Vec<_>>(),
    ))
}

fn bt_show(ui: &SettingsApp, bt: &Rc<RefCell<BtState>>, look: bluetooth::Look) {
    let mut b = bt.borrow_mut();
    ui.set_bt_ready(true);
    ui.set_bt_present(look.present);
    ui.set_bt_on(look.on);
    ui.set_bt_mine(bt_rows(&look.mine, &b.busy, true));
    ui.set_bt_nearby(bt_rows(&look.nearby, &b.busy, false));
    b.look = look;
}

/// Show the lists again with the busy marks as they are now.
fn bt_redraw(ui: &SettingsApp, bt: &Rc<RefCell<BtState>>) {
    let look = bt.borrow().look.clone();
    bt_show(ui, bt, look);
}

/// Run a bluetoothctl action for a device on a thread; the page is read
/// again when it's done.
fn bt_act(
    ui: &SettingsApp,
    bt: &Rc<RefCell<BtState>>,
    tx: &mpsc::Sender<Done>,
    mac: String,
    work: impl FnOnce(&str) -> std::result::Result<(), String> + Send + 'static,
) {
    ui.set_bt_error("".into());
    bt.borrow_mut().busy.insert(mac.clone());
    bt_redraw(ui, bt);
    let tx = tx.clone();
    std::thread::spawn(move || {
        let r = work(&mac);
        let _ = tx.send(Done::BtAction(Some(mac), r, false));
    });
}

fn bt_wire(ui: &SettingsApp, bt: &Rc<RefCell<BtState>>, tx: &mpsc::Sender<Done>) {
    {
        let w = ui.as_weak();
        let tx = tx.clone();
        ui.on_bt_toggled(move |on| {
            let Some(ui) = w.upgrade() else { return };
            ui.set_bt_error("".into());
            ui.set_bt_on(on);
            let tx = tx.clone();
            std::thread::spawn(move || {
                let r = bluetooth::ctl(5, &["power", if on { "on" } else { "off" }])
                    .map(|_| ())
                    .map_err(|_| {
                        format!("Couldn't turn Bluetooth {}.", if on { "on" } else { "off" })
                    });
                let ok = r.is_ok();
                let _ = tx.send(Done::BtAction(None, r, on && ok));
            });
        });
    }
    {
        let w = ui.as_weak();
        let bt = bt.clone();
        let tx = tx.clone();
        ui.on_bt_connect(move |i| {
            let Some(ui) = w.upgrade() else { return };
            let Some(d) = bt.borrow().look.mine.get(i as usize).cloned() else {
                return;
            };
            bt_act(&ui, &bt, &tx, d.mac, move |mac| {
                bluetooth::ctl(20, &["connect", mac])
                    .map(|_| ())
                    .map_err(|_| wx_settings::bt::connect_error(&d.name))
            });
        });
    }
    {
        let w = ui.as_weak();
        let bt = bt.clone();
        let tx = tx.clone();
        ui.on_bt_disconnect(move |i| {
            let Some(ui) = w.upgrade() else { return };
            let Some(d) = bt.borrow().look.mine.get(i as usize).cloned() else {
                return;
            };
            bt_act(&ui, &bt, &tx, d.mac, move |mac| {
                bluetooth::ctl(10, &["disconnect", mac])
                    .map(|_| ())
                    .map_err(|_| format!("Couldn't disconnect {}.", d.name))
            });
        });
    }
    {
        let w = ui.as_weak();
        let bt = bt.clone();
        let tx = tx.clone();
        ui.on_bt_forget(move |i| {
            let Some(ui) = w.upgrade() else { return };
            let Some(d) = bt.borrow().look.mine.get(i as usize).cloned() else {
                return;
            };
            bt_act(&ui, &bt, &tx, d.mac, move |mac| {
                bluetooth::ctl(10, &["remove", mac])
                    .map(|_| ())
                    .map_err(|_| format!("Couldn't forget {}.", d.name))
            });
        });
    }
    {
        let w = ui.as_weak();
        let bt = bt.clone();
        ui.on_bt_pair(move |i| {
            let Some(ui) = w.upgrade() else { return };
            let Some(d) = bt.borrow().look.nearby.get(i as usize).cloned() else {
                return;
            };
            ui.set_bt_error("".into());
            {
                let mut b = bt.borrow_mut();
                if b.pairing.is_some() {
                    return;
                }
                if b.session.is_none() {
                    drop(b);
                    ui.set_bt_error(format!("Couldn't pair with {}.", d.name).into());
                    return;
                }
                if let Some(s) = b.session.as_mut() {
                    s.send(&format!("pair {}", d.mac));
                }
                b.busy.insert(d.mac.clone());
                b.pairing = Some((d.mac.clone(), d.name.clone()));
            }
            bt_redraw(&ui, &bt);
            // Nothing heard back: give up, so the row doesn't spin forever.
            let w = ui.as_weak();
            let bt = bt.clone();
            Timer::single_shot(PAIR_TIMEOUT, move || {
                let Some(ui) = w.upgrade() else { return };
                let stuck = bt
                    .borrow()
                    .pairing
                    .as_ref()
                    .is_some_and(|(mac, _)| *mac == d.mac);
                if stuck {
                    bt_pair_ended(
                        &ui,
                        &bt,
                        Some(wx_settings::bt::pair_error("timeout", &d.name)),
                    );
                    if let Some(s) = bt.borrow_mut().session.as_mut() {
                        s.send(&format!("cancel-pairing {}", d.mac));
                    }
                }
            });
        });
    }
    {
        let w = ui.as_weak();
        let bt = bt.clone();
        ui.on_bt_pair_answer(move |yes| {
            let Some(ui) = w.upgrade() else { return };
            let kind = ui.get_bt_pair_kind();
            ui.set_bt_pair_open(false);
            let mut b = bt.borrow_mut();
            let mac = b.pairing.as_ref().map(|(m, _)| m.clone());
            let Some(s) = b.session.as_mut() else { return };
            if kind == PAIR_CONFIRM {
                s.send(if yes { "yes" } else { "no" });
            } else if !yes && let Some(mac) = mac {
                s.send(&format!("cancel-pairing {mac}"));
            }
        });
    }
}

/// A pairing from here ended: the row stops spinning; `error` says why it
/// failed.
fn bt_pair_ended(ui: &SettingsApp, bt: &Rc<RefCell<BtState>>, error: Option<String>) {
    ui.set_bt_pair_open(false);
    {
        let mut b = bt.borrow_mut();
        if let Some((mac, _)) = b.pairing.take() {
            b.busy.remove(&mac);
        }
    }
    if let Some(e) = error {
        ui.set_bt_error(e.into());
    }
    bt_redraw(ui, bt);
}

fn bt_pair_dialog(ui: &SettingsApp, bt: &Rc<RefCell<BtState>>, kind: i32, code: &str) {
    let name = bt.borrow().pairing.as_ref().map(|(_, n)| n.clone());
    let name = name.unwrap_or_else(|| {
        if kind == PAIR_CONFIRM {
            "a nearby device".into()
        } else {
            "the device".into()
        }
    });
    ui.set_bt_pair_kind(kind);
    ui.set_bt_pair_name(name.into());
    ui.set_bt_pair_code(wx_settings::bt::spaced(code).into());
    ui.set_bt_pair_open(true);
}

/// What bluetoothctl's agent asked or said.
fn bt_agent(ui: &SettingsApp, bt: &Rc<RefCell<BtState>>, tx: &mpsc::Sender<Done>, e: AgentEvent) {
    let ours = bt.borrow().pairing.is_some();
    let answer = |line: &str| {
        if let Some(s) = bt.borrow_mut().session.as_mut() {
            s.send(line);
        }
    };
    match e {
        // A phone or computer: both show this code.
        AgentEvent::Confirm(code) => bt_pair_dialog(ui, bt, PAIR_CONFIRM, &code),
        // A keyboard: type this code on it.
        AgentEvent::Show(code) => bt_pair_dialog(ui, bt, PAIR_TYPE, &code),
        // It wants a code typed on it: pick one, answer with it, show it.
        AgentEvent::AskPasskey | AgentEvent::AskPin => {
            let code = bluetooth::random_code();
            answer(&code);
            bt_pair_dialog(ui, bt, PAIR_TYPE, &code);
        }
        // Pairings and services are accepted only while pairing from here.
        AgentEvent::Authorize | AgentEvent::AuthorizeService(_) => {
            answer(if ours { "yes" } else { "no" });
        }
        AgentEvent::Canceled => {
            ui.set_bt_pair_open(false);
        }
        AgentEvent::Paired => {
            let pairing = bt.borrow().pairing.clone();
            ui.set_bt_pair_open(false);
            match pairing {
                // Trusted, so it reconnects on its own later; then connected.
                Some((mac, _)) => {
                    let tx = tx.clone();
                    std::thread::spawn(move || {
                        let _ = bluetooth::ctl(5, &["trust", &mac]);
                        let _ = bluetooth::ctl(20, &["connect", &mac]);
                        let _ = tx.send(Done::BtAction(Some(mac), Ok(()), false));
                    });
                    // The row spins until it's connected.
                    bt.borrow_mut().pairing = None;
                }
                None => bt_look(ui, bt, tx),
            }
        }
        AgentEvent::PairFailed(why) => {
            let name = bt.borrow().pairing.as_ref().map(|(_, n)| n.clone());
            let error = match name {
                // Already paired: nothing went wrong.
                _ if why.contains("AlreadyExists") => None,
                Some(n) => Some(wx_settings::bt::pair_error(&why, &n)),
                None => None,
            };
            bt_pair_ended(ui, bt, error);
            bt_look(ui, bt, tx);
        }
    }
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

// The shipped wallpapers, in app.slint's order (`Thumbs`), shared with the
// `settings` provider (ADR-0020).
use wx_settings_core::appearance::WALLPAPERS;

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

// ---------------------------------------------------------------- search

fn search_wire(ui: &SettingsApp) {
    let w = ui.as_weak();
    ui.global::<Search>().on_edited(move |q| {
        let Some(ui) = w.upgrade() else { return };
        show_search(&ui, &q);
    });
}

/// What `query` finds, grouped by page in sidebar order, and which pages
/// have something (the others fade in the sidebar).
fn show_search(ui: &SettingsApp, query: &str) {
    let mut matches = vec![false; search::PAGES.len()];
    let mut groups: Vec<SearchGroup> = Vec::new();
    let mut hits: Vec<SearchHit> = Vec::new();
    let mut at: Option<usize> = None;
    let found = search::search(query);
    for e in &found {
        let Some(page) = search::page_index(e.page) else {
            continue;
        };
        matches[page] = true;
        if at != Some(page) {
            if let Some(prev) = at {
                groups.push(search_group(prev, std::mem::take(&mut hits)));
            }
            at = Some(page);
        }
        hits.push(SearchHit {
            page: page as i32,
            title: e.title.into(),
            place: e.place().into(),
            art: search_art(ui, e),
            lit: e.lit.into(),
        });
    }
    if let Some(prev) = at {
        groups.push(search_group(prev, hits));
    }
    let s = ui.global::<Search>();
    s.set_count(found.len() as i32);
    s.set_matches(ModelRc::new(VecModel::from(matches)));
    s.set_groups(ModelRc::new(VecModel::from(groups)));
}

/// The result's icon: the row's own drawing in Settings, or the page's.
fn search_art(ui: &SettingsApp, e: &search::Entry) -> slint::Image {
    let i = ui.global::<Icons>();
    let name = if e.art == "page" { e.page } else { e.art };
    match name {
        "mini-wifi" | "wifi" => i.get_mini_wifi(),
        "mini-bt" | "bluetooth" => i.get_mini_bt(),
        "mini-display" | "display" => i.get_mini_display(),
        "mini-moon" => i.get_mini_moon(),
        "mini-sound" | "sound" => i.get_mini_sound(),
        "mini-bell" => i.get_mini_bell(),
        "mini-mic" | "voice" => i.get_mini_mic(),
        "appearance" => i.get_mini_palette(),
        "agents" => i.get_mini_agent(),
        "models" => i.get_mini_models(),
        "permissions" => i.get_mini_shield(),
        "activity" => i.get_mini_activity(),
        "context" => i.get_mini_context(),
        "apps" => i.get_mini_apps(),
        "keyboard" => i.get_mini_keyboard(),
        "updates" => i.get_mini_updates(),
        "about" => i.get_mini_info(),
        "app-web" => i.get_app_web(),
        "app-terminal" => i.get_app_terminal(),
        "doc-folder" => i.get_doc_folder(),
        _ => slint::Image::default(),
    }
}

fn search_group(page: usize, hits: Vec<SearchHit>) -> SearchGroup {
    SearchGroup {
        title: search::PAGES[page].1.into(),
        hits: ModelRc::new(VecModel::from(hits)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Search opens pages by the sidebar's index: both lists must agree.
    #[test]
    fn search_pages_are_the_sidebars() {
        let ids: Vec<&str> = search::PAGES.iter().map(|(id, _)| *id).collect();
        assert_eq!(ids, PAGES);
    }
}
