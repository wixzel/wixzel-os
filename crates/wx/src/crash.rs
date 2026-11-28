//! `wx crash`: crash help (docs/milestones/m4-agents.md, M5).
//!
//! `wx crash watch` (the user unit `wixzel-crash-help.service`) follows the
//! journal for systemd-coredump's reports of this user's programs and posts
//! "*App* quit unexpectedly" with two actions, Ask (the default agent's name)
//! and Mute. `wx crash help PID` puts the crash report (`coredumpctl info`)
//! in a folder of its own and starts the default agent there with a task to
//! explain it. The agent works in that folder, in its sandbox, like any
//! other: it reads the report, and changes nothing outside the folder.
//!
//! Settings are `~/.config/wixzel/crash-help.json`:
//! `{"enabled": true, "muted": ["foot"]}`.

use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{Value, json};

use crate::agent::{self, Places};
use crate::{Result, home};

/// systemd-coredump's journal message id (systemd's catalog).
pub const COREDUMP_MESSAGE: &str = "fc2e22bc6ee647b6b90729ab34a250b1";

const USAGE: &str = "\
usage: wx crash COMMAND

  watch            post a notification when one of your programs crashes
  help PID         ask the default agent what happened to crash PID
  mute NAME        no more notifications for program NAME
  unmute NAME      notifications for NAME again
  on | off         crash notifications on or off
  status           whether they're on, and what's muted";

/// One crash, from a coredump journal entry.
#[derive(Debug, Clone, PartialEq)]
pub struct Crash {
    pub pid: u32,
    /// The program's short name (`COREDUMP_COMM`).
    pub name: String,
    pub exe: String,
    pub signal: String,
}

/// A crash of `uid`'s, from one line of `journalctl -o json`. Journal fields
/// can be strings or, for binary data, arrays of bytes; only strings count.
pub fn parse_entry(line: &str, uid: u32) -> Option<Crash> {
    let v: Value = serde_json::from_str(line).ok()?;
    let field = |k: &str| v[k].as_str().map(str::to_owned);
    if field("MESSAGE_ID")? != COREDUMP_MESSAGE {
        return None;
    }
    if field("COREDUMP_UID")?.parse::<u32>().ok()? != uid {
        return None;
    }
    let pid = field("COREDUMP_PID")?.parse().ok()?;
    let name = field("COREDUMP_COMM")?;
    if name.is_empty() || name.chars().any(char::is_control) {
        return None;
    }
    Some(Crash {
        pid,
        exe: field("COREDUMP_EXE").unwrap_or_default(),
        signal: field("COREDUMP_SIGNAL_NAME").unwrap_or_default(),
        name,
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub enabled: bool,
    pub muted: Vec<String>,
}

fn settings_file(home: &Path) -> PathBuf {
    home.join(".config/wixzel/crash-help.json")
}

/// The settings; on, with nothing muted, when there are none.
pub fn load(home: &Path) -> Settings {
    let v: Value = std::fs::read_to_string(settings_file(home))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    Settings {
        enabled: v["enabled"].as_bool().unwrap_or(true),
        muted: v["muted"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|m| m.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default(),
    }
}

fn save(home: &Path, s: &Settings) -> Result<()> {
    let f = settings_file(home);
    if let Some(d) = f.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    let text = format!("{:#}\n", json!({ "enabled": s.enabled, "muted": s.muted }));
    std::fs::write(&f, text).map_err(|e| format!("{}: {e}", f.display()))
}

/// Whether a crash gets a notification: on, not muted, and not the same
/// program again within a minute (a crash loop is one notification).
pub fn worth_telling(s: &Settings, c: &Crash, last: Option<(&str, u64)>, now: u64) -> bool {
    s.enabled
        && !s.muted.iter().any(|m| *m == c.name)
        && !last.is_some_and(|(name, at)| name == c.name && now.saturating_sub(at) < 60)
}

/// The task the agent starts with (the "diagnose skill").
pub fn task(c: &Crash) -> String {
    let what = if c.exe.is_empty() {
        c.name.clone()
    } else {
        format!("{} ({})", c.name, c.exe)
    };
    let how = if c.signal.is_empty() {
        String::new()
    } else {
        format!(", with {}", c.signal)
    };
    format!(
        "{what} quit unexpectedly{how}. Its crash report is crash.txt in this folder. \
         Read it and tell me in plain words what most likely went wrong and what I can do \
         about it. Don't change anything outside this folder; if a fix needs a system \
         change, say what it is and I'll decide."
    )
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The folder a crash's help works in: `~/.cache/wixzel/crashes/NAME-PID`.
pub fn folder(home: &Path, c: &Crash) -> PathBuf {
    let safe: String = c
        .name
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || "-_.".contains(ch) {
                ch
            } else {
                '_'
            }
        })
        .collect();
    let safe = safe.trim_start_matches('.');
    home.join(".cache/wixzel/crashes").join(format!(
        "{}-{}",
        if safe.is_empty() { "app" } else { safe },
        c.pid
    ))
}

/// The name people know an app by: `Name=` from the desktop entry whose
/// `Exec` runs `exe` (foot is "Terminal"). None when no entry matches.
pub fn name_from_desktop(entry: &str, exe: &str) -> Option<String> {
    let base = Path::new(exe).file_name()?.to_str()?;
    let mut name = None;
    let mut runs = false;
    let mut in_main = false;
    for l in entry.lines() {
        let l = l.trim();
        if l.starts_with('[') {
            in_main = l == "[Desktop Entry]";
            continue;
        }
        if !in_main {
            continue;
        }
        if let Some(n) = l.strip_prefix("Name=") {
            name = Some(n.trim().to_owned());
        } else if let Some(cmd) = l.strip_prefix("Exec=") {
            let first = cmd
                .split_whitespace()
                .find(|w| !w.contains('=') && *w != "env")
                .unwrap_or("");
            runs = Path::new(first).file_name().and_then(|f| f.to_str()) == Some(base);
        }
    }
    name.filter(|n| runs && !n.is_empty() && !n.chars().any(char::is_control))
}

/// The crash's app as people know it, else its program name.
fn shown_name(c: &Crash) -> String {
    let exe = if c.exe.is_empty() { &c.name } else { &c.exe };
    let mut dirs = vec![PathBuf::from("/usr/share/applications")];
    if let Ok(h) = home() {
        dirs.insert(0, h.join(".local/share/applications"));
    }
    for d in dirs {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            if e.path().extension().and_then(|x| x.to_str()) != Some("desktop") {
                continue;
            }
            if let Some(n) = std::fs::read_to_string(e.path())
                .ok()
                .and_then(|t| name_from_desktop(&t, exe))
            {
                return n;
            }
        }
    }
    c.name.clone()
}

fn post(c: &Crash, agent_title: &str) {
    // Actions as the spec pairs them: key, label. The shell keeps them with
    // the notification; its buttons are waiting on a preview (M5 in the
    // plan), and until then `wx crash help PID` is the way in.
    let shown = shown_name(c);
    let actions = format!(
        "['ask', 'Ask {}', 'mute', 'Mute {}']",
        gvariant_text(agent_title),
        gvariant_text(&shown)
    );
    // The shell's buttons run `wx crash help PID` and `wx crash mute NAME`
    // from these.
    let hints = format!(
        "{{'x-wixzel-crash-pid': <uint32 {}>, 'x-wixzel-crash-name': <'{}'>}}",
        c.pid,
        gvariant_text(&c.name)
    );
    let _ = Command::new("gdbus")
        .args([
            "call",
            "--session",
            "--dest",
            "org.freedesktop.Notifications",
            "--object-path",
            "/org/freedesktop/Notifications",
            "--method",
            "org.freedesktop.Notifications.Notify",
            "Wixzel",
            "0",
            "",
            &format!("{shown} quit unexpectedly"),
            &format!("{agent_title} can look at what happened."),
            &actions,
            &hints,
            "0",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// Text inside a single-quoted GVariant string.
fn gvariant_text(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control())
        .flat_map(|c| match c {
            '\'' | '\\' => vec!['\\', c],
            c => vec![c],
        })
        .collect()
}

fn watch(home: &Path) -> Result<i32> {
    let uid = rustix::process::getuid().as_raw();
    let mut child = Command::new("journalctl")
        .args([
            "--follow",
            "--lines=0",
            "--output=json",
            &format!("MESSAGE_ID={COREDUMP_MESSAGE}"),
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| format!("journalctl: {e}"))?;
    let out = child.stdout.take().ok_or("journalctl: no output")?;
    let mut last: Option<(String, u64)> = None;
    for line in std::io::BufReader::new(out).lines() {
        let Ok(line) = line else { break };
        let Some(c) = parse_entry(&line, uid) else {
            continue;
        };
        let t = now();
        if !worth_telling(
            &load(home),
            &c,
            last.as_ref().map(|(n, a)| (n.as_str(), *a)),
            t,
        ) {
            continue;
        }
        last = Some((c.name.clone(), t));
        let at = Places {
            home: home.to_path_buf(),
        };
        let cat = agent::catalogue(&agent::profile_dirs());
        let title = agent::default_agent(&cat, &at)
            .and_then(|id| cat.iter().find(|e| e.id == id).map(|e| e.title.clone()))
            .unwrap_or_else(|| "An agent".into());
        post(&c, &title);
    }
    let _ = child.wait();
    Err("journalctl stopped".into())
}

/// The crash report for `pid`, from `coredumpctl info`.
fn report(pid: u32) -> Result<(Crash, String)> {
    let out = Command::new("coredumpctl")
        .args(["info", "--no-pager", &pid.to_string()])
        .output()
        .map_err(|e| format!("coredumpctl: {e}"))?;
    if !out.status.success() {
        return Err(format!("no crash report for {pid}"));
    }
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let get = |key: &str| {
        text.lines()
            .find_map(|l| l.trim_start().strip_prefix(key))
            .map(|v| v.trim().to_owned())
            .unwrap_or_default()
    };
    let exe = get("Executable:");
    let name = Path::new(&exe)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "app".into());
    Ok((
        Crash {
            pid,
            name,
            exe,
            signal: get("Signal:"),
        },
        text,
    ))
}

fn help(home: &Path, pid: u32) -> Result<i32> {
    let (c, text) = report(pid)?;
    let dir = folder(home, &c);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    std::fs::write(dir.join("crash.txt"), text).map_err(|e| e.to_string())?;
    let at = Places {
        home: home.to_path_buf(),
    };
    let cat = agent::catalogue(&agent::profile_dirs());
    let Some(id) = agent::default_agent(&cat, &at) else {
        return Err("no default agent yet; set one with `wx agent default ID`".into());
    };
    // The folder is Wixzel's own, made for this; no question about it.
    let dir = dir.canonicalize().map_err(|e| e.to_string())?;
    crate::trust_project(&crate::settings_dir(home), &id, &dir, true)?;
    agent::start(
        &cat,
        &at,
        &[
            id,
            "--in".into(),
            dir.display().to_string(),
            "--prompt".into(),
            task(&c),
        ],
    )
}

pub fn cli(args: &[String]) -> Result<i32> {
    let home = home()?;
    let mut s = load(&home);
    match args {
        [c] if c == "watch" => watch(&home),
        [c, pid] if c == "help" => help(
            &home,
            pid.parse()
                .map_err(|_| format!("{pid:?} isn't a process id"))?,
        ),
        [c, name] if c == "mute" || c == "unmute" => {
            s.muted.retain(|m| m != name);
            if c == "mute" {
                s.muted.push(name.clone());
            }
            save(&home, &s)?;
            Ok(0)
        }
        [c] if c == "on" || c == "off" => {
            s.enabled = c == "on";
            save(&home, &s)?;
            Ok(0)
        }
        [c, j] if c == "status" && j == "--json" => {
            println!("{}", json!({"enabled": s.enabled, "muted": s.muted}));
            Ok(0)
        }
        [c] if c == "status" => {
            println!(
                "crash notifications are {}",
                if s.enabled { "on" } else { "off" }
            );
            for m in &s.muted {
                println!("muted: {m}");
            }
            Ok(0)
        }
        _ => Err(USAGE.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_is_named_as_people_know_it() {
        let foot = "[Desktop Entry]\nName=Terminal\nExec=foot --server\n\n[Desktop Action New]\nName=New window\nExec=foot\n";
        assert_eq!(
            name_from_desktop(foot, "/usr/bin/foot").as_deref(),
            Some("Terminal")
        );
        assert_eq!(name_from_desktop(foot, "/usr/bin/footy"), None);
        let env = "[Desktop Entry]\nName=Files\nExec=env GTK=1 /usr/bin/wx-files %U\n";
        assert_eq!(
            name_from_desktop(env, "/usr/bin/wx-files").as_deref(),
            Some("Files")
        );
    }

    fn entry(uid: u32, comm: &str) -> String {
        json!({
            "MESSAGE_ID": COREDUMP_MESSAGE,
            "COREDUMP_UID": uid.to_string(),
            "COREDUMP_PID": "4242",
            "COREDUMP_COMM": comm,
            "COREDUMP_EXE": "/usr/bin/foot",
            "COREDUMP_SIGNAL_NAME": "SIGSEGV",
        })
        .to_string()
    }

    #[test]
    fn only_this_users_coredumps_count() {
        let c = parse_entry(&entry(1000, "foot"), 1000).unwrap();
        assert_eq!(
            c,
            Crash {
                pid: 4242,
                name: "foot".into(),
                exe: "/usr/bin/foot".into(),
                signal: "SIGSEGV".into()
            }
        );
        assert_eq!(parse_entry(&entry(1001, "foot"), 1000), None);
        assert_eq!(parse_entry(&entry(1000, "fo\not"), 1000), None);
        assert_eq!(parse_entry(r#"{"MESSAGE_ID":"x"}"#, 1000), None);
        assert_eq!(parse_entry("not json", 1000), None);
        // Binary fields come as byte arrays: not a name.
        let bytes = json!({"MESSAGE_ID": COREDUMP_MESSAGE, "COREDUMP_UID": "1000",
            "COREDUMP_PID": "1", "COREDUMP_COMM": [102, 111]})
        .to_string();
        assert_eq!(parse_entry(&bytes, 1000), None);
    }

    #[test]
    fn muted_off_and_repeated_crashes_stay_quiet() {
        let c = parse_entry(&entry(1000, "foot"), 1000).unwrap();
        let on = Settings {
            enabled: true,
            muted: vec![],
        };
        assert!(worth_telling(&on, &c, None, 100));
        assert!(!worth_telling(&on, &c, Some(("foot", 90)), 100));
        assert!(worth_telling(&on, &c, Some(("foot", 10)), 100));
        assert!(worth_telling(&on, &c, Some(("files", 90)), 100));
        let muted = Settings {
            enabled: true,
            muted: vec!["foot".into()],
        };
        assert!(!worth_telling(&muted, &c, None, 100));
        let off = Settings {
            enabled: false,
            muted: vec![],
        };
        assert!(!worth_telling(&off, &c, None, 100));
    }

    #[test]
    fn settings_round_trip_and_default_to_on() {
        let d = capd::dev::temp_dir("crash-settings");
        assert_eq!(
            load(&d),
            Settings {
                enabled: true,
                muted: vec![]
            }
        );
        let s = Settings {
            enabled: false,
            muted: vec!["foot".into()],
        };
        save(&d, &s).unwrap();
        assert_eq!(load(&d), s);
    }

    #[test]
    fn the_folder_and_task_are_plain() {
        let mut c = parse_entry(&entry(1000, "foot"), 1000).unwrap();
        assert!(task(&c).contains("foot (/usr/bin/foot) quit unexpectedly, with SIGSEGV"));
        assert!(task(&c).contains("crash.txt"));
        let home = Path::new("/home/u");
        assert_eq!(
            folder(home, &c),
            Path::new("/home/u/.cache/wixzel/crashes/foot-4242")
        );
        c.name = "../../x y".into();
        let f = folder(home, &c);
        assert!(f.starts_with("/home/u/.cache/wixzel/crashes/"), "{f:?}");
        assert_eq!(f.file_name().unwrap(), "_.._x_y-4242");
        assert_eq!(gvariant_text("it's\n"), "it\\'s");
    }
}
