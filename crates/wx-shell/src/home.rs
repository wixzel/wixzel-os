//! `wx-shell home`: Wixzel Home, the panel the dock's Wixzel mark opens
//! (docs/design/wixzel-home.md), or with `--quick` the quick menu.
//!
//! Like the ask bar it's a short process. Running it while Home is open
//! closes Home instead, so the same command toggles it (Super). The dock
//! passes `--mark-x`, the mark's centre on screen, so Home grows out of it;
//! without it Home reads the last position the dock wrote.
//!
//! With `--listen` it opens listening, for `wx-shell voice --home`, which
//! starts it and writes the words and level to its stdin as JSON lines.
//! Stdin closing (the words were sent) closes Home.
//!
//! The default agent is pinned first (a click runs `wx agent start`), and
//! All apps ends with "Get more" (agents plan, screen 6): assistant apps and
//! models for this device from `wx get list --json`, one click each with
//! `wx get install ID`. Without `wx get` the section stays hidden.

use std::{
    cell::RefCell,
    collections::HashSet,
    path::{Path, PathBuf},
    process::Command,
    rc::Rc,
    time::{Duration, Instant, SystemTime},
};

use serde_json::Value;
use slint::{ComponentHandle, ModelRc, Timer, VecModel};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

use crate::apps::App;
use crate::{
    HomeAgent, HomeApp, HomeMode, HomeOffer, HomeResult, HomeSuggestion, HomeWindow, Icons,
};

/// How often "Get more" reads how far a download is.
const PROGRESS_EVERY: Duration = Duration::from_secs(2);

/// What a row in Home opens.
#[derive(Clone)]
enum Pick {
    App(App),
    Path(PathBuf),
    Ask(String),
    Make(String),
    /// A setting: its page, and the row to light there.
    Setting(&'static str, &'static str),
}

/// Where the shell keeps its small run-time files.
pub(crate) fn runtime_dir() -> PathBuf {
    let base = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
    base.join("wixzel")
}

fn pid_file() -> PathBuf {
    runtime_dir().join("home.pid")
}

/// The file the dock writes the mark's centre to.
pub(crate) fn mark_file() -> PathBuf {
    runtime_dir().join("dock-mark-x")
}

/// The pid of a Home that's open now, if any.
pub(crate) fn open_pid() -> Option<u32> {
    let pid: u32 = std::fs::read_to_string(pid_file())
        .ok()?
        .trim()
        .parse()
        .ok()?;
    is_home(pid).then_some(pid)
}

fn is_home(pid: u32) -> bool {
    let cmd = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
    let mut args = cmd.split(|b| *b == 0);
    let exe = args.next().unwrap_or_default();
    exe.ends_with(b"wx-shell") && args.next() == Some(b"home".as_slice())
}

pub fn run(args: &[String]) -> crate::Result<()> {
    let listen = args.iter().any(|a| a == "--listen");
    if let Some(pid) = open_pid() {
        // Home is open: this press closes it. Holding the mark replaces it
        // with a listening Home.
        crate::spawn_args("kill", &[&pid.to_string()]);
        if !listen {
            return Ok(());
        }
    }
    let quick = args.iter().any(|a| a == "--quick");
    let mark_x = flag(args, "--mark-x")
        .or_else(|| std::fs::read_to_string(mark_file()).ok())
        .and_then(|v| v.trim().parse::<f32>().ok());

    std::fs::create_dir_all(runtime_dir())?;
    std::fs::write(pid_file(), std::process::id().to_string())?;
    let result = show(quick, mark_x, listen);
    let _ = std::fs::remove_file(pid_file());
    result
}

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn show(quick: bool, mark_x: Option<f32>, listen: bool) -> crate::Result<()> {
    let window = crate::layer::install()?;
    let ui = HomeWindow::new()?;
    wx_exact_icons!(ui.global::<Icons>());
    ui.set_dark(crate::dark());
    ui.set_quick(quick);
    if let Some(x) = mark_x {
        ui.set_mark_x(x);
    }
    let user = std::env::var("USER").unwrap_or_default();
    let name = full_name(&user).unwrap_or(user);
    ui.set_user_initial(
        name.chars()
            .next()
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_default()
            .into(),
    );
    ui.set_user_name(name.into());

    // Every installed app for All apps; the pinned row is pins.json's.
    let installed = Rc::new(crate::apps::installed());
    // Pins move along the row (ADR-0018), so the list changes.
    let pinned: Rc<RefCell<Vec<App>>> = Rc::new(RefCell::new(crate::apps::pinned(&installed)));
    // The default agent's name, once `wx agent list` answers: pinned first.
    let agent_pin: Rc<RefCell<Option<String>>> = Rc::default();
    // The tiles, now and again once the surface's scale is known (or
    // changes): apps' own icons are scaled to the pixels they take.
    let tiles = {
        let (ui, installed, pinned) = (ui.as_weak(), installed.clone(), pinned.clone());
        let pin = agent_pin.clone();
        Rc::new(move || {
            let Some(ui) = ui.upgrade() else { return };
            let icons = ui.global::<Icons>();
            let tile = |a: &App| {
                // AppTileLabeled's size in home.slint.
                let (icon, own) = crate::apps::image(&icons, a, 46);
                HomeApp {
                    icon,
                    own,
                    name: a.name.as_str().into(),
                    ink: a.ink(),
                    // The blue "installed lately" dot isn't wired yet.
                    fresh: false,
                }
            };
            let agent = pin.borrow().as_ref().map(|name| HomeApp {
                icon: icons.get_robot(),
                own: false,
                name: name.as_str().into(),
                ink: true,
                fresh: false,
            });
            // The default agent, first when there is one, doesn't move.
            ui.set_pinned_fixed(i32::from(agent.is_some()));
            ui.set_pinned(ModelRc::new(VecModel::from(
                agent
                    .into_iter()
                    .chain(pinned.borrow().iter().map(tile))
                    .collect::<Vec<_>>(),
            )));
            ui.set_apps(ModelRc::new(VecModel::from(
                installed.iter().map(tile).collect::<Vec<_>>(),
            )));
        })
    };
    tiles();
    let t = tiles.clone();
    crate::layer::on_scale(move |_| t());

    let desk = crate::desktop::desktop_dir();
    let recent = recent_files(&desk, 3);
    ui.set_suggestions(ModelRc::new(VecModel::from(
        recent
            .iter()
            .map(|(p, age)| HomeSuggestion {
                icon: file_icon(&ui, p),
                title: file_name(p).into(),
                detail: format!("Desktop · {age}").into(),
                action: "Open".into(),
                kind: "file".into(),
            })
            .collect::<Vec<_>>(),
    )));
    let suggested: Vec<PathBuf> = recent.into_iter().map(|(p, _)| p).collect();

    // Agents come from the timeline, off the UI thread so Home opens at once,
    // and a timer picks them up (the layer platform has no event-loop proxy,
    // so invoke_from_event_loop can't reach this loop).
    let (atx, arx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = atx.send(running_agents());
    });
    let agents_timer = Rc::new(Timer::default());
    let (w, t) = (ui.as_weak(), Rc::downgrade(&agents_timer));
    agents_timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(30),
        move || {
            let Ok(agents) = arx.try_recv() else { return };
            if let Some(t) = t.upgrade() {
                t.stop();
            }
            if let Some(ui) = w.upgrade() {
                ui.set_agents(ModelRc::new(VecModel::from(agent_rows(agents))));
            }
        },
    );

    // The default agent and "Get more", also off the UI thread; installs
    // report back on the same channel.
    let (gtx, grx) = std::sync::mpsc::channel::<Fetched>();
    let t = gtx.clone();
    std::thread::spawn(move || {
        let agents = crate::agents::wx_json(&["agent", "list", "--json"], 5)
            .map(|v| crate::agents::parse_agents(&v))
            .unwrap_or_default();
        let _ = t.send(Fetched::Default(
            crate::agents::default_agent(&agents).map(|a| a.title.clone()),
        ));
    });
    let fetch_offers = {
        let t = gtx.clone();
        move || {
            let t = t.clone();
            std::thread::spawn(move || {
                let _ = t.send(Fetched::Offers(offers_now()));
            });
        }
    };
    fetch_offers();
    let offers: Rc<RefCell<Vec<Offer>>> = Rc::default();
    let getting: Rc<RefCell<HashSet<String>>> = Rc::default();
    let failed: Rc<RefCell<HashSet<String>>> = Rc::default();
    let show_offers = {
        let (w, o, g, f, all) = (
            ui.as_weak(),
            offers.clone(),
            getting.clone(),
            failed.clone(),
            installed.clone(),
        );
        Rc::new(move || {
            let Some(ui) = w.upgrade() else { return };
            let icons = ui.global::<Icons>();
            let rows: Vec<HomeOffer> = o
                .borrow()
                .iter()
                .map(|x| {
                    let state =
                        offer_state(x, g.borrow().contains(&x.id), offer_app(&all, x).is_some());
                    let (getting, progress) = getting_line(x.downloading);
                    HomeOffer {
                        icon: if x.model {
                            icons.get_cpu()
                        } else {
                            icons.get_chat_circle()
                        },
                        name: x.title.as_str().into(),
                        line: if state == 1 {
                            getting.into()
                        } else if f.borrow().contains(&x.id) {
                            "Couldn't get it. Try again.".into()
                        } else {
                            x.line().into()
                        },
                        note: x.note.as_str().into(),
                        model: x.model,
                        state,
                        progress: if state == 1 { progress } else { -1.0 },
                        can_stop: state == 1 && x.downloading_model.is_some(),
                    }
                })
                .collect();
            ui.set_offers(ModelRc::new(VecModel::from(rows)));
        })
    };
    let fetched_timer = Timer::default();
    let (pin, t, o, g, f, so) = (
        agent_pin.clone(),
        tiles.clone(),
        offers.clone(),
        getting.clone(),
        failed.clone(),
        show_offers.clone(),
    );
    let refetch = fetch_offers.clone();
    // While something is being got, the list is read again every two
    // seconds (as Settings reads `wx model list`), so its percent moves.
    let mut last_read = Instant::now();
    let mut reading = true;
    fetched_timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(40),
        move || {
            let busy = !g.borrow().is_empty() || o.borrow().iter().any(|x| x.downloading.is_some());
            if busy && !reading && last_read.elapsed() >= PROGRESS_EVERY {
                reading = true;
                last_read = Instant::now();
                refetch();
            }
            while let Ok(msg) = grx.try_recv() {
                match msg {
                    Fetched::Default(name) => {
                        *pin.borrow_mut() = name;
                        t();
                    }
                    Fetched::Offers(list) => {
                        reading = false;
                        *o.borrow_mut() = list;
                        so();
                    }
                    Fetched::Got(id, ok) => {
                        g.borrow_mut().remove(&id);
                        if ok {
                            f.borrow_mut().remove(&id);
                            refetch();
                        } else {
                            f.borrow_mut().insert(id);
                        }
                        so();
                    }
                }
            }
        },
    );
    let (o, g, so) = (offers.clone(), getting.clone(), show_offers.clone());
    ui.on_get_offer(move |i| {
        let Some(id) = o.borrow().get(i as usize).map(|x| x.id.clone()) else {
            return;
        };
        if !g.borrow_mut().insert(id.clone()) {
            return;
        }
        so();
        // Runs on after Home closes: it's wx's own process.
        let t = gtx.clone();
        std::thread::spawn(move || {
            let ok = Command::new(crate::request::wx_path())
                .args(["get", "install", &id])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
            let _ = t.send(Fetched::Got(id, ok));
        });
    });
    // Stop while getting a model: `wx model cancel` ends the download and
    // clears what arrived; the next read shows Get again.
    let (o, refetch) = (offers.clone(), fetch_offers.clone());
    ui.on_stop_offer(move |i| {
        let Some(model) = o
            .borrow()
            .get(i as usize)
            .and_then(|x| x.downloading_model.clone())
        else {
            return;
        };
        let _ = Command::new(crate::request::wx_path())
            .args(["model", "cancel", &model])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        refetch();
    });
    let (o, all) = (offers.clone(), installed.clone());
    ui.on_open_offer(move |i| {
        let app = o.borrow().get(i as usize).and_then(|x| offer_app(&all, x));
        launch(app.as_ref());
    });

    // Listening: the words and level arrive on stdin, read off the UI
    // thread and picked up by a timer (the layer platform has no event-loop
    // proxy, so invoke_from_event_loop can't reach this loop).
    let listener = Timer::default();
    if listen {
        ui.set_mode(HomeMode::Listening);
        let (tx, rx) = std::sync::mpsc::channel::<Option<Value>>();
        std::thread::spawn(move || {
            use std::io::BufRead;
            for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                if let Ok(v) = serde_json::from_str::<Value>(&line) {
                    let _ = tx.send(Some(v));
                }
            }
            // The words were sent (or the voice is gone): the pill takes over.
            let _ = tx.send(None);
        });
        let w = ui.as_weak();
        listener.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(30),
            move || {
                let Some(ui) = w.upgrade() else { return };
                while let Ok(msg) = rx.try_recv() {
                    let Some(v) = msg else {
                        crate::layer::quit();
                        return;
                    };
                    if let Some(words) = v["words"].as_str() {
                        ui.set_transcript(words.into());
                    }
                    if let Some(level) = v["level"].as_f64() {
                        ui.set_level(level as f32);
                    }
                }
            },
        );
    }

    let picks: Rc<RefCell<Vec<Pick>>> = Rc::default();
    let (w, p, d, all) = (ui.as_weak(), picks.clone(), desk.clone(), installed.clone());
    ui.on_edited(move |q| {
        let Some(ui) = w.upgrade() else { return };
        let (rows, list) = results(&ui, &all, &d, &q);
        *p.borrow_mut() = list;
        ui.set_mode(if q.trim().is_empty() {
            HomeMode::Home
        } else {
            HomeMode::Typing
        });
        ui.set_results(ModelRc::new(VecModel::from(rows)));
    });
    let p = picks.clone();
    ui.on_pick_result(move |i| {
        if let Some(pick) = p.borrow().get(i as usize) {
            open(pick);
        }
    });
    ui.on_submit(|q| {
        if !q.trim().is_empty() {
            open(&Pick::Ask(q.to_string()));
        }
    });
    // An app dragged out of Home (ADR-0018): onto the dock, it's pinned
    // there. Home keeps it and stays open; the dock only reads which app
    // it is.
    let drag = |a: Option<&App>| {
        if let Some(a) = a {
            let item = crate::pins::item(&crate::apps::pin_id(a));
            // Home covers the dock: it lets the pointer through while the
            // drag lasts, or the dock never hears it (R2.33).
            crate::layer::data::start_drag_through(crate::layer::data::Payload::Items(item));
        }
    };
    // A pin moved along the row: saved to pins.json (the dock follows it),
    // and the row shown again from it.
    let (pin, ps, inst, t) = (
        agent_pin.clone(),
        pinned.clone(),
        installed.clone(),
        tiles.clone(),
    );
    ui.on_move_pin(move |from, to| {
        let first = usize::from(pin.borrow().is_some());
        let (Some(from), Some(to)) = (
            (from as usize).checked_sub(first),
            (to as usize).checked_sub(first),
        ) else {
            return;
        };
        let before: Vec<String> = ps.borrow().iter().map(crate::apps::pin_id).collect();
        let after = crate::pins::reorder(&before, from, to);
        if let Err(e) = crate::pins::save_shown(&crate::pins::path(), &before, after) {
            eprintln!("wx-shell: couldn't save the pins: {e}");
        }
        *ps.borrow_mut() = crate::apps::pinned(&inst);
        t();
    });
    // Right-click on an app in All apps (R2.34): Open, and Pin to dock or
    // Unpin from dock. Pins go to pins.json, which the dock follows.
    let menu_for: std::rc::Rc<std::cell::Cell<Option<usize>>> = std::rc::Rc::default();
    let (w, all, ps, m) = (
        ui.as_weak(),
        installed.clone(),
        pinned.clone(),
        menu_for.clone(),
    );
    ui.on_app_menu(move |i, x, y| {
        let (Some(ui), Some(a)) = (w.upgrade(), all.get(i as usize)) else {
            return;
        };
        let shown: Vec<String> = ps.borrow().iter().map(crate::apps::pin_id).collect();
        let rows = crate::app_menu::rows(crate::app_menu::Facts {
            can_open: true,
            can_pin: true,
            pinned: shown.contains(&crate::apps::pin_id(a)),
            windows: 0,
        });
        let items = crate::app_menu::items(&ui.global::<Icons>(), &rows);
        ui.set_menu_items(ModelRc::new(VecModel::from(items)));
        m.set(Some(i as usize));
        ui.invoke_show_menu(x, y);
    });
    let (all, ps, inst, t) = (
        installed.clone(),
        pinned.clone(),
        installed.clone(),
        tiles.clone(),
    );
    ui.on_menu_activated(move |id| {
        let Some(a) = menu_for.take().and_then(|i| all.get(i)) else {
            return;
        };
        let before: Vec<String> = ps.borrow().iter().map(crate::apps::pin_id).collect();
        let pin = crate::apps::pin_id(a);
        let after = match id.as_str() {
            "open" => return launch(Some(a)),
            "pin" => crate::pins::insert(&before, &pin, before.len()),
            "unpin" => crate::pins::remove(&before, &pin).0,
            _ => return,
        };
        if let Err(e) = crate::pins::save_shown(&crate::pins::path(), &before, after) {
            eprintln!("wx-shell: couldn't save the pins: {e}");
        }
        *ps.borrow_mut() = crate::apps::pinned(&inst);
        t();
    });
    let all = installed.clone();
    ui.on_drag_app(move |i| drag(all.get(i as usize)));
    // The default agent, when pinned, is first.
    let pin = agent_pin.clone();
    ui.on_launch(move |i| {
        let first = usize::from(pin.borrow().is_some());
        match (i as usize).checked_sub(first) {
            Some(n) => launch(pinned.borrow().get(n)),
            None => {
                crate::spawn_args(
                    &crate::request::wx_path().display().to_string(),
                    &["agent", "start"],
                );
                crate::layer::quit();
            }
        }
    });
    let all = installed.clone();
    ui.on_launch_app(move |i| launch(all.get(i as usize)));
    ui.on_open_suggestion(move |i| {
        if let Some(p) = suggested.get(i as usize) {
            open(&Pick::Path(p.clone()));
        }
    });
    let w = ui.as_weak();
    ui.on_stop_agent(move |i| {
        let Some(ui) = w.upgrade() else { return };
        let agents = ui.get_agents();
        if let Some(a) = slint::Model::row_data(&agents, i as usize) {
            crate::spawn_args(
                &crate::request::wx_path().display().to_string(),
                &["stop", &a.name],
            );
        }
    });
    // Timeline: the dock's Agents popover, the activity there is so far.
    ui.on_open_timeline(|| {
        crate::me(&["agents"]);
        crate::layer::quit();
    });
    ui.on_new_app(|| open(&Pick::Make("Make an app that ".into())));
    ui.on_new_widget(|| open(&Pick::Make("Make a widget that ".into())));
    ui.on_dismiss(crate::layer::quit);
    ui.on_settings(|| {
        crate::spawn("wx-settings");
        crate::layer::quit();
    });
    ui.on_lock(|| {
        crate::spawn_args("loginctl", &["lock-session"]);
        crate::layer::quit();
    });
    ui.on_sleep(|| system("suspend"));
    ui.on_restart(|| system("reboot"));
    // Ends this session: logind closes it and the login screen comes back.
    ui.on_log_out(|| {
        match std::env::var("XDG_SESSION_ID") {
            Ok(id) if !id.is_empty() => crate::spawn_args("loginctl", &["terminate-session", &id]),
            _ => {
                let user = std::env::var("USER").unwrap_or_default();
                crate::spawn_args("loginctl", &["terminate-user", &user]);
            }
        }
        crate::layer::quit();
    });
    ui.on_shut_down(|| system("poweroff"));

    ui.show()?;
    // Open on the next frame, so the panel fades in, and take the keyboard.
    let w = ui.as_weak();
    let opener = Timer::default();
    opener.start(
        slint::TimerMode::SingleShot,
        Duration::from_millis(16),
        move || {
            if let Some(ui) = w.upgrade() {
                ui.set_open(true);
                ui.invoke_focus_field();
            }
        },
    );
    crate::layer::run(
        window,
        crate::layer::Placement {
            namespace: "wx-home",
            layer: Layer::Overlay,
            anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
            width: 0,
            height: 0,
            // Stop above the dock, which stays visible under the mark.
            exclusive_zone: 0,
            keyboard: KeyboardInteractivity::Exclusive,
            input_height: 0,
        },
    )?;
    Ok(())
}

fn launch(app: Option<&App>) {
    if let Some(a) = app {
        open(&Pick::App(a.clone()));
    }
}

fn open(pick: &Pick) {
    let me = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "wx-shell".into());
    match pick {
        Pick::App(app) => app.launch(),
        Pick::Path(p) if p.is_dir() => crate::apps::open_folder(p),
        Pick::Path(p) => {
            if Path::new("/usr/bin/xdg-open").is_file() {
                crate::spawn_args("xdg-open", &[&p.display().to_string()]);
            }
        }
        // The ask bar runs requests: it shows the plan and asks before
        // anything changes.
        Pick::Ask(q) => crate::spawn_args(&me, &["ask", "--run", q]),
        Pick::Make(text) => crate::spawn_args(&me, &["ask", "--text", text]),
        Pick::Setting(page, "") => crate::spawn_args("wx-settings", &[page]),
        Pick::Setting(page, lit) => crate::spawn_args("wx-settings", &[page, lit]),
    }
    crate::layer::quit();
}

fn system(what: &str) {
    crate::spawn_args("systemctl", &[what]);
    crate::layer::quit();
}

/// Results while typing: matching apps, then Desktop files, then Ask and
/// Make, always last, so typing an app's name and Enter opens it.
fn results(ui: &HomeWindow, apps: &[App], desk: &Path, q: &str) -> (Vec<HomeResult>, Vec<Pick>) {
    let q = q.trim();
    if q.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let low = q.to_lowercase();
    let icons = ui.global::<Icons>();
    let mut rows = Vec::new();
    let mut picks = Vec::new();
    for app in crate::apps::matching(apps, &low).into_iter().take(5) {
        let (icon, own) = crate::apps::image(&icons, &app, 30);
        rows.push(HomeResult {
            icon,
            own,
            title: app.name.as_str().into(),
            detail: "App".into(),
            kind: "app".into(),
        });
        picks.push(Pick::App(app));
    }
    for (name, _) in crate::desktop::desktop_files(desk)
        .into_iter()
        .filter(|(n, _)| n.to_lowercase().contains(&low))
        .take(5)
    {
        let path = desk.join(&name);
        rows.push(HomeResult {
            icon: file_icon(ui, &path),
            own: false,
            title: name.into(),
            detail: "Desktop".into(),
            kind: "file".into(),
        });
        picks.push(Pick::Path(path));
    }
    // Settings (the index Settings' search uses): the best few.
    for e in crate::settings_search::search(q).into_iter().take(3) {
        rows.push(HomeResult {
            icon: setting_icon(&icons, e.page),
            own: true,
            title: e.title.into(),
            detail: if e.lit.is_empty() {
                format!("Settings › {}", e.title)
            } else {
                format!("Settings › {}", e.place())
            }
            .into(),
            kind: "setting".into(),
        });
        picks.push(Pick::Setting(e.page, e.lit));
    }
    rows.push(HomeResult {
        icon: icons.get_chat_circle(),
        own: false,
        title: format!("Ask: \"{q}\"").into(),
        detail: "Answer it, or do it for me".into(),
        kind: "ask".into(),
    });
    picks.push(Pick::Ask(q.to_string()));
    rows.push(HomeResult {
        icon: icons.get_squares_four(),
        own: false,
        title: format!("Make a {q} widget").into(),
        detail: "New widget on your desktop".into(),
        kind: "make".into(),
    });
    picks.push(Pick::Make(format!("Make a {q} widget")));
    (rows, picks)
}

/// A settings page's drawn icon, as in Settings' sidebar.
fn setting_icon(icons: &Icons, page: &str) -> slint::Image {
    match page {
        "wifi" => icons.get_mini_wifi(),
        "bluetooth" => icons.get_mini_bt(),
        "display" => icons.get_mini_display(),
        "sound" => icons.get_mini_sound(),
        "appearance" => icons.get_mini_palette(),
        "voice" => icons.get_mini_mic(),
        "agents" => icons.get_mini_agent(),
        "models" => icons.get_mini_models(),
        "permissions" => icons.get_mini_shield(),
        "activity" => icons.get_mini_activity(),
        "context" => icons.get_mini_context(),
        "apps" => icons.get_mini_apps(),
        "updates" => icons.get_mini_updates(),
        _ => icons.get_mini_info(),
    }
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn file_icon(ui: &HomeWindow, p: &Path) -> slint::Image {
    let icons = ui.global::<Icons>();
    match crate::desktop::file_kind(&file_name(p), p.is_dir()) {
        "folder" => icons.get_folder_simple(),
        "image" => icons.get_file_image(),
        "pdf" => icons.get_file_pdf(),
        "text" => icons.get_file_text(),
        "zip" => icons.get_file_zip(),
        "music" => icons.get_music_notes(),
        _ => icons.get_file(),
    }
}

/// The newest files on the Desktop, with how long ago each changed.
fn recent_files(desk: &Path, n: usize) -> Vec<(PathBuf, String)> {
    let now = SystemTime::now();
    let mut files: Vec<(PathBuf, SystemTime)> = crate::desktop::desktop_files(desk)
        .into_iter()
        .filter_map(|(name, _)| {
            let p = desk.join(name);
            let t = p.metadata().and_then(|m| m.modified()).ok()?;
            Some((p, t))
        })
        .collect();
    files.sort_by_key(|f| std::cmp::Reverse(f.1));
    files
        .into_iter()
        .take(n)
        .map(|(p, t)| {
            let secs = now.duration_since(t).map_or(0, |d| d.as_secs());
            (p, crate::desktop::ago(secs, 0))
        })
        .collect()
}

/// Running tasks from `wx timeline --json`: (agent, what, latest step).
fn agent_rows(agents: Vec<(String, String, String)>) -> Vec<HomeAgent> {
    agents
        .into_iter()
        .map(|(agent, task, detail)| HomeAgent {
            initial: agent
                .chars()
                .next()
                .map(|c| c.to_uppercase().to_string())
                .unwrap_or_default()
                .into(),
            name: agent.into(),
            task: task.into(),
            detail: detail.into(),
            progress: -1.0,
            state: 0,
        })
        .collect()
}

pub(crate) fn running_agents() -> Vec<(String, String, String)> {
    let out = Command::new(crate::request::wx_path())
        .args(["timeline", "--json"])
        .output();
    let Ok(out) = out else { return Vec::new() };
    let v: Value = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
    agents_from(&v)
}

fn agents_from(v: &Value) -> Vec<(String, String, String)> {
    // A timeline that fails its check shows nothing rather than lies.
    if v["tampered"].as_bool() == Some(true) {
        return Vec::new();
    }
    v["tasks"]
        .as_array()
        .map(|tasks| {
            tasks
                .iter()
                .filter(|t| t["state"] == "running")
                .map(|t| {
                    let agent = t["agent"].as_str().unwrap_or("Agent").to_string();
                    let what = t["request"]
                        .as_str()
                        .or(t["about"].as_str())
                        .unwrap_or("Working")
                        .to_string();
                    let step = t["items"]
                        .as_array()
                        .and_then(|i| i.last())
                        .and_then(|i| i["text"].as_str())
                        .unwrap_or("Working")
                        .to_string();
                    (agent, what, step)
                })
                .collect()
        })
        .unwrap_or_default()
}

/// What Home's background reads send back.
enum Fetched {
    /// The default agent's name, if one is set.
    Default(Option<String>),
    Offers(Vec<Offer>),
    /// An install finished: its id, and whether it worked.
    Got(String, bool),
}

/// Something "Get more" offers, from `wx get list --json`.
#[derive(Clone, Debug, PartialEq)]
struct Offer {
    id: String,
    title: String,
    maker: String,
    about: String,
    /// A model for this device; else an assistant app.
    model: bool,
    installed: bool,
    available: bool,
    note: String,
    /// A model being downloaded (by this click, or setup's background job):
    /// the bytes that have arrived, and the size in bytes if known.
    downloading: Option<(u64, Option<u64>)>,
    /// The model being downloaded, for Stop (`wx model cancel`).
    downloading_model: Option<String>,
}

/// "Getting it · 42% of 2.8 GB" and the bar's fraction, from what has
/// arrived of how much; "Getting it…" (and no bar, -1) while the size isn't
/// known. Never 100% until it's checked and installed.
fn getting_line(arrived: Option<(u64, Option<u64>)>) -> (String, f32) {
    match arrived {
        Some((received, Some(size))) if size > 0 => {
            let percent = (u128::from(received) * 100 / u128::from(size)).min(99) as u64;
            (
                format!("Getting it · {percent}% of {}", gb(size)),
                percent as f32 / 100.0,
            )
        }
        _ => ("Getting it…".into(), -1.0),
    }
}

/// "2.8 GB", "12 GB": one decimal under 10 (Settings' sizes).
fn gb(bytes: u64) -> String {
    let g = bytes as f64 / 1e9;
    if g < 10.0 {
        format!("{g:.1} GB")
    } else {
        format!("{} GB", g.round() as u64)
    }
}

impl Offer {
    fn line(&self) -> &str {
        if self.about.is_empty() {
            &self.maker
        } else {
            &self.about
        }
    }
}

/// The offers, apps and models; anything of another kind, or without an
/// id or a title, is left out.
fn parse_offers(v: &Value) -> Vec<Offer> {
    let text = |e: &Value, k: &str| e[k].as_str().unwrap_or_default().to_string();
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let model = match e["kind"].as_str()? {
                "model" => true,
                "app" => false,
                _ => return None,
            };
            Some(Offer {
                id: e["id"].as_str().filter(|i| !i.is_empty())?.to_string(),
                title: e["title"].as_str().filter(|t| !t.is_empty())?.to_string(),
                maker: text(e, "maker"),
                about: text(e, "about"),
                model,
                installed: e["installed"].as_bool() == Some(true),
                available: e["available"].as_bool() != Some(false),
                note: text(e, "note"),
                downloading: (e["downloading"].as_bool() == Some(true))
                    .then(|| (e["received"].as_u64().unwrap_or(0), e["size"].as_u64())),
                downloading_model: (e["downloading"].as_bool() == Some(true))
                    .then(|| e["model"].as_str())
                    .flatten()
                    .filter(|m| !m.is_empty())
                    .map(str::to_owned),
            })
        })
        .collect()
}

/// `wx get list --json` now; empty (the section hides) when it fails.
fn offers_now() -> Vec<Offer> {
    crate::agents::wx_json(&["get", "list", "--json"], 10)
        .map(|v| parse_offers(&v))
        .unwrap_or_default()
}

/// HomeOffer's state: 0 to get, 1 getting it (clicked here, or a download
/// under way), 2 here and opens, 3 here, 4 not for this device.
fn offer_state(o: &Offer, getting: bool, has_app: bool) -> i32 {
    let getting = getting || o.downloading.is_some();
    match (getting, o.installed, has_app, o.available) {
        (true, ..) => 1,
        (false, true, true, _) => 2,
        (false, true, false, _) => 3,
        (false, false, _, false) => 4,
        (false, false, _, true) => 0,
    }
}

/// The installed app an assistant app offer stands for, by name.
fn offer_app(apps: &[App], o: &Offer) -> Option<App> {
    if o.model || !o.installed {
        return None;
    }
    apps.iter()
        .find(|a| a.name.eq_ignore_ascii_case(&o.title))
        .cloned()
}

/// The account's full name from /etc/passwd, when it has one.
fn full_name(user: &str) -> Option<String> {
    let passwd = std::fs::read_to_string("/etc/passwd").ok()?;
    let line = passwd.lines().find(|l| l.split(':').next() == Some(user))?;
    let gecos = line.split(':').nth(4)?.split(',').next()?.trim();
    (!gecos.is_empty()).then(|| gecos.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_running_tasks_show_and_a_tampered_timeline_shows_nothing() {
        let v = json!({ "tasks": [
            { "agent": "claude-code", "request": "Tidy Downloads", "state": "running", "items": [{ "text": "Moved 3 of 8" }] },
            { "agent": "codex", "request": "Old job", "state": "done", "items": [] },
        ]});
        assert_eq!(
            agents_from(&v),
            vec![(
                "claude-code".into(),
                "Tidy Downloads".into(),
                "Moved 3 of 8".into()
            )]
        );
        let mut t = v.clone();
        t["tampered"] = json!(true);
        assert!(agents_from(&t).is_empty());
    }

    #[test]
    fn get_more_lists_apps_and_models_and_says_what_a_click_does() {
        let v = json!([
            { "id": "claude-desktop", "title": "Claude", "maker": "Anthropic", "about": "Anthropic's desktop app", "kind": "app", "installed": false, "available": true, "note": "180 MB" },
            { "id": "gemma-e2b", "title": "Gemma 4 E2B", "maker": "Google", "about": "", "kind": "model", "installed": true, "available": true, "note": "" },
            { "id": "big", "title": "Big model", "kind": "model", "installed": false, "available": false, "note": "Needs 16 GB" },
            { "id": "x", "title": "Something else", "kind": "game" },
            { "title": "No id", "kind": "app" },
        ]);
        let o = parse_offers(&v);
        assert_eq!(o.len(), 3);
        assert!(!o[0].model && o[1].model);
        assert_eq!(o[1].line(), "Google");
        assert_eq!(offer_state(&o[0], false, false), 0);
        assert_eq!(offer_state(&o[0], true, false), 1);
        assert_eq!(offer_state(&o[1], false, false), 3);
        assert_eq!(offer_state(&o[2], false, false), 4);
        let mut here = o[0].clone();
        here.installed = true;
        assert_eq!(offer_state(&here, false, true), 2);
        // A model is never matched to an app.
        assert_eq!(offer_app(&[], &o[1]), None);
        assert_eq!(parse_offers(&json!({"error": "no"})), vec![]);
    }

    #[test]
    fn a_download_shows_its_percent_of_the_size() {
        let v = json!([
            { "id": "gemma", "title": "Gemma 4 E2B", "kind": "model", "installed": false, "available": true,
              "downloading": true, "model": "gemma-4-e2b", "received": 1_190_000_000u64, "size": 2_841_640_960u64 },
            { "id": "qwen", "title": "Qwen3", "kind": "model", "installed": false, "available": true,
              "downloading": true, "received": 5 },
            { "id": "other", "title": "Other", "kind": "model", "installed": false, "available": true },
        ]);
        let o = parse_offers(&v);
        assert_eq!(o[0].downloading, Some((1_190_000_000, Some(2_841_640_960))));
        assert_eq!(o[0].downloading_model.as_deref(), Some("gemma-4-e2b"));
        assert_eq!(o[1].downloading_model, None, "no model named: no Stop");
        // A download started elsewhere (setup's) shows as getting it too.
        assert_eq!(offer_state(&o[0], false, false), 1);
        assert_eq!(offer_state(&o[2], false, false), 0);
        let (line, bar) = getting_line(o[0].downloading);
        assert_eq!(line, "Getting it · 41% of 2.8 GB");
        assert!((bar - 0.41).abs() < 1e-6);
        // No size known: no percent, no bar.
        assert_eq!(getting_line(o[1].downloading), ("Getting it…".into(), -1.0));
        assert_eq!(getting_line(None), ("Getting it…".into(), -1.0));
        assert_eq!(
            getting_line(Some((0, Some(0)))),
            ("Getting it…".into(), -1.0)
        );
        // Never 100% (nor more) before it's checked and installed.
        assert_eq!(
            getting_line(Some((10, Some(10)))).0,
            "Getting it · 99% of 0.0 GB"
        );
        assert_eq!(
            getting_line(Some((u64::MAX, Some(12_000_000_000)))).0,
            "Getting it · 99% of 12 GB"
        );
        assert_eq!(
            getting_line(Some((0, Some(1_000_000_000)))).0,
            "Getting it · 0% of 1.0 GB"
        );
    }

    #[test]
    fn full_name_is_read_from_gecos() {
        // Reads the real /etc/passwd: root always exists and has a name or none.
        let _ = full_name("root");
        assert_eq!(full_name("no-such-user-wixzel"), None);
    }
}
