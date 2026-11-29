//! The installed apps, read from their freedesktop `.desktop` entries
//! (Desktop Entry Specification 1.5), for Home's All apps, Home's search and
//! the ask bar. Terminal (foot) comes first under our own name; every other
//! app is listed by its name, A to Z, and drawn with a Wixzel glyph picked
//! from its categories (the shell has no SVG or PNG icon loading, and the
//! glyphs keep every app in the Wixzel look).
//!
//! Launching never goes through a shell: `Exec` is split into arguments by
//! the spec's quoting rules, field codes are dropped, and the program runs
//! directly (in foot for `Terminal=true` apps).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// One app the user can open.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct App {
    /// The desktop file ID, e.g. `chromium-browser.desktop`.
    pub id: String,
    pub name: String,
    /// The program and its arguments.
    pub argv: Vec<String>,
    /// Which Wixzel glyph to draw (see `glyph_for`) when the app has no
    /// icon of its own to show.
    pub glyph: &'static str,
    /// Its `Icon=`: a third-party app shows this, its own icon (see
    /// `app_icons`); Wixzel's apps keep the glyph.
    pub icon: Option<String>,
    pub terminal: bool,
    /// `StartupWMClass`: the window app ID it opens with, when that isn't
    /// its desktop file ID.
    pub wm_class: Option<String>,
    /// `SingleMainWindow` (or the older `X-GNOME-SingleWindow`): the app has
    /// one window, so starting it while it runs brings that window forward.
    /// Apps without it (browsers, Files) decide for themselves: starting
    /// them again usually opens another window.
    pub single_window: bool,
    /// The field code its `Exec` takes files with (ADR-0018, files dropped
    /// on it in the dock): 'f' one file, 'F' several, 'u' and 'U' the same
    /// as URLs; None when it takes none.
    pub file_arg: Option<char>,
}

impl App {
    /// Terminal: foot, under the name people know.
    fn terminal() -> App {
        App {
            id: "foot.desktop".into(),
            name: "Terminal".into(),
            argv: vec!["foot".into()],
            glyph: "terminal",
            icon: None,
            terminal: false,
            wm_class: None,
            single_window: false,
            file_arg: None,
        }
    }

    /// Whether a window with this Wayland app ID is this app's: its
    /// desktop file ID, its StartupWMClass or its program's name, ignoring
    /// case.
    pub(crate) fn owns(&self, app_id: &str) -> bool {
        let a = app_id.trim().to_lowercase();
        if a.is_empty() {
            return false;
        }
        let stem = self.id.trim_end_matches(".desktop").to_lowercase();
        let prog = self
            .argv
            .first()
            .and_then(|p| Path::new(p).file_name())
            .map(|p| p.to_string_lossy().to_lowercase());
        stem == a
            || self
                .wm_class
                .as_ref()
                .is_some_and(|c| c.to_lowercase() == a)
            || prog.is_some_and(|p| p == a)
    }

    /// Draw it as an ink tile, like Terminal (the Icons set's rule).
    pub(crate) fn ink(&self) -> bool {
        self.glyph == "terminal"
    }

    /// Start it, detached. A one-window app that's already running is
    /// brought forward instead (and back from minimised).
    pub(crate) fn launch(&self) {
        if self.single_window && self.focus_running() {
            return;
        }
        let Some((prog, rest)) = self.argv.split_first() else {
            return;
        };
        let rest: Vec<&str> = rest.iter().map(String::as_str).collect();
        if self.terminal {
            let mut args = vec!["-e", prog.as_str()];
            args.extend(rest);
            crate::spawn_args("foot", &args);
        } else {
            crate::spawn_args(prog, &rest);
        }
    }
}

impl App {
    /// Focuses this app's window, if Hyprland has one; true if it did.
    fn focus_running(&self) -> bool {
        let Ok(out) = std::process::Command::new("hyprctl")
            .args(["clients", "-j"])
            .output()
        else {
            return false;
        };
        let Some(address) = window_of(self, &String::from_utf8_lossy(&out.stdout)) else {
            return false;
        };
        let to = format!(r#"hl.dsp.focus({{ window = "address:{address}" }})"#);
        crate::spawn_args("hyprctl", &["dispatch", &to]);
        true
    }
}

/// The address of `app`'s first window in `hyprctl clients -j`.
fn window_of(app: &App, clients: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(clients).ok()?;
    v.as_array()?.iter().find_map(|c| {
        let class = c["class"].as_str().or_else(|| c["initialClass"].as_str())?;
        let address = c["address"].as_str()?;
        (app.owns(class) && address.starts_with("0x")).then(|| address.to_string())
    })
}

/// Pinned in Home and the dock when installed, by desktop file ID (names
/// are translated): Terminal, Files, Settings and Chromium (Aqeel,
/// 2026-11-28), and the Store (2026-11-29, m4-store.md). Each pin lists the IDs it goes by, first found wins:
/// Fedora names Chromium chromium-browser, others chromium.
pub(crate) const PINNED: &[&[&str]] = &[
    &["foot.desktop"],
    &["org.wixzel.Files.desktop"],
    &["wixzel-settings.desktop"],
    &["chromium-browser.desktop", "chromium.desktop"],
    &["wixzel-store.desktop"],
];

/// The pinned apps that are installed, in the order of pins.json
/// (crate::pins; PINNED until it's changed).
pub(crate) fn pinned(installed: &[App]) -> Vec<App> {
    pinned_from(&crate::pins::load(&crate::pins::path()), installed)
}

/// The installed apps among `pins`, in that order; a pin that isn't
/// installed doesn't show. A pin from PINNED also finds the app under its
/// other IDs (chromium-browser or chromium).
pub(crate) fn pinned_from(pins: &[String], installed: &[App]) -> Vec<App> {
    let mut out: Vec<App> = Vec::new();
    for id in pins {
        let group: Vec<&str> = PINNED
            .iter()
            .find(|g| g.contains(&id.as_str()))
            .map_or_else(|| vec![id.as_str()], |g| g.to_vec());
        let found = group
            .iter()
            .find_map(|g| installed.iter().find(|a| a.id == *g));
        if let Some(a) = found
            && !out.iter().any(|o| o.id == a.id)
        {
            out.push(a.clone());
        }
    }
    out
}

/// The pin ID an app is listed under in pins.json: its PINNED name when it
/// has one (so the file reads the same on every distribution), else its own.
pub(crate) fn pin_id(app: &App) -> String {
    PINNED
        .iter()
        .find(|g| g.contains(&app.id.as_str()))
        .and_then(|g| g.first())
        .map_or_else(|| app.id.clone(), |s| s.to_string())
}

/// One app in the dock.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DockEntry {
    pub app: App,
    /// The window app ID it stands for when it isn't an installed app.
    pub window_id: Option<String>,
    pub running: bool,
    pub focused: bool,
}

/// What a window groups under in the dock: an agent session's window
/// (`wixzel-session-<agent>-<n>`, crates/wx/src/session.rs) under its
/// agent, so one agent's sessions share one icon; any other window under its
/// own app ID.
pub(crate) fn group_id(app_id: &str) -> String {
    if let Some(name) = app_id.strip_prefix("wixzel-session-")
        && let Some((agent, n)) = name.rsplit_once('-')
        && !agent.is_empty()
        && !n.is_empty()
        && n.bytes().all(|b| b.is_ascii_digit())
    {
        return format!("wixzel-session-{agent}");
    }
    app_id.to_owned()
}

/// The dock's apps: the pinned ones, then every other open app once, in
/// the order its first window opened. A window no installed app owns still
/// shows, under its title.
pub(crate) fn dock_entries(
    pinned: &[App],
    installed: &[App],
    wins: &[crate::windows::Win],
) -> Vec<DockEntry> {
    let mut out: Vec<DockEntry> = pinned
        .iter()
        .map(|a| DockEntry {
            app: a.clone(),
            window_id: None,
            running: wins.iter().any(|w| a.owns(&w.app_id)),
            focused: wins.iter().any(|w| w.activated && a.owns(&w.app_id)),
        })
        .collect();
    for w in wins {
        let group = group_id(&w.app_id);
        let has = |e: &DockEntry| match &e.window_id {
            Some(id) => *id == group,
            None => e.app.owns(&w.app_id),
        };
        if let Some(e) = out.iter_mut().find(|e| has(e)) {
            e.running = true;
            e.focused |= w.activated;
            continue;
        }
        let (app, owned) = for_window(installed, &w.app_id, &w.title);
        out.push(DockEntry {
            app,
            window_id: (!owned).then(|| group.clone()),
            running: true,
            focused: w.activated,
        });
    }
    out
}

/// The app a window belongs to, and whether it's an installed one; else one
/// made up from the window (named by its title, its icon by its app ID).
pub(crate) fn for_window(installed: &[App], app_id: &str, title: &str) -> (App, bool) {
    match installed.iter().find(|a| a.owns(app_id)) {
        Some(a) => (a.clone(), true),
        None => (
            App {
                id: app_id.to_string(),
                name: if title.is_empty() {
                    app_id.to_string()
                } else {
                    title.to_string()
                },
                argv: Vec::new(),
                glyph: "app",
                // A window's app ID is often its icon's name too.
                icon: Some(app_id.to_string()),
                terminal: false,
                wm_class: None,
                single_window: false,
                file_arg: None,
            },
            false,
        ),
    }
}

/// Open a folder in the file manager (the first installed app in the
/// FileManager category, Files in the image), or in Terminal when there's
/// none.
pub(crate) fn open_folder(p: &Path) {
    let dir = p.display().to_string();
    match installed()
        .into_iter()
        .find(|a| a.glyph == "folder" && !a.argv.is_empty())
    {
        Some(fm) => {
            let (prog, rest) = fm.argv.split_first().expect("argv isn't empty");
            let mut args: Vec<&str> = rest.iter().map(String::as_str).collect();
            args.push(&dir);
            crate::spawn_args(prog, &args);
        }
        None => crate::spawn_args("foot", &["--working-directory", &dir]),
    }
}

/// Every installed app: Terminal, then the rest by name.
pub(crate) fn installed() -> Vec<App> {
    let lang = std::env::var("LC_ALL")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| std::env::var("LANG").ok())
        .unwrap_or_default();
    let desktops: Vec<String> = std::env::var("XDG_CURRENT_DESKTOP")
        .unwrap_or_default()
        .split(':')
        .map(|s| s.to_lowercase())
        .collect();
    collect(&data_dirs(), &lang, &desktops)
}

/// Apps whose name contains `q` (case-insensitive), in list order.
pub(crate) fn matching(apps: &[App], q: &str) -> Vec<App> {
    let q = q.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    apps.iter()
        .filter(|a| a.name.to_lowercase().contains(&q))
        .cloned()
        .collect()
}

/// `$XDG_DATA_HOME/applications` first (the user's own entries win), then
/// each of `$XDG_DATA_DIRS`, then Flatpak's exports if those didn't have them.
fn data_dirs() -> Vec<PathBuf> {
    let home = std::env::var("HOME").unwrap_or_default();
    let user = std::env::var("XDG_DATA_HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("{home}/.local/share"));
    let sys = std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let mut dirs: Vec<PathBuf> = std::iter::once(user.as_str())
        .chain(sys.split(':'))
        .filter(|d| !d.is_empty())
        .map(|d| Path::new(d).join("applications"))
        .collect();
    // Flatpak's apps (Flathub, architecture §4.13), even when the session's
    // XDG_DATA_DIRS wasn't given them.
    for d in [
        format!("{home}/.local/share/flatpak/exports/share/applications"),
        "/var/lib/flatpak/exports/share/applications".to_string(),
    ] {
        let d = PathBuf::from(d);
        if !dirs.contains(&d) {
            dirs.push(d);
        }
    }
    dirs
}

fn collect(dirs: &[PathBuf], lang: &str, desktops: &[String]) -> Vec<App> {
    // The first entry for an ID wins, even a hidden one (that's how a user
    // hides a system app).
    let mut seen: HashMap<String, Option<App>> = HashMap::new();
    for dir in dirs {
        let mut files = Vec::new();
        walk(dir, dir, &mut files, 0);
        for (id, path) in files {
            if seen.contains_key(&id) {
                continue;
            }
            // Entries are small; skip anything that isn't.
            let ok = std::fs::metadata(&path).is_ok_and(|m| m.len() < 256 * 1024);
            let text = if ok {
                std::fs::read_to_string(&path).ok()
            } else {
                None
            };
            let app = text.and_then(|t| parse(&t, &id, lang, desktops));
            seen.insert(id, app);
        }
    }
    let mut apps: Vec<App> = seen
        .into_values()
        .flatten()
        // foot's own entries (foot, footclient, foot-server): it's Terminal.
        .filter(|a| !a.id.starts_with("foot"))
        .collect();
    apps.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then(a.id.cmp(&b.id))
    });
    apps.insert(0, App::terminal());
    apps
}

/// The `.desktop` files under `dir`, with their desktop file IDs
/// (subfolders join with '-', as the spec says).
fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>, depth: u32) {
    if depth > 3 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            walk(root, &p, out, depth + 1);
        } else if p.extension().is_some_and(|e| e == "desktop")
            && let Ok(rel) = p.strip_prefix(root)
        {
            let id = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("-");
            out.push((id, p));
        }
    }
}

/// One entry, or None when it isn't an app to list.
pub(crate) fn parse(text: &str, id: &str, lang: &str, desktops: &[String]) -> Option<App> {
    let mut keys: HashMap<&str, &str> = HashMap::new();
    let mut in_entry = false;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            keys.entry(k.trim()).or_insert(v.trim());
        }
    }
    let yes = |k: &str| keys.get(k).is_some_and(|v| *v == "true");
    if keys.get("Type") != Some(&"Application") || yes("NoDisplay") || yes("Hidden") {
        return None;
    }
    let list = |k: &str| -> Option<Vec<String>> {
        keys.get(k).map(|v| {
            v.split(';')
                .filter(|s| !s.is_empty())
                .map(|s| s.to_lowercase())
                .collect()
        })
    };
    if let Some(only) = list("OnlyShowIn")
        && !only.iter().any(|d| desktops.contains(d))
    {
        return None;
    }
    if let Some(not) = list("NotShowIn")
        && not.iter().any(|d| desktops.contains(d))
    {
        return None;
    }
    let name = localized(&keys, "Name", lang).map(unescape)?;
    if name.trim().is_empty() {
        return None;
    }
    let argv = split_exec(&unescape(keys.get("Exec")?));
    if argv.is_empty() {
        return None;
    }
    // TryExec: hide an app whose program is gone.
    if let Some(t) = keys.get("TryExec") {
        let t = unescape(t);
        if !runnable(&t) {
            return None;
        }
    }
    let cats = list("Categories").unwrap_or_default();
    Some(App {
        id: id.into(),
        name: name.trim().into(),
        argv,
        glyph: glyph_for(&cats),
        icon: keys
            .get("Icon")
            .map(|v| unescape(v))
            .filter(|v| !v.is_empty()),
        terminal: yes("Terminal"),
        wm_class: keys.get("StartupWMClass").map(|v| unescape(v)),
        single_window: yes("SingleMainWindow") || yes("X-GNOME-SingleWindow"),
        file_arg: keys.get("Exec").and_then(|e| file_code(e)),
    })
}

/// `Name[ll_CC]`, then `Name[ll]`, then `Name` (encoding and modifiers in
/// the locale are ignored).
fn localized<'a>(keys: &HashMap<&str, &'a str>, key: &str, lang: &str) -> Option<&'a str> {
    let base = lang.split(['.', '@']).next().unwrap_or("");
    let short = base.split('_').next().unwrap_or("");
    [base, short]
        .iter()
        .filter(|l| !l.is_empty() && **l != "C" && **l != "POSIX")
        .find_map(|l| keys.get(format!("{key}[{l}]").as_str()).copied())
        .or_else(|| keys.get(key).copied())
}

/// A string value's escapes: \s \n \t \r \\.
fn unescape(v: &str) -> String {
    let mut out = String::new();
    let mut it = v.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('s') => out.push(' '),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some(o) => out.push(o),
            None => out.push('\\'),
        }
    }
    out
}

/// `Exec` into arguments: spaces separate, double quotes group (inside
/// them a backslash escapes " ` $ \), and field codes (%f %U …) are
/// dropped since nothing is being opened with the app; %% is a '%'.
pub(crate) fn split_exec(exec: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut has = false;
    let mut quoted = false;
    let mut it = exec.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '"' => {
                quoted = !quoted;
                has = true;
            }
            '\\' if quoted => {
                if let Some(n) = it.next() {
                    cur.push(n);
                }
            }
            ' ' | '\t' if !quoted => {
                if has {
                    args.push(std::mem::take(&mut cur));
                    has = false;
                }
            }
            // "%%" is a percent sign; any other field code is dropped.
            '%' => {
                if it.next() == Some('%') {
                    cur.push('%');
                    has = true;
                }
            }
            _ => {
                cur.push(c);
                has = true;
            }
        }
    }
    if has {
        args.push(cur);
    }
    args
}

/// The first file field code in an `Exec` (%f %F %u %U), if any.
fn file_code(exec: &str) -> Option<char> {
    let mut it = exec.chars();
    while let Some(c) = it.next() {
        if c == '%' {
            match it.next() {
                Some(k @ ('f' | 'F' | 'u' | 'U')) => return Some(k),
                _ => continue,
            }
        }
    }
    None
}

/// The arguments to open `paths` with an app that takes files as `code`:
/// one file for %f and %u (the rest are left out), all of them for %F and
/// %U; URLs as `file://` URIs. None when it takes no files.
pub(crate) fn file_args(code: Option<char>, paths: &[PathBuf]) -> Option<Vec<String>> {
    let as_url = |p: &PathBuf| wx_platform::data::file_uri(p);
    let as_path = |p: &PathBuf| p.to_string_lossy().into_owned();
    match code? {
        'f' => paths.first().map(|p| vec![as_path(p)]),
        'u' => paths.first().map(|p| vec![as_url(p)]),
        'F' => Some(paths.iter().map(as_path).collect()),
        'U' => Some(paths.iter().map(as_url).collect()),
        _ => None,
    }
}

impl App {
    /// Open `paths` with this app (files dropped on it in the dock). An app
    /// whose entry takes no files is started with them anyway: most take
    /// paths as arguments. Terminal opens in the first one's folder.
    pub(crate) fn open_with(&self, paths: &[PathBuf]) {
        if paths.is_empty() {
            return self.launch();
        }
        if self.id == "foot.desktop" {
            let first = &paths[0];
            let dir = if first.is_dir() {
                first.clone()
            } else {
                first.parent().map(Path::to_path_buf).unwrap_or_default()
            };
            let dir = dir.display().to_string();
            return crate::spawn_args("foot", &["--working-directory", &dir]);
        }
        let files = file_args(self.file_arg, paths)
            .unwrap_or_else(|| paths.iter().map(|p| p.display().to_string()).collect());
        let Some((prog, rest)) = self.argv.split_first() else {
            return;
        };
        let mut args: Vec<&str> = Vec::new();
        if self.terminal {
            args.extend(["-e", prog.as_str()]);
        }
        args.extend(rest.iter().map(String::as_str));
        args.extend(files.iter().map(String::as_str));
        if self.terminal {
            crate::spawn_args("foot", &args);
        } else {
            crate::spawn_args(prog, &args);
        }
    }
}

/// An absolute program that exists, or a name found on $PATH.
fn runnable(prog: &str) -> bool {
    if prog.contains('/') {
        return Path::new(prog).is_file();
    }
    std::env::var("PATH")
        .unwrap_or_else(|_| "/usr/local/bin:/usr/bin:/bin".into())
        .split(':')
        .any(|d| Path::new(d).join(prog).is_file())
}

/// The Wixzel glyph for an app's freedesktop categories, most specific
/// first.
pub(crate) fn glyph_for(cats: &[String]) -> &'static str {
    const ORDER: &[(&str, &str)] = &[
        ("packagemanager", "store"),
        ("terminalemulator", "terminal"),
        ("filemanager", "folder"),
        ("webbrowser", "globe"),
        ("settings", "gear"),
        ("desktopsettings", "gear"),
        ("texteditor", "note"),
        ("calculator", "calculator"),
        ("calendar", "calendar"),
        ("email", "chat"),
        ("chat", "chat"),
        ("instantmessaging", "chat"),
        ("photography", "image"),
        ("viewer", "image"),
        ("graphics", "image"),
        ("music", "music"),
        ("audio", "music"),
        ("video", "play"),
        ("audiovideo", "play"),
        ("monitor", "pulse"),
        ("development", "command"),
        ("office", "document"),
        ("system", "cpu"),
    ];
    ORDER
        .iter()
        .find(|(c, _)| cats.iter().any(|x| x == c))
        .map_or("app", |(_, g)| g)
}

/// What to draw for an app: its own icon (`true`) when it's a third-party
/// app with one, else its Wixzel glyph (`false`, drawn tinted on a tile).
/// `size` is the logical size the own icon is drawn at (its Image's width
/// in the .slint), so it can be scaled to exactly the pixels it takes.
pub(crate) fn image(icons: &crate::Icons<'_>, a: &App, size: u32) -> (slint::Image, bool) {
    a.icon
        .as_deref()
        .filter(|n| !crate::app_icons::is_wixzel(n))
        .and_then(|n| crate::app_icons::named(n, size))
        .or_else(|| drawn(icons, a.glyph))
        .map_or_else(|| (glyph(icons, a.glyph), false), |img| (img, true))
}

/// Frost's drawn icon for our own apps (ADR-0016): shown in colour, no tile.
/// None for a glyph that has no drawn icon yet.
pub(crate) fn drawn(icons: &crate::Icons<'_>, g: &str) -> Option<slint::Image> {
    Some(match g {
        "terminal" => icons.get_app_terminal(),
        "folder" => icons.get_app_files(),
        "globe" => icons.get_app_web(),
        "gear" => icons.get_app_settings(),
        "store" => icons.get_app_store(),
        "note" => icons.get_app_notes(),
        "image" => icons.get_app_photos(),
        "music" => icons.get_app_music(),
        _ => return None,
    })
}

/// The image for a glyph name from `glyph_for`.
pub(crate) fn glyph(icons: &crate::Icons<'_>, g: &str) -> slint::Image {
    match g {
        "terminal" => icons.get_terminal_window(),
        "folder" => icons.get_folder(),
        "globe" => icons.get_globe(),
        "gear" => icons.get_gear(),
        "note" => icons.get_note_pencil(),
        "calculator" => icons.get_calculator(),
        "calendar" => icons.get_calendar_blank(),
        "chat" => icons.get_chat_circle(),
        "image" => icons.get_image(),
        "music" => icons.get_music_notes(),
        "play" => icons.get_play(),
        "pulse" => icons.get_pulse(),
        "command" => icons.get_command(),
        "document" => icons.get_file_text(),
        "cpu" => icons.get_cpu(),
        "store" => icons.get_download_simple(),
        _ => icons.get_app_window(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_window_apps_are_found_running_and_others_say_so() {
        let one = parse(
            "[Desktop Entry]\nType=Application\nName=Settings\nExec=wx-settings\nStartupWMClass=wixzel-settings\nSingleMainWindow=true\n",
            "wixzel-settings.desktop",
            "en",
            &[],
        )
        .unwrap();
        assert!(one.single_window);
        let many = parse(
            "[Desktop Entry]\nType=Application\nName=Web\nExec=chromium-browser %U\n",
            "chromium-browser.desktop",
            "en",
            &[],
        )
        .unwrap();
        assert!(!many.single_window);
        let gnome = parse(
            "[Desktop Entry]\nType=Application\nName=G\nExec=g\nX-GNOME-SingleWindow=true\n",
            "g.desktop",
            "en",
            &[],
        )
        .unwrap();
        assert!(gnome.single_window);
        let clients = r#"[{"address":"0x5f1a","class":"foot"},{"address":"0x6b20","class":"wixzel-settings"}]"#;
        assert_eq!(window_of(&one, clients).as_deref(), Some("0x6b20"));
        assert_eq!(window_of(&one, "[]"), None);
        assert_eq!(window_of(&one, "not json"), None);
    }

    const HYPR: &[&str] = &["hyprland"];

    fn desk() -> Vec<String> {
        HYPR.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn reads_a_browser() {
        let t = "[Desktop Entry]\nType=Application\nName=Chromium\nName[de]=Chromium-Browser\n\
                 Exec=/usr/bin/chromium-browser %U\nCategories=Network;WebBrowser;\n\
                 [Desktop Action new-window]\nName=New Window\nExec=chromium-browser --new\n";
        let a = parse(t, "chromium-browser.desktop", "en_IN.UTF-8", &desk()).unwrap();
        assert_eq!(a.name, "Chromium");
        assert_eq!(a.argv, vec!["/usr/bin/chromium-browser"]);
        assert_eq!(a.glyph, "globe");
        assert!(!a.terminal);
        let de = parse(t, "c.desktop", "de_DE.UTF-8", &desk()).unwrap();
        assert_eq!(de.name, "Chromium-Browser");
    }

    #[test]
    fn skips_what_isnt_listed() {
        let base = "[Desktop Entry]\nType=Application\nName=X\nExec=x\n";
        assert!(parse(base, "x.desktop", "", &desk()).is_some());
        for extra in [
            "NoDisplay=true\n",
            "Hidden=true\n",
            "OnlyShowIn=GNOME;KDE;\n",
            "NotShowIn=Hyprland;\n",
            "TryExec=/nonexistent/x\n",
        ] {
            assert!(
                parse(&format!("{base}{extra}"), "x.desktop", "", &desk()).is_none(),
                "{extra}"
            );
        }
        assert!(
            parse(
                "[Desktop Entry]\nType=Link\nName=X\nURL=x\n",
                "x",
                "",
                &desk()
            )
            .is_none()
        );
        assert!(
            parse(
                "[Desktop Entry]\nType=Application\nName=X\n",
                "x",
                "",
                &desk()
            )
            .is_none()
        );
        assert!(
            parse(
                "[Desktop Entry]\nType=Application\nName=X\nExec=x\nOnlyShowIn=Hyprland;\n",
                "x",
                "",
                &desk()
            )
            .is_some()
        );
    }

    #[test]
    fn keeps_the_apps_icon_name() {
        let a = parse(
            "[Desktop Entry]\nType=Application\nName=Claude\nExec=claude-desktop %U\nIcon=claude-desktop\nStartupWMClass=com.anthropic.Claude\n",
            "com.anthropic.Claude.desktop",
            "en",
            &[],
        )
        .unwrap();
        assert_eq!(a.icon.as_deref(), Some("claude-desktop"));
        assert!(a.owns("com.anthropic.Claude"));
        let b = parse(
            "[Desktop Entry]\nType=Application\nName=X\nExec=x\nIcon=\n",
            "x.desktop",
            "en",
            &[],
        )
        .unwrap();
        assert_eq!(b.icon, None);
    }

    #[test]
    fn dropped_files_follow_the_field_code() {
        assert_eq!(file_code("viewer --new %F"), Some('F'));
        assert_eq!(file_code("app 100%% %u"), Some('u'));
        assert_eq!(file_code("app %i %c"), None);
        let paths = vec![PathBuf::from("/tmp/a b.pdf"), PathBuf::from("/tmp/c")];
        assert_eq!(
            file_args(Some('f'), &paths),
            Some(vec!["/tmp/a b.pdf".into()])
        );
        assert_eq!(
            file_args(Some('U'), &paths),
            Some(vec!["file:///tmp/a%20b.pdf".into(), "file:///tmp/c".into()])
        );
        assert_eq!(file_args(Some('F'), &paths).map(|v| v.len()), Some(2));
        assert_eq!(file_args(None, &paths), None);
        let a = parse(
            "[Desktop Entry]\nType=Application\nName=View\nExec=view %U\n",
            "view.desktop",
            "",
            &[],
        )
        .unwrap();
        assert_eq!(a.file_arg, Some('U'));
        assert_eq!(a.argv, vec!["view"]);
    }

    #[test]
    fn splits_exec_without_a_shell() {
        assert_eq!(split_exec("foo %f --bar"), vec!["foo", "--bar"]);
        assert_eq!(
            split_exec(r#""/opt/My App/run" --name "a \"b\"" 100%%"#),
            vec!["/opt/My App/run", "--name", "a \"b\"", "100%"]
        );
        // Shell syntax is just text: nothing is run through sh.
        assert_eq!(split_exec("x; rm -rf ~"), vec!["x;", "rm", "-rf", "~"]);
        assert_eq!(split_exec(r#"env A=1 "" x"#), vec!["env", "A=1", "", "x"]);
        assert!(split_exec("  %U ").is_empty());
    }

    #[test]
    fn the_dock_shows_pinned_then_open_apps() {
        use crate::windows::Win;
        let app = |id: &str, name: &str, exec: &str| App {
            id: id.into(),
            name: name.into(),
            argv: vec![exec.into()],
            glyph: "app",
            icon: None,
            terminal: false,
            wm_class: None,
            single_window: false,
            file_arg: None,
        };
        let installed = vec![
            App::terminal(),
            app(
                "chromium-browser.desktop",
                "Chromium",
                "/usr/bin/chromium-browser",
            ),
            app("org.wixzel.Files.desktop", "Files", "wx-files"),
            App {
                wm_class: Some("Code".into()),
                single_window: false,
                ..app("code.desktop", "Editor", "/usr/share/code/code")
            },
        ];
        let pinned = pinned_from(&crate::pins::defaults(), &installed);
        assert_eq!(
            pinned.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(),
            ["Terminal", "Files", "Chromium"]
        );
        let win = |id: &str, title: &str, on: bool| Win {
            app_id: id.into(),
            title: title.into(),
            activated: on,
        };
        let wins = vec![
            win("foot", "~", false),
            win("Chromium-browser", "Wixzel", true),
            win("foot", "htop", false),
            win("code", "main.rs", false),
            win("mystery", "", false),
            win("mystery", "", false),
        ];
        let e = dock_entries(&pinned, &installed, &wins);
        let row: Vec<(&str, bool, bool)> = e
            .iter()
            .map(|e| (e.app.name.as_str(), e.running, e.focused))
            .collect();
        assert_eq!(
            row,
            [
                ("Terminal", true, false),
                ("Files", false, false),
                ("Chromium", true, true),
                ("Editor", true, false),
                ("mystery", true, false),
            ]
        );
        assert_eq!(e[4].window_id.as_deref(), Some("mystery"));

        // One agent's sessions share one icon; another agent gets its own.
        let wins = vec![
            win("wixzel-session-claude-1", "Claude Code", false),
            win("wixzel-session-codex-1", "Codex", false),
            win("wixzel-session-claude-2", "Claude Code", true),
        ];
        let e = dock_entries(&[], &installed, &wins);
        let row: Vec<(&str, Option<&str>, bool)> = e
            .iter()
            .map(|e| (e.app.name.as_str(), e.window_id.as_deref(), e.focused))
            .collect();
        assert_eq!(
            row,
            [
                ("Claude Code", Some("wixzel-session-claude"), true),
                ("Codex", Some("wixzel-session-codex"), false),
            ]
        );
        assert_eq!(
            group_id("wixzel-session-my-agent-12"),
            "wixzel-session-my-agent"
        );
        assert_eq!(group_id("wixzel-session-claude"), "wixzel-session-claude");
        assert_eq!(group_id("wixzel-session--3"), "wixzel-session--3");
        assert_eq!(group_id("foot"), "foot");
        assert_eq!(dock_entries(&pinned, &installed, &[]).len(), 3);
        // Pinned by desktop ID, not name, and only when installed.
        let renamed = vec![App {
            name: "Chromium Web Browser".into(),
            ..app("chromium.desktop", "", "/usr/bin/chromium")
        }];
        assert_eq!(pinned_from(&crate::pins::defaults(), &renamed).len(), 1);
        assert!(pinned_from(&crate::pins::defaults(), &[]).is_empty());
    }

    #[test]
    fn glyphs_follow_categories() {
        let g = |c: &str| glyph_for(&c.split(';').map(String::from).collect::<Vec<_>>());
        assert_eq!(g("system;filemanager"), "folder");
        assert_eq!(g("graphics;viewer"), "image");
        assert_eq!(g("game"), "app");
        // The Store, before System's chip.
        assert_eq!(g("system;packagemanager"), "store");
    }

    #[test]
    fn lists_terminal_first_then_by_name_and_user_entries_win() {
        let tmp = std::env::temp_dir().join(format!("wx-apps-{}", std::process::id()));
        let (user, sys) = (tmp.join("user"), tmp.join("sys"));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(sys.join("kde")).unwrap();
        std::fs::create_dir_all(&user).unwrap();
        let w = |d: &Path, f: &str, body: &str| {
            std::fs::write(
                d.join(f),
                format!("[Desktop Entry]\nType=Application\n{body}"),
            )
            .unwrap()
        };
        w(&sys, "zed.desktop", "Name=zed\nExec=zed\n");
        w(&sys, "app.desktop", "Name=Alpha\nExec=alpha\n");
        w(&sys, "hidden.desktop", "Name=Gone\nExec=gone\n");
        w(&sys.join("kde"), "k.desktop", "Name=Kay\nExec=k\n");
        w(&sys, "foot.desktop", "Name=Foot\nExec=foot\n");
        w(
            &user,
            "hidden.desktop",
            "Name=Gone\nExec=gone\nHidden=true\n",
        );
        w(
            &user,
            "app.desktop",
            "Name=Alpha (mine)\nExec=alpha --mine\n",
        );
        let apps = collect(&[user, sys], "", &desk());
        let names: Vec<&str> = apps.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, vec!["Terminal", "Alpha (mine)", "Kay", "zed"]);
        assert_eq!(apps[2].id, "kde-k.desktop");
        assert_eq!(matching(&apps, "ALP").len(), 1);
        assert!(matching(&apps, " ").is_empty());
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
