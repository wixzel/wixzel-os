//! Default apps (Settings › Default apps, and the `settings` provider): the
//! four kinds, which types each sets, and `mimeapps.list` with a choice
//! written in, as `xdg-mime default` would.

use std::path::PathBuf;

use crate::apps::{self, App, Dirs};

/// A Default apps row: the types it sets, and the ones an app must handle
/// (any of them) to be offered.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AppKind {
    pub id: &'static str,
    pub offer_for: &'static [&'static str],
    pub sets: &'static [&'static str],
}

/// Web browser, Code editor, Music and video, Files. (Terminal has no type
/// to set: the shell opens foot.)
pub const APP_KINDS: [AppKind; 4] = [
    AppKind {
        id: "browser",
        offer_for: &["x-scheme-handler/https", "x-scheme-handler/http"],
        // What `xdg-settings set default-web-browser` sets.
        sets: &[
            "x-scheme-handler/http",
            "x-scheme-handler/https",
            "text/html",
            "application/xhtml+xml",
        ],
    },
    AppKind {
        id: "editor",
        offer_for: &["text/plain"],
        sets: &[
            "text/plain",
            "text/markdown",
            "text/rust",
            "text/x-python",
            "text/x-csrc",
            "application/x-shellscript",
            "application/json",
            "application/xml",
        ],
    },
    AppKind {
        id: "media",
        offer_for: &["video/mp4", "audio/mpeg", "video/webm", "audio/ogg"],
        sets: &[
            "video/mp4",
            "video/x-matroska",
            "video/webm",
            "video/quicktime",
            "audio/mpeg",
            "audio/ogg",
            "audio/flac",
            "audio/x-wav",
            "audio/mp4",
        ],
    },
    AppKind {
        id: "files",
        offer_for: &["inode/directory"],
        sets: &["inode/directory"],
    },
];

/// Whether an app that lists `mimes` handles this kind.
pub fn handles(kind: &AppKind, mimes: &[String]) -> bool {
    kind.offer_for.iter().any(|m| mimes.iter().any(|x| x == m))
}

/// The types this kind sets that the app says it opens. The browser is
/// always set for http and https, as xdg-settings does.
pub fn types_to_set(kind: &AppKind, mimes: &[String]) -> Vec<&'static str> {
    kind.sets
        .iter()
        .copied()
        .filter(|m| {
            mimes.iter().any(|x| x == m) || (kind.id == "browser" && m.starts_with("x-scheme"))
        })
        .collect()
}

/// mimeapps.list with `id` as the default for each of `types`: their lines
/// under `[Default Applications]` replaced (made, with the group, when
/// missing); every other line, comment and group kept as it was.
pub fn with_defaults(text: &str, types: &[&str], id: &str) -> String {
    const GROUP: &str = "[Default Applications]";
    let mut out: Vec<String> = Vec::new();
    let mut inside = false;
    let mut seen_group = false;
    let mut done: Vec<&str> = Vec::new();
    // Where the group's own lines end, to add the missing types there.
    let mut group_end: Option<usize> = None;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            if inside {
                group_end = Some(out.len());
            }
            inside = t == GROUP;
            if inside {
                seen_group = true;
                group_end = None;
            }
            out.push(line.to_owned());
            continue;
        }
        if inside
            && let Some((k, _)) = t.split_once('=')
            && let Some(m) = types.iter().find(|m| **m == k.trim())
        {
            if !done.contains(m) {
                out.push(format!("{m}={id};"));
                done.push(*m);
            }
            continue;
        }
        out.push(line.to_owned());
    }
    let missing: Vec<String> = types
        .iter()
        .filter(|m| !done.contains(*m))
        .map(|m| format!("{m}={id};"))
        .collect();
    if !seen_group {
        if out.last().is_some_and(|l| !l.trim().is_empty()) {
            out.push(String::new());
        }
        out.push(GROUP.to_owned());
        out.extend(missing);
    } else {
        // Before the blank lines that end the group, if any.
        let mut at = group_end.unwrap_or(out.len());
        while at > 0 && out[at - 1].trim().is_empty() {
            at -= 1;
        }
        for (i, l) in missing.into_iter().enumerate() {
            out.insert(at + i, l);
        }
    }
    let mut s = out.join("\n");
    s.push('\n');
    s
}

/// The kind with this id: `browser`, `editor`, `media` or `files`.
pub fn kind(id: &str) -> Option<&'static AppKind> {
    APP_KINDS.iter().find(|k| k.id == id)
}

/// The installed apps offered for a kind, by name.
pub fn offered(dirs: &Dirs, kind: &AppKind) -> Vec<App> {
    let mut list: Vec<App> = apps::all_apps(dirs)
        .into_iter()
        .filter(|a| !a.hidden && handles(kind, &a.mime_types))
        .collect();
    list.sort_by_key(|a| a.name.to_lowercase());
    list
}

/// The app opening this kind now, if it's one of those offered.
pub fn current(dirs: &Dirs, kind: &AppKind, offered: &[App]) -> Option<App> {
    kind.offer_for
        .iter()
        .find_map(|m| apps::default_app(dirs, m))
        .filter(|a| offered.iter().any(|o| o.id == a.id))
}

/// The user's mimeapps.list files that come before the shared ones:
/// `~/.config/mimeapps.list`, and each `~/.config/DESKTOP-mimeapps.list`
/// that exists (it would win otherwise).
pub fn user_lists(dirs: &Dirs) -> Vec<PathBuf> {
    let config = crate::config_dir();
    let main = config.join("mimeapps.list");
    let mut out: Vec<PathBuf> = dirs
        .lists
        .iter()
        .filter(|p| p.parent() == Some(config.as_path()) && **p != main && p.is_file())
        .cloned()
        .collect();
    out.push(main);
    out
}

/// Makes `id` the default for `types` in the user's lists, each rewritten
/// whole (a link is followed, so a dotfiles link stays a link).
pub fn set_default(dirs: &Dirs, types: &[&str], id: &str) -> Result<(), String> {
    if types.is_empty() {
        return Err("it opens none of these".into());
    }
    for list in user_lists(dirs) {
        let real = if list.is_symlink() {
            list.canonicalize().map_err(|e| e.to_string())?
        } else {
            list
        };
        let text = match std::fs::read_to_string(&real) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e.to_string()),
        };
        let new = with_defaults(&text, types, id);
        if new != text {
            crate::write_whole(&real, &new).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}
