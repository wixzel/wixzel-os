//! Opening files with their default app, the freedesktop way: a file's type
//! from its name, the default from `mimeapps.list`, the app from its
//! `.desktop` file, run by its `Exec` line. This is what `xdg-open` does on a
//! desktop it doesn't know (Hyprland), without needing xdg-utils in the
//! image; when no app is found and `xdg-open` is installed, it gets a try.
//!
//! The type comes from the name's extension (a short table of the kinds v0
//! can open), not from sniffing the bytes, as shared-mime-info would.

use std::path::{Path, PathBuf};

/// A file's type from its name, or `inode/directory`.
pub fn mime(name: &str, dir: bool) -> &'static str {
    if dir {
        return "inode/directory";
    }
    let ext = name
        .rsplit_once('.')
        .filter(|(b, _)| !b.is_empty())
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "txt" | "text" | "log" | "conf" | "ini" | "cfg" => "text/plain",
        "md" | "markdown" => "text/markdown",
        "csv" => "text/csv",
        "html" | "htm" => "text/html",
        "json" => "application/json",
        "xml" => "application/xml",
        "sh" => "application/x-shellscript",
        "rs" => "text/rust",
        "py" => "text/x-python",
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "heic" => "image/heic",
        "bmp" => "image/bmp",
        "mp3" => "audio/mpeg",
        "ogg" | "oga" => "audio/ogg",
        "flac" => "audio/flac",
        "wav" => "audio/x-wav",
        "m4a" => "audio/mp4",
        "mp4" | "m4v" => "video/mp4",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "zip" => "application/zip",
        "gz" | "tgz" => "application/gzip",
        "xz" => "application/x-xz",
        "tar" => "application/x-tar",
        "7z" => "application/x-7z-compressed",
        "doc" | "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xls" | "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "ppt" | "pptx" => {
            "application/vnd.openxmlformats-officedocument.presentationml.presentation"
        }
        "odt" => "application/vnd.oasis.opendocument.text",
        "desktop" => "application/x-desktop",
        _ => "application/octet-stream",
    }
}

/// An app from its .desktop file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    /// The desktop id, e.g. `org.wixzel.Files.desktop`.
    pub id: String,
    pub name: String,
    pub exec: String,
    pub mime_types: Vec<String>,
    pub hidden: bool,
}

/// Where the lookup reads, highest priority first.
#[derive(Clone, Debug, Default)]
pub struct Dirs {
    /// mimeapps.list files, in order.
    pub lists: Vec<PathBuf>,
    /// `applications` folders, in order.
    pub apps: Vec<PathBuf>,
}

impl Dirs {
    /// The XDG locations: `$XDG_CONFIG_HOME`, `$XDG_CONFIG_DIRS`, then each
    /// data dir's `applications/`, each with the `$desktop-mimeapps.list`
    /// first for every name in `$XDG_CURRENT_DESKTOP`.
    pub fn from_env() -> Dirs {
        let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        let home = crate::places::home();
        let config_home = env("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"));
        let config_dirs: Vec<PathBuf> = env("XDG_CONFIG_DIRS")
            .unwrap_or_else(|| "/etc/xdg".into())
            .split(':')
            .map(PathBuf::from)
            .collect();
        let data_home = env("XDG_DATA_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local/share"));
        let data_dirs: Vec<PathBuf> = env("XDG_DATA_DIRS")
            .unwrap_or_else(|| "/usr/local/share:/usr/share".into())
            .split(':')
            .map(PathBuf::from)
            .collect();
        let desktops: Vec<String> = env("XDG_CURRENT_DESKTOP")
            .unwrap_or_default()
            .split(':')
            .filter(|d| !d.is_empty())
            .map(str::to_lowercase)
            .collect();
        let mut lists = Vec::new();
        let mut add = |dir: &Path| {
            for d in &desktops {
                lists.push(dir.join(format!("{d}-mimeapps.list")));
            }
            lists.push(dir.join("mimeapps.list"));
        };
        add(&config_home);
        for d in &config_dirs {
            add(d);
        }
        let mut apps = vec![data_home.join("applications")];
        add(&data_home.join("applications"));
        for d in &data_dirs {
            add(&d.join("applications"));
            apps.push(d.join("applications"));
        }
        Dirs { lists, apps }
    }
}

/// Read a .desktop file's main group.
pub fn parse_desktop(id: &str, text: &str) -> Option<App> {
    let mut in_main = false;
    let (mut name, mut exec, mut mimes) = (None, None, Vec::new());
    let mut hidden = false;
    let mut is_app = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_main = line == "[Desktop Entry]";
            continue;
        }
        if !in_main {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        match k.trim() {
            "Name" => name = Some(v.trim().to_string()),
            "Exec" => exec = Some(v.trim().to_string()),
            "MimeType" => {
                mimes = v
                    .split(';')
                    .filter(|m| !m.is_empty())
                    .map(|m| m.trim().to_string())
                    .collect()
            }
            "Type" => is_app = v.trim() == "Application",
            "Hidden" | "NoDisplay" => hidden |= v.trim() == "true",
            _ => {}
        }
    }
    Some(App {
        id: id.to_string(),
        name: name?,
        exec: exec?,
        mime_types: mimes,
        hidden: hidden || !is_app,
    })
}

/// Find a desktop id in the applications folders. Ids with dashes may live
/// in subfolders (`kde-foo.desktop` in `kde/foo.desktop`); v0 checks the
/// plain file only.
pub fn find_app(dirs: &Dirs, id: &str) -> Option<App> {
    if id.contains('/') || id.contains("..") {
        return None;
    }
    dirs.apps.iter().find_map(|d| {
        let text = std::fs::read_to_string(d.join(id)).ok()?;
        parse_desktop(id, &text)
    })
}

/// Every app in the applications folders (the first of each id wins).
pub fn all_apps(dirs: &Dirs) -> Vec<App> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for d in &dirs.apps {
        let Ok(rd) = std::fs::read_dir(d) else {
            continue;
        };
        let mut names: Vec<String> = rd
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".desktop"))
            .collect();
        names.sort();
        for n in names {
            if !seen.insert(n.clone()) {
                continue;
            }
            if let Ok(text) = std::fs::read_to_string(d.join(&n))
                && let Some(a) = parse_desktop(&n, &text)
            {
                out.push(a);
            }
        }
    }
    out
}

/// The ids a list names for `mime` in one of its groups.
fn list_ids(text: &str, group: &str, mime: &str) -> Vec<String> {
    let mut inside = false;
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            inside = line == group;
            continue;
        }
        if !inside {
            continue;
        }
        if let Some((k, v)) = line.split_once('=')
            && k.trim() == mime
        {
            out.extend(
                v.split(';')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from),
            );
        }
    }
    out
}

/// The default app for a type: the first installed app named under
/// `[Default Applications]` in the lists, in order; else the first app
/// that says it handles the type (and isn't removed for it in
/// `[Removed Associations]`).
pub fn default_app(dirs: &Dirs, mime: &str) -> Option<App> {
    let texts: Vec<String> = dirs
        .lists
        .iter()
        .filter_map(|p| std::fs::read_to_string(p).ok())
        .collect();
    for t in &texts {
        for id in list_ids(t, "[Default Applications]", mime) {
            if let Some(a) = find_app(dirs, &id) {
                return Some(a);
            }
        }
    }
    let removed: Vec<String> = texts
        .iter()
        .flat_map(|t| list_ids(t, "[Removed Associations]", mime))
        .collect();
    all_apps(dirs)
        .into_iter()
        .find(|a| a.mime_types.iter().any(|m| m == mime) && !removed.contains(&a.id))
}

/// Apps that say they open `mime`, for Open with…; the default first.
pub fn apps_for(dirs: &Dirs, mime: &str) -> Vec<App> {
    let mut v: Vec<App> = all_apps(dirs)
        .into_iter()
        .filter(|a| a.mime_types.iter().any(|m| m == mime))
        .collect();
    if let Some(d) = default_app(dirs, mime)
        && let Some(i) = v.iter().position(|a| a.id == d.id)
    {
        let d = v.remove(i);
        v.insert(0, d);
    }
    v
}

/// The command line for an Exec value with one file: field codes replaced
/// (%f %F %u %U with the file, %c with the name, %% with %; the rest
/// dropped), split as the spec quotes it. None if it's empty.
pub fn command(exec: &str, file: &Path, app_name: &str) -> Option<Vec<String>> {
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut has = false;
    let mut file_used = false;
    let mut chars = exec.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                has = true;
            }
            '\\' if quoted => {
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            }
            ' ' | '\t' if !quoted => {
                if has || !cur.is_empty() {
                    args.push(std::mem::take(&mut cur));
                    has = false;
                }
            }
            '%' => match chars.next() {
                Some('f' | 'F') => {
                    cur.push_str(&file.to_string_lossy());
                    file_used = true;
                    has = true;
                }
                Some('u' | 'U') => {
                    cur.push_str(&format!(
                        "file://{}",
                        crate::ops::encode(&file.to_string_lossy())
                    ));
                    file_used = true;
                    has = true;
                }
                Some('c') => cur.push_str(app_name),
                Some('%') => cur.push('%'),
                _ => {}
            },
            c => cur.push(c),
        }
    }
    if has || !cur.is_empty() {
        args.push(cur);
    }
    if args.is_empty() {
        return None;
    }
    // An Exec with no field code still gets the file, as xdg-open does.
    if !file_used {
        args.push(file.to_string_lossy().into_owned());
    }
    Some(args)
}

/// Start a command in the background, detached from Files.
pub fn spawn(args: &[String]) -> std::io::Result<()> {
    let (cmd, rest) = args
        .split_first()
        .ok_or_else(|| std::io::Error::other("empty command"))?;
    std::process::Command::new(cmd)
        .args(rest)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        // Reap it when it exits, so no zombie is left behind.
        .map(|mut child| drop(std::thread::spawn(move || child.wait())))
}

/// Open `file` with `app`.
pub fn open_with(app: &App, file: &Path) -> std::io::Result<()> {
    let args = command(&app.exec, file, &app.name)
        .ok_or_else(|| std::io::Error::other("the app has no command"))?;
    spawn(&args)
}

/// Open a file with its default app; xdg-open if none is known and it's
/// installed. Err says why nothing opened, in the window's words.
pub fn open(dirs: &Dirs, file: &Path) -> Result<(), String> {
    let name = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let m = mime(&name, file.is_dir());
    if let Some(app) = default_app(dirs, m) {
        return open_with(&app, file).map_err(|e| format!("{} didn't start: {e}", app.name));
    }
    if Path::new("/usr/bin/xdg-open").is_file() {
        return spawn(&["xdg-open".into(), file.to_string_lossy().into_owned()])
            .map_err(|e| e.to_string());
    }
    Err(format!("No app here opens {} yet", kind_words(m)))
}

/// "PDFs", "pictures"… for "No app here opens … yet".
fn kind_words(mime: &str) -> &'static str {
    match mime {
        "application/pdf" => "PDFs",
        m if m.starts_with("image/") => "pictures",
        m if m.starts_with("audio/") => "music",
        m if m.starts_with("video/") => "videos",
        m if m.starts_with("text/") => "text files",
        "application/zip"
        | "application/gzip"
        | "application/x-xz"
        | "application/x-tar"
        | "application/x-7z-compressed" => "archives",
        _ => "files like this",
    }
}
