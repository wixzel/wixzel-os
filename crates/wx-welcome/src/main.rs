//! wx-welcome: the welcome setup on first boot (docs/milestones/m4-gui-checklist.md §5).
//!
//! Shows the approved screens (ui/welcome/welcome.slint) full screen on a
//! Wayland layer surface and does each step: the language and keyboard,
//! Wi-Fi through NetworkManager, the account, the look (theme and
//! wallpaper), where Wixzel thinks (this device, cloud keys or an
//! OpenRouter sign-in, or both), the
//! agents, then hands over
//! to the desktop. It runs unprivileged; changes that need root go through
//! `sudo -n wx-welcome-helper`, which checks them again.
//!
//!   wx-welcome           run, unless setup is done (/var/lib/wixzel/welcome-done)
//!   wx-welcome --force   run anyway (development)
//!
//! Environment:
//!   WX_THEME=dark           dark theme (light is the default)
//!   WX_WELCOME_ROOT=DIR     run the helper on DIR, without sudo (dev VM, tests)
//!   WX_NMCLI=path           the nmcli to use (tests use a stand-in)

// Icons drawn from their SVG at the exact size shown (generated).
#[macro_use]
#[path = "../../../ui/icons/icons.rs"]
mod exact_icons;
// The Slint platform, shared with the shell (crates/wx-platform).
use wx_platform as layer;

use std::{
    cell::RefCell,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    rc::Rc,
    sync::mpsc,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use slint::{ComponentHandle, Model, ModelRc, SharedString, Timer, TimerMode, VecModel};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};
use wx_welcome::{AGENTS, CLOUDS, LANGUAGES, LAYOUTS, MARKER, THINK, WALLPAPERS, Wifi};

slint::include_modules!();

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Rows the Wi-Fi card fits.
const MAX_NETWORKS: usize = 6;
const RESCAN: Duration = Duration::from_secs(10);
/// While nothing has been found yet, look again sooner, and give up (say so)
/// after this many empty scans.
const RESCAN_LOOKING: Duration = Duration::from_secs(3);
const EMPTY_SCANS: u32 = 4;
/// The Wi-Fi card's states (welcome.slint `wifi-state`).
const LOOKING: i32 = 0;
const LISTED: i32 = 1;
const PROBLEM: i32 = 2;
const WIFI_PAGE: i32 = 2;

fn main() {
    if let Err(e) = run() {
        eprintln!("wx-welcome: {e}");
        std::process::exit(1);
    }
}

/// Answers from work done off the UI thread.
enum Done {
    /// A scan's networks, or why there's no list.
    Networks(std::result::Result<Vec<Wifi>, String>),
    Joined(std::result::Result<(), String>),
    /// A sign-in ended, for this cloud account: its key, None when the
    /// window was closed (nothing changes), or why it failed.
    SignedIn(usize, std::result::Result<Option<String>, String>),
    /// On the USB stick: the disks Wixzel can go on (the helper's answer).
    Disks(std::result::Result<Value, String>),
    /// The install's progress: how far, and what it's doing.
    Progress(f32, String),
    Installed(std::result::Result<(), String>),
}

fn run() -> Result<()> {
    let force = std::env::args().any(|a| a == "--force");
    let root =
        std::env::var_os("WX_WELCOME_ROOT").map_or_else(|| PathBuf::from("/"), PathBuf::from);
    if !force && root.join(MARKER).exists() {
        return Ok(());
    }

    let window = layer::install()?;
    let ui = Welcome::new()?;
    wx_exact_icons!(ui.global::<Icons>());
    ui.set_dark(std::env::var("WX_THEME").is_ok_and(|t| t == "dark"));
    // On the USB stick, the installer's pages come first (ADR-0027).
    let live = root.join(wx_install::LIVE_MARKER).is_file();
    ui.set_live(live);

    ui.set_languages(ModelRc::new(VecModel::from(
        LANGUAGES
            .iter()
            .map(|l| Language {
                name: l.name.into(),
                native: l.native.into(),
                font: l.font.into(),
            })
            .collect::<Vec<_>>(),
    )));
    ui.set_layouts(ModelRc::new(VecModel::from(
        LAYOUTS
            .iter()
            .map(|k| SharedString::from(k.name))
            .collect::<Vec<_>>(),
    )));
    ui.set_agents(ModelRc::new(VecModel::from(
        AGENTS
            .iter()
            .map(|a| Agent {
                id: a.id.into(),
                name: a.name.into(),
                vendor: a.vendor.into(),
                about: a.about.into(),
                selected: a.default,
            })
            .collect::<Vec<_>>(),
    )));

    // Where Wixzel thinks: the cloud accounts, none added yet. A key that's
    // added is kept here, in this process, until Ready hands it to the
    // helper (on stdin), which writes it where wx-model reads it. A key
    // from signing in (OpenRouter) is kept and handed over the same way.
    ui.set_clouds(ModelRc::new(VecModel::from(
        CLOUDS
            .iter()
            .map(|c| CloudAccount {
                id: c.id.into(),
                name: c.name.into(),
                line: c.line.into(),
                sign_in: c.sign_in,
                added: false,
                signed_in: "".into(),
            })
            .collect::<Vec<_>>(),
    )));
    ui.set_key_open(-1);
    let keys: Rc<RefCell<Vec<Option<String>>>> = Rc::new(RefCell::new(vec![None; CLOUDS.len()]));
    {
        let w = ui.as_weak();
        let keys = keys.clone();
        ui.on_add_key(move |i, text| {
            let Some(ui) = w.upgrade() else { return };
            let Some(slot) = usize::try_from(i).ok().filter(|i| *i < CLOUDS.len()) else {
                return;
            };
            match wx_welcome::check_key(&text) {
                Ok(()) => {
                    keys.borrow_mut()[slot] = Some(text.trim().to_owned());
                    set_added(&ui, slot, true);
                    ui.set_key_open(-1);
                    ui.set_key_text("".into());
                    ui.set_key_error("".into());
                    ui.invoke_focus_keys();
                }
                Err(e) => ui.set_key_error(e.into()),
            }
        });
    }
    {
        let w = ui.as_weak();
        let keys = keys.clone();
        ui.on_remove_key(move |i| {
            let Some(ui) = w.upgrade() else { return };
            if let Some(slot) = usize::try_from(i).ok().filter(|i| *i < CLOUDS.len()) {
                keys.borrow_mut()[slot] = None;
                set_added(&ui, slot, false);
            }
        });
    }

    // Wi-Fi: on a cable the screen is passed over.
    let wired =
        wx_welcome::parse_wired(&nmcli(&["-t", "-f", "TYPE,STATE", "device"]).unwrap_or_default());
    ui.set_wired(wired);
    ui.set_online(wired);
    ui.set_networks(ModelRc::new(VecModel::from(Vec::<Network>::new())));
    ui.set_wifi_state(LOOKING);
    let networks: Rc<RefCell<Vec<Wifi>>> = Rc::default();
    let (tx, rx) = mpsc::channel::<Done>();
    scan(tx.clone());

    // The installer: the disks' by-id names, in the order shown.
    let disk_ids: Rc<RefCell<Vec<String>>> = Rc::default();
    if live {
        look_for_disks(&ui, &root, tx.clone());
    }
    ui.on_install_check_passphrase(|a, b| {
        let msg = match wx_install::check_passphrase(&a) {
            Err(e) => e,
            Ok(()) if a != b => "The two don't match.".into(),
            Ok(()) => String::new(),
        };
        msg.into()
    });
    {
        let w = ui.as_weak();
        let root = root.clone();
        let tx = tx.clone();
        let disk_ids = disk_ids.clone();
        ui.on_install_start(move || {
            let Some(ui) = w.upgrade() else { return };
            let Some(id) = disk_ids
                .borrow()
                .get(ui.get_install_disk().max(0) as usize)
                .cloned()
            else {
                return;
            };
            let disks = ui.get_install_disks();
            let beside = ui.get_install_beside()
                && disks
                    .row_data(ui.get_install_disk().max(0) as usize)
                    .is_some_and(|d| d.beside);
            let lock = ui.get_install_lock();
            let mut input = json!({
                "disk": id,
                "mode": if beside { "beside" } else { "whole" },
                "encrypt": lock,
            });
            if lock && !ui.get_install_tpm() {
                input["passphrase"] = Value::String(ui.get_install_passphrase().to_string());
            }
            ui.set_install_failed("".into());
            ui.set_install_progress(0.0);
            ui.set_install_doing("Getting ready".into());
            let root = root.clone();
            let tx = tx.clone();
            std::thread::spawn(move || {
                let r = install(&root, &input, &tx);
                let _ = tx.send(Done::Installed(r));
            });
        });
    }
    {
        let w = ui.as_weak();
        let root = root.clone();
        let tx = tx.clone();
        ui.on_install_start_over(move || {
            let Some(ui) = w.upgrade() else { return };
            ui.set_install_failed("".into());
            ui.set_install_step(1);
            look_for_disks(&ui, &root, tx.clone());
        });
    }
    ui.on_install_restart(|| {
        if let Err(e) = Command::new("systemctl")
            .arg("reboot")
            .stdin(Stdio::null())
            .status()
        {
            eprintln!("wx-welcome: restart: {e}");
        }
    });

    // Sign in (OpenRouter): the private browser window opens over setup,
    // which steps aside (below windows, no keyboard) until it's closed.
    // One sign-in at a time.
    let signing_in = Rc::new(std::cell::Cell::new(false));
    {
        let w = ui.as_weak();
        let tx = tx.clone();
        let signing_in = signing_in.clone();
        ui.on_sign_in(move |i| {
            let Some(ui) = w.upgrade() else { return };
            let Some(slot) = usize::try_from(i)
                .ok()
                .filter(|i| CLOUDS.get(*i).is_some_and(|c| c.sign_in))
            else {
                return;
            };
            if signing_in.replace(true) {
                return;
            }
            ui.set_key_open(-1);
            ui.set_key_error("".into());
            layer::set_layer(Layer::Bottom, KeyboardInteractivity::None);
            let tx = tx.clone();
            std::thread::spawn(move || {
                let r =
                    wx_welcome::sign_in::sign_in(Path::new(wx_welcome::sign_in::PRIVATE_BROWSER));
                let _ = tx.send(Done::SignedIn(slot, r));
            });
        });
    }

    // Language and keyboard: the system's, and live in this session.
    let apply_locale = {
        let w = ui.as_weak();
        let root = root.clone();
        move || {
            let Some(ui) = w.upgrade() else { return };
            let locale =
                LANGUAGES[(ui.get_language().max(0) as usize).min(LANGUAGES.len() - 1)].locale;
            let kb = &LAYOUTS[(ui.get_layout().max(0) as usize).min(LAYOUTS.len() - 1)];
            let input = json!({ "locale": locale, "layout": kb.layout, "variant": kb.variant });
            let root = root.clone();
            std::thread::spawn(move || {
                if let Err(e) = helper(&root, "locale", &input) {
                    eprintln!("wx-welcome: language and keyboard: {e}");
                }
            });
        }
    };
    // Picking a language picks its keyboard too, until a keyboard is
    // picked by hand.
    let keyboard_picked = Rc::new(std::cell::Cell::new(false));
    {
        let w = ui.as_weak();
        let a = apply_locale.clone();
        let keyboard_picked = keyboard_picked.clone();
        ui.on_language_chosen(move |i| {
            let Some(ui) = w.upgrade() else { return };
            if !keyboard_picked.get() {
                let k = wx_welcome::keyboard_for(i.max(0) as usize);
                if k as i32 != ui.get_layout() {
                    ui.set_layout(k as i32);
                    live_keymap(&LAYOUTS[k]);
                }
            }
            a();
        });
    }
    ui.on_layout_chosen(move |i| {
        keyboard_picked.set(true);
        if let Some(kb) = LAYOUTS.get(i as usize) {
            live_keymap(kb);
        }
        apply_locale();
    });

    // Wi-Fi: join in the background; the button shows it's working.
    {
        let w = ui.as_weak();
        let networks = networks.clone();
        let tx = tx.clone();
        ui.on_connect(move |i, password| {
            let Some(ui) = w.upgrade() else { return };
            let Some(net) = networks.borrow().get(i as usize).cloned() else {
                return;
            };
            if net.secure && password.is_empty() {
                ui.set_wifi_error("Type the network's password.".into());
                return;
            }
            ui.set_connecting(true);
            ui.set_wifi_error("".into());
            let tx = tx.clone();
            let password = password.to_string();
            std::thread::spawn(move || {
                let mut args = vec!["device", "wifi", "connect", net.ssid.as_str()];
                if net.secure {
                    args.extend(["password", password.as_str()]);
                }
                let r = nmcli(&args)
                    .map(|_| ())
                    .map_err(|e| wx_welcome::wifi_error(&net.ssid, &e));
                let _ = tx.send(Done::Joined(r));
            });
        });
    }

    // Account: made when "Create account" is pressed.
    ui.on_derive_username(|name| wx_welcome::derive_username(&name).into());
    {
        let w = ui.as_weak();
        let root = root.clone();
        ui.on_create_account(move |name, username, password| {
            let Some(ui) = w.upgrade() else { return "".into() };
            let input = json!({ "full_name": name.as_str(), "username": username.as_str(), "password": password.as_str() });
            let msg = match helper(&root, "account", &input) {
                Ok(_) => String::new(),
                Err(e) => e,
            };
            ui.set_account_error(msg.as_str().into());
            msg.into()
        });
    }

    // Ready: save, install, mark done, and hand over to the desktop.
    {
        let w = ui.as_weak();
        let root = root.clone();
        let keys = keys.clone();
        ui.on_finish(move || {
            let Some(ui) = w.upgrade() else { return };
            let picked: Vec<String> = ui
                .get_agents()
                .iter()
                .filter(|a| a.selected)
                .map(|a| a.id.to_string())
                .collect();
            // "Make it yours": what's showing is what's saved.
            let theme = if ui.get_dark() { "dark" } else { "light" };
            let wallpaper = WALLPAPERS
                .get(ui.get_wallpaper().max(0) as usize)
                .copied()
                .unwrap_or(WALLPAPERS[0]);
            // Where Wixzel thinks, and the keys added there (only when the
            // cloud is in use; the helper drops them otherwise too).
            let think = THINK
                .get(ui.get_think().max(0) as usize)
                .copied()
                .unwrap_or("both");
            let mut added = serde_json::Map::new();
            if think != "device" {
                for (c, k) in CLOUDS.iter().zip(keys.borrow().iter()) {
                    if let Some(k) = k {
                        added.insert(c.id.to_owned(), Value::String(k.clone()));
                    }
                }
            }
            let input = json!({
                "agents": picked,
                "theme": theme,
                "wallpaper": wallpaper,
                "think": think,
                "keys": added,
            });
            match helper(&root, "finish", &input) {
                Ok(v) => println!("{v}"),
                // Nothing else to do from here; the console login still works.
                Err(e) => eprintln!("wx-welcome: finishing: {e}"),
            }
            layer::quit();
        });
    }

    // "Try again" after a problem or an empty scan.
    let empty_scans = Rc::new(std::cell::Cell::new(0u32));
    {
        let w = ui.as_weak();
        let tx = tx.clone();
        let empty_scans = empty_scans.clone();
        ui.on_rescan(move || {
            let Some(ui) = w.upgrade() else { return };
            empty_scans.set(0);
            ui.set_wifi_state(LOOKING);
            scan(tx.clone());
        });
    }

    // Answers from the background, and rescans while the Wi-Fi screen is open.
    let poll = Timer::default();
    {
        let w = ui.as_weak();
        let empty_scans = empty_scans.clone();
        let mut last_scan = Instant::now();
        poll.start(TimerMode::Repeated, Duration::from_millis(100), move || {
            let Some(ui) = w.upgrade() else { return };
            while let Ok(done) = rx.try_recv() {
                match done {
                    Done::Disks(r) => show_disks(&ui, &disk_ids, r),
                    Done::Progress(p, says) => {
                        ui.set_install_progress(p);
                        ui.set_install_doing(says.into());
                    }
                    Done::Installed(Ok(())) => {
                        ui.set_install_progress(1.0);
                        ui.set_install_step(5);
                        // The passphrase isn't needed any more.
                        ui.set_install_passphrase("".into());
                    }
                    Done::Installed(Err(why)) => {
                        eprintln!("wx-welcome: install: {why}");
                        ui.set_install_failed(why.into());
                    }
                    Done::SignedIn(slot, r) => {
                        signing_in.set(false);
                        layer::set_layer(Layer::Overlay, KeyboardInteractivity::Exclusive);
                        match r {
                            Ok(Some(key)) => {
                                keys.borrow_mut()[slot] = Some(key);
                                // OpenRouter gives a key and a user id, no
                                // name, so there's no "as …" to show.
                                set_signed_in(&ui, slot, "Signed in");
                                ui.invoke_focus_keys();
                            }
                            // The window was closed: nothing changes.
                            Ok(None) => ui.invoke_focus_keys(),
                            // Say why, with the key field there instead.
                            Err(why) => {
                                ui.set_key_text("".into());
                                ui.set_key_open(slot as i32);
                                ui.set_key_error(why.into());
                            }
                        }
                    }
                    Done::Networks(Err(why)) => {
                        eprintln!("wx-welcome: Wi-Fi: {why}");
                        if ui.get_wifi_state() != LISTED {
                            ui.set_wifi_state(PROBLEM);
                            ui.set_wifi_status(why.into());
                        }
                    }
                    Done::Networks(Ok(list)) if list.is_empty() => {
                        empty_scans.set(empty_scans.get() + 1);
                        if ui.get_wifi_state() == LOOKING && empty_scans.get() >= EMPTY_SCANS {
                            eprintln!("wx-welcome: Wi-Fi: {EMPTY_SCANS} scans found nothing");
                            ui.set_wifi_state(PROBLEM);
                            ui.set_wifi_status(
                                "No Wi-Fi networks found nearby. Try again, or skip for now."
                                    .into(),
                            );
                        }
                    }
                    Done::Networks(Ok(list)) => {
                        empty_scans.set(0);
                        // Don't move rows under a network being joined.
                        if ui.get_network() < 0 && !ui.get_connecting() {
                            show_networks(&ui, &networks, list);
                            ui.set_wifi_state(LISTED);
                        }
                    }
                    Done::Joined(r) => {
                        ui.set_connecting(false);
                        match r {
                            Ok(()) => {
                                ui.set_online(true);
                                ui.set_network(-1);
                                ui.set_wifi_password("".into());
                                ui.invoke_focus_keys();
                                scan(tx.clone());
                            }
                            Err(e) => ui.set_wifi_error(e.into()),
                        }
                    }
                }
            }
            let every = if ui.get_wifi_state() == LOOKING {
                RESCAN_LOOKING
            } else {
                RESCAN
            };
            if ui.get_page() == WIFI_PAGE
                && ui.get_wifi_state() != PROBLEM
                && last_scan.elapsed() >= every
                && !ui.get_connecting()
            {
                last_scan = Instant::now();
                scan(tx.clone());
            }
        });
    }

    ui.show()?;
    layer::run(
        window,
        layer::Placement {
            namespace: "wx-welcome",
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

/// Marks a cloud account added (its key is in) or not. A pasted key, or
/// Remove, clears what a sign-in said.
fn set_added(ui: &Welcome, slot: usize, added: bool) {
    let clouds = ui.get_clouds();
    if let Some(mut row) = clouds.row_data(slot) {
        row.added = added;
        row.signed_in = "".into();
        clouds.set_row_data(slot, row);
    }
}

/// Marks a cloud account added by signing in, with what its row says.
fn set_signed_in(ui: &Welcome, slot: usize, says: &str) {
    let clouds = ui.get_clouds();
    if let Some(mut row) = clouds.row_data(slot) {
        row.added = true;
        row.signed_in = says.into();
        clouds.set_row_data(slot, row);
    }
}

fn show_networks(ui: &Welcome, networks: &Rc<RefCell<Vec<Wifi>>>, list: Vec<Wifi>) {
    let rows: Vec<Network> = list
        .iter()
        .map(|w| Network {
            name: w.ssid.as_str().into(),
            strength: w.strength,
            secure: w.secure,
            connected: w.connected,
        })
        .collect();
    if list.iter().any(|w| w.connected) {
        ui.set_online(true);
    }
    *networks.borrow_mut() = list;
    ui.set_networks(ModelRc::new(VecModel::from(rows)));
}

fn scan(tx: mpsc::Sender<Done>) {
    std::thread::spawn(move || {
        let _ = tx.send(Done::Networks(look_for_networks()));
    });
}

/// One scan, or a plain reason there can't be one: NetworkManager missing
/// or stopped, no Wi-Fi device, the radio off (turned on if it can be), the
/// device not ready, or the scan itself failing.
fn look_for_networks() -> std::result::Result<Vec<Wifi>, String> {
    let devices = || {
        nmcli(&["-t", "-f", "DEVICE,TYPE,STATE", "device"])
            .map_err(|e| format!("Wi-Fi isn't available: {}.", wx_welcome::first_line(&e)))
    };
    let mut list = devices()?;
    if nmcli(&["radio", "wifi"]).is_ok_and(|r| r.trim() == "disabled") {
        nmcli(&["radio", "wifi", "on"]).map_err(|e| {
            format!(
                "Wi-Fi is turned off, and turning it on failed: {}.",
                wx_welcome::first_line(&e)
            )
        })?;
        std::thread::sleep(Duration::from_secs(2));
        list = devices()?;
    }
    wx_welcome::wifi_readiness(&list)?;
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
    Ok(wx_welcome::parse_wifi_list(&out, MAX_NETWORKS))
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

/// The picked layout, now, in the setup session's compositor, so the
/// try-it field types in it. The variant is cleared first, so no step
/// pairs a layout with another one's variant.
fn live_keymap(kb: &wx_welcome::LayoutInfo) {
    let steps: [(&str, &str); 4] = [
        ("variant", ""),
        ("layout", kb.layout),
        ("variant", kb.variant),
        ("options", kb.options()),
    ];
    let hyprland = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some();
    if !hyprland && std::env::var_os("SWAYSOCK").is_none() {
        return;
    }
    for (i, (key, value)) in steps.into_iter().enumerate() {
        if i == 2 && value.is_empty() {
            continue;
        }
        let mut cmd = if hyprland {
            let name = format!("input:kb_{key}");
            let mut c = Command::new("hyprctl");
            c.args(["keyword", name.as_str(), value]);
            c
        } else {
            // swaymsg joins its arguments into one command; "" is an
            // empty value there.
            let value = if value.is_empty() { "\"\"" } else { value };
            let name = format!("xkb_{key}");
            let mut c = Command::new("swaymsg");
            c.args(["input", "type:keyboard", name.as_str(), value]);
            c
        };
        let _ = cmd.stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
}

/// The helper, for one action: through sudo, or on a test folder.
fn helper_command(root: &Path, action: &str) -> std::result::Result<Command, String> {
    Ok(if root == Path::new("/") {
        let mut c = Command::new("sudo");
        c.args(["-n", "/usr/libexec/wixzel/wx-welcome-helper", action]);
        c
    } else {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let mut c = Command::new(exe.with_file_name("wx-welcome-helper"));
        c.arg("--root").arg(root).arg(action);
        c
    })
}

/// The last thing the helper said on stderr: the message to show.
fn last_line(stderr: &[u8]) -> String {
    let err = String::from_utf8_lossy(stderr);
    err.lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("Something went wrong. Try again.")
        .trim()
        .to_owned()
}

/// Asks the helper for the disks, in the background.
fn look_for_disks(ui: &Welcome, root: &Path, tx: mpsc::Sender<Done>) {
    ui.set_install_looking(true);
    // Not the preview's sample disk while the helper looks.
    ui.set_install_disks(ModelRc::new(VecModel::from(Vec::<InstallDisk>::new())));
    let root = root.to_owned();
    std::thread::spawn(move || {
        let _ = tx.send(Done::Disks(helper(&root, "disks", &json!({}))));
    });
}

fn show_disks(ui: &Welcome, ids: &Rc<RefCell<Vec<String>>>, r: std::result::Result<Value, String>) {
    ui.set_install_looking(false);
    let list = match r {
        Ok(v) => {
            ui.set_install_tpm(v["tpm"].as_bool().unwrap_or(false));
            v["disks"].as_array().cloned().unwrap_or_default()
        }
        Err(e) => {
            eprintln!("wx-welcome: disks: {e}");
            Vec::new()
        }
    };
    let rows: Vec<InstallDisk> = list.iter().map(install_disk).collect();
    *ids.borrow_mut() = list
        .iter()
        .map(|d| d["id"].as_str().unwrap_or("").to_owned())
        .collect();
    ui.set_install_no_disks(
        "Wixzel OS needs a disk of at least 32 GB inside this computer, and there isn't one it can use. The USB stick itself can't be used."
            .into(),
    );
    let first_beside = rows.first().is_some_and(|d| d.beside);
    if let Some(d) = list.first() {
        let size = d["size"].as_f64().unwrap_or(0.0);
        let free = d["free"].as_f64().unwrap_or(0.0);
        if size > 0.0 {
            ui.set_install_windows_share(((size - free) / size).clamp(0.05, 0.95) as f32);
        }
    }
    ui.set_install_disk(0);
    ui.set_install_beside(first_beside);
    ui.set_install_disks(ModelRc::new(VecModel::from(rows)));
}

/// "256 GB", "1.5 TB": sizes as disks are sold.
fn size_text(bytes: f64) -> String {
    let gb = bytes / 1e9;
    if gb >= 1000.0 {
        let tb = format!("{:.1}", gb / 1000.0);
        format!("{} TB", tb.trim_end_matches(".0"))
    } else {
        format!("{} GB", gb.round())
    }
}

fn install_disk(d: &Value) -> InstallDisk {
    let model = d["model"].as_str().unwrap_or("").trim();
    let short = if model.is_empty() { "disk" } else { model };
    let size = size_text(d["size"].as_f64().unwrap_or(0.0));
    let windows = d["windows"].as_bool().unwrap_or(false);
    let beside = d["beside"].as_bool().unwrap_or(false);
    let place = if d["usb"].as_bool().unwrap_or(false) {
        "Plugged in by USB"
    } else {
        "Inside this computer"
    };
    InstallDisk {
        name: format!("{} · {size}", if model.is_empty() { "Disk" } else { model }).into(),
        short: short.into(),
        line: if windows {
            format!("{place} · Windows is on it")
        } else {
            place.to_owned()
        }
        .into(),
        size: size.into(),
        free: size_text(d["free"].as_f64().unwrap_or(0.0)).into(),
        windows,
        beside,
        room_short: windows && !beside,
    }
}

/// Runs the install through the helper, passing on each step as it starts.
fn install(root: &Path, input: &Value, tx: &mpsc::Sender<Done>) -> std::result::Result<(), String> {
    use std::io::BufRead;
    let mut child = helper_command(root, "install")?
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Setup couldn't start its helper ({e})."))?;
    if let Some(mut pipe) = child.stdin.take() {
        pipe.write_all(input.to_string().as_bytes())
            .map_err(|e| e.to_string())?;
    }
    let mut installed = false;
    if let Some(out) = child.stdout.take() {
        for line in std::io::BufReader::new(out)
            .lines()
            .map_while(std::result::Result::ok)
        {
            let Ok(v) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if let Some(says) = v["says"].as_str() {
                let p = v["progress"].as_f64().unwrap_or(0.0) as f32;
                let _ = tx.send(Done::Progress(p, says.to_owned()));
            }
            if v["installed"] == true {
                installed = true;
            }
        }
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if out.status.success() && installed {
        Ok(())
    } else {
        Err(last_line(&out.stderr))
    }
}

/// One helper action. Ok(its JSON) or Err(the message to show).
fn helper(root: &Path, action: &str, input: &Value) -> std::result::Result<Value, String> {
    let mut child = helper_command(root, action)?
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Setup couldn't start its helper ({e})."))?;
    if let Some(mut pipe) = child.stdin.take() {
        pipe.write_all(input.to_string().as_bytes())
            .map_err(|e| e.to_string())?;
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if out.status.success() {
        serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())
    } else {
        Err(last_line(&out.stderr))
    }
}
