//! The sidebar's places: Home, Recent, Downloads, Documents, Pictures and
//! Trash, where the user's folders are (XDG user dirs), and what Recent
//! lists.

use std::{
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use crate::ops::{self, Entry};

/// What a place is, for its icon and its empty-folder words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Home,
    Recent,
    Downloads,
    Documents,
    Pictures,
    Desktop,
    Music,
    Videos,
    /// Any other folder.
    Folder,
    /// The Pi's own storage (Devices › This Pi).
    Device,
    /// A removable drive.
    Drive,
    /// Everything moved to the Trash, from every drive.
    Trash,
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

fn config_home() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".config"))
}

/// A user folder from `~/.config/user-dirs.dirs` (`XDG_DOWNLOAD_DIR` and so
/// on), else its usual name under Home.
pub fn user_dir(key: &str, fallback: &str) -> PathBuf {
    let h = home();
    let text = std::fs::read_to_string(config_home().join("user-dirs.dirs")).unwrap_or_default();
    user_dir_from(&text, key, &h).unwrap_or_else(|| h.join(fallback))
}

/// Read one key from user-dirs.dirs text. Only `"$HOME/…"` and absolute
/// paths are allowed, as xdg-user-dirs writes them.
pub fn user_dir_from(text: &str, key: &str, home: &Path) -> Option<PathBuf> {
    for line in text.lines() {
        let line = line.trim();
        let Some(v) = line
            .strip_prefix(key)
            .and_then(|r| r.trim_start().strip_prefix('='))
        else {
            continue;
        };
        let v = v.trim().trim_matches('"');
        if let Some(rest) = v.strip_prefix("$HOME") {
            let rest = rest.trim_start_matches('/');
            // "$HOME/" alone means the folder is turned off: Home itself.
            return Some(if rest.is_empty() {
                home.to_path_buf()
            } else {
                home.join(rest)
            });
        }
        if v.starts_with('/') {
            return Some(PathBuf::from(v));
        }
    }
    None
}

/// The Places section, in the approved order.
pub fn sidebar() -> Vec<(Kind, &'static str, PathBuf)> {
    vec![
        (Kind::Home, "Home", home()),
        (Kind::Recent, "Recent", PathBuf::new()),
        (
            Kind::Downloads,
            "Downloads",
            user_dir("XDG_DOWNLOAD_DIR", "Downloads"),
        ),
        (
            Kind::Documents,
            "Documents",
            user_dir("XDG_DOCUMENTS_DIR", "Documents"),
        ),
        (
            Kind::Pictures,
            "Pictures",
            user_dir("XDG_PICTURES_DIR", "Pictures"),
        ),
        (Kind::Trash, "Trash", PathBuf::new()),
    ]
}

/// What kind of place a folder is (a user folder keeps its words and icon
/// wherever it's reached from).
pub fn kind_of(dir: &Path) -> Kind {
    let h = home();
    if dir == h {
        return Kind::Home;
    }
    let known = [
        ("XDG_DOWNLOAD_DIR", "Downloads", Kind::Downloads),
        ("XDG_DOCUMENTS_DIR", "Documents", Kind::Documents),
        ("XDG_PICTURES_DIR", "Pictures", Kind::Pictures),
        ("XDG_DESKTOP_DIR", "Desktop", Kind::Desktop),
        ("XDG_MUSIC_DIR", "Music", Kind::Music),
        ("XDG_VIDEOS_DIR", "Videos", Kind::Videos),
    ];
    for (key, name, kind) in known {
        if user_dir(key, name) == dir {
            return kind;
        }
    }
    Kind::Folder
}

/// The words for an empty folder: a title and one line on what goes there.
pub fn empty_words(kind: Kind) -> (&'static str, &'static str) {
    match kind {
        Kind::Pictures => (
            "No pictures yet",
            "Photos and screenshots you save are kept here.",
        ),
        Kind::Downloads => (
            "No downloads yet",
            "Files you download from the web land here.",
        ),
        Kind::Documents => (
            "No documents yet",
            "Letters, notes and other documents you save are kept here.",
        ),
        Kind::Desktop => (
            "Nothing on the desktop yet",
            "Files you put here show on your desktop too.",
        ),
        Kind::Music => (
            "No music yet",
            "Songs and recordings you save are kept here.",
        ),
        Kind::Videos => (
            "No videos yet",
            "Videos and screen recordings are kept here.",
        ),
        Kind::Recent => (
            "Nothing recent yet",
            "Files you add or change in the last 30 days show here.",
        ),
        Kind::Home => ("Home is empty", "Your folders and files live here."),
        Kind::Trash => (
            "The Trash is empty",
            "Things you move to the Trash wait here until you empty it.",
        ),
        Kind::Drive | Kind::Device => (
            "This drive is empty",
            "Copy files here to carry them with you.",
        ),
        Kind::Folder => (
            "This folder is empty",
            "Copy or move files here to keep them together.",
        ),
    }
}

/// Recent: files added or changed in the last 30 days, newest first, from
/// Home and the folders in it (two levels down), plus any files listed in
/// `recently-used.xbel` (written by apps that record what they open).
/// Hidden folders aren't searched. At most `max` files.
pub fn recent(home: &Path, now: SystemTime, max: usize) -> Vec<Entry> {
    let since = now - Duration::from_secs(30 * 24 * 3600);
    let mut found = Vec::new();
    walk(home, 0, since, &mut found);
    let xbel = home.join(".local/share/recently-used.xbel");
    if let Ok(text) = std::fs::read_to_string(xbel) {
        for p in xbel_paths(&text) {
            if p.is_file() && !found.iter().any(|e: &Entry| e.path == p) {
                let name = p
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                found.push(ops::entry(&p, name));
            }
        }
    }
    found.retain(|e| e.modified.is_some_and(|m| m >= since));
    found.sort_by_key(|e| std::cmp::Reverse(e.modified));
    found.truncate(max);
    found
}

fn walk(dir: &Path, depth: u32, since: SystemTime, out: &mut Vec<Entry>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.filter_map(Result::ok) {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let Ok(t) = e.file_type() else { continue };
        if t.is_dir() {
            if depth < 2 {
                walk(&e.path(), depth + 1, since, out);
            }
        } else if t.is_file()
            && e.metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .is_some_and(|m| m >= since)
        {
            out.push(ops::entry(&e.path(), name));
        }
    }
}

/// The local files in a recently-used.xbel: every `href="file://…"`.
pub fn xbel_paths(text: &str) -> Vec<PathBuf> {
    text.split("href=\"file://")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .map(|p| PathBuf::from(ops::decode(p)))
        .collect()
}
