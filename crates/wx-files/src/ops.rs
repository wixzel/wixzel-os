//! File operations: listing a folder, copy, move, rename, and moving to the
//! Trash with undo.
//!
//! Nothing here overwrites: every operation that lands on a name either
//! picks a free one ("Report 2.pdf") or refuses, and renames use
//! `RENAME_NOREPLACE`, so a file that appears at the last moment is never
//! replaced. Moving to the Trash follows the freedesktop Trash spec, as the
//! desktop does (m4-toolkit.md): the home trash `$XDG_DATA_HOME/Trash`, or
//! `$topdir/.Trash-$uid` for a file on another drive, a `.trashinfo` written
//! first and claimed with create-new, and the path percent-encoded.

use std::{
    io::{self, Write},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::SystemTime,
};

/// One thing in a folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    /// A folder, or a link to one.
    pub dir: bool,
    /// Bytes, for files.
    pub size: u64,
    /// Items inside, for folders (hidden ones not counted).
    pub items: Option<u64>,
    pub modified: Option<SystemTime>,
}

/// The folder's contents: folders first, then files, each by name ignoring
/// case. Hidden names (starting with a dot) are left out in v0.
pub fn list(dir: &Path) -> io::Result<Vec<Entry>> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir)? {
        let Ok(e) = e else { continue };
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let path = e.path();
        out.push(entry(&path, name));
    }
    sort(&mut out);
    Ok(out)
}

/// What [`list`] says about one path.
pub fn entry(path: &Path, name: String) -> Entry {
    // Follow links, so a link to a folder opens like one; a broken link
    // shows as a file of no size.
    let meta = std::fs::metadata(path).or_else(|_| std::fs::symlink_metadata(path));
    let (dir, size, modified) = match &meta {
        Ok(m) => (m.is_dir(), m.len(), m.modified().ok()),
        Err(_) => (false, 0, None),
    };
    let items = dir.then(|| count(path));
    Entry {
        name,
        path: path.to_path_buf(),
        dir,
        size: if dir { 0 } else { size },
        items,
        modified,
    }
}

/// Items in a folder, hidden ones not counted; stops at 100,000.
fn count(dir: &Path) -> u64 {
    std::fs::read_dir(dir)
        .map(|r| {
            r.filter_map(Result::ok)
                .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
                .take(100_000)
                .count() as u64
        })
        .unwrap_or(0)
}

/// Folders first, then by name ignoring case.
pub fn sort(v: &mut [Entry]) {
    v.sort_by(|a, b| {
        b.dir
            .cmp(&a.dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
}

/// A name in `dir` that isn't taken: `name`, else "base 2.ext", "base 3.ext"…
pub fn free_name(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !exists(&first) {
        return first;
    }
    let (base, ext) = split_ext(name);
    (2..)
        .map(|n| dir.join(format!("{base} {n}{ext}")))
        .find(|p| !exists(p))
        .unwrap_or(first)
}

/// Exists, counting a broken link as there.
fn exists(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok()
}

/// "Report.pdf" → ("Report", ".pdf"); ".bashrc" and folders-like names keep
/// all of it as the base.
fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    }
}

fn err(kind: io::ErrorKind, msg: &str) -> io::Error {
    io::Error::new(kind, msg.to_string())
}

/// `inner` is `outer` or inside it.
fn inside(inner: &Path, outer: &Path) -> bool {
    let (Ok(i), Ok(o)) = (inner.canonicalize(), outer.canonicalize()) else {
        return false;
    };
    i.starts_with(o)
}

/// Rename `from` to `to`, failing if `to` exists. Uses RENAME_NOREPLACE where
/// the filesystem has it (Linux); else checks first.
pub fn rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    match renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
        Ok(()) => Ok(()),
        Err(e) if e == rustix::io::Errno::INVAL || e == rustix::io::Errno::NOSYS => {
            // A filesystem without the flag (some FUSE and network ones).
            if exists(to) {
                return Err(err(io::ErrorKind::AlreadyExists, "that name is taken"));
            }
            std::fs::rename(from, to)
        }
        Err(e) => Err(e.into()),
    }
}

/// Copy `src` (a file, a link or a whole folder) into `dir`, under a free
/// name. Returns where the copy is.
pub fn copy_into(src: &Path, dir: &Path) -> io::Result<PathBuf> {
    let name = file_name(src)?;
    if std::fs::metadata(src)?.is_dir() && inside(dir, src) {
        return Err(err(
            io::ErrorKind::InvalidInput,
            "a folder can't be copied into itself",
        ));
    }
    let to = free_name(dir, &name);
    if let Err(e) = copy_tree(src, &to) {
        let _ = remove_tree(&to);
        return Err(e);
    }
    Ok(to)
}

fn copy_tree(src: &Path, to: &Path) -> io::Result<()> {
    let meta = std::fs::symlink_metadata(src)?;
    if meta.file_type().is_symlink() {
        std::os::unix::fs::symlink(std::fs::read_link(src)?, to)
    } else if meta.is_dir() {
        std::fs::create_dir(to)?;
        for e in std::fs::read_dir(src)? {
            let e = e?;
            copy_tree(&e.path(), &to.join(e.file_name()))?;
        }
        std::fs::set_permissions(to, meta.permissions())
    } else {
        // create_new, then copy the bytes: never replaces a file that raced in.
        let mut out = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(to)?;
        let mut inp = std::fs::File::open(src)?;
        io::copy(&mut inp, &mut out)?;
        out.flush()?;
        std::fs::set_permissions(to, meta.permissions())
    }
}

fn remove_tree(p: &Path) -> io::Result<()> {
    match std::fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => std::fs::remove_dir_all(p),
        Ok(_) => std::fs::remove_file(p),
        Err(e) => Err(e),
    }
}

fn file_name(p: &Path) -> io::Result<String> {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or_else(|| err(io::ErrorKind::InvalidInput, "no name"))
}

/// Move `src` into `dir`, under a free name. Across drives it copies, then
/// removes the original only once the copy is whole. Moving something into
/// the folder it's already in does nothing.
pub fn move_into(src: &Path, dir: &Path) -> io::Result<PathBuf> {
    let name = file_name(src)?;
    if src.parent().is_some_and(|p| same(p, dir)) {
        return Ok(src.to_path_buf());
    }
    if std::fs::symlink_metadata(src)?.is_dir() && inside(dir, src) {
        return Err(err(
            io::ErrorKind::InvalidInput,
            "a folder can't be moved into itself",
        ));
    }
    loop {
        let to = free_name(dir, &name);
        match rename_noreplace(src, &to) {
            Ok(()) => return Ok(to),
            // Something took the name between the check and the rename.
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) if e.raw_os_error() == Some(rustix::io::Errno::XDEV.raw_os_error()) => {
                let to = copy_into(src, dir)?;
                remove_tree(src)?;
                return Ok(to);
            }
            Err(e) => return Err(e),
        }
    }
}

fn same(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// Why a new name was refused, in the window's words.
pub fn check_name(name: &str) -> Result<(), &'static str> {
    if name.trim().is_empty() {
        return Err("A name can't be empty");
    }
    if name.contains('/') {
        return Err("A name can't have a / in it");
    }
    if name.contains('\0') {
        return Err("That name has a character files can't use");
    }
    if name == "." || name == ".." {
        return Err("That name is kept for the system");
    }
    if name.len() > 255 {
        return Err("That name is too long");
    }
    Ok(())
}

/// Rename `path` to `new_name` in the same folder. Refuses a taken name
/// rather than replacing what's there. Returns the new path.
pub fn rename(path: &Path, new_name: &str) -> io::Result<PathBuf> {
    check_name(new_name).map_err(|m| err(io::ErrorKind::InvalidInput, m))?;
    let dir = path
        .parent()
        .ok_or_else(|| err(io::ErrorKind::InvalidInput, "no folder"))?;
    let to = dir.join(new_name);
    if to == path {
        return Ok(to);
    }
    rename_noreplace(path, &to).map_err(|e| {
        if e.kind() == io::ErrorKind::AlreadyExists {
            err(
                io::ErrorKind::AlreadyExists,
                &format!("There's already something called {new_name} here"),
            )
        } else {
            e
        }
    })?;
    Ok(to)
}

/// Something moved to the Trash, kept so Undo can put it back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trashed {
    /// Where it was.
    pub from: PathBuf,
    /// Where it is now, in the trash's `files`.
    pub to: PathBuf,
    /// Its `.trashinfo`.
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
    pub fn undo(&self) -> io::Result<()> {
        rename_noreplace(&self.to, &self.from).map_err(|e| {
            if e.kind() == io::ErrorKind::AlreadyExists {
                err(io::ErrorKind::AlreadyExists, "something else is there now")
            } else {
                e
            }
        })?;
        let _ = std::fs::remove_file(&self.info);
        Ok(())
    }
}

/// The home trash: `$XDG_DATA_HOME/Trash`, or `~/.local/share/Trash`.
pub fn home_trash() -> PathBuf {
    let data = std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::places::home().join(".local/share"));
    data.join("Trash")
}

/// Move `p` to the Trash it belongs in: `home` (the home trash) when it's on
/// the same drive, else the drive's own `.Trash-$uid`, so nothing is copied
/// across drives. `when` is the deletion date, `YYYY-MM-DDThh:mm:ss`.
pub fn trash(p: &Path, home: &Path, when: &str) -> io::Result<Trashed> {
    let abs = std::path::absolute(p)?;
    let meta = std::fs::symlink_metadata(&abs)?;
    // The home trash's drive: its nearest existing ancestor's.
    let home_dev = home
        .ancestors()
        .find_map(|a| std::fs::metadata(a).ok())
        .map(|m| m.dev());
    if home_dev == Some(meta.dev()) {
        return trash_in(&abs, home, &abs.to_string_lossy(), when);
    }
    let top = mount_point(&abs, meta.dev());
    let uid = rustix::process::getuid().as_raw();
    let trash = top.join(format!(".Trash-{uid}"));
    // The spec: a per-user trash at the top of the drive, 0700.
    if !trash.is_dir() {
        std::fs::create_dir(&trash)?;
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&trash, std::fs::Permissions::from_mode(0o700))?;
    }
    // Paths in a drive's trash are relative to the drive's top.
    let rel = abs.strip_prefix(&top).unwrap_or(&abs).to_string_lossy();
    trash_in(&abs, &trash, &rel, when)
}

/// The top of the drive `p` is on: the highest ancestor on the same device.
fn mount_point(p: &Path, dev: u64) -> PathBuf {
    let mut top = p.to_path_buf();
    for a in p.ancestors().skip(1) {
        match std::fs::metadata(a) {
            Ok(m) if m.dev() == dev => top = a.to_path_buf(),
            _ => break,
        }
    }
    top
}

fn trash_in(abs: &Path, trash: &Path, shown: &str, when: &str) -> io::Result<Trashed> {
    let files = trash.join("files");
    let info = trash.join("info");
    std::fs::create_dir_all(&files)?;
    std::fs::create_dir_all(&info)?;
    let name = file_name(abs)?;
    let body = format!(
        "[Trash Info]\nPath={}\nDeletionDate={when}\n",
        encode(shown)
    );
    for n in 1u32.. {
        let candidate = if n == 1 {
            name.clone()
        } else {
            format!("{name}.{n}")
        };
        let info_path = info.join(format!("{candidate}.trashinfo"));
        // create_new: two programs trashing at once can't pick the same name.
        let created = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&info_path);
        match created {
            Ok(mut f) => {
                f.write_all(body.as_bytes())?;
                let to = files.join(&candidate);
                if let Err(e) = rename_noreplace(abs, &to) {
                    let _ = std::fs::remove_file(&info_path);
                    // A stray file in files/ with no info: try the next name.
                    if e.kind() == io::ErrorKind::AlreadyExists {
                        continue;
                    }
                    return Err(e);
                }
                return Ok(Trashed {
                    from: abs.to_path_buf(),
                    to,
                    info: info_path,
                });
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    unreachable!()
}

/// Percent-encode a path for a .trashinfo file (RFC 2396, '/' kept).
pub fn encode(path: &str) -> String {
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

/// Undo of [`encode`], for paths in file:// URIs and trash info.
pub fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Some(v) = std::str::from_utf8(&b[i + 1..i + 3])
                .ok()
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// One thing in a Trash, as the Trash view lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrashItem {
    /// The file in the trash's `files`, named as it was (`name` is the
    /// original name, not the trash's `a.txt.2`).
    pub entry: Entry,
    /// Where it was, and so where Restore puts it.
    pub from: PathBuf,
    /// Its `.trashinfo`.
    pub info: PathBuf,
    /// `DeletionDate`, as written (`YYYY-MM-DDThh:mm:ss`).
    pub deleted: String,
}

/// The trashes to look in: the home trash, then each drive's
/// `.Trash-$uid` at its top (`tops`), where it exists. Each with the folder
/// its relative paths start from (`None` for the home trash, whose paths
/// are absolute).
pub fn trashes(home: &Path, tops: &[PathBuf]) -> Vec<(PathBuf, Option<PathBuf>)> {
    let uid = rustix::process::getuid().as_raw();
    let mut v = vec![(home.to_path_buf(), None)];
    for t in tops {
        let tr = t.join(format!(".Trash-{uid}"));
        if tr.is_dir() && !v.iter().any(|(p, _)| *p == tr) {
            v.push((tr, Some(t.clone())));
        }
    }
    v
}

/// What's in one trash: every `info/*.trashinfo` whose file is still in
/// `files`, newest first. `top` is the drive's top for a drive's trash.
pub fn list_trash(trash: &Path, top: Option<&Path>) -> Vec<TrashItem> {
    let Ok(rd) = std::fs::read_dir(trash.join("info")) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for e in rd.filter_map(Result::ok) {
        let fname = e.file_name().to_string_lossy().into_owned();
        let Some(stem) = fname.strip_suffix(".trashinfo") else {
            continue;
        };
        let file = trash.join("files").join(stem);
        if std::fs::symlink_metadata(&file).is_err() {
            continue;
        }
        let text = std::fs::read_to_string(e.path()).unwrap_or_default();
        let Some((path, deleted)) = parse_info(&text) else {
            continue;
        };
        let from = match top {
            Some(t) if !path.starts_with('/') => t.join(&path),
            _ => PathBuf::from(&path),
        };
        // Restore writes there: no climbing out with "..", and a home
        // trash's paths must be absolute.
        if !from.is_absolute()
            || from
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            continue;
        }
        let name = from
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| stem.to_string());
        out.push(TrashItem {
            entry: entry(&file, name),
            from,
            info: e.path(),
            deleted,
        });
    }
    // The ISO dates sort as text.
    out.sort_by(|a, b| b.deleted.cmp(&a.deleted));
    out
}

/// `Path` (decoded) and `DeletionDate` from a .trashinfo.
pub fn parse_info(text: &str) -> Option<(String, String)> {
    let mut lines = text.lines().map(str::trim);
    if lines.next() != Some("[Trash Info]") {
        return None;
    }
    let (mut path, mut date) = (None, String::new());
    for l in lines {
        if let Some(v) = l.strip_prefix("Path=") {
            path = Some(decode(v));
        } else if let Some(v) = l.strip_prefix("DeletionDate=") {
            date = v.to_string();
        }
    }
    path.filter(|p| !p.is_empty()).map(|p| (p, date))
}

/// Put a trashed thing back where it was. If something new has that name
/// now, it comes back as "name 2" beside it; a folder that's gone is made
/// again. Returns where it landed.
pub fn restore(t: &TrashItem) -> io::Result<PathBuf> {
    let dir = t.from.parent().ok_or_else(|| {
        err(
            io::ErrorKind::InvalidInput,
            "it has no folder to go back to",
        )
    })?;
    std::fs::create_dir_all(dir)?;
    let name = file_name(&t.from)?;
    loop {
        let to = if exists(&t.from) {
            free_name(dir, &name)
        } else {
            t.from.clone()
        };
        match rename_noreplace(&t.entry.path, &to) {
            Ok(()) => {
                let _ = std::fs::remove_file(&t.info);
                return Ok(to);
            }
            // Taken between the check and the move: pick again.
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
}

/// Delete a trashed thing for good: its file (a whole folder too), then its
/// info.
pub fn delete_forever(t: &TrashItem) -> io::Result<()> {
    match remove_tree(&t.entry.path) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let _ = std::fs::remove_file(&t.info);
    Ok(())
}

/// Empty one trash: everything in `files` and `info` (strays with no info
/// too). The trash's own folders stay. Keeps going past what it can't
/// delete and returns how many things that was.
pub fn empty_trash(trash: &Path) -> usize {
    let mut failed = 0;
    for sub in ["files", "info"] {
        let Ok(rd) = std::fs::read_dir(trash.join(sub)) else {
            continue;
        };
        for e in rd.filter_map(Result::ok) {
            if remove_tree(&e.path()).is_err() && sub == "files" {
                failed += 1;
            }
        }
    }
    let _ = std::fs::remove_file(trash.join("directorysizes"));
    failed
}
