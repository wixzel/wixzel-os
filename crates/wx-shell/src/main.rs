//! wx-shell: the Wixzel desktop's own surfaces.
//!
//!   wx-shell          the dock, across the bottom of the screen
//!   wx-shell ask      the ask bar (Super+Space), until Esc or a pick
//!   wx-shell desktop  apps, ~/Desktop and widgets, under every window
//!   wx-shell home     Wixzel Home, above the dock's mark (again: closes it);
//!                     --quick for the quick menu
//!   wx-shell ask --run TEXT    the ask bar, running TEXT at once
//!   wx-shell ask --text TEXT   the ask bar with TEXT typed in
//!   wx-shell pick-agent  pick the agent Super+A opens (agents.rs)
//!   wx-shell agents   the Agents popover over the Ask pill (agents.rs);
//!                     again: closes it
//!   wx-shell status --panel quick|clock  quick settings, or the calendar
//!                     and notifications, above the dock (status.rs)
//!   wx-shell voice    the voice pill, listening until --send (voice.rs)
//!   wx-shell switch [next|prev]  the Alt+Tab switcher (switch.rs); run
//!                     again while it's open, it moves the pick
//!   wx-shell lock     the lock screen (lock.rs), until the password; the
//!                     dock also starts it on loginctl lock-session and
//!                     before sleep (logind.rs)
//!   wx-shell login    the login screen (login.rs), as greetd's greeter
//!   wx-shell unpinned --id ID --at N --name NAME  the Undo toast for a pin
//!                     dragged off the dock (dock_dnd.rs)
//!   wx-shell theme [light|dark]  print or set the light/dark choice, and
//!                     update the desktop (--apply: update without setting)
//!
//! Each runs as its own short process: the ask bar and the pill cost nothing
//! while they're closed.
//!
//! Environment:
//!   WX_THEME=light|dark  overrides the stored choice (~/.config/wixzel/theme;
//!                     light is the default) and stops the dock and desktop
//!                     following it
//!   WX=path           the wx to run requests with (tests use a stand-in)

// Icons drawn from their SVG at the exact size shown (generated).
#[macro_use]
#[path = "../../../ui/icons/icons.rs"]
mod exact_icons;
mod agents;
mod app_icons;
mod app_menu;
mod apps;
mod desk_drop;
mod desktop;
mod desktop_menu;
mod dock_dnd;
mod full_screen_bar;
mod home;
mod snap;
mod window_menu;
// The settings index Settings' own search uses (std only).
#[path = "../../wx-settings/src/search.rs"]
#[allow(dead_code)] // Settings uses all of it; Home only finds and opens
mod settings_search;
// The Slint platform, shared with Settings and Files (crates/wx-platform).
use wx_platform as layer;
mod lock;
mod login;
mod logind;
mod notify;
mod pins;
mod request;
mod status;
mod switch;
mod theme;
mod thumbs;
mod voice;
mod windows;

use std::{
    io::Write,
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

pub(crate) type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Whether to draw dark now: the stored choice, or `WX_THEME`.
pub(crate) fn dark() -> bool {
    theme::current().is_dark()
}

fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None => dock(),
        Some("ask") => agents::once("ask", !args[1..].is_empty(), || ask(&args[1..])),
        Some("request-run") => request::run(&args[1..]),
        Some("desktop") => desktop::run(),
        Some("home") => home::run(&args[1..]),
        Some("pick-agent") => agents::pick(&args[1..]),
        Some("agents") => agents::popover(&args[1..]),
        Some("status") => status::run(&args[1..]),
        Some("voice") => voice::run(&args[1..]),
        Some("switch") => switch::run(&args[1..]),
        Some("lock") => lock::run(&args[1..]),
        Some("login") => login::run(&args[1..]),
        Some("theme") => theme::cli(&args[1..]),
        Some("unpinned") => dock_dnd::unpinned(&args[1..]),
        Some("app-menu") => app_menu::run(&args[1..]),
        Some("snap") => snap::run(&args[1..]),
        Some("window-menu") => window_menu::run(&args[1..]),
        Some("full-screen-bar") => full_screen_bar::run(&args[1..]),
        Some(other) => Err(format!(
            "unknown mode {other:?}; use no argument for the dock, ask, agents, desktop, full-screen-bar, home, lock, login, pick-agent, snap, status, switch, voice, window-menu or theme"
        )
        .into()),
    }
}

fn dock() -> Result<()> {
    let window = layer::install()?;
    let dock = Dock::new()?;
    wx_exact_icons!(dock.global::<Icons>());
    dock.set_dark(dark());
    let _theme = theme::follow(dock.as_weak(), |d, dark| d.set_dark(dark));
    dock.set_state(bar_state());
    // The desktop's notification service; the list is what the clock shows.
    notify::serve();
    // Lock on logind's Lock (Home's Lock item, loginctl) and before sleep.
    logind::watch();
    let counts: Rc<std::cell::RefCell<std::collections::HashMap<String, i32>>> = Rc::default();

    // The apps: the pinned ones (pins.json), then whatever else is open,
    // from the compositor's window list. A click brings an open app
    // forward, or starts it. Pins move by dragging (dock_dnd).
    let installed = Rc::new(apps::installed());
    let shared = dock_dnd::Shared::new(installed, counts.clone());
    shared.rebuild(&dock);
    let _pins_timer = dock_dnd::wire(&dock, &shared);
    // Again once the surface's scale is known (or changes): apps' own icons
    // are scaled to the pixels they take.
    layer::on_scale({
        let (d, sh) = (dock.as_weak(), shared.clone());
        move |_| {
            if let Some(d) = d.upgrade() {
                sh.rebuild(&d);
            }
        }
    });
    let watcher = windows::Watcher::start().map(Rc::new);
    if watcher.is_none() {
        eprintln!("wx-shell: the compositor doesn't list windows; the dock shows pinned apps only");
    }
    let windows_timer = Timer::default();
    if let Some(wt) = watcher.clone() {
        let (w, sh) = (dock.as_weak(), shared.clone());
        windows_timer.start(TimerMode::Repeated, Duration::from_millis(120), move || {
            let Some(wins) = wt.latest() else { return };
            if let Some(d) = w.upgrade() {
                sh.windows(&d, wins);
            }
        });
    }
    // Right-click on an app: its menu (R2.34).
    let _menu_timer = dock_dnd::wire_menu(&dock, &shared, watcher.clone());
    let sh = shared.clone();
    dock.on_app_clicked(move |i| {
        let Some(entry) = sh.entries.borrow().get(i as usize).cloned() else {
            return;
        };
        match (&watcher, entry.running) {
            // An agent's grouped sessions: its newest window.
            (Some(wt), true) => {
                wt.activate(entry.window_id.is_some(), |w| match &entry.window_id {
                    Some(id) => *id == apps::group_id(&w.app_id),
                    None => entry.app.owns(&w.app_id),
                })
            }
            _ => entry.app.launch(),
        }
    });
    // The Ask pill opens Ask while no agent has run today, then the Agents
    // popover (agents::Today); Super+Space is always Ask. Frost has a pill
    // for each, so there each does one thing.
    let agents_today = Rc::new(std::cell::Cell::new(false));
    let t = agents_today.clone();
    dock.on_ask_clicked(move || {
        if t.get() {
            me(&["agents"]);
        } else {
            me(&["ask"]);
        }
    });
    dock.on_ask_field_clicked(|| me(&["ask"]));
    dock.on_agents_clicked(|| me(&["agents"]));
    dock.on_ask_moved(|x| {
        let _ = std::fs::create_dir_all(home::runtime_dir());
        let _ = std::fs::write(agents::pill_file(), format!("{x}"));
    });
    dock.on_status_clicked(|| me(&["status", "--panel", "quick"]));
    dock.on_clock_clicked(|| me(&["status", "--panel", "clock"]));
    dock.on_right_moved(|x| {
        let _ = std::fs::create_dir_all(home::runtime_dir());
        let _ = std::fs::write(status::right_file(), format!("{x}"));
    });
    // The Wixzel mark opens Home where the mark is. Holding it starts voice:
    // Home opens listening, and letting go sends (m4-toolkit.md, "The voice
    // overlay").
    let w = dock.as_weak();
    let open_home = move |extra: &[&str]| {
        let Some(d) = w.upgrade() else { return };
        let x = format!("{}", d.get_mark_x());
        let mut args = vec!["home", "--mark-x", &x];
        args.extend_from_slice(extra);
        me(&args);
        d.set_home_open(true);
    };
    let o = open_home.clone();
    dock.on_mark_clicked(move || o(&[]));
    let held: Rc<std::cell::RefCell<Option<std::process::ChildStdin>>> = Rc::default();
    let (w, h) = (dock.as_weak(), held.clone());
    dock.on_mark_held(move || {
        let Some(d) = w.upgrade() else { return };
        *h.borrow_mut() = start_voice(&format!("{}", d.get_mark_x()));
    });
    dock.on_mark_released(move || {
        if let Some(mut stdin) = held.borrow_mut().take() {
            let _ = writeln!(stdin, "send").and_then(|()| stdin.flush());
        }
    });
    dock.on_mark_menu(move || open_home(&["--quick"]));
    // Tell Home where the mark is when it opens from Super, not from a click.
    dock.on_mark_moved(|x| {
        let _ = std::fs::create_dir_all(home::runtime_dir());
        let _ = std::fs::write(home::mark_file(), format!("{x}"));
    });
    // The ring on the mark follows whether Home is open, however it opened;
    // the pill and the clock show when their panel is.
    let home_timer = Timer::default();
    let w = dock.as_weak();
    home_timer.start(TimerMode::Repeated, Duration::from_millis(300), move || {
        if let Some(d) = w.upgrade() {
            let open = home::open_pid().is_some();
            if d.get_home_open() != open {
                d.set_home_open(open);
            }
            let panel = if agents::popover_open() {
                3
            } else {
                status::open_panel()
            };
            if d.get_panel() != panel {
                d.set_panel(panel);
            }
        }
    });

    // Notifications: the clock's red dot and the apps' counts follow the
    // list (a stat a second; it's read again only when it changes).
    let notes_timer = Timer::default();
    let (w, sh, c) = (dock.as_weak(), shared.clone(), counts.clone());
    // None until the first read; then the file's time (None: no file yet).
    let seen: std::cell::Cell<Option<Option<SystemTime>>> = std::cell::Cell::new(None);
    let notes_tick = move || {
        // Buttons pressed in the clock's panel go back to their senders.
        notify::deliver_actions();
        let Some(d) = w.upgrade() else { return };
        let stamp = std::fs::metadata(notify::path())
            .and_then(|m| m.modified())
            .ok();
        let dnd = status::dnd() != status::Dnd::Off;
        let mut s = d.get_state();
        if s.dnd != dnd {
            s.dnd = dnd;
            d.set_state(s.clone());
        }
        if seen.get() == Some(stamp) {
            return;
        }
        seen.set(Some(stamp));
        let notes = notify::load();
        s.unread = notes.len() as i32;
        d.set_state(s);
        *c.borrow_mut() = notify::counts(&notes);
        show_apps(&d, &sh.entries.borrow(), &c.borrow());
    };
    notes_tick();
    notes_timer.start(TimerMode::Repeated, Duration::from_secs(1), notes_tick);

    // Wi-Fi, sound and what agents are doing, read off the UI thread every
    // few seconds (the layer platform has no event-loop proxy, so a timer
    // picks them up).
    let (btx, brx) = std::sync::mpsc::channel::<status::Bar>();
    std::thread::spawn(move || {
        let mut today = agents::Today::default();
        loop {
            if btx.send(status::bar(&mut today)).is_err() {
                return;
            }
            std::thread::sleep(Duration::from_secs(3));
        }
    });
    let bar_timer = Timer::default();
    let w = dock.as_weak();
    bar_timer.start(TimerMode::Repeated, Duration::from_millis(250), move || {
        let Some(d) = w.upgrade() else { return };
        let Some(b) = brx.try_iter().last() else {
            return;
        };
        let mut s = d.get_state();
        s.wifi = b.wifi;
        s.wifi_name = b.wifi_name.into();
        s.volume = b.volume;
        s.muted = b.muted;
        s.agents_busy = b.agents;
        s.agent_line = b.agent_line.into();
        s.waiting = b.waiting;
        d.set_state(s);
        agents_today.set(b.ran_today);
    });

    // Keep the clock right: update now, then on each minute boundary.
    let clock = Rc::new(Timer::default());
    schedule_clock(dock.as_weak(), clock.clone());

    let reserve = dock.get_reserve().round() as u32;
    let headroom = dock.get_headroom().round() as u32;
    // The surface needs a size before Slint lays out; show() maps it.
    dock.show()?;
    layer::run(
        window,
        layer::Placement {
            namespace: "wx-dock",
            layer: Layer::Top,
            anchor: Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
            width: 0,
            height: reserve + headroom,
            // Windows keep clear of the reserve only; the headroom above it
            // shows app names and takes no clicks.
            exclusive_zone: reserve as i32,
            keyboard: KeyboardInteractivity::None,
            input_height: reserve,
        },
    )?;
    Ok(())
}

/// The logical size the dock draws an app's own icon at: FrostApp's Image
/// in ui/shell/taskbar.slint, which must say the same.
pub(crate) const DOCK_ICON: u32 = 40;

pub(crate) fn show_apps(
    dock: &Dock,
    entries: &[apps::DockEntry],
    counts: &std::collections::HashMap<String, i32>,
) {
    let icons = dock.global::<Icons>();
    let items: Vec<AppItem> = entries
        .iter()
        .map(|e| {
            // The Frost dock draws an app's own icon 40px wide (FrostApp in
            // taskbar.slint). A PNG made for another size is stretched there
            // pixel by pixel, which made Chromium's icon jagged (R2.31).
            let (icon, own) = apps::image(&icons, &e.app, DOCK_ICON);
            AppItem {
                icon,
                own,
                name: e.app.name.as_str().into(),
                running: e.running,
                focused: e.focused,
                ink: e.app.ink(),
                badge: counts.get(&e.app.name.to_lowercase()).copied().unwrap_or(0),
            }
        })
        .collect();
    dock.set_apps(ModelRc::new(VecModel::from(items)));
}

/// `wx-shell voice --home`, with a pipe to say "send" down when the mark is
/// let go (no socket to race with if it's let go at once).
fn start_voice(mark_x: &str) -> Option<std::process::ChildStdin> {
    let me = std::env::current_exe().ok()?;
    let spawned = Command::new(me)
        .args(["voice", "--home", "--mark-x", mark_x])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn();
    match spawned {
        Ok(mut child) => {
            let stdin = child.stdin.take();
            drop(std::thread::spawn(move || child.wait()));
            stdin
        }
        Err(e) => {
            eprintln!("wx-shell: couldn't start voice: {e}");
            None
        }
    }
}

fn bar_state() -> BarState {
    let (clock, date) = now();
    BarState {
        clock: clock.into(),
        date: date.into(),
        workspaces: ModelRc::new(VecModel::from(vec![1])),
        active: 1,
        // Wi-Fi, sound and agents arrive from status::bar() within a moment;
        // until then the pill shows nothing joined.
        wifi: 0,
        wifi_name: "".into(),
        volume: 0.0,
        muted: false,
        battery: -1.0,
        charging: false,
        mic_live: false,
        agents_busy: 0,
        agent_line: "".into(),
        unread: 0,
        dnd: false,
        waiting: 0,
    }
}

fn schedule_clock(dock: slint::Weak<Dock>, timer: Rc<Timer>) {
    // "Match the time of day" switches light and dark on the hour.
    status::follow_time_of_day();
    if let Some(d) = dock.upgrade() {
        let mut s = d.get_state();
        let (clock, date) = now();
        s.clock = clock.into();
        s.date = date.into();
        d.set_state(s);
    }
    // Time zones are whole minutes, so UTC's second-of-minute is local's too.
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let wait = Duration::from_secs(60 - secs % 60) + Duration::from_millis(50);
    let t = timer.clone();
    timer.start(TimerMode::SingleShot, wait, move || {
        schedule_clock(dock.clone(), t.clone())
    });
}

/// The local time and date, from `date` once a minute; this avoids pulling a
/// time-zone library into the shell.
fn now() -> (String, String) {
    let out = Command::new("date").arg("+%H:%M|%a %-d %b").output();
    let text = out
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    match text.split_once('|') {
        Some((c, d)) => (c.to_string(), d.to_string()),
        None => (String::new(), String::new()),
    }
}

/// Run this program again with `args`.
pub(crate) fn me(args: &[&str]) {
    match std::env::current_exe() {
        Ok(me) => spawn_args(&me.display().to_string(), args),
        Err(e) => eprintln!("wx-shell: can't find myself: {e}"),
    }
}

fn ask(args: &[String]) -> Result<()> {
    let window = layer::install()?;
    let ui = AskOverlay::new()?;
    wx_exact_icons!(ui.global::<Icons>());
    ui.set_dark(dark());
    let installed = std::rc::Rc::new(apps::installed());

    let (w, all) = (ui.as_weak(), installed.clone());
    ui.on_edited(move |q| {
        if let Some(ui) = w.upgrade() {
            ui.set_phase(AskPhase::Suggest);
            ui.set_suggestions(ModelRc::new(VecModel::from(suggestions(&ui, &all, &q))));
        }
    });
    let job = request::Job::new(ui.as_weak());
    // Files or text dropped on Ask (ADR-0018): chips under the field, and
    // part of the request when it's sent.
    let attached: Rc<std::cell::RefCell<Vec<request::Attached>>> = Rc::default();
    let show_chips = {
        let (w, a) = (ui.as_weak(), attached.clone());
        move || {
            if let Some(ui) = w.upgrade() {
                let chips: Vec<slint::SharedString> =
                    a.borrow().iter().map(|x| x.chip().into()).collect();
                ui.set_attached(ModelRc::new(VecModel::from(chips)));
            }
        }
    };
    layer::data::on_drag({
        let (w, a, show) = (ui.as_weak(), attached.clone(), show_chips.clone());
        move |e| {
            let Some(ui) = w.upgrade() else { return };
            use layer::data::{Action, DragEvent, Kind};
            match e {
                DragEvent::Enter { kind, .. } => {
                    let takes = matches!(kind, Kind::Files | Kind::Text);
                    ui.set_drop_over(takes);
                    // A copy: nothing moves, Ask only reads the paths.
                    layer::data::set_drop_action(if takes { Action::Copy } else { Action::None });
                }
                DragEvent::Motion { .. } | DragEvent::Done { .. } => {}
                DragEvent::Leave => ui.set_drop_over(false),
                DragEvent::Drop { payload, .. } => {
                    ui.set_drop_over(false);
                    let mut list = a.borrow_mut();
                    for x in request::attachments(payload) {
                        if !list.contains(&x) {
                            list.push(x);
                        }
                    }
                    drop(list);
                    show();
                }
            }
        }
    });
    ui.on_detach({
        let (a, show) = (attached.clone(), show_chips.clone());
        move |i| {
            let i = i as usize;
            if i < a.borrow().len() {
                a.borrow_mut().remove(i);
            }
            show();
        }
    });
    let (w, j, all, a) = (
        ui.as_weak(),
        job.clone(),
        installed.clone(),
        attached.clone(),
    );
    ui.on_pick(move |i| {
        let Some(ui) = w.upgrade() else { return };
        let q = ui.get_query();
        match apps::matching(&all, &q).into_iter().take(5).nth(i as usize) {
            Some(app) => {
                app.launch();
                layer::quit();
            }
            None => j.start(&request::with_attached(&q, &a.borrow())),
        }
    });
    let (j, a) = (job.clone(), attached.clone());
    ui.on_submit(move |q| {
        if !q.trim().is_empty() {
            j.start(&request::with_attached(&q, &a.borrow()));
        }
    });
    let j = job.clone();
    ui.on_run(move || j.answer(true));
    // A command offered when no tool fits (ADR-0025): Run in Terminal.
    let j = job.clone();
    ui.on_run_command(move || j.run_command());
    // Cancel denies the plan and closes; wx do then ends by itself.
    let j = job.clone();
    ui.on_cancel(move || {
        j.answer(false);
        layer::quit();
    });
    let j = job.clone();
    ui.on_stop(move || j.stop());
    // Esc or a click outside only hides the bar: the request runs on its
    // own (request-run), the dock shows it, and opening the bar shows it
    // again. A plan waiting for Run keeps waiting.
    ui.on_dismiss(layer::quit);

    // From Home: run a request at once, or start with some text typed in.
    let flag = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    if let Some(text) = flag("--text") {
        ui.set_query(text.as_str().into());
        ui.invoke_edited(text.as_str().into());
    } else if let Some(text) = flag("--run") {
        ui.set_query(text.as_str().into());
        job.start(&text);
    } else if let Some(text) = job.attach() {
        // A request running, or one that ended while the bar was closed.
        ui.set_query(text.as_str().into());
    }

    ui.show()?;
    layer::run(
        window,
        layer::Placement {
            namespace: "wx-ask",
            layer: Layer::Overlay,
            anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
            width: 0,
            height: 0,
            // Cover the whole screen, dock included, and take the keyboard.
            exclusive_zone: -1,
            keyboard: KeyboardInteractivity::Exclusive,
            input_height: 0,
        },
    )?;
    Ok(())
}

/// Apps whose name matches, then a last row that asks Wixzel.
fn suggestions(ui: &AskOverlay, all: &[apps::App], q: &str) -> Vec<Suggestion> {
    if q.trim().is_empty() {
        return Vec::new();
    }
    let icons = ui.global::<Icons>();
    let mut out: Vec<Suggestion> = apps::matching(all, q)
        .into_iter()
        .take(5)
        .map(|a| {
            let (icon, own) = apps::image(&icons, &a, 32);
            Suggestion {
                icon,
                own,
                title: a.name.as_str().into(),
                subtitle: "App".into(),
                kind: "app".into(),
            }
        })
        .collect();
    out.push(Suggestion {
        icon: icons.get_chat_circle(),
        own: false,
        title: format!("Ask Wixzel: \"{}\"", q.trim()).into(),
        subtitle: "Answer it, or do it for me".into(),
        kind: "ask".into(),
    });
    out
}

pub(crate) fn spawn(program: &str) {
    spawn_args(program, &[]);
}

pub(crate) fn spawn_args(program: &str, args: &[&str]) {
    match Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        // Reap it when it exits, so no zombie is left behind.
        Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
        Err(e) => eprintln!("wx-shell: couldn't start {program}: {e}"),
    }
}
