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
///
/// Not `--noninteractive`: that swaps in flatpak's quiet transaction,
/// which prints no percentages, so the Store could only show a spinner.
/// `-y` answers its questions, and any it would still ask (two refs
/// matching one ID) it answers "no" itself, as stdin isn't a terminal.
pub fn install_args(id: &str) -> Option<Vec<String>> {
    valid_id(id).then(|| {
        ["install", "--user", "-y", REMOTE, id]
            .map(String::from)
            .to_vec()
    })
}

/// Update `id` (or every app, for None) in its installation. Not
/// `--noninteractive`, so it prints its percentages ([`install_args`]).
pub fn update_args(scope: Scope, id: Option<&str>) -> Option<Vec<String>> {
    let mut a: Vec<String> = ["update", scope.flag(), "-y"].map(String::from).to_vec();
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

/// What a line of flatpak's output says about a download: how far the
/// current part is, and which part of how many. flatpak prints one line
/// per update when its output isn't a terminal: "Installing 2/3…
/// ████▌  45%  1.2 MB/s  00:12".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    pub percent: Option<u8>,
    pub part: Option<(u16, u16)>,
}

impl Progress {
    pub fn is_empty(&self) -> bool {
        self.percent.is_none() && self.part.is_none()
    }
}

pub fn progress(line: &str) -> Progress {
    Progress {
        percent: percent(line),
        part: part(line),
    }
}

/// The last percentage in `line`, if any.
fn percent(line: &str) -> Option<u8> {
    let b = line.as_bytes();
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
            && let Ok(n) = line[j..i].parse::<u16>()
            && n <= 100
        {
            found = Some(n as u8);
        }
    }
    found
}

/// The first "n/m" in `line` with 1 ≤ n ≤ m: the part being downloaded.
fn part(line: &str) -> Option<(u16, u16)> {
    let b = line.as_bytes();
    for (i, _) in line.match_indices('/') {
        let start = b[..i]
            .iter()
            .rposition(|c| !c.is_ascii_digit())
            .map_or(0, |k| k + 1);
        let end = b[i + 1..]
            .iter()
            .position(|c| !c.is_ascii_digit())
            .map_or(b.len(), |k| i + 1 + k);
        if start == i || end == i + 1 {
            continue;
        }
        if let (Ok(n), Ok(m)) = (
            line[start..i].parse::<u16>(),
            line[i + 1..end].parse::<u16>(),
        ) && 1 <= n
            && n <= m
        {
            return Some((n, m));
        }
    }
    None
}

/// Add `chunk` to `pending` and take out the lines it completes (ended
/// by "\n" or "\r"), so a read that splits "45%" never reads as "5%".
/// `pending` keeps at most 4 KiB of an unfinished line.
pub fn complete_lines(pending: &mut String, chunk: &str) -> Vec<String> {
    pending.push_str(chunk);
    let mut lines = Vec::new();
    while let Some(i) = pending.find(['\n', '\r']) {
        let line: String = pending.drain(..=i).collect();
        let line = line.trim_end_matches(['\n', '\r']);
        if !line.trim().is_empty() {
            lines.push(line.to_owned());
        }
    }
    if pending.len() > 4096 {
        let from = pending.len() - 4096;
        let cut = (from..pending.len())
            .find(|&i| pending.is_char_boundary(i))
            .unwrap_or(0);
        pending.drain(..cut);
    }
    lines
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
            vec!["install", "--user", "-y", "flathub", "org.videolan.VLC"]
        );
        assert!(install_args("--system").is_none());
        assert!(install_args("org.x.App; rm -rf /").is_none());
        assert_eq!(
            update_args(Scope::System, None).unwrap(),
            vec!["update", "--system", "-y"]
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
    fn installs_and_updates_print_their_progress() {
        // --noninteractive is flatpak's quiet mode: no percentages.
        for a in [
            install_args("org.videolan.VLC").unwrap(),
            update_args(Scope::User, Some("org.videolan.VLC")).unwrap(),
            update_args(Scope::System, None).unwrap(),
        ] {
            assert!(!a.iter().any(|x| x == "--noninteractive"), "{a:?}");
            assert!(a.iter().any(|x| x == "-y"), "{a:?}");
        }
    }

    #[test]
    fn progress_is_the_percentage_and_the_part() {
        // flatpak 1.16's line when its output isn't a terminal.
        assert_eq!(
            progress("Installing 2/3… ████▌                45%  1.2 MB/s  00:12"),
            Progress {
                percent: Some(45),
                part: Some((2, 3))
            }
        );
        assert_eq!(
            progress("Updating 1/1…"),
            Progress {
                percent: None,
                part: Some((1, 1))
            }
        );
        assert_eq!(progress("[####    ] 45%\r[#####   ] 57%").percent, Some(57));
        assert!(progress("no numbers").is_empty());
        assert!(progress("Looking for matches…").is_empty());
        assert_eq!(progress("100%").percent, Some(100));
        assert_eq!(progress("250%").percent, None);
        assert_eq!(progress("%").percent, None);
        // Speeds and sizes aren't parts.
        assert_eq!(progress("12%  3.1 MB/s").part, None);
        assert_eq!(progress("0/3 3/2 /4 5/").part, None);
    }

    #[test]
    fn lines_are_whole_before_they_are_read() {
        let mut p = String::new();
        assert!(complete_lines(&mut p, "Installing 1/2… ██ 4").is_empty());
        assert_eq!(
            complete_lines(&mut p, "5%\nInstalling 1/2… ███ 5"),
            vec!["Installing 1/2… ██ 45%"]
        );
        assert_eq!(
            complete_lines(&mut p, "0%\r\n"),
            vec!["Installing 1/2… ███ 50%"]
        );
        assert!(p.is_empty());
        complete_lines(&mut p, &"é".repeat(5000));
        assert!(p.len() <= 4096);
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
