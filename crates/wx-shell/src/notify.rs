//! Notifications: the desktop's org.freedesktop.Notifications service, and
//! the list it keeps (m4-toolkit.md, "The dock").
//!
//! The dock serves the D-Bus name on a thread of its own and adds each
//! notification to `$XDG_RUNTIME_DIR/wixzel/notifications.json`. The clock's
//! panel (`wx-shell status`) lists that file and removes what's dismissed;
//! the dock reads it for its red dot and the apps' counts. There are no
//! pop-up toasts yet (not designed): a notification waits in the list.
//!
//! The panel shows a notification's actions as buttons (agents plan,
//! screen 5). A crash notice from `wx crash watch` (its hints carry
//! x-wixzel-crash-pid and x-wixzel-crash-name) runs `wx crash help PID` or
//! `wx crash mute NAME` from the panel. Any other action is handed to the
//! dock through `notify-actions`, and the dock, which owns the bus name,
//! sends the spec's ActionInvoked and NotificationClosed signals: a signal
//! from any other connection would be ignored by the sender.

use std::{collections::HashMap, io::Write, path::PathBuf, sync::OnceLock, time::SystemTime};

use serde_json::{Value, json};

/// One notification, as the list keeps it.
#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub id: u32,
    pub app: String,
    pub summary: String,
    pub body: String,
    /// Seconds since 1970.
    pub time: u64,
    /// The sender's actions, (key, label) as the spec pairs them: the
    /// panel's buttons.
    pub actions: Vec<(String, String)>,
    /// A crash notice's process and program (from its hints), for
    /// `wx crash help` and `wx crash mute`.
    pub crash: Option<Crash>,
}

/// What a crash notice names: the process that died and its program.
#[derive(Clone, Debug, PartialEq)]
pub struct Crash {
    pub pid: u32,
    pub name: String,
}

/// The crash in a notification's hints, when it carries both.
fn crash_hint(hints: &HashMap<String, zbus::zvariant::OwnedValue>) -> Option<Crash> {
    let pid: u32 = hints.get("x-wixzel-crash-pid")?.try_into().ok()?;
    let name: &str = hints.get("x-wixzel-crash-name")?.try_into().ok()?;
    crash_from(pid, name)
}

/// A pid of 0 or an empty name names nothing.
fn crash_from(pid: u32, name: &str) -> Option<Crash> {
    (pid > 0 && !name.trim().is_empty()).then(|| Crash {
        pid,
        name: name.to_string(),
    })
}

/// The most the list keeps; older ones fall off.
const KEEP: usize = 50;

pub fn path() -> PathBuf {
    crate::home::runtime_dir().join("notifications.json")
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The list, newest first. A missing or broken file is an empty list.
pub fn load() -> Vec<Note> {
    let text = std::fs::read_to_string(path()).unwrap_or_default();
    parse(&text)
}

fn parse(text: &str) -> Vec<Note> {
    let v: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|n| {
                    Some(Note {
                        id: u32::try_from(n["id"].as_u64()?).ok()?,
                        app: n["app"].as_str().unwrap_or_default().to_string(),
                        summary: n["summary"].as_str().unwrap_or_default().to_string(),
                        body: n["body"].as_str().unwrap_or_default().to_string(),
                        time: n["time"].as_u64().unwrap_or(0),
                        actions: n["actions"]
                            .as_array()
                            .map(|a| {
                                a.iter()
                                    .filter_map(|p| {
                                        Some((
                                            p[0].as_str()?.to_string(),
                                            p[1].as_str()?.to_string(),
                                        ))
                                    })
                                    .collect()
                            })
                            .unwrap_or_default(),
                        crash: n["crash"]["pid"]
                            .as_u64()
                            .and_then(|p| u32::try_from(p).ok())
                            .and_then(|p| crash_from(p, n["crash"]["name"].as_str()?)),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn render(notes: &[Note]) -> String {
    let a: Vec<Value> = notes
        .iter()
        .map(|n| {
            let crash = n
                .crash
                .as_ref()
                .map(|c| json!({"pid": c.pid, "name": c.name}));
            json!({"id": n.id, "app": n.app, "summary": n.summary, "body": n.body, "time": n.time, "actions": n.actions, "crash": crash})
        })
        .collect();
    Value::Array(a).to_string()
}

/// Write the list whole (a reader sees the old file or the new one).
pub fn save(notes: &[Note]) {
    let p = path();
    let _ = std::fs::create_dir_all(crate::home::runtime_dir());
    let tmp = p.with_extension(format!("tmp{}", std::process::id()));
    if std::fs::write(&tmp, render(notes)).is_ok() && std::fs::rename(&tmp, &p).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// Add a notification, or replace the one it names; returns its id.
fn add(notes: &mut Vec<Note>, replaces: u32, mut n: Note) -> u32 {
    if replaces != 0
        && let Some(old) = notes.iter_mut().find(|o| o.id == replaces)
    {
        n.id = replaces;
        *old = n;
        return replaces;
    }
    n.id = notes
        .iter()
        .map(|o| o.id)
        .max()
        .unwrap_or(0)
        .wrapping_add(1)
        .max(1);
    let id = n.id;
    notes.insert(0, n);
    notes.truncate(KEEP);
    id
}

/// The spec's flat action list, key then label, as pairs; an odd one out
/// is dropped, and so is "default" (the click on the notification itself).
fn pairs(flat: &[String]) -> Vec<(String, String)> {
    flat.as_chunks::<2>()
        .0
        .iter()
        .filter(|p| p[0] != "default")
        .map(|p| (p[0].clone(), p[1].clone()))
        .take(3)
        .collect()
}

/// How many notifications each app has waiting, by app name, lower case.
pub fn counts(notes: &[Note]) -> HashMap<String, i32> {
    let mut out = HashMap::new();
    for n in notes {
        *out.entry(n.app.to_lowercase()).or_insert(0) += 1;
    }
    out
}

/// "2 min ago", "1 h ago", "Yesterday".
pub fn age(time: u64, now: u64) -> String {
    let s = now.saturating_sub(time);
    match s {
        0..60 => "Now".into(),
        60..3600 => format!("{} min ago", s / 60),
        3600..86400 => format!("{} h ago", s / 3600),
        86400..172800 => "Yesterday".into(),
        _ => format!("{} days ago", s / 86400),
    }
}

struct Server;

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Server {
    fn get_capabilities(&self) -> Vec<String> {
        vec!["body".into(), "actions".into()]
    }

    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        app_name: String,
        replaces_id: u32,
        _app_icon: String,
        summary: String,
        body: String,
        actions: Vec<String>,
        hints: HashMap<String, zbus::zvariant::OwnedValue>,
        _expire_timeout: i32,
    ) -> u32 {
        let mut notes = load();
        let id = add(
            &mut notes,
            replaces_id,
            Note {
                id: 0,
                app: app_name,
                summary,
                body,
                time: now(),
                actions: pairs(&actions),
                crash: crash_hint(&hints),
            },
        );
        save(&notes);
        id
    }

    fn close_notification(&self, id: u32) {
        let mut notes = load();
        notes.retain(|n| n.id != id);
        save(&notes);
    }

    #[zbus(out_args("name", "vendor", "version", "spec_version"))]
    fn get_server_information(&self) -> (String, String, String, String) {
        (
            "Wixzel".into(),
            "Wixzel".into(),
            env!("CARGO_PKG_VERSION").into(),
            "1.2".into(),
        )
    }
}

/// The dock's connection, which owns the name: signals go out on it.
static CONN: OnceLock<zbus::blocking::Connection> = OnceLock::new();

/// Where the panel leaves actions for the dock to send, one JSON line each.
fn actions_file() -> PathBuf {
    crate::home::runtime_dir().join("notify-actions")
}

/// The panel: a button on notification `id` was pressed. The dock sends it
/// on (deliver_actions).
pub fn invoke(id: u32, key: &str) {
    let _ = std::fs::create_dir_all(crate::home::runtime_dir());
    let line = json!({"id": id, "key": key}).to_string();
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(actions_file());
    if let Ok(mut f) = file {
        let _ = writeln!(f, "{line}");
    }
}

/// The actions the panel left, (id, key), from the file's text.
fn parse_actions(text: &str) -> Vec<(u32, String)> {
    text.lines()
        .filter_map(|l| {
            let v: Value = serde_json::from_str(l).ok()?;
            let id = u32::try_from(v["id"].as_u64()?).ok()?;
            Some((id, v["key"].as_str()?.to_string()))
        })
        .collect()
}

/// The dock, once a second: send the actions the panel left as the spec's
/// ActionInvoked, then NotificationClosed (2: dismissed by the user).
pub fn deliver_actions() {
    let file = actions_file();
    if !file.exists() {
        return;
    }
    // Take the file whole, so a button pressed meanwhile starts a new one.
    let taken = file.with_extension(format!("taking{}", std::process::id()));
    if std::fs::rename(&file, &taken).is_err() {
        return;
    }
    let text = std::fs::read_to_string(&taken).unwrap_or_default();
    let _ = std::fs::remove_file(&taken);
    let Some(conn) = CONN.get() else { return };
    for (id, key) in parse_actions(&text) {
        let path = "/org/freedesktop/Notifications";
        let iface = "org.freedesktop.Notifications";
        let _ = conn.emit_signal(
            None::<()>,
            path,
            iface,
            "ActionInvoked",
            &(id, key.as_str()),
        );
        let _ = conn.emit_signal(None::<()>, path, iface, "NotificationClosed", &(id, 2u32));
    }
}

/// Serve org.freedesktop.Notifications on the session bus, on a thread of
/// its own, for as long as the dock runs. Without a session bus, or with
/// another notification service already running, the dock goes on without.
pub fn serve() {
    std::thread::spawn(|| {
        let conn = zbus::blocking::connection::Builder::session()
            .and_then(|b| b.name("org.freedesktop.Notifications"))
            .and_then(|b| b.serve_at("/org/freedesktop/Notifications", Server))
            .and_then(|b| b.build());
        match conn {
            // The connection answers on zbus's own thread; keep it open.
            Ok(conn) => {
                let _ = CONN.set(conn);
                loop {
                    std::thread::park();
                }
            }
            Err(e) => eprintln!("wx-shell: notifications are off: {e}"),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(app: &str) -> Note {
        Note {
            id: 0,
            app: app.into(),
            summary: "s".into(),
            body: "b".into(),
            time: 5,
            actions: vec![],
            crash: None,
        }
    }

    #[test]
    fn notes_round_trip_newest_first_and_replace_in_place() {
        let mut notes = Vec::new();
        let a = add(&mut notes, 0, note("Files"));
        let b = add(&mut notes, 0, note("Claude"));
        assert_eq!((a, b), (1, 2));
        assert_eq!(notes[0].app, "Claude");
        let again = add(&mut notes, a, note("Files again"));
        assert_eq!(again, a);
        assert_eq!(notes.len(), 2);
        assert_eq!(parse(&render(&notes)), notes);
        assert_eq!(parse("not json"), Vec::new());
        assert_eq!(counts(&notes).get("claude"), Some(&1));
        let mut with = note("Wixzel");
        with.actions = pairs(&["ask".into(), "Ask Claude Code".into(), "odd".into()]);
        assert_eq!(
            with.actions,
            [("ask".to_string(), "Ask Claude Code".to_string())]
        );
        add(&mut notes, 0, with);
        assert_eq!(parse(&render(&notes)), notes);
        assert_eq!(pairs(&["default".into(), "Open".into()]), vec![]);
    }

    #[test]
    fn crash_hints_are_kept_and_round_trip() {
        use zbus::zvariant::{OwnedValue, Value as V};
        let mut hints = HashMap::new();
        hints.insert("x-wixzel-crash-pid".to_string(), OwnedValue::from(4242u32));
        hints.insert(
            "x-wixzel-crash-name".to_string(),
            OwnedValue::try_from(V::from("foot")).unwrap(),
        );
        let crash = crash_hint(&hints);
        assert_eq!(
            crash,
            Some(Crash {
                pid: 4242,
                name: "foot".into()
            })
        );
        let mut n = note("Wixzel");
        n.crash = crash;
        let mut notes = Vec::new();
        add(&mut notes, 0, n);
        assert_eq!(parse(&render(&notes)), notes);
        // Half a crash, or a pid of the wrong type, is no crash.
        hints.remove("x-wixzel-crash-name");
        assert_eq!(crash_hint(&hints), None);
        hints.insert(
            "x-wixzel-crash-name".to_string(),
            OwnedValue::try_from(V::from("foot")).unwrap(),
        );
        hints.insert("x-wixzel-crash-pid".to_string(), OwnedValue::from(-1i32));
        assert_eq!(crash_hint(&hints), None);
        assert_eq!(crash_from(0, "foot"), None);
        assert_eq!(crash_from(7, " "), None);
    }

    #[test]
    fn actions_left_for_the_dock_parse_line_by_line() {
        let text = "{\"id\":3,\"key\":\"reply\"}\nnot json\n{\"id\":4,\"key\":\"open now\"}\n";
        assert_eq!(
            parse_actions(text),
            vec![(3, "reply".to_string()), (4, "open now".to_string())]
        );
    }

    #[test]
    fn the_list_keeps_the_newest_fifty() {
        let mut notes = Vec::new();
        for _ in 0..60 {
            add(&mut notes, 0, note("x"));
        }
        assert_eq!(notes.len(), KEEP);
        assert_eq!(notes[0].id, 60);
    }

    #[test]
    fn ages_read_plainly() {
        assert_eq!(age(100, 130), "Now");
        assert_eq!(age(0, 150), "2 min ago");
        assert_eq!(age(0, 7200), "2 h ago");
        assert_eq!(age(0, 90000), "Yesterday");
    }
}
