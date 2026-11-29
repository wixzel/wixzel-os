//! The dock's status area (direction C, approved 2026-11-28; m4-toolkit.md,
//! "The dock"): what Wi-Fi, sound and Bluetooth are doing, do not disturb,
//! the light/dark choice by time of day, and `wx-shell status`, the panel
//! the Wi-Fi and sound pill and the clock open.
//!
//!   wx-shell status --panel quick   quick settings (again: closes it)
//!   wx-shell status --panel clock   the calendar and notifications
//!
//! Everything is read from and set with the system's own tools, each held
//! to a few seconds: nmcli (NetworkManager), wpctl (PipeWire), bluetoothctl
//! (BlueZ). A tool that's missing or fails reads as "off" or "none", never as
//! a made-up value.

use std::{cell::RefCell, path::PathBuf, process::Command, rc::Rc, sync::mpsc, time::Duration};

use slint::{ComponentHandle, ModelRc, Timer, TimerMode, VecModel};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

use crate::{CalDay, Icons, NoteRow, QuickRow, QuickState, StatusWindow, theme};

// ---- Reading and setting the system --------------------------------------

/// `prog args` held to 3 seconds; its output when it succeeds.
fn out(prog: &str, args: &[&str]) -> Option<String> {
    let o = Command::new("timeout")
        .arg("3")
        .arg(prog)
        .args(args)
        .output()
        .ok()?;
    o.status
        .success()
        .then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

/// The same, where only success matters.
fn succeeds(prog: &str, args: &[&str]) -> bool {
    out(prog, args).is_some()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Net {
    pub ssid: String,
    pub signal: u8,
    pub secure: bool,
    pub active: bool,
}

/// Whether the Wi-Fi radio is on; None without NetworkManager.
pub fn wifi_on() -> Option<bool> {
    out("nmcli", &["radio", "wifi"]).map(|s| s.trim() == "enabled")
}

/// Networks in range, from NetworkManager's last scan: the joined one
/// first, then by strength, one row per name.
pub fn networks() -> Vec<Net> {
    out(
        "nmcli",
        &[
            "-t",
            "-f",
            "ACTIVE,SIGNAL,SECURITY,SSID",
            "device",
            "wifi",
            "list",
            "--rescan",
            "no",
        ],
    )
    .map(|s| parse_networks(&s))
    .unwrap_or_default()
}

fn parse_networks(text: &str) -> Vec<Net> {
    let mut nets: Vec<Net> = Vec::new();
    for line in text.lines() {
        // nmcli -t escapes ':' in values as '\:'; the SSID is last, so it
        // keeps whatever is left.
        let mut f = line.splitn(4, ':');
        let (Some(active), Some(signal), Some(security), Some(ssid)) =
            (f.next(), f.next(), f.next(), f.next())
        else {
            continue;
        };
        let ssid = ssid.replace("\\:", ":").replace("\\\\", "\\");
        if ssid.is_empty() {
            continue;
        }
        let n = Net {
            ssid,
            signal: signal.parse().unwrap_or(0),
            secure: !security.is_empty() && security != "--",
            active: active == "yes",
        };
        match nets.iter_mut().find(|o| o.ssid == n.ssid) {
            Some(o) => {
                o.active |= n.active;
                o.signal = o.signal.max(n.signal);
            }
            None => nets.push(n),
        }
    }
    nets.sort_by(|a, b| b.active.cmp(&a.active).then(b.signal.cmp(&a.signal)));
    nets
}

/// Bars for a signal strength: 1 to 3.
pub fn level(signal: u8) -> i32 {
    match signal {
        67.. => 3,
        34..67 => 2,
        _ => 1,
    }
}

/// Join a network: a saved one comes up, an open one is joined; a new one
/// with a password returns false (Settings asks for it).
pub fn join(n: &Net) -> bool {
    if saved(n) {
        succeeds("nmcli", &["connection", "up", "id", &n.ssid]);
        return true;
    }
    if !n.secure {
        succeeds("nmcli", &["device", "wifi", "connect", &n.ssid]);
        return true;
    }
    false
}

/// The default output's volume (0 to 1.5) and whether it's muted; None
/// without PipeWire.
pub fn volume() -> Option<(f32, bool)> {
    parse_volume(&out("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"])?)
}

fn parse_volume(text: &str) -> Option<(f32, bool)> {
    let rest = text.trim().strip_prefix("Volume:")?.trim();
    let v = rest.split_whitespace().next()?.parse().ok()?;
    Some((v, rest.contains("[MUTED]")))
}

pub fn set_volume(v: f32) {
    let v = format!("{:.2}", v.clamp(0.0, 1.0));
    crate::spawn_args("wpctl", &["set-volume", "@DEFAULT_AUDIO_SINK@", &v]);
    crate::spawn_args("wpctl", &["set-mute", "@DEFAULT_AUDIO_SINK@", "0"]);
}

pub fn toggle_mute() {
    crate::spawn_args("wpctl", &["set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"]);
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sink {
    pub id: String,
    pub name: String,
    pub default: bool,
}

/// Sound outputs, from `wpctl status`.
pub fn sinks() -> Vec<Sink> {
    out("wpctl", &["status"])
        .map(|s| parse_sinks(&s))
        .unwrap_or_default()
}

fn parse_sinks(text: &str) -> Vec<Sink> {
    let mut sinks = Vec::new();
    let (mut audio, mut in_sinks) = (false, false);
    for line in text.lines() {
        let bare = line
            .trim_start_matches(|c: char| " │├└─".contains(c))
            .trim_end();
        if bare == "Audio" {
            audio = true;
            continue;
        }
        if bare == "Video" || bare == "Settings" {
            audio = false;
        }
        if !audio {
            continue;
        }
        if bare.ends_with(':') {
            in_sinks = bare == "Sinks:";
            continue;
        }
        if !in_sinks || bare.is_empty() {
            in_sinks &= !bare.is_empty();
            continue;
        }
        // "*   46. Built-in Audio Analog Stereo      [vol: 0.40]"
        let default = bare.starts_with('*');
        let bare = bare.trim_start_matches('*').trim_start();
        let Some((id, rest)) = bare.split_once(". ") else {
            continue;
        };
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let name = rest.split(" [vol:").next().unwrap_or(rest).trim();
        sinks.push(Sink {
            id: id.into(),
            name: name.into(),
            default,
        });
    }
    sinks
}

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub mac: String,
    pub name: String,
    pub connected: bool,
}

/// Whether Bluetooth is powered; None when there's no adapter (or BlueZ).
pub fn bluetooth() -> Option<bool> {
    let s = out("bluetoothctl", &["show"])?;
    if !s.contains("Controller") {
        return None;
    }
    Some(s.lines().any(|l| l.trim() == "Powered: yes"))
}

/// Paired devices, connected ones first.
pub fn devices() -> Vec<Device> {
    let paired = out("bluetoothctl", &["devices", "Paired"]).unwrap_or_default();
    let connected = out("bluetoothctl", &["devices", "Connected"]).unwrap_or_default();
    parse_devices(&paired, &connected)
}

fn parse_devices(paired: &str, connected: &str) -> Vec<Device> {
    let row = |l: &str| {
        let rest = l.trim().strip_prefix("Device ")?;
        let (mac, name) = rest.split_once(' ')?;
        Some((mac.to_string(), name.trim().to_string()))
    };
    let on: Vec<String> = connected.lines().filter_map(row).map(|(m, _)| m).collect();
    let mut devs: Vec<Device> = paired
        .lines()
        .filter_map(row)
        .map(|(mac, name)| Device {
            connected: on.contains(&mac),
            mac,
            name,
        })
        .collect();
    devs.sort_by_key(|d| std::cmp::Reverse(d.connected));
    devs
}

// ---- Do not disturb ----------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dnd {
    Off,
    /// For an hour (0) or until tomorrow morning (1): off at this time.
    Until(u64, i32),
    Forever,
}

fn dnd_file() -> PathBuf {
    theme::config_dir().join("wixzel/dnd")
}

/// Do not disturb now; a time that has passed is off.
pub fn dnd() -> Dnd {
    parse_dnd(
        &std::fs::read_to_string(dnd_file()).unwrap_or_default(),
        crate::notify::now(),
    )
}

fn parse_dnd(text: &str, now: u64) -> Dnd {
    let mut w = text.split_whitespace();
    match (w.next(), w.next().and_then(|t| t.parse::<u64>().ok())) {
        (Some("forever"), _) => Dnd::Forever,
        (Some(kind @ ("hour" | "morning")), Some(t)) if t > now => {
            Dnd::Until(t, if kind == "hour" { 0 } else { 1 })
        }
        _ => Dnd::Off,
    }
}

/// Turn do not disturb off (None), or on: 0 for an hour, 1 until 07:00
/// tomorrow, 2 until it's turned off.
pub fn set_dnd(choice: Option<i32>) {
    let text = match choice {
        None => {
            let _ = std::fs::remove_file(dnd_file());
            return;
        }
        Some(0) => format!("hour {}\n", crate::notify::now() + 3600),
        Some(1) => match out("date", &["-d", "tomorrow 07:00", "+%s"]) {
            Some(t) => format!("morning {}\n", t.trim()),
            None => format!("morning {}\n", crate::notify::now() + 12 * 3600),
        },
        Some(_) => "forever\n".into(),
    };
    let _ = std::fs::create_dir_all(theme::config_dir().join("wixzel"));
    let _ = std::fs::write(dnd_file(), text);
}

fn dnd_label(d: Dnd) -> String {
    match d {
        Dnd::Off => "Off".into(),
        Dnd::Forever => "Until I turn it off".into(),
        Dnd::Until(t, _) => out("date", &["-d", &format!("@{t}"), "+%H:%M"])
            .map(|s| format!("Until {}", s.trim()))
            .unwrap_or_else(|| "On".into()),
    }
}

// ---- Light and dark by the time of day -------------------------------------

fn auto_file() -> PathBuf {
    theme::config_dir().join("wixzel/theme-auto")
}

pub fn theme_auto() -> bool {
    auto_file().exists()
}

/// Light from 07:00 to 19:00, dark otherwise.
fn by_hour(hour: u32) -> theme::Theme {
    if (7..19).contains(&hour) {
        theme::Theme::Light
    } else {
        theme::Theme::Dark
    }
}

/// 0 light, 1 dark, 2 match the time of day.
pub fn set_theme(choice: i32) {
    let want = match choice {
        0 => theme::Theme::Light,
        1 => theme::Theme::Dark,
        _ => {
            let _ = std::fs::create_dir_all(theme::config_dir().join("wixzel"));
            let _ = std::fs::write(auto_file(), "");
            follow_time_of_day();
            return;
        }
    };
    let _ = std::fs::remove_file(auto_file());
    crate::me(&["theme", want.word()]);
}

/// With "match the time of day" on, switch when the hour says so. The dock
/// calls this each minute.
pub fn follow_time_of_day() {
    if !theme_auto() {
        return;
    }
    let Some(hour) = out("date", &["+%H"]).and_then(|h| h.trim().parse().ok()) else {
        return;
    };
    let want = by_hour(hour);
    if theme::read(&theme::config_dir()) != want {
        crate::me(&["theme", want.word()]);
    }
}

// ---- What the dock shows -----------------------------------------------------

/// The dock's status, read off the UI thread every few seconds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bar {
    pub wifi: i32,
    pub wifi_name: String,
    pub volume: f32,
    pub muted: bool,
    pub agents: i32,
    pub agent_line: String,
    /// Agent sessions waiting on you: the pill's amber count.
    pub waiting: i32,
    /// An agent has run today: a click on the pill opens the Agents
    /// popover rather than Ask.
    pub ran_today: bool,
}

/// `today` carries what's been seen since midnight across calls.
pub fn bar(today: &mut crate::agents::Today) -> Bar {
    let (wifi, wifi_name) = match wifi_on() {
        Some(true) => match networks().into_iter().find(|n| n.active) {
            Some(n) => (level(n.signal), n.ssid),
            None => (0, String::new()),
        },
        _ => (-1, String::new()),
    };
    let (volume, muted) = volume().unwrap_or((0.0, true));
    // The ask bar's request is in the sessions (as Wixzel), so the
    // orchestrator's own task isn't counted twice.
    let agents: Vec<_> = crate::home::running_agents()
        .into_iter()
        .filter(|(a, _, _)| a != "orchestrator")
        .collect();
    let sessions = crate::agents::sessions().unwrap_or_default();
    let live = sessions
        .iter()
        .filter(|s| s.state != crate::agents::State::Done)
        .count();
    Bar {
        wifi,
        wifi_name,
        volume,
        muted,
        agents: (agents.len() + live) as i32,
        agent_line: agent_line(&agents, &sessions),
        waiting: crate::agents::waiting_count(&sessions),
        ran_today: today.see(&sessions, crate::agents::midnight_ms()),
    }
}

/// "Claude Code · editing 3 files", "Codex · waiting on you", or "2 agents
/// working": the requests `wx do` runs, then the agent sessions still open.
fn agent_line(agents: &[(String, String, String)], sessions: &[crate::agents::Session]) -> String {
    use crate::agents::State;
    let live: Vec<&crate::agents::Session> =
        sessions.iter().filter(|s| s.state != State::Done).collect();
    match (agents, live.as_slice()) {
        ([], []) => String::new(),
        ([(agent, _, step)], []) => format!("{agent} · {}", lower_first(step)),
        ([], [s]) => format!(
            "{} · {}",
            s.shown_name(),
            match s.state {
                State::Waiting => "waiting on you",
                State::Idle => "idle",
                _ => "working",
            }
        ),
        _ => format!("{} agents working", agents.len() + live.len()),
    }
}

fn lower_first(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) if c.clone().next().is_some_and(char::is_lowercase) => {
            f.to_lowercase().chain(c).collect()
        }
        _ => s.into(),
    }
}

// ---- The panel ---------------------------------------------------------------

fn pid_file() -> PathBuf {
    crate::home::runtime_dir().join("status.pid")
}

/// Where the dock's right end is (the dock writes it).
pub fn right_file() -> PathBuf {
    crate::home::runtime_dir().join("dock-right-x")
}

/// The panel that's open: 0 none, 1 quick settings, 2 the clock's.
pub fn open_panel() -> i32 {
    let text = std::fs::read_to_string(pid_file()).unwrap_or_default();
    let mut w = text.split_whitespace();
    let (Some(pid), Some(which)) = (w.next().and_then(|p| p.parse::<u32>().ok()), w.next()) else {
        return 0;
    };
    if !is_status(pid) {
        return 0;
    }
    if which == "clock" { 2 } else { 1 }
}

fn open_pid() -> Option<u32> {
    let text = std::fs::read_to_string(pid_file()).ok()?;
    let pid = text.split_whitespace().next()?.parse().ok()?;
    is_status(pid).then_some(pid)
}

fn is_status(pid: u32) -> bool {
    let cmd = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
    let mut args = cmd.split(|b| *b == 0);
    let exe = args.next().unwrap_or_default();
    exe.ends_with(b"wx-shell") && args.next() == Some(b"status".as_slice())
}

pub fn run(args: &[String]) -> crate::Result<()> {
    let which = args
        .iter()
        .position(|a| a == "--panel")
        .and_then(|i| args.get(i + 1))
        .map_or("quick", String::as_str);
    let panel = if which == "clock" { 2 } else { 1 };
    if let Some(pid) = open_pid() {
        // Open already: the same panel closes; the other one replaces it.
        let same = open_panel() == panel;
        crate::spawn_args("kill", &[&pid.to_string()]);
        if same {
            return Ok(());
        }
    }
    std::fs::create_dir_all(crate::home::runtime_dir())?;
    std::fs::write(pid_file(), format!("{} {which}", std::process::id()))?;
    let result = show(panel);
    let _ = std::fs::remove_file(pid_file());
    result
}

/// Everything the quick settings show, read off the UI thread.
#[derive(Clone, Default)]
struct Snap {
    wifi: Option<bool>,
    nets: Vec<Net>,
    bt: Option<bool>,
    devs: Vec<Device>,
    vol: Option<(f32, bool)>,
    sinks: Vec<Sink>,
    dnd: Option<Dnd>,
}

fn snap() -> Snap {
    let wifi = wifi_on();
    let bt = bluetooth();
    Snap {
        nets: if wifi == Some(true) {
            networks()
        } else {
            Vec::new()
        },
        devs: if bt == Some(true) {
            devices()
        } else {
            Vec::new()
        },
        wifi,
        bt,
        vol: volume(),
        sinks: sinks(),
        dnd: Some(dnd()),
    }
}

fn quick_state(s: &Snap) -> QuickState {
    let dark = theme::current().is_dark();
    let d = s.dnd.unwrap_or(Dnd::Off);
    let joined = s.nets.iter().find(|n| n.active);
    let (volume, muted) = s.vol.unwrap_or((0.0, false));
    QuickState {
        wifi_on: s.wifi == Some(true),
        wifi_name: joined.map(|n| n.ssid.as_str()).unwrap_or_default().into(),
        wifi_level: match (s.wifi, joined) {
            (Some(true), Some(n)) => level(n.signal),
            (Some(true), None) => 0,
            _ => -1,
        },
        bt_ready: s.bt.is_some(),
        bt_on: s.bt == Some(true),
        bt_name: s
            .devs
            .iter()
            .find(|d| d.connected)
            .map(|d| d.name.as_str())
            .unwrap_or_default()
            .into(),
        dark,
        theme_choice: if theme_auto() {
            2
        } else if dark {
            1
        } else {
            0
        },
        dnd: d != Dnd::Off,
        dnd_label: dnd_label(d).into(),
        dnd_choice: match d {
            Dnd::Off => -1,
            Dnd::Until(_, c) => c,
            Dnd::Forever => 2,
        },
        volume: volume.min(1.0),
        muted,
        sound_ready: s.vol.is_some(),
    }
}

fn show(panel: i32) -> crate::Result<()> {
    let window = crate::layer::install()?;
    let ui = StatusWindow::new()?;
    wx_exact_icons!(ui.global::<Icons>());
    ui.set_dark(crate::dark());
    let _theme = theme::follow(ui.as_weak(), |u, dark| u.set_dark(dark));
    ui.set_panel(panel);
    if let Some(x) = std::fs::read_to_string(right_file())
        .ok()
        .and_then(|v| v.trim().parse::<f32>().ok())
    {
        ui.set_right_x(x);
    }

    // The system is read off the UI thread; a timer picks the answers up
    // (the layer platform has no event-loop proxy).
    let current: Rc<RefCell<Snap>> = Rc::default();
    let (tx, rx) = mpsc::channel::<Snap>();
    let refresh = Rc::new(move |after: Duration| {
        let tx = tx.clone();
        std::thread::spawn(move || {
            std::thread::sleep(after);
            let _ = tx.send(snap());
        });
    });
    let pickup = Timer::default();
    let (w, cur) = (ui.as_weak(), current.clone());
    pickup.start(TimerMode::Repeated, Duration::from_millis(40), move || {
        let Some(ui) = w.upgrade() else { return };
        while let Ok(s) = rx.try_recv() {
            apply(&ui, &s);
            *cur.borrow_mut() = s;
            // Open once there's something true to show.
            ui.set_open(true);
        }
    });
    if panel == 1 {
        refresh(Duration::ZERO);
    } else {
        // The clock's panel needs only do not disturb; open at once.
        let s = Snap {
            dnd: Some(dnd()),
            ..Snap::default()
        };
        ui.set_quick(quick_state(&s));
        calendar(&ui);
        show_notes(&ui, &crate::notify::load());
    }

    let (cur, r) = (current.clone(), refresh.clone());
    ui.on_toggle(move |what| {
        match what.as_str() {
            "wifi" => {
                let on = cur.borrow().wifi == Some(true);
                let arg = if on { "off" } else { "on" };
                std::thread::spawn(move || succeeds("nmcli", &["radio", "wifi", arg]));
            }
            "bt" => {
                let on = cur.borrow().bt == Some(true);
                let arg = if on { "off" } else { "on" };
                std::thread::spawn(move || succeeds("bluetoothctl", &["power", arg]));
            }
            "dark" => set_theme(if theme::current().is_dark() { 0 } else { 1 }),
            "dnd" => set_dnd(if dnd() == Dnd::Off { Some(2) } else { None }),
            _ => {}
        }
        r(Duration::from_millis(400));
        r(Duration::from_millis(2000));
    });
    let w = ui.as_weak();
    ui.on_set_volume(move |v| {
        set_volume(v);
        if let Some(ui) = w.upgrade() {
            let mut q = ui.get_quick();
            q.volume = v;
            q.muted = false;
            ui.set_quick(q);
        }
    });
    let (w, r) = (ui.as_weak(), refresh.clone());
    ui.on_mute(move || {
        toggle_mute();
        if let Some(ui) = w.upgrade() {
            let mut q = ui.get_quick();
            q.muted = !q.muted;
            ui.set_quick(q);
        }
        r(Duration::from_millis(300));
    });
    let (cur, r) = (current.clone(), refresh.clone());
    ui.on_pick_network(move |i| {
        let Some(n) = cur.borrow().nets.get(i as usize).cloned() else {
            return;
        };
        if n.active {
            return;
        }
        if n.secure && !saved(&n) {
            // A new network with a password: Settings asks for it.
            crate::spawn_args("wx-settings", &["wifi"]);
            crate::layer::quit();
            return;
        }
        std::thread::spawn(move || join(&n));
        r(Duration::from_millis(1500));
        r(Duration::from_millis(5000));
    });
    let (cur, r) = (current.clone(), refresh.clone());
    ui.on_pick_device(move |i| {
        let Some(d) = cur.borrow().devs.get(i as usize).cloned() else {
            return;
        };
        let verb = if d.connected { "disconnect" } else { "connect" };
        std::thread::spawn(move || succeeds("bluetoothctl", &[verb, &d.mac]));
        r(Duration::from_millis(2500));
        r(Duration::from_millis(6000));
    });
    let (cur, r) = (current.clone(), refresh.clone());
    ui.on_pick_output(move |i| {
        let Some(s) = cur.borrow().sinks.get(i as usize).cloned() else {
            return;
        };
        crate::spawn_args("wpctl", &["set-default", &s.id]);
        r(Duration::from_millis(300));
    });
    let r = refresh.clone();
    ui.on_set_theme(move |c| {
        set_theme(c);
        r(Duration::from_millis(400));
    });
    let r = refresh.clone();
    ui.on_set_dnd(move |c| {
        set_dnd(Some(c));
        r(Duration::ZERO);
    });
    let r = refresh.clone();
    ui.on_opened(move |view| {
        // A fresh scan for the Wi-Fi list; the answers come in a few seconds.
        if view == "wifi" {
            crate::spawn_args("nmcli", &["device", "wifi", "rescan"]);
            r(Duration::from_millis(3500));
        }
    });
    ui.on_open_settings(|page| {
        crate::spawn_args("wx-settings", &[page.as_str()]);
        crate::layer::quit();
    });
    let w = ui.as_weak();
    ui.on_dismiss_note(move |i| {
        let mut notes = crate::notify::load();
        if (i as usize) < notes.len() {
            notes.remove(i as usize);
            crate::notify::save(&notes);
        }
        if let Some(ui) = w.upgrade() {
            show_notes(&ui, &notes);
        }
    });
    // A notification's button: a crash notice's run `wx crash`; any other
    // goes back to its sender (the dock sends the signal). Either way the
    // notification goes.
    let w = ui.as_weak();
    ui.on_note_action(move |i, j| {
        let mut notes = crate::notify::load();
        let Some(n) = notes.get(i as usize).cloned() else {
            return;
        };
        let Some((key, _)) = n.actions.get(j as usize) else {
            return;
        };
        match crash_command(&n, key) {
            Some(args) => {
                let refs: Vec<&str> = args.iter().map(String::as_str).collect();
                crate::spawn_args(&crate::request::wx_path().display().to_string(), &refs);
            }
            None => crate::notify::invoke(n.id, key),
        }
        notes.remove(i as usize);
        crate::notify::save(&notes);
        if let Some(ui) = w.upgrade() {
            show_notes(&ui, &notes);
        }
        // Asking opens the agent; the panel steps out of its way.
        if key == "ask" && n.crash.is_some() {
            crate::layer::quit();
        }
    });
    let w = ui.as_weak();
    ui.on_clear_notes(move || {
        crate::notify::save(&[]);
        if let Some(ui) = w.upgrade() {
            show_notes(&ui, &[]);
        }
    });
    ui.on_dismiss(crate::layer::quit);

    ui.show()?;
    if panel == 2 {
        // Open on the next frame, so the panel animates in.
        let w = ui.as_weak();
        Timer::single_shot(Duration::from_millis(16), move || {
            if let Some(ui) = w.upgrade() {
                ui.set_open(true);
            }
        });
    }
    crate::layer::run(
        window,
        crate::layer::Placement {
            namespace: "wx-status",
            layer: Layer::Overlay,
            anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
            width: 0,
            height: 0,
            exclusive_zone: -1,
            keyboard: KeyboardInteractivity::Exclusive,
            input_height: 0,
        },
    )?;
    Ok(())
}

/// Whether NetworkManager has this network saved (it joins without asking).
fn saved(n: &Net) -> bool {
    out("nmcli", &["-t", "-f", "NAME", "connection", "show"])
        .is_some_and(|s| s.lines().any(|l| l.replace("\\:", ":") == n.ssid))
}

fn apply(ui: &StatusWindow, s: &Snap) {
    ui.set_quick(quick_state(s));
    let icons = ui.global::<Icons>();
    let nets: Vec<QuickRow> = s
        .nets
        .iter()
        .take(8)
        .map(|n| QuickRow {
            icon: match level(n.signal) {
                3 => icons.get_wifi_high(),
                2 => icons.get_wifi_medium(),
                _ => icons.get_wifi_low(),
            },
            text: n.ssid.as_str().into(),
            detail: if n.active {
                "Connected".into()
            } else {
                "".into()
            },
            locked: n.secure,
            selected: n.active,
        })
        .collect();
    ui.set_networks(ModelRc::new(VecModel::from(nets)));
    let devs: Vec<QuickRow> = s
        .devs
        .iter()
        .map(|d| QuickRow {
            icon: icons.get_bluetooth(),
            text: d.name.as_str().into(),
            detail: if d.connected {
                "Connected".into()
            } else {
                "".into()
            },
            locked: false,
            selected: d.connected,
        })
        .collect();
    ui.set_devices(ModelRc::new(VecModel::from(devs)));
    let outs: Vec<QuickRow> = s
        .sinks
        .iter()
        .map(|o| QuickRow {
            icon: Default::default(),
            text: o.name.as_str().into(),
            detail: "".into(),
            locked: false,
            selected: o.default,
        })
        .collect();
    ui.set_outputs(ModelRc::new(VecModel::from(outs)));
}

fn show_notes(ui: &StatusWindow, notes: &[crate::notify::Note]) {
    let now = crate::notify::now();
    let rows: Vec<NoteRow> = notes
        .iter()
        .map(|n| {
            let title = if n.summary.is_empty() {
                &n.app
            } else {
                &n.summary
            };
            let first = n.body.lines().next().unwrap_or_default();
            let age = crate::notify::age(n.time, now);
            let actions: Vec<slint::SharedString> = n
                .actions
                .iter()
                .map(|(_, label)| label.as_str().into())
                .collect();
            NoteRow {
                title: title.as_str().into(),
                detail: if first.is_empty() {
                    age.into()
                } else {
                    format!("{first} · {age}").into()
                },
                alert: n.crash.is_some(),
                actions: ModelRc::new(VecModel::from(actions)),
            }
        })
        .collect();
    ui.set_notes(ModelRc::new(VecModel::from(rows)));
}

/// The `wx` arguments a crash notice's button runs: "ask" gets help from the
/// default agent, "mute" stops notices for that program. None for anything
/// else, which goes back to the sender.
fn crash_command(n: &crate::notify::Note, key: &str) -> Option<Vec<String>> {
    let c = n.crash.as_ref()?;
    match key {
        "ask" => Some(vec!["crash".into(), "help".into(), c.pid.to_string()]),
        "mute" => Some(vec!["crash".into(), "mute".into(), c.name.clone()]),
        _ => None,
    }
}

// ---- The calendar --------------------------------------------------------------

fn calendar(ui: &StatusWindow) {
    // "2026 11 28 November", from date: no time-zone library in the shell.
    let text = out("date", &["+%Y %m %d %B"]).unwrap_or_default();
    let mut w = text.split_whitespace();
    let (Some(y), Some(m), Some(d), Some(name)) = (
        w.next().and_then(|v| v.parse::<i32>().ok()),
        w.next().and_then(|v| v.parse::<u32>().ok()),
        w.next().and_then(|v| v.parse::<u32>().ok()),
        w.next(),
    ) else {
        return;
    };
    ui.set_month(format!("{name} {y}").into());
    let days: Vec<CalDay> = month_grid(y, m, d)
        .into_iter()
        .map(|(day, other, today)| CalDay {
            day: day.to_string().into(),
            other,
            today,
        })
        .collect();
    ui.set_days(ModelRc::new(VecModel::from(days)));
}

fn days_in(y: i32, m: u32) -> u32 {
    match m {
        2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Monday is 0.
fn weekday(y: i32, m: u32, d: u32) -> u32 {
    // Sakamoto's method; 0 is Sunday there.
    const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let y = if m < 3 { y - 1 } else { y };
    let w = (y + y / 4 - y / 100 + y / 400 + T[m as usize - 1] + d as i32).rem_euclid(7);
    ((w + 6) % 7) as u32
}

/// Whole weeks from Monday: (day, from another month, today).
fn month_grid(y: i32, m: u32, today: u32) -> Vec<(u32, bool, bool)> {
    let lead = weekday(y, m, 1);
    let (py, pm) = if m == 1 { (y - 1, 12) } else { (y, m - 1) };
    let prev = days_in(py, pm);
    let mut out: Vec<(u32, bool, bool)> = (0..lead)
        .map(|i| (prev - lead + 1 + i, true, false))
        .collect();
    out.extend((1..=days_in(y, m)).map(|d| (d, false, d == today)));
    let mut next = 1;
    while !out.len().is_multiple_of(7) {
        out.push((next, true, false));
        next += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn networks_parse_with_escaped_names_one_row_each_joined_first() {
        let text = "no:40:WPA2:Cafe\\: Guest\nyes:71:WPA2:wifi.exe\nno:90::Open one\nno:30:WPA2:wifi.exe\nno:20:--:\n";
        let nets = parse_networks(text);
        assert_eq!(nets.len(), 3);
        assert_eq!(nets[0].ssid, "wifi.exe");
        assert!(nets[0].active && nets[0].secure);
        assert_eq!(nets[1].ssid, "Open one");
        assert!(!nets[1].secure);
        assert_eq!(nets[2].ssid, "Cafe: Guest");
        assert_eq!((level(90), level(50), level(10)), (3, 2, 1));
    }

    #[test]
    fn volume_parses_and_muted_shows() {
        assert_eq!(parse_volume("Volume: 0.40\n"), Some((0.4, false)));
        assert_eq!(parse_volume("Volume: 0.62 [MUTED]\n"), Some((0.62, true)));
        assert_eq!(parse_volume("nothing"), None);
    }

    #[test]
    fn sinks_come_from_the_audio_section_only() {
        let text = "PipeWire 'pipewire-0' [1.4.0]\n └─ Clients:\n        33. pipewire\n\nAudio\n ├─ Devices:\n │      44. Built-in Audio\n │  \n ├─ Sinks:\n │  *   46. Built-in Audio Analog Stereo      [vol: 0.40]\n │      51. MSI monitor (HDMI)               [vol: 1.00]\n │  \n ├─ Sources:\n │  *   47. Built-in Audio Analog Mono      [vol: 1.00]\n\nVideo\n ├─ Sinks:\n │      60. Not sound\n";
        let s = parse_sinks(text);
        assert_eq!(s.len(), 2);
        assert_eq!(
            s[0],
            Sink {
                id: "46".into(),
                name: "Built-in Audio Analog Stereo".into(),
                default: true
            }
        );
        assert_eq!(s[1].name, "MSI monitor (HDMI)");
        assert!(!s[1].default);
    }

    #[test]
    fn devices_list_paired_connected_first() {
        let paired = "Device AA:BB:CC:DD:EE:01 Keychron K2\nDevice AA:BB:CC:DD:EE:02 MX Master 3\n";
        let connected = "Device AA:BB:CC:DD:EE:02 MX Master 3\n";
        let d = parse_devices(paired, connected);
        assert_eq!(d[0].name, "MX Master 3");
        assert!(d[0].connected && !d[1].connected);
    }

    #[test]
    fn do_not_disturb_ends_on_time() {
        assert_eq!(parse_dnd("forever\n", 10), Dnd::Forever);
        assert_eq!(parse_dnd("hour 100\n", 10), Dnd::Until(100, 0));
        assert_eq!(parse_dnd("morning 100\n", 10), Dnd::Until(100, 1));
        assert_eq!(parse_dnd("hour 100\n", 200), Dnd::Off);
        assert_eq!(parse_dnd("", 0), Dnd::Off);
    }

    #[test]
    fn the_time_of_day_picks_light_by_day() {
        assert_eq!(by_hour(6), theme::Theme::Dark);
        assert_eq!(by_hour(7), theme::Theme::Light);
        assert_eq!(by_hour(18), theme::Theme::Light);
        assert_eq!(by_hour(19), theme::Theme::Dark);
    }

    #[test]
    fn the_ask_pill_says_what_agents_do() {
        let one = vec![(
            "Claude Code".to_string(),
            "Fix it".to_string(),
            "Editing 3 files".to_string(),
        )];
        assert_eq!(agent_line(&one, &[]), "Claude Code · editing 3 files");
        assert_eq!(agent_line(&[], &[]), "");
        let two = vec![one[0].clone(), one[0].clone()];
        assert_eq!(agent_line(&two, &[]), "2 agents working");
        // Agent sessions count too; a finished one doesn't.
        let v = serde_json::json!([
            { "name": "codex-1", "agent": "codex", "title": "Codex", "state": "waiting", "started": 1 },
            { "name": "gemini-1", "agent": "gemini", "title": "Gemini CLI", "state": "done", "started": 2 },
        ]);
        let sessions = crate::agents::parse_sessions(&v);
        assert_eq!(agent_line(&[], &sessions), "Codex · waiting on you");
        assert_eq!(agent_line(&one, &sessions), "2 agents working");
        // An acronym keeps its capitals.
        assert_eq!(lower_first("NPM install"), "NPM install");
    }

    #[test]
    fn crash_buttons_run_wx_crash_and_others_go_back() {
        let mut n = crate::notify::Note {
            id: 1,
            app: "Wixzel".into(),
            summary: "Terminal quit unexpectedly".into(),
            body: String::new(),
            time: 0,
            actions: vec![
                ("ask".into(), "Ask Claude Code".into()),
                ("mute".into(), "Mute Terminal".into()),
            ],
            crash: Some(crate::notify::Crash {
                pid: 4242,
                name: "foot".into(),
            }),
        };
        assert_eq!(
            crash_command(&n, "ask"),
            Some(vec!["crash".into(), "help".into(), "4242".into()])
        );
        assert_eq!(
            crash_command(&n, "mute"),
            Some(vec!["crash".into(), "mute".into(), "foot".into()])
        );
        assert_eq!(crash_command(&n, "other"), None);
        // Without the hints, "ask" is just the sender's own action.
        n.crash = None;
        assert_eq!(crash_command(&n, "ask"), None);
    }

    #[test]
    fn november_2026_starts_on_a_sunday() {
        assert_eq!(weekday(2026, 11, 1), 6);
        assert_eq!(weekday(2026, 11, 28), 5);
        let g = month_grid(2026, 11, 28);
        assert_eq!(g.len() % 7, 0);
        assert_eq!(g[0], (26, true, false));
        assert_eq!(g[6], (1, false, false));
        assert!(g.iter().filter(|d| d.2).count() == 1);
        assert_eq!(days_in(2028, 2), 29);
        assert_eq!(days_in(2100, 2), 28);
    }
}
