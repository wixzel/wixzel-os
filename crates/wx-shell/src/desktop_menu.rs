//! The desktop's right-click menus (direction A, approved 2026-11-28) and
//! what their rows do. A file or folder has Open with, Cut, Copy, Duplicate
//! and Rename, a folder also Paste into folder, and the background Paste
//! (m4-pi-issues R2.67); share, sort and wallpaper come with the pieces
//! they need. Rows that need the desktop's state (the clipboard, the grid,
//! the rename field) are done in desktop.rs; [`act`] does the rest.
//!
//! Moving to the Trash follows the freedesktop Trash spec and is undone from
//! the toast, so nothing asks first.

use std::path::{Path, PathBuf};

use slint::{ComponentHandle, ModelRc, VecModel};

use crate::{DesktopWindow, MenuItem, MenuKind, MenuLeaf};

/// What was right-clicked.
#[derive(Clone, Debug)]
pub enum Target {
    Desktop,
    App(&'static str),
    Path(PathBuf),
    Widget,
}

fn row(id: &str, label: &str, icon: slint::Image) -> MenuItem {
    MenuItem {
        kind: MenuKind::Action,
        id: id.into(),
        label: label.into(),
        icon,
        ..Default::default()
    }
}

fn leaf(id: &str, label: &str, icon: slint::Image) -> MenuLeaf {
    MenuLeaf {
        kind: MenuKind::Action,
        id: id.into(),
        label: label.into(),
        icon,
        ..Default::default()
    }
}

fn separator() -> MenuItem {
    MenuItem {
        kind: MenuKind::Separator,
        ..Default::default()
    }
}

/// The rows for what was clicked. Rows that ask an agent come first and are
/// marked `ai` only for their styling, never labelled. `can_paste`: the
/// clipboard holds files. `with`: the apps that open the clicked file, for
/// Open with (`with:N` is the Nth).
pub fn items(
    ui: &DesktopWindow,
    target: &Target,
    can_paste: bool,
    with: &[wx_files::apps::App],
) -> Vec<MenuItem> {
    let icons = ui.global::<crate::Icons>();
    let ask = |id: &str, label: &str, icon| MenuItem {
        ai: true,
        ..row(id, label, icon)
    };
    match target {
        Target::Desktop => vec![
            MenuItem {
                shortcut: "Super+Space".into(),
                ..ask("ask", "Ask Wixzel…", icons.get_chat_teardrop_text())
            },
            ask("tidy", "Tidy up the desktop", icons.get_magic_wand()),
            row("edit", "Edit desktop", icons.get_pencil_simple()),
            separator(),
            MenuItem {
                shortcut: "Ctrl+V".into(),
                disabled: !can_paste,
                ..row("paste", "Paste", icons.get_clipboard_text())
            },
            MenuItem {
                kind: MenuKind::Submenu,
                children: ModelRc::new(VecModel::from(vec![
                    MenuLeaf {
                        ai: true,
                        ..leaf("new.app", "App…", icons.get_app_window())
                    },
                    MenuLeaf {
                        ai: true,
                        ..leaf("new.widget", "Widget…", icons.get_squares_four())
                    },
                    MenuLeaf {
                        kind: MenuKind::Separator,
                        ..Default::default()
                    },
                    leaf("new.folder", "Folder", icons.get_folder_plus()),
                    leaf("new.file", "Text file", icons.get_file_plus()),
                ])),
                ..row("new", "New", icons.get_plus())
            },
        ],
        Target::App(_) => vec![row("open", "Open", icons.get_arrow_square_out())],
        Target::Path(p) => {
            let mut leaves: Vec<MenuLeaf> = with
                .iter()
                .enumerate()
                .map(|(n, a)| leaf(&format!("with:{n}"), &a.name, icons.get_app_window()))
                .collect();
            if leaves.is_empty() {
                leaves.push(MenuLeaf {
                    disabled: true,
                    ..leaf("with:none", "No other apps yet", icons.get_app_window())
                });
            }
            let mut v = vec![
                ask(
                    "ask.file",
                    "Ask about this file",
                    icons.get_chat_teardrop_text(),
                ),
                ask("summarise", "Summarise", icons.get_article()),
                separator(),
                MenuItem {
                    shortcut: "Enter".into(),
                    ..row("open", "Open", icons.get_arrow_square_out())
                },
                MenuItem {
                    kind: MenuKind::Submenu,
                    children: ModelRc::new(VecModel::from(leaves)),
                    ..row("with", "Open with", icons.get_app_window())
                },
                row("terminal", "Open in Terminal", icons.get_terminal_window()),
                separator(),
                MenuItem {
                    shortcut: "Ctrl+X".into(),
                    ..row("cut", "Cut", icons.get_scissors())
                },
                MenuItem {
                    shortcut: "Ctrl+C".into(),
                    ..row("copy", "Copy", icons.get_copy())
                },
                MenuItem {
                    disabled: !can_paste,
                    ..row("paste", "Paste into folder", icons.get_clipboard_text())
                },
                row("duplicate", "Duplicate", icons.get_copy()),
                MenuItem {
                    shortcut: "F2".into(),
                    ..row("rename", "Rename", icons.get_pencil_simple())
                },
                separator(),
                MenuItem {
                    shortcut: "Delete".into(),
                    destructive: true,
                    ..row("trash", "Move to Trash", icons.get_trash())
                },
            ];
            if p.is_dir() {
                // Folders aren't summarised; ask about them instead.
                v.remove(1);
            } else {
                v.retain(|r| r.id != "paste");
            }
            v
        }
        Target::Widget => Vec::new(),
    }
}

/// What a row does. Returns a toast to show, if any.
pub fn act(id: &str, target: &Target, desk: &Path) -> Option<Trashed> {
    let path = match target {
        Target::Path(p) => Some(p.clone()),
        _ => None,
    };
    let shown = |p: &Path| p.display().to_string();
    match (id, &path) {
        ("ask", _) => crate::me(&["ask"]),
        ("tidy", _) => crate::me(&[
            "ask",
            "--run",
            &format!("Tidy up the files on my Desktop ({})", shown(desk)),
        ]),
        ("new.app", _) => crate::me(&["ask", "--text", "Make an app that "]),
        ("new.widget", _) => crate::me(&["ask", "--text", "Make a widget that "]),
        ("new.folder", _) => {
            if let Err(e) = std::fs::create_dir(unique(desk, "New folder", "")) {
                eprintln!("wx-shell: couldn't make a folder: {e}");
            }
        }
        ("new.file", _) => {
            if let Err(e) = std::fs::write(unique(desk, "New text file", ".txt"), "") {
                eprintln!("wx-shell: couldn't make a file: {e}");
            }
        }
        ("ask.file", Some(p)) => {
            crate::me(&["ask", "--run", &format!("Tell me about {}", shown(p))])
        }
        ("summarise", Some(p)) => crate::me(&["ask", "--run", &format!("Summarise {}", shown(p))]),
        ("open", _) => match target {
            Target::App(cmd) => crate::spawn(cmd),
            Target::Path(p) if p.is_dir() => crate::apps::open_folder(p),
            Target::Path(p) if Path::new("/usr/bin/xdg-open").is_file() => {
                crate::spawn_args("xdg-open", &[&shown(p)])
            }
            _ => {}
        },
        ("terminal", Some(p)) => {
            let dir = if p.is_dir() {
                p.clone()
            } else {
                p.parent().unwrap_or(desk).to_path_buf()
            };
            crate::spawn_args("foot", &["--working-directory", &shown(&dir)]);
        }
        ("trash", Some(p)) => match trash(p, &trash_dir(), &now_iso()) {
            Ok(t) => return Some(t),
            Err(e) => eprintln!("wx-shell: couldn't move {} to the Trash: {e}", shown(p)),
        },
        _ => {}
    }
    None
}

/// `base`, or `base 2`, `base 3`… so nothing is overwritten.
fn unique(dir: &Path, base: &str, ext: &str) -> PathBuf {
    let first = dir.join(format!("{base}{ext}"));
    if !first.exists() {
        return first;
    }
    (2..)
        .map(|n| dir.join(format!("{base} {n}{ext}")))
        .find(|p| !p.exists())
        .unwrap_or(first)
}

/// Something moved to the Trash, kept so Undo can put it back.
#[derive(Clone, Debug)]
pub struct Trashed {
    pub from: PathBuf,
    pub to: PathBuf,
    pub info: PathBuf,
}

impl Trashed {
    pub fn name(&self) -> String {
        self.from
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// Put it back where it was, unless something new took its place.
    pub fn undo(&self) -> std::io::Result<()> {
        if self.from.exists() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "something else is there now",
            ));
        }
        std::fs::rename(&self.to, &self.from)?;
        let _ = std::fs::remove_file(&self.info);
        Ok(())
    }
}

/// ~/.local/share/Trash, the home trash every file manager shares.
fn trash_dir() -> PathBuf {
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/share")
        });
    data.join("Trash")
}

fn now_iso() -> String {
    let out = std::process::Command::new("date")
        .arg("+%Y-%m-%dT%H:%M:%S")
        .output();
    out.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

/// Move `p` into `trash`/files with its .trashinfo, per the freedesktop spec.
/// The info file is written first, as the spec asks, and claims the name.
pub fn trash(p: &Path, trash: &Path, when: &str) -> std::io::Result<Trashed> {
    let files = trash.join("files");
    let info = trash.join("info");
    std::fs::create_dir_all(&files)?;
    std::fs::create_dir_all(&info)?;
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".into());
    let abs = std::path::absolute(p)?;
    let body = format!(
        "[Trash Info]\nPath={}\nDeletionDate={when}\n",
        encode(&abs.to_string_lossy())
    );
    for n in 1.. {
        let candidate = if n == 1 {
            name.clone()
        } else {
            format!("{name}.{n}")
        };
        let info_path = info.join(format!("{candidate}.trashinfo"));
        // create_new: two trashers can't pick the same name.
        let created = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&info_path);
        match created {
            Ok(mut f) => {
                use std::io::Write;
                f.write_all(body.as_bytes())?;
                let to = files.join(&candidate);
                if let Err(e) = std::fs::rename(p, &to) {
                    let _ = std::fs::remove_file(&info_path);
                    return Err(e);
                }
                return Ok(Trashed {
                    from: abs,
                    to,
                    info: info_path,
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    unreachable!()
}

/// Percent-encode a path for a .trashinfo file (RFC 2396, '/' kept).
fn encode(path: &str) -> String {
    let mut out = String::new();
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("wx-menu-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn trash_writes_the_spec_info_and_undo_puts_it_back() {
        let d = tmp("trash");
        let desk = d.join("Desktop");
        std::fs::create_dir_all(&desk).unwrap();
        let f = desk.join("my notes.txt");
        std::fs::write(&f, "hi").unwrap();
        let t = trash(&f, &d.join("Trash"), "2026-11-28T14:00:00").unwrap();
        assert!(!f.exists());
        assert_eq!(std::fs::read_to_string(&t.to).unwrap(), "hi");
        let info = std::fs::read_to_string(&t.info).unwrap();
        assert!(info.starts_with("[Trash Info]\nPath=/"), "{info}");
        assert!(
            info.contains("my%20notes.txt\nDeletionDate=2026-11-28T14:00:00\n"),
            "{info}"
        );
        t.undo().unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "hi");
        assert!(!t.info.exists());
    }

    #[test]
    fn a_second_file_with_the_same_name_gets_its_own_trash_name() {
        let d = tmp("twice");
        let a = d.join("a.txt");
        std::fs::write(&a, "1").unwrap();
        let t1 = trash(&a, &d.join("Trash"), "x").unwrap();
        std::fs::write(&a, "2").unwrap();
        let t2 = trash(&a, &d.join("Trash"), "x").unwrap();
        assert_ne!(t1.to, t2.to);
        assert_eq!(std::fs::read_to_string(&t2.to).unwrap(), "2");
    }

    #[test]
    fn undo_never_overwrites_a_new_file() {
        let d = tmp("undo");
        let a = d.join("a.txt");
        std::fs::write(&a, "old").unwrap();
        let t = trash(&a, &d.join("Trash"), "x").unwrap();
        std::fs::write(&a, "new").unwrap();
        assert!(t.undo().is_err());
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "new");
    }

    #[test]
    fn new_names_never_clash() {
        let d = tmp("unique");
        assert_eq!(unique(&d, "New folder", ""), d.join("New folder"));
        std::fs::create_dir(d.join("New folder")).unwrap();
        assert_eq!(unique(&d, "New folder", ""), d.join("New folder 2"));
    }
}
