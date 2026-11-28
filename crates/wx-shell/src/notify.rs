//! Notifications: the desktop's org.freedesktop.Notifications service, and
//! the list it keeps (m4-toolkit.md, "The dock").
//!
//! The dock serves the D-Bus name on a thread of its own and adds each
//! notification to `$XDG_RUNTIME_DIR/wixzel/notifications.json`. The clock's
//! panel (`wx-shell status`) lists that file and removes what's dismissed;
//! the dock reads it for its red dot and the apps' counts. There are no
//! pop-up toasts yet (not designed): a notification waits in the list.

use std::{collections::HashMap, path::PathBuf, time::SystemTime};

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
    /// The sender's actions, (key, label) as the spec pairs them. Kept so
    /// the panel can offer them; its buttons wait on a preview (crash help,
    /// m4-agents.md M5), so nothing invokes them yet.
    pub actions: Vec<(String, String)>,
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
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn render(notes: &[Note]) -> String {
    let a: Vec<Value> = notes
        .iter()
        .map(|n| json!({"id": n.id, "app": n.app, "summary": n.summary, "body": n.body, "time": n.time, "actions": n.actions}))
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
    flat.chunks_exact(2)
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
        _hints: HashMap<String, zbus::zvariant::OwnedValue>,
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
            Ok(_conn) => loop {
                std::thread::park();
            },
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
