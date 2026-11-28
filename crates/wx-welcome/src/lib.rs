//! The welcome setup's step logic (docs/milestones/m4-gui-checklist.md §5).
//!
//! Two programs use it:
//! - `wx-welcome`, the screens, unprivileged: the tables it shows, the
//!   username it suggests, and what it reads from `nmcli`.
//! - `wx-welcome-helper`, run through `sudo` by the setup user: [`helper`]
//!   checks every field again and does the change. Like `wx-sys`, tests give
//!   it a folder that stands in for `/`, and commands are written to that
//!   folder's `commands.log` instead of run.

use std::io::Write;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use rustix::fs::{Mode, OFlags};
use serde_json::{Value, json};

pub type Result<T> = std::result::Result<T, String>;

/// Written as setup's last step; nothing in setup runs once it's there.
pub const MARKER: &str = "var/lib/wixzel/welcome-done";
/// What the helper remembers between its runs (root's, not the UI's).
pub const STATE: &str = "var/lib/wixzel/welcome.json";
/// Agent installers that ship with the OS, one POSIX sh script per agent id.
pub const INSTALLERS: &str = "usr/libexec/wixzel/agent-install";
/// One-boot autologin for the new user, so Ready goes straight to the desktop.
pub const AUTOLOGIN: &str = "run/systemd/system/getty@tty1.service.d/wixzel-welcome.conf";
/// The autologin's ticket: tty1's login takes it (removes it) the one time
/// it logs the new user in. Without it, Log out ended the session and tty1
/// logged the same user straight back in (on the Pi, 2026-11-28).
pub const AUTOLOGIN_ONCE: &str = "run/wixzel/autologin-once";

/// Languages on the first screen: (name, name in itself, locale).
pub const LANGUAGES: &[(&str, &str, &str)] = &[
    ("English (US)", "English", "en_US.UTF-8"),
    ("English (UK)", "English", "en_GB.UTF-8"),
    ("Spanish", "Español", "es_ES.UTF-8"),
    ("French", "Français", "fr_FR.UTF-8"),
    ("German", "Deutsch", "de_DE.UTF-8"),
    ("Portuguese", "Português", "pt_PT.UTF-8"),
    ("Italian", "Italiano", "it_IT.UTF-8"),
    ("Turkish", "Türkçe", "tr_TR.UTF-8"),
];

/// Keyboard layouts: (name, XKB layout).
pub const LAYOUTS: &[(&str, &str)] = &[
    ("US", "us"),
    ("UK", "gb"),
    ("Spanish", "es"),
    ("French (AZERTY)", "fr"),
    ("German (QWERTZ)", "de"),
    ("Portuguese", "pt"),
];

pub struct AgentInfo {
    pub id: &'static str,
    pub name: &'static str,
    pub vendor: &'static str,
    pub about: &'static str,
    /// Ticked when the screen opens.
    pub default: bool,
}

/// Agents on the agents screen. Installers for them are separate files in
/// [`INSTALLERS`]; an agent without one is saved as picked and installed
/// later from Settings.
pub const AGENTS: &[AgentInfo] = &[
    AgentInfo {
        id: "claude-code",
        name: "Claude Code",
        vendor: "Anthropic",
        about: "Writes and runs code with you, in the terminal",
        default: true,
    },
    AgentInfo {
        id: "codex",
        name: "Codex",
        vendor: "OpenAI",
        about: "Coding agent for the terminal",
        default: false,
    },
    AgentInfo {
        id: "gemini-cli",
        name: "Gemini CLI",
        vendor: "Google",
        about: "Google's agent for the terminal",
        default: false,
    },
    AgentInfo {
        id: "opencode",
        name: "OpenCode",
        vendor: "Open source",
        about: "Works with any model, local or cloud",
        default: false,
    },
];

pub fn is_agent(id: &str) -> bool {
    AGENTS.iter().any(|a| a.id == id)
}

// ---------------------------------------------------------------- account

/// The username the account screen suggests from a name, until the user
/// edits it: the first word, lowercased, letters and digits only.
/// "Alex Morgan" → "alex"; "José María" → "jose".
pub fn derive_username(name: &str) -> String {
    let first = name.split_whitespace().next().unwrap_or("");
    let mut out = String::new();
    for c in first.chars().flat_map(char::to_lowercase) {
        let c = fold_accent(c);
        if c.is_ascii_lowercase() || (c.is_ascii_digit() && !out.is_empty()) {
            out.push(c);
        }
        if out.len() == 32 {
            break;
        }
    }
    out
}

/// The plain letter under the common Latin accents (enough for the
/// languages setup offers).
fn fold_accent(c: char) -> char {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
        'ç' => 'c',
        'è' | 'é' | 'ê' | 'ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' | 'ı' => 'i',
        'ñ' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' => 'o',
        'ù' | 'ú' | 'û' | 'ü' => 'u',
        'ý' | 'ÿ' => 'y',
        'ş' => 's',
        'ğ' => 'g',
        'ß' => 's',
        other => other,
    }
}

/// A username `useradd` takes and that can't be mistaken for an option or
/// a system account's name. The message is shown under the field.
pub fn check_username(u: &str) -> Result<()> {
    let ok = (1..=32).contains(&u.len())
        && u.starts_with(|c: char| c.is_ascii_lowercase())
        && u.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-');
    if !ok {
        return Err(
            "Use lowercase letters and digits for the username, starting with a letter.".into(),
        );
    }
    Ok(())
}

/// The name as `useradd -c` takes it: no colon (it ends the passwd field),
/// comma (it splits GECOS) or control characters. Removed, not refused.
pub fn clean_full_name(name: &str) -> String {
    let s: String = name
        .chars()
        .filter(|c| !c.is_control() && *c != ':' && *c != ',')
        .collect();
    s.trim().chars().take(100).collect()
}

/// Any password but an empty one. A newline would end `chpasswd`'s line.
pub fn check_password(p: &str) -> Result<()> {
    if p.is_empty() {
        return Err("Type a password.".into());
    }
    if p.contains(['\n', '\r', '\0']) {
        return Err("The password can't contain a line break.".into());
    }
    Ok(())
}

pub struct PasswdEntry {
    pub name: String,
    pub uid: u32,
    pub gid: u32,
    pub home: String,
}

pub fn passwd(root: &Path) -> Vec<PasswdEntry> {
    let text = std::fs::read_to_string(root.join("etc/passwd")).unwrap_or_default();
    text.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(':').collect();
            if f.len() < 7 {
                return None;
            }
            Some(PasswdEntry {
                name: f[0].to_owned(),
                uid: f[2].parse().ok()?,
                gid: f[3].parse().ok()?,
                home: f[5].to_owned(),
            })
        })
        .collect()
}

pub fn is_regular_uid(uid: u32) -> bool {
    (1000..60000).contains(&uid)
}

// ---------------------------------------------------------------- Wi-Fi

#[derive(Debug, Clone, PartialEq)]
pub struct Wifi {
    pub ssid: String,
    /// 1–3 bars.
    pub strength: i32,
    pub secure: bool,
    pub connected: bool,
}

/// Splits one line of `nmcli -t` output, where `:` separates fields and
/// `\:` and `\\` are a literal colon and backslash.
pub fn split_terse(line: &str) -> Vec<String> {
    let mut fields = vec![String::new()];
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(n) = chars.next() {
                    fields.last_mut().expect("never empty").push(n);
                }
            }
            ':' => fields.push(String::new()),
            c => fields.last_mut().expect("never empty").push(c),
        }
    }
    fields
}

pub fn bars(signal: i32) -> i32 {
    match signal {
        67.. => 3,
        34..=66 => 2,
        _ => 1,
    }
}

/// The network list from `nmcli -t -f IN-USE,SSID,SIGNAL,SECURITY device
/// wifi list`: hidden networks left out, one row per name (the strongest),
/// the connected one first, then by strength. At most `max` rows, to fit
/// the card.
pub fn parse_wifi_list(out: &str, max: usize) -> Vec<Wifi> {
    let mut list: Vec<(Wifi, i32)> = Vec::new();
    for line in out.lines() {
        let f = split_terse(line);
        if f.len() < 4 || f[1].is_empty() {
            continue;
        }
        let signal: i32 = f[2].trim().parse().unwrap_or(0);
        let security = f[3].trim();
        let w = Wifi {
            ssid: f[1].clone(),
            strength: bars(signal),
            secure: !(security.is_empty() || security == "--"),
            connected: f[0].trim() == "*",
        };
        match list.iter_mut().find(|(x, _)| x.ssid == w.ssid) {
            Some((x, s)) => {
                x.connected |= w.connected;
                if signal > *s {
                    *s = signal;
                    x.strength = w.strength;
                    x.secure = w.secure;
                }
            }
            None => list.push((w, signal)),
        }
    }
    list.sort_by(|(a, sa), (b, sb)| b.connected.cmp(&a.connected).then(sb.cmp(sa)));
    list.into_iter().take(max).map(|(w, _)| w).collect()
}

/// Whether `nmcli -t -f TYPE,STATE device` shows a connected cable.
pub fn parse_wired(out: &str) -> bool {
    out.lines().any(|l| {
        let f = split_terse(l);
        f.len() >= 2
            && f[0] == "ethernet"
            && f[1].starts_with("connected")
            && !f[1].contains("externally")
    })
}

/// Whether there's a Wi-Fi device ready to scan, from
/// `nmcli -t -f DEVICE,TYPE,STATE device`: Ok(its name), or Err(what to show
/// instead of a list).
pub fn wifi_readiness(devices: &str) -> std::result::Result<String, String> {
    let wifi = devices
        .lines()
        .map(split_terse)
        .find(|f| f.len() >= 3 && f[1] == "wifi");
    let Some(f) = wifi else {
        return Err("This computer's Wi-Fi didn't start. Plug in a cable, or skip for now.".into());
    };
    let (dev, state) = (f[0].as_str(), f[2].as_str());
    match state {
        "unavailable" => Err(format!(
            "Wi-Fi isn't ready ({dev} is unavailable). Plug in a cable, or skip for now."
        )),
        "unmanaged" => Err(format!(
            "Wi-Fi isn't set up on this computer ({dev} isn't managed). Plug in a cable, or skip for now."
        )),
        _ => Ok(dev.to_owned()),
    }
}

/// The first line of an `nmcli` error, without its "Error: " prefix.
pub fn first_line(stderr: &str) -> String {
    let l = stderr
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim();
    l.strip_prefix("Error: ")
        .unwrap_or(l)
        .trim_end_matches('.')
        .to_owned()
}

/// What to show when joining a network failed, from `nmcli`'s error.
pub fn wifi_error(ssid: &str, stderr: &str) -> String {
    let e = stderr.to_lowercase();
    if e.contains("secrets were required")
        || e.contains("psk: property is invalid")
        || e.contains("no secrets")
        || e.contains("802-1x")
    {
        "That password didn't work. Check it and try again.".into()
    } else if e.contains("no network with ssid") {
        format!("{ssid} is out of range now. Pick another network.")
    } else {
        format!("Couldn't join {ssid}. Try again, or skip for now.")
    }
}

// ---------------------------------------------------------------- helper

/// Where the helper works: `/` for real, or a test folder (commands logged).
pub struct Sys {
    pub root: PathBuf,
}

impl Sys {
    pub fn real(&self) -> bool {
        self.root == Path::new("/")
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }

    /// Runs a fixed program with a clean environment, feeding `stdin`; in a
    /// test folder, logs it (stdin shown as `<secret>`).
    fn command(&self, program: &str, args: &[&str], stdin: Option<&str>) -> Result<()> {
        if !self.real() {
            let mut line = format!("{program} {}", args.join(" "));
            if stdin.is_some() {
                line.push_str(" < <secret>");
            }
            let log = self.path("commands.log");
            let mut text = std::fs::read_to_string(&log).unwrap_or_default();
            text.push_str(&line);
            text.push('\n');
            return std::fs::write(&log, text).map_err(|e| e.to_string());
        }
        let mut child = Command::new(program)
            .args(args)
            .env_clear()
            .env("PATH", "/usr/bin:/usr/sbin")
            .env("LANG", "C")
            .stdin(if stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("{program}: {e}"))?;
        if let (Some(text), Some(mut pipe)) = (stdin, child.stdin.take()) {
            pipe.write_all(text.as_bytes())
                .map_err(|e| format!("{program}: {e}"))?;
        }
        let out = child
            .wait_with_output()
            .map_err(|e| format!("{program}: {e}"))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            let last: String = err.lines().last().unwrap_or("").chars().take(300).collect();
            return Err(format!("{program} failed: {last}"));
        }
        Ok(())
    }

    fn state(&self) -> Value {
        std::fs::read_to_string(self.path(STATE))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_else(|| json!({}))
    }

    fn save_state(&self, key: &str, value: Value) -> Result<()> {
        let mut state = self.state();
        state[key] = value;
        write_root_file(&self.path(STATE), &state.to_string())
    }

    pub fn done(&self) -> bool {
        self.path(MARKER).exists()
    }
}

/// A root-owned file, written whole (the folders are created if missing).
fn write_root_file(path: &Path, content: &str) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let tmp = path.with_extension("wx-new");
    std::fs::write(&tmp, content).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
}

/// Runs one helper action: `locale`, `account` or `finish`, with the JSON
/// the screens sent. Returns what to print, or the message to show.
pub fn helper(sys: &Sys, action: &str, input: &Value) -> Result<Value> {
    if sys.done() {
        return Err("Setup is already done.".into());
    }
    let s = |k: &str| {
        input
            .get(k)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned()
    };
    match action {
        "locale" => set_locale(sys, &s("locale"), &s("layout")),
        "account" => account(sys, &s("full_name"), &s("username"), &s("password")),
        "finish" => {
            let ids = |k: &str| -> Result<Vec<String>> {
                let list = input
                    .get(k)
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let ids: Vec<String> = list
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect();
                if ids.len() != list.len() || ids.iter().any(|i| !is_agent(i)) {
                    return Err(format!("{k} must name known agents"));
                }
                Ok(ids)
            };
            finish(sys, &ids("agents")?, &ids("sign_in")?)
        }
        other => Err(format!("{other:?} isn't a setup step")),
    }
}

fn set_locale(sys: &Sys, locale: &str, layout: &str) -> Result<Value> {
    if !LANGUAGES.iter().any(|l| l.2 == locale) {
        return Err(format!("{locale:?} isn't one of setup's languages"));
    }
    if !LAYOUTS.iter().any(|l| l.1 == layout) {
        return Err(format!("{layout:?} isn't one of setup's keyboard layouts"));
    }
    let lang = format!("LANG={locale}");
    sys.command("/usr/bin/localectl", &["set-locale", &lang], None)?;
    sys.command("/usr/bin/localectl", &["set-x11-keymap", layout], None)?;
    sys.save_state("locale", json!(locale))?;
    sys.save_state("layout", json!(layout))?;
    Ok(json!({ "locale": locale, "layout": layout }))
}

fn account(sys: &Sys, full_name: &str, username: &str, password: &str) -> Result<Value> {
    check_username(username)?;
    check_password(password)?;
    let name = clean_full_name(full_name);
    if name.is_empty() {
        return Err("Type your name.".into());
    }
    let users = passwd(&sys.root);
    let ours = sys.state()["user"].as_str().map(str::to_owned);
    if let Some(u) = users.iter().find(|u| u.name == username) {
        if ours.as_deref() != Some(username) {
            let msg = if is_regular_uid(u.uid) {
                "That username is taken."
            } else {
                "That name belongs to the system. Pick another username."
            };
            return Err(msg.into());
        }
        // Setup restarted after making this account: update it.
        sys.command("/usr/sbin/usermod", &["-c", &name, "--", username], None)?;
    } else {
        if let Some(other) = users.iter().find(|u| is_regular_uid(u.uid)) {
            return Err(format!(
                "This computer already has an account ({}).",
                other.name
            ));
        }
        sys.command(
            "/usr/sbin/useradd",
            &["-m", "-G", "wheel", "-c", &name, "--", username],
            None,
        )?;
        if !sys.real() {
            simulate_useradd(sys, username, &name)?;
        }
        sys.save_state("user", json!(username))?;
        add_keyboard(sys, username)?;
    }
    sys.command(
        "/usr/sbin/chpasswd",
        &[],
        Some(&format!("{username}:{password}\n")),
    )?;
    Ok(json!({ "user": username, "name": name }))
}

/// In a test folder, what `useradd -m` would have left: a passwd line and
/// a home with skel's files.
fn simulate_useradd(sys: &Sys, username: &str, name: &str) -> Result<()> {
    let passwd = sys.path("etc/passwd");
    let mut text = std::fs::read_to_string(&passwd).unwrap_or_default();
    text.push_str(&format!(
        "{username}:x:1000:1000:{name}:/home/{username}:/bin/bash\n"
    ));
    write_root_file(&passwd, &text)?;
    let home = sys.path(&format!("home/{username}"));
    copy_dir(&sys.path("etc/skel"), &home).map_err(|e| e.to_string())
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    let Ok(entries) = std::fs::read_dir(from) else {
        return Ok(());
    };
    for e in entries {
        let e = e?;
        let target = to.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_dir(&e.path(), &target)?;
        } else {
            std::fs::copy(e.path(), target)?;
        }
    }
    Ok(())
}

/// The user's Hyprland gets the layout picked on the first screen. Hyprland
/// doesn't read localed, so the line goes at the end of the user's config
/// (from skel). Nothing to do for US, Hyprland's default, or without one.
fn add_keyboard(sys: &Sys, username: &str) -> Result<()> {
    let layout = sys.state()["layout"].as_str().unwrap_or("us").to_owned();
    if layout == "us" || !LAYOUTS.iter().any(|l| l.1 == layout) {
        return Ok(());
    }
    let user = user_entry(sys, username)?;
    let Ok(dir) = open_home_dir(sys, &user, ".config/hypr", false) else {
        return Ok(());
    };
    let fd = match rustix::fs::openat(
        &dir,
        "hyprland.lua",
        OFlags::WRONLY | OFlags::APPEND | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT) => return Ok(()),
        Err(e) => return Err(format!("hyprland.lua: {e}")),
    };
    let line = format!(
        "\n-- Keyboard picked in the welcome setup.\nhl.config({{ input = {{ kb_layout = \"{layout}\" }} }})\n"
    );
    std::fs::File::from(fd)
        .write_all(line.as_bytes())
        .map_err(|e| format!("hyprland.lua: {e}"))
}

fn user_entry(sys: &Sys, username: &str) -> Result<PasswdEntry> {
    passwd(&sys.root)
        .into_iter()
        .find(|u| u.name == username && is_regular_uid(u.uid))
        .ok_or_else(|| format!("no account {username}"))
}

/// Opens `rel` inside the user's home one folder at a time, never through
/// a symlink; with `create`, makes missing folders, owned by the user.
fn open_home_dir(sys: &Sys, user: &PasswdEntry, rel: &str, create: bool) -> Result<OwnedFd> {
    let flags = OFlags::DIRECTORY | OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let home = user.home.trim_start_matches('/');
    if home.is_empty() || home.split('/').any(|p| p == "..") {
        return Err("bad home folder".into());
    }
    let mut fd = rustix::fs::open(&sys.root, flags, Mode::empty()).map_err(|e| e.to_string())?;
    for (i, part) in home
        .split('/')
        .chain(rel.split('/'))
        .filter(|p| !p.is_empty())
        .enumerate()
    {
        let in_home = i >= home.split('/').filter(|p| !p.is_empty()).count();
        fd = match rustix::fs::openat(&fd, part, flags, Mode::empty()) {
            Ok(next) => next,
            Err(rustix::io::Errno::NOENT) if create && in_home => {
                rustix::fs::mkdirat(&fd, part, Mode::from_raw_mode(0o755))
                    .map_err(|e| format!("{part}: {e}"))?;
                let next = rustix::fs::openat(&fd, part, flags, Mode::empty())
                    .map_err(|e| format!("{part}: {e}"))?;
                chown(sys, &next, user)?;
                next
            }
            Err(e) => return Err(format!("{rel}: {e}")),
        };
    }
    Ok(fd)
}

fn chown(sys: &Sys, fd: &OwnedFd, user: &PasswdEntry) -> Result<()> {
    if !sys.real() {
        return Ok(());
    }
    rustix::fs::fchown(
        fd,
        Some(rustix::fs::Uid::from_raw(user.uid)),
        Some(rustix::fs::Gid::from_raw(user.gid)),
    )
    .map_err(|e| e.to_string())
}

/// Writes `name` in a user-owned folder, through a new file and a rename.
fn put_user_file(
    sys: &Sys,
    dir: &OwnedFd,
    user: &PasswdEntry,
    name: &str,
    content: &str,
) -> Result<()> {
    let tmp = format!(".{name}.wx-new");
    let _ = rustix::fs::unlinkat(dir, tmp.as_str(), rustix::fs::AtFlags::empty());
    let fd = rustix::fs::openat(
        dir,
        tmp.as_str(),
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o644),
    )
    .map_err(|e| format!("{name}: {e}"))?;
    chown(sys, &fd, user)?;
    std::fs::File::from(fd)
        .write_all(content.as_bytes())
        .map_err(|e| format!("{name}: {e}"))?;
    rustix::fs::renameat(dir, tmp.as_str(), dir, name).map_err(|e| format!("{name}: {e}"))
}

fn finish(sys: &Sys, agents: &[String], sign_in: &[String]) -> Result<Value> {
    let username = sys.state()["user"]
        .as_str()
        .map(str::to_owned)
        .ok_or("Make your account first.")?;
    let user = user_entry(sys, &username)?;

    // The picks, for Settings and for the first login (sign-ins).
    let (with, without): (Vec<&String>, Vec<&String>) = agents
        .iter()
        .partition(|id| sys.path(&format!("{INSTALLERS}/{id}")).is_file());
    let record = json!({
        "picked": agents,
        "installing": with,
        "install_later": without,
        "sign_in": sign_in.iter().filter(|s| agents.contains(*s)).collect::<Vec<_>>(),
    });
    let dir = open_home_dir(sys, &user, ".config/wixzel", true)?;
    put_user_file(sys, &dir, &user, "agents.json", &format!("{record:#}\n"))?;

    // Installs run as the user in their own transient units, so they outlive
    // the setup session; the log is the user's.
    if !with.is_empty() {
        let cache = open_home_dir(sys, &user, ".cache/wixzel", true)?;
        put_user_file(sys, &cache, &user, "agent-install.log", "")?;
    }
    let log = format!("{}/.cache/wixzel/agent-install.log", user.home);
    for id in &with {
        let unit = format!("--unit=wixzel-agent-install-{id}");
        let uid = format!("--uid={}", user.uid);
        let gid = format!("--gid={}", user.gid);
        let home = format!("--setenv=HOME={}", user.home);
        let name = format!("--setenv=USER={username}");
        let out = format!("--property=StandardOutput=append:{log}");
        let err = format!("--property=StandardError=append:{log}");
        let script = format!("/{INSTALLERS}/{id}");
        sys.command(
            "/usr/bin/systemd-run",
            &[
                "--no-block",
                "--collect",
                &unit,
                &uid,
                &gid,
                &home,
                &name,
                "--setenv=PATH=/usr/local/bin:/usr/bin",
                &out,
                &err,
                "/bin/sh",
                &script,
            ],
            None,
        )?;
    }

    // Ready → desktop: tty1 logs the new user in once, this boot only.
    write_root_file(&sys.path(AUTOLOGIN_ONCE), "")?;
    write_root_file(&sys.path(AUTOLOGIN), &autologin_conf(&username))?;
    sys.command("/usr/bin/systemctl", &["daemon-reload"], None)?;
    write_root_file(&sys.path(MARKER), "")?;
    Ok(record)
}

/// tty1's login for the boot setup finishes on: the new user, once (while
/// the ticket is there), then the usual login.
fn autologin_conf(username: &str) -> String {
    let once = format!("/{AUTOLOGIN_ONCE}");
    format!(
        "# Written by the welcome setup: this boot only (in /run), log {username} in on tty1 once.\n\
         [Service]\n\
         ExecStart=\n\
         ExecStart=-/usr/bin/sh -c 'if rm {once} 2>/dev/null; then exec /usr/sbin/agetty --autologin {username} --noclear - ${{TERM}}; fi; exec /usr/sbin/agetty --noclear - ${{TERM}}'\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(label: &str) -> Sys {
        let root = std::env::temp_dir().join(format!("wx-welcome-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("etc/skel/.config/hypr")).unwrap();
        std::fs::write(root.join("etc/skel/.config/hypr/hyprland.lua"), "-- skel\n").unwrap();
        std::fs::write(root.join("etc/passwd"), "root:x:0:0:root:/root:/bin/bash\nsshd:x:74:74::/usr/share/empty.sshd:/usr/sbin/nologin\nwx-welcome:x:980:980::/var/lib/wx-welcome:/usr/sbin/nologin\n").unwrap();
        Sys { root }
    }

    fn log(sys: &Sys) -> String {
        std::fs::read_to_string(sys.root.join("commands.log")).unwrap_or_default()
    }

    fn make(sys: &Sys, user: &str, pw: &str) -> Result<Value> {
        helper(
            sys,
            "account",
            &json!({ "full_name": "Alex Morgan", "username": user, "password": pw }),
        )
    }

    #[test]
    fn wifi_readiness_names_the_problem() {
        assert_eq!(
            wifi_readiness("wld0:wifi:disconnected\nlo:loopback:connected (externally)\n"),
            Ok("wld0".into())
        );
        assert_eq!(wifi_readiness("wld0:wifi:connected\n"), Ok("wld0".into()));
        let e = wifi_readiness("wld0:wifi:unavailable\n").unwrap_err();
        assert!(e.contains("wld0 is unavailable"), "{e}");
        assert!(
            wifi_readiness("wld0:wifi:unmanaged\n")
                .unwrap_err()
                .contains("isn't managed")
        );
        assert!(
            wifi_readiness("eth0:ethernet:connected\n")
                .unwrap_err()
                .contains("didn't start")
        );
        assert!(wifi_readiness("").is_err());
        assert_eq!(
            first_line("Error: NetworkManager is not running.\n"),
            "NetworkManager is not running"
        );
    }

    #[test]
    fn usernames_come_from_the_name() {
        assert_eq!(derive_username("Alex Morgan"), "alex");
        assert_eq!(derive_username("  José María"), "jose");
        assert_eq!(derive_username("Çağrı"), "cagri");
        assert_eq!(derive_username("42 Bob"), "");
        assert_eq!(derive_username("R2D2"), "r2d2");
        assert_eq!(derive_username("王"), "");
        assert_eq!(derive_username(&"a".repeat(50)).len(), 32);
        for good in ["alex", "a", "dev-1", "x_y"] {
            check_username(good).unwrap();
        }
        for bad in ["", "Alex", "1abc", "-r", "a b", "a:b", "ü", &"a".repeat(33)] {
            assert!(check_username(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn no_password_rules() {
        for ok in ["1", "a", "password", "correct horse", "pa:ss", "ü"] {
            check_password(ok).unwrap();
        }
        assert!(check_password("").is_err());
        assert!(check_password("a\nroot:x").is_err());
        assert_eq!(clean_full_name("  Alex: Morgan,\n "), "Alex Morgan");
    }

    #[test]
    fn nmcli_output_becomes_the_network_list() {
        let out = "\
 :Home-5G:82:WPA2
 :Home:55:WPA2 WPA3
*:Cafe\\: Guest:30:
 ::90:WPA2
 :Home:70:WPA2
 :Lab\\\\1:10:--
";
        let list = parse_wifi_list(out, 6);
        let names: Vec<&str> = list.iter().map(|w| w.ssid.as_str()).collect();
        assert_eq!(names, ["Cafe: Guest", "Home-5G", "Home", "Lab\\1"]);
        assert!(list[0].connected && !list[0].secure && list[0].strength == 1);
        assert_eq!(
            (list[2].strength, list[2].secure),
            (3, true),
            "the strongest Home wins"
        );
        assert!(!list[3].secure, "-- is open");
        assert_eq!(parse_wifi_list(out, 2).len(), 2);
        assert!(parse_wired("ethernet:connected\nwifi:disconnected\n"));
        assert!(!parse_wired(
            "ethernet:unavailable\nwifi:connected\nloopback:connected (externally)\n"
        ));
        assert!(!parse_wired(
            "ethernet:connecting (getting IP configuration)\n"
        ));
        assert!(
            wifi_error(
                "Home",
                "Error: Connection activation failed: Secrets were required, but not provided."
            )
            .contains("password")
        );
        assert!(
            wifi_error("Home", "Error: No network with SSID 'Home' found.")
                .contains("out of range")
        );
        assert!(wifi_error("Home", "Error: something else").contains("Couldn't join Home"));
    }

    #[test]
    fn locale_takes_only_the_listed_choices() {
        let sys = temp_root("locale");
        helper(
            &sys,
            "locale",
            &json!({ "locale": "en_GB.UTF-8", "layout": "gb" }),
        )
        .unwrap();
        assert_eq!(
            log(&sys),
            "/usr/bin/localectl set-locale LANG=en_GB.UTF-8\n/usr/bin/localectl set-x11-keymap gb\n"
        );
        for bad in [
            json!({ "locale": "en_GB.UTF-8; rm -rf /", "layout": "gb" }),
            json!({ "locale": "xx_XX.UTF-8", "layout": "gb" }),
            json!({ "locale": "en_GB.UTF-8", "layout": "-h" }),
            json!({}),
        ] {
            assert!(helper(&sys, "locale", &bad).is_err(), "{bad}");
        }
        assert!(helper(&sys, "shell", &json!({})).is_err());
    }

    #[test]
    fn the_account_is_made_once_with_its_keyboard() {
        let sys = temp_root("account");
        helper(
            &sys,
            "locale",
            &json!({ "locale": "de_DE.UTF-8", "layout": "de" }),
        )
        .unwrap();
        for taken in ["root", "sshd", "wx-welcome"] {
            assert!(make(&sys, taken, "x").is_err(), "{taken}");
        }
        assert!(make(&sys, "alex", "").is_err());
        make(&sys, "alex", "1").unwrap();
        let l = log(&sys);
        assert!(
            l.contains("/usr/sbin/useradd -m -G wheel -c Alex Morgan -- alex\n"),
            "{l}"
        );
        assert!(
            l.ends_with("/usr/sbin/chpasswd  < <secret>\n"),
            "the password goes on stdin, never in argv: {l}"
        );
        assert!(!l.contains(":1"), "{l}");
        let hypr =
            std::fs::read_to_string(sys.root.join("home/alex/.config/hypr/hyprland.lua")).unwrap();
        assert!(
            hypr.starts_with("-- skel\n")
                && hypr.ends_with("hl.config({ input = { kb_layout = \"de\" } })\n"),
            "{hypr}"
        );

        // Setup restarted: the same username updates it; another is refused.
        make(&sys, "alex", "2").unwrap();
        assert!(log(&sys).contains("/usr/sbin/usermod -c Alex Morgan -- alex\n"));
        assert_eq!(
            std::fs::read_to_string(sys.root.join("home/alex/.config/hypr/hyprland.lua")).unwrap(),
            hypr,
            "the keyboard line is added once"
        );
        assert!(
            make(&sys, "other", "x")
                .unwrap_err()
                .contains("already has an account")
        );
    }

    #[test]
    fn finish_saves_agents_installs_and_hands_over_once() {
        let sys = temp_root("finish");
        assert!(
            helper(&sys, "finish", &json!({ "agents": [], "sign_in": [] })).is_err(),
            "no account yet"
        );
        make(&sys, "alex", "pw").unwrap();
        std::fs::create_dir_all(sys.root.join(INSTALLERS)).unwrap();
        std::fs::write(sys.root.join(INSTALLERS).join("claude-code"), "#!/bin/sh\n").unwrap();
        assert!(
            helper(
                &sys,
                "finish",
                &json!({ "agents": ["claude-code", "../../bin/sh"], "sign_in": [] })
            )
            .is_err()
        );
        assert!(
            helper(
                &sys,
                "finish",
                &json!({ "agents": "claude-code" , "sign_in": [] })
            )
            .is_ok(),
            "a non-list is no agents"
        );
        // That run finished setup; start again for the real check.
        std::fs::remove_file(sys.root.join(MARKER)).unwrap();

        let r = helper(
            &sys,
            "finish",
            &json!({ "agents": ["claude-code", "codex"], "sign_in": ["codex", "opencode"] }),
        )
        .unwrap();
        assert_eq!(r["installing"], json!(["claude-code"]));
        assert_eq!(r["install_later"], json!(["codex"]));
        assert_eq!(r["sign_in"], json!(["codex"]), "only picked agents sign in");
        let saved: Value = serde_json::from_str(
            &std::fs::read_to_string(sys.root.join("home/alex/.config/wixzel/agents.json"))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(saved, r);
        let l = log(&sys);
        assert!(l.contains("/usr/bin/systemd-run --no-block --collect --unit=wixzel-agent-install-claude-code --uid=1000 --gid=1000 --setenv=HOME=/home/alex"), "{l}");
        assert!(
            l.contains("/bin/sh /usr/libexec/wixzel/agent-install/claude-code\n"),
            "{l}"
        );
        assert!(!l.contains("install-codex"), "{l}");
        assert!(
            sys.root
                .join("home/alex/.cache/wixzel/agent-install.log")
                .exists()
        );
        let conf = std::fs::read_to_string(sys.root.join(AUTOLOGIN)).unwrap();
        assert!(conf.contains("--autologin alex "), "{conf}");
        // Once: the login takes the ticket, and without it it's the usual one.
        assert!(sys.root.join(AUTOLOGIN_ONCE).exists());
        assert!(conf.contains("if rm /run/wixzel/autologin-once 2>/dev/null; then exec /usr/sbin/agetty --autologin alex "), "{conf}");
        assert!(
            conf.contains("fi; exec /usr/sbin/agetty --noclear - ${TERM}'"),
            "{conf}"
        );
        assert!(sys.done());

        // Once done, the helper (and so the sudo rule) does nothing.
        for (action, input) in [
            ("locale", json!({ "locale": "en_US.UTF-8", "layout": "us" })),
            (
                "account",
                json!({ "full_name": "X", "username": "x", "password": "x" }),
            ),
            ("finish", json!({ "agents": [], "sign_in": [] })),
        ] {
            assert_eq!(
                helper(&sys, action, &input).unwrap_err(),
                "Setup is already done."
            );
        }
    }

    #[test]
    fn a_symlinked_home_folder_cant_redirect_a_write() {
        let sys = temp_root("symlink");
        make(&sys, "alex", "pw").unwrap();
        // ~/.config/wixzel pointing at a root-owned folder.
        std::fs::create_dir_all(sys.root.join("etc/sudoers.d")).unwrap();
        std::os::unix::fs::symlink(
            sys.root.join("etc/sudoers.d"),
            sys.root.join("home/alex/.config/wixzel"),
        )
        .unwrap();
        assert!(helper(&sys, "finish", &json!({ "agents": [], "sign_in": [] })).is_err());
        assert!(
            std::fs::read_dir(sys.root.join("etc/sudoers.d"))
                .unwrap()
                .next()
                .is_none()
        );
        assert!(!sys.done());
    }

    #[test]
    fn the_tables_match_the_approved_screens() {
        // ui/welcome/welcome.slint's preview data, which the program replaces.
        let slint = include_str!("../../../ui/welcome/welcome.slint");
        for (name, native, _) in LANGUAGES {
            assert!(
                slint.contains(&format!("{{ name: \"{name}\", native: \"{native}\" }}")),
                "{name}"
            );
        }
        for (name, _) in LAYOUTS {
            assert!(slint.contains(&format!("\"{name}\"")), "{name}");
        }
        for a in AGENTS {
            assert!(
                slint.contains(&format!(
                    "id: \"{}\", name: \"{}\", vendor: \"{}\", about: \"{}\", selected: {}",
                    a.id, a.name, a.vendor, a.about, a.default
                )),
                "{}",
                a.id
            );
        }
    }
}
