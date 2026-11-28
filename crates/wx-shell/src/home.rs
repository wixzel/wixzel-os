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

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    process::Command,
    rc::Rc,
    time::{Duration, SystemTime},
};

use serde_json::Value;
use slint::{ComponentHandle, ModelRc, Timer, VecModel};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

use crate::apps::App;
use crate::{HomeAgent, HomeApp, HomeMode, HomeResult, HomeSuggestion, HomeWindow, Icons};

/// What a row in Home opens.
#[derive(Clone)]
enum Pick {
    App(App),
    Path(PathBuf),
    Ask(String),
    Make(String),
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

    // Every installed app for All apps; the pinned row is apps::PINNED.
    let installed = Rc::new(crate::apps::installed());
    let pinned: Rc<Vec<App>> = Rc::new(crate::apps::pinned(&installed));
    // The tiles, now and again once the surface's scale is known (or
    // changes): apps' own icons are scaled to the pixels they take.
    let tiles = {
        let (ui, installed, pinned) = (ui.as_weak(), installed.clone(), pinned.clone());
        move || {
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
                }
            };
            ui.set_pinned(ModelRc::new(VecModel::from(
                pinned.iter().map(tile).collect::<Vec<_>>(),
            )));
            ui.set_apps(ModelRc::new(VecModel::from(
                installed.iter().map(tile).collect::<Vec<_>>(),
            )));
        }
    };
    tiles();
    crate::layer::on_scale(move |_| tiles());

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
    ui.on_launch(move |i| launch(pinned.get(i as usize)));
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
    fn full_name_is_read_from_gecos() {
        // Reads the real /etc/passwd: root always exists and has a name or none.
        let _ = full_name("root");
        assert_eq!(full_name("no-such-user-wixzel"), None);
    }
}
