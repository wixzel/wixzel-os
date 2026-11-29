//! What's installed and what can be updated, read from the `flatpak`
//! command, and the arguments for installing, updating and removing.
//! Installs are per user, so they never ask for a password
//! (docs/milestones/m4-store.md).

use crate::flathub::valid_id;

pub const REMOTE: &str = "flathub";
pub const REMOTE_URL: &str = "https://dl.flathub.org/repo/flathub.flatpakrepo";

/// Which installation an app is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    User,
    System,
}

impl Scope {
    pub fn flag(self) -> &'static str {
        match self {
            Scope::User => "--user",
            Scope::System => "--system",
        }
    }
}

/// An installed app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    pub id: String,
    pub name: String,
    pub version: String,
    /// As flatpak prints it ("149.8 MB").
    pub size: String,
    pub scope: Scope,
}

/// An update waiting for an installed app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Update {
    pub id: String,
    pub version: String,
    /// As flatpak prints it.
    pub download: String,
    pub scope: Scope,
}

/// Arguments that list the installed apps (tab-separated columns).
pub const LIST: &[&str] = &[
    "list",
    "--app",
    "--columns=application,name,version,size,installation",
];

/// Arguments that list the updates waiting in one installation.
pub fn updates_args(scope: Scope) -> Vec<String> {
    vec![
        "remote-ls".into(),
        scope.flag().into(),
        "--updates".into(),
        "--app".into(),
        "--columns=application,version,download-size".into(),
    ]
}

/// `flatpak list` output: one app a line.
pub fn parse_list(out: &str) -> Vec<Installed> {
    let mut apps: Vec<Installed> = out
        .lines()
        .filter_map(|l| {
            let c: Vec<&str> = l.split('\t').map(str::trim).collect();
            let id = *c.first()?;
            if !valid_id(id) {
                return None;
            }
            let scope = match c.get(4).copied().unwrap_or("system") {
                "user" => Scope::User,
                _ => Scope::System,
            };
            let name = c.get(1).copied().filter(|n| !n.is_empty()).unwrap_or(id);
            Some(Installed {
                id: id.to_owned(),
                name: crate::flathub::plain(name),
                version: c.get(2).copied().unwrap_or("").to_owned(),
                size: c.get(3).copied().unwrap_or("").to_owned(),
                scope,
            })
        })
        .collect();
    // The same app in both installations shows once (the user's runs).
    apps.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then((a.scope == Scope::System).cmp(&(b.scope == Scope::System)))
    });
    apps.dedup_by(|b, a| a.id == b.id);
    apps
}

/// `flatpak remote-ls --updates` output for one installation.
pub fn parse_updates(out: &str, scope: Scope) -> Vec<Update> {
    out.lines()
        .filter_map(|l| {
            let c: Vec<&str> = l.split('\t').map(str::trim).collect();
            let id = *c.first()?;
            valid_id(id).then(|| Update {
                id: id.to_owned(),
                version: c.get(1).copied().unwrap_or("").to_owned(),
                download: c.get(2).copied().unwrap_or("").to_owned(),
                scope,
            })
        })
        .collect()
}

/// Add Flathub for the user if it isn't there yet.
pub fn remote_add_args() -> Vec<String> {
    [
        "remote-add",
        "--user",
        "--if-not-exists",
        REMOTE,
        REMOTE_URL,
    ]
    .map(String::from)
    .to_vec()
}

/// Install `id` from Flathub for the user. None for an ID that isn't one.
pub fn install_args(id: &str) -> Option<Vec<String>> {
    valid_id(id).then(|| {
        ["install", "--user", "--noninteractive", "-y", REMOTE, id]
            .map(String::from)
            .to_vec()
    })
}

/// Update `id` (or every app, for None) in its installation.
pub fn update_args(scope: Scope, id: Option<&str>) -> Option<Vec<String>> {
    let mut a: Vec<String> = ["update", scope.flag(), "--noninteractive", "-y"]
        .map(String::from)
        .to_vec();
    if let Some(id) = id {
        if !valid_id(id) {
            return None;
        }
        a.push(id.to_owned());
    }
    Some(a)
}

/// Remove `id` from its installation.
pub fn remove_args(scope: Scope, id: &str) -> Option<Vec<String>> {
    valid_id(id).then(|| {
        ["uninstall", scope.flag(), "--noninteractive", "-y", id]
            .map(String::from)
            .to_vec()
    })
}

/// Start `id`.
pub fn run_args(id: &str) -> Option<Vec<String>> {
    valid_id(id).then(|| vec!["run".to_owned(), id.to_owned()])
}

/// The last percentage in a piece of flatpak's output ("Installing 1/2…
/// 45%"), if any.
pub fn progress(text: &str) -> Option<u8> {
    let b = text.as_bytes();
    let mut found = None;
    for (i, &c) in b.iter().enumerate() {
        if c != b'%' {
            continue;
        }
        let mut j = i;
        while j > 0 && b[j - 1].is_ascii_digit() {
            j -= 1;
        }
        if j < i
            && let Ok(n) = text[j..i].parse::<u16>()
            && n <= 100
        {
            found = Some(n as u8);
        }
    }
    found
}

/// The line of flatpak's error output worth showing: its last "error:"
/// line without the prefix, else its last line.
pub fn error_line(stderr: &str) -> String {
    let lines: Vec<&str> = stderr
        .split(['\n', '\r'])
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let line = lines
        .iter()
        .rev()
        .find(|l| l.to_ascii_lowercase().starts_with("error:"))
        .or(lines.last())
        .copied()
        .unwrap_or("flatpak stopped");
    let line = line
        .strip_prefix("error:")
        .or_else(|| line.strip_prefix("Error:"))
        .unwrap_or(line)
        .trim();
    let mut s = crate::flathub::plain(line);
    if let Some(f) = s.get(..1) {
        s = f.to_uppercase() + &s[1..];
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_apps_once_by_name() {
        let out = "org.videolan.VLC\tVLC\t3.0.21\t149.8 MB\tsystem\n\
                   org.mozilla.firefox\tFirefox\t133.0\t280.1 MB\tuser\n\
                   org.videolan.VLC\tVLC\t3.0.22\t150.0 MB\tuser\n\
                   not-an-id\tX\t1\t1 MB\tuser\n";
        let l = parse_list(out);
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].id, "org.mozilla.firefox");
        assert_eq!(l[0].scope, Scope::User);
        assert_eq!(l[1].id, "org.videolan.VLC");
        // The user's copy is the one that runs.
        assert_eq!(l[1].scope, Scope::User);
        assert_eq!(l[1].version, "3.0.22");
        assert!(parse_list("").is_empty());
    }

    #[test]
    fn updates_carry_their_installation() {
        let u = parse_updates("org.videolan.VLC\t3.0.22\t38.1 MB\n", Scope::System);
        assert_eq!(
            u,
            vec![Update {
                id: "org.videolan.VLC".into(),
                version: "3.0.22".into(),
                download: "38.1 MB".into(),
                scope: Scope::System
            }]
        );
    }

    #[test]
    fn commands_are_per_user_and_checked() {
        assert_eq!(
            install_args("org.videolan.VLC").unwrap(),
            vec![
                "install",
                "--user",
                "--noninteractive",
                "-y",
                "flathub",
                "org.videolan.VLC"
            ]
        );
        assert!(install_args("--system").is_none());
        assert!(install_args("org.x.App; rm -rf /").is_none());
        assert_eq!(
            update_args(Scope::System, None).unwrap(),
            vec!["update", "--system", "--noninteractive", "-y"]
        );
        assert!(update_args(Scope::User, Some("-y")).is_none());
        assert_eq!(
            remove_args(Scope::User, "org.videolan.VLC").unwrap(),
            vec![
                "uninstall",
                "--user",
                "--noninteractive",
                "-y",
                "org.videolan.VLC"
            ]
        );
        assert_eq!(
            run_args("org.videolan.VLC").unwrap(),
            vec!["run", "org.videolan.VLC"]
        );
        assert_eq!(remote_add_args()[1], "--user");
    }

    #[test]
    fn progress_is_the_last_percentage() {
        assert_eq!(progress("Installing 1/2… 12%  3.1 MB/s"), Some(12));
        assert_eq!(progress("[####    ] 45%\r[#####   ] 57%"), Some(57));
        assert_eq!(progress("no numbers"), None);
        assert_eq!(progress("100%"), Some(100));
        assert_eq!(progress("250%"), None);
        assert_eq!(progress("%"), None);
    }

    #[test]
    fn errors_in_one_line() {
        assert_eq!(
            error_line("Looking for matches…\nerror: No remote refs found for ‘org.x.App’\n"),
            "No remote refs found for 'org.x.App'"
        );
        assert_eq!(error_line("Unable to connect\n"), "Unable to connect");
        assert_eq!(error_line(""), "Flatpak stopped");
    }
}
