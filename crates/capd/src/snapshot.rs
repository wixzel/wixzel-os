//! Copies kept before a call deletes or overwrites a user's file outside the
//! project, and putting them back (T11; docs/milestones/m2-guardrails.md §3).
//!
//! Each snapshot is a folder `ID/` holding `data` (the file, a reflink copy
//! where the filesystem allows it) and `record.json` (who, what, where).

use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use rustix::fs::{AtFlags, FileType, Mode, OFlags, RenameFlags};
use rustix::io::Errno;
use serde_json::{Value, json};

/// A file bigger than this is only kept when it can be reflinked.
pub const MAX_COPY: u64 = 1 << 30;
/// Snapshots older than this are removed when capd starts.
pub const KEEP_SECS: u64 = 30 * 24 * 3600;

pub struct Store {
    dir: PathBuf,
}

/// Where the file is: a location under the home, an optional folder in it,
/// and the file's name.
#[derive(Clone, Debug)]
pub struct Place {
    /// As the user knows it, such as `~/Documents`.
    pub location: String,
    pub folder: Option<String>,
    pub name: String,
}

impl Place {
    pub fn shown(&self) -> String {
        match &self.folder {
            Some(f) => format!("{}/{f}/{}", self.location, self.name),
            None => format!("{}/{}", self.location, self.name),
        }
    }
}

fn nofollow_dir() -> OFlags {
    OFlags::DIRECTORY | OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC
}

/// The folder `folder` inside `location`, never through a symlink.
pub fn open_folder(location: &OwnedFd, folder: Option<&str>) -> Result<OwnedFd, String> {
    match folder {
        None => rustix::fs::openat(location, ".", nofollow_dir(), Mode::empty())
            .map_err(|e| e.to_string()),
        Some(name) if !is_filename(name) => Err("a folder must be a single name".into()),
        Some(name) => rustix::fs::openat(location, name, nofollow_dir(), Mode::empty())
            .map_err(|e| format!("{name}: {e} (symlinks aren't followed)")),
    }
}

fn is_filename(name: &str) -> bool {
    !name.is_empty() && name.len() <= 255 && name != "." && name != ".." && !name.contains('/')
}

fn random_hex(n: usize) -> String {
    let mut bytes = vec![0u8; n];
    let _ = File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut bytes));
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Copies `src` into the new file `dest`: a reflink if possible.
fn clone_into(src: &OwnedFd, dest: &OwnedFd, size: u64) -> Result<(), String> {
    if rustix::fs::ioctl_ficlone(dest, src).is_ok() {
        return Ok(());
    }
    if size > MAX_COPY {
        return Err(format!(
            "it's {} MB and this filesystem can't keep a cheap copy",
            size >> 20
        ));
    }
    let mut from = File::from(src.try_clone().map_err(|e| e.to_string())?);
    let mut to = File::from(dest.try_clone().map_err(|e| e.to_string())?);
    std::io::copy(&mut from, &mut to)
        .and_then(|_| to.sync_all())
        .map(|_| ())
        .map_err(|e| e.to_string())
}

pub fn valid_id(id: &str) -> bool {
    id.len() <= 48
        && id.starts_with("f-")
        && id[2..]
            .chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c) || c == '-')
}

impl Store {
    /// Opens the store in `dir`, removing snapshots older than [`KEEP_SECS`].
    pub fn open(dir: PathBuf, now: u64) -> Result<Store, String> {
        if !dir.exists() {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&dir)
                .map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let store = Store { dir };
        for r in store.records() {
            let old = r["ts"]
                .as_u64()
                .is_some_and(|t| now.saturating_sub(t) > KEEP_SECS);
            if old && let Some(id) = r["id"].as_str().filter(|i| valid_id(i)) {
                let _ = std::fs::remove_dir_all(store.dir.join(id));
            }
        }
        Ok(store)
    }

    /// Keeps a copy of `place.name` in `folder` before it's destroyed.
    /// `Ok(None)`: nothing is there, so nothing needs keeping. Anything but a
    /// regular file is refused.
    pub fn take(
        &self,
        folder: &OwnedFd,
        place: &Place,
        about: Value,
        now: u64,
    ) -> Result<Option<String>, String> {
        let name = place.name.as_str();
        if !is_filename(name) {
            return Err("the name must be a single file name".into());
        }
        let stat = match rustix::fs::statat(folder, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(s) => s,
            Err(Errno::NOENT) => return Ok(None),
            Err(e) => return Err(format!("{name}: {e}")),
        };
        if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
            return Err(format!(
                "{name} isn't a file; only files can be changed this way"
            ));
        }
        let src = rustix::fs::openat(
            folder,
            name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(|e| format!("{name}: {e}"))?;
        let id = format!("f-{now}-{}", random_hex(3));
        let dir = self.dir.join(&id);
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .map_err(|e| format!("can't keep a copy: {e}"))?;
        let result = (|| {
            let data = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(dir.join("data"))
                .map_err(|e| e.to_string())?;
            clone_into(&src, &OwnedFd::from(data), stat.st_size as u64)?;
            let mut record = about;
            record["id"] = id.clone().into();
            record["ts"] = now.into();
            record["path"] = place.shown().into();
            record["location"] = place.location.clone().into();
            record["folder"] = json!(place.folder);
            record["name"] = place.name.clone().into();
            record["bytes"] = (stat.st_size as u64).into();
            record["mode"] = (stat.st_mode & 0o7777).into();
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(dir.join("record.json"))
                .map_err(|e| e.to_string())?;
            f.write_all(record.to_string().as_bytes())
                .and_then(|()| f.sync_all())
                .map_err(|e| e.to_string())
        })();
        match result {
            Ok(()) => Ok(Some(id)),
            Err(e) => {
                let _ = std::fs::remove_dir_all(&dir);
                Err(format!("can't keep a copy of {}: {e}", place.shown()))
            }
        }
    }

    fn records(&self) -> Vec<Value> {
        let mut list: Vec<Value> = std::fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| valid_id(&e.file_name().to_string_lossy()))
            .filter_map(|e| std::fs::read_to_string(e.path().join("record.json")).ok())
            .filter_map(|t| serde_json::from_str(&t).ok())
            .collect();
        list.sort_by(|a: &Value, b: &Value| {
            (b["ts"].as_u64(), b["id"].as_str()).cmp(&(a["ts"].as_u64(), a["id"].as_str()))
        });
        list
    }

    /// Every snapshot, newest first.
    pub fn list(&self) -> Value {
        json!({ "snapshots": self.records() })
    }

    pub fn record(&self, id: &str) -> Result<Value, String> {
        if !valid_id(id) {
            return Err("not a snapshot id".into());
        }
        let text = std::fs::read_to_string(self.dir.join(id).join("record.json"))
            .map_err(|_| format!("no snapshot {id}"))?;
        serde_json::from_str(&text).map_err(|e| e.to_string())
    }

    /// Puts snapshot `id` back in `folder` (opened by the caller from the
    /// record's location). Each snapshot is put back once. Whatever has the
    /// name now (the new content of an overwritten file, or something made
    /// since) is kept as a new snapshot first, so nothing is lost and the
    /// undo can be undone. Returns (path, that new snapshot).
    pub fn restore(
        &self,
        id: &str,
        folder: &OwnedFd,
        about: Value,
        now: u64,
    ) -> Result<(String, Option<String>), String> {
        let mut record = self.record(id)?;
        if record.get("restored").is_some_and(|r| !r.is_null()) {
            return Err(format!("{id} was already put back"));
        }
        let name = record["name"].as_str().unwrap_or("").to_owned();
        if !is_filename(&name) {
            return Err("the snapshot's record is damaged".into());
        }
        let place = Place {
            location: record["location"].as_str().unwrap_or("").to_owned(),
            folder: record["folder"].as_str().map(str::to_owned),
            name: name.clone(),
        };
        let data = rustix::fs::open(
            self.dir.join(id).join("data"),
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(|e| format!("the snapshot's copy is missing: {e}"))?;
        let size = rustix::fs::fstat(&data).map_err(|e| e.to_string())?.st_size as u64;
        let mode = record["mode"].as_u64().unwrap_or(0o644) as u32 & 0o777;
        let tmp = format!(".{name}.wx-undo-{}", random_hex(3));
        let fd = rustix::fs::openat(
            folder,
            tmp.as_str(),
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::from_raw_mode(mode),
        )
        .map_err(|e| format!("can't write in {}: {e}", place.location))?;
        let cleanup = || {
            let _ = rustix::fs::unlinkat(folder, tmp.as_str(), AtFlags::empty());
        };
        if let Err(e) = clone_into(&data, &fd, size) {
            cleanup();
            return Err(e);
        }
        // What's there now is kept (and must be a plain file to be replaced).
        let kept = match self.take(folder, &place, about, now) {
            Ok(k) => k,
            Err(e) => {
                cleanup();
                return Err(e);
            }
        };
        let flags = match kept {
            Some(_) => RenameFlags::empty(),
            None => RenameFlags::NOREPLACE,
        };
        if let Err(e) =
            rustix::fs::renameat_with(folder, tmp.as_str(), folder, name.as_str(), flags)
        {
            cleanup();
            if let Some(k) = &kept {
                self.discard(k);
            }
            return Err(match e {
                Errno::EXIST => format!("something named {name} appeared meanwhile; try again"),
                e => format!("{}: {e}", place.shown()),
            });
        }
        record["restored"] = now.into();
        let file = self.dir.join(id).join("record.json");
        let tmp_record = self.dir.join(id).join("record.json.tmp");
        let _ = std::fs::write(&tmp_record, record.to_string())
            .and_then(|()| std::fs::rename(&tmp_record, &file));
        Ok((place.shown(), kept))
    }

    /// Removes snapshot `id` (when the call it was for didn't happen).
    pub fn discard(&self, id: &str) {
        if valid_id(id) {
            let _ = std::fs::remove_dir_all(self.dir.join(id));
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dev::temp_dir;

    fn dir_fd(p: &Path) -> OwnedFd {
        rustix::fs::open(p, nofollow_dir(), Mode::empty()).unwrap()
    }

    #[test]
    fn a_deleted_file_comes_back_once() {
        let t = temp_dir("snap");
        let home = t.join("docs");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join("a.txt"), "hello").unwrap();
        let store = Store::open(t.join("snaps"), 100).unwrap();
        let place = Place {
            location: "~/Documents".into(),
            folder: None,
            name: "a.txt".into(),
        };
        let fd = dir_fd(&home);
        let id = store
            .take(&fd, &place, json!({ "kind": "delete" }), 100)
            .unwrap()
            .unwrap();
        std::fs::remove_file(home.join("a.txt")).unwrap();
        let (path, kept) = store.restore(&id, &fd, json!({}), 101).unwrap();
        assert_eq!(path, "~/Documents/a.txt");
        assert!(kept.is_none());
        assert_eq!(
            std::fs::read_to_string(home.join("a.txt")).unwrap(),
            "hello"
        );
        assert!(store.restore(&id, &fd, json!({}), 102).is_err());
        assert_eq!(store.list()["snapshots"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn what_has_the_name_now_is_kept_before_restoring() {
        let t = temp_dir("snap");
        let home = t.join("docs");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join("a.txt"), "old").unwrap();
        let store = Store::open(t.join("snaps"), 100).unwrap();
        let place = Place {
            location: "~/Documents".into(),
            folder: None,
            name: "a.txt".into(),
        };
        let fd = dir_fd(&home);
        let id = store.take(&fd, &place, json!({}), 100).unwrap().unwrap();
        std::fs::write(home.join("a.txt"), "new").unwrap();
        let (_, kept) = store.restore(&id, &fd, json!({}), 101).unwrap();
        assert_eq!(std::fs::read_to_string(home.join("a.txt")).unwrap(), "old");
        store.restore(&kept.unwrap(), &fd, json!({}), 102).unwrap();
        assert_eq!(std::fs::read_to_string(home.join("a.txt")).unwrap(), "new");
    }

    #[test]
    fn missing_files_need_no_snapshot_and_odd_ones_are_refused() {
        let t = temp_dir("snap");
        let home = t.join("docs");
        std::fs::create_dir_all(home.join("sub")).unwrap();
        std::os::unix::fs::symlink("/etc/passwd", home.join("link")).unwrap();
        let store = Store::open(t.join("snaps"), 0).unwrap();
        let fd = dir_fd(&home);
        let place = |n: &str| Place {
            location: "~/D".into(),
            folder: None,
            name: n.into(),
        };
        assert_eq!(store.take(&fd, &place("none"), json!({}), 0), Ok(None));
        assert!(store.take(&fd, &place("sub"), json!({}), 0).is_err());
        assert!(store.take(&fd, &place("link"), json!({}), 0).is_err());
        assert!(store.take(&fd, &place(".."), json!({}), 0).is_err());
    }

    #[test]
    fn old_snapshots_are_pruned_and_ids_checked() {
        let t = temp_dir("snap");
        std::fs::create_dir_all(t.join("docs")).unwrap();
        std::fs::write(t.join("docs/a"), "x").unwrap();
        let store = Store::open(t.join("snaps"), 0).unwrap();
        let place = Place {
            location: "~/D".into(),
            folder: None,
            name: "a".into(),
        };
        let id = store
            .take(&dir_fd(&t.join("docs")), &place, json!({}), 10)
            .unwrap()
            .unwrap();
        assert!(t.join("snaps").join(&id).exists());
        Store::open(t.join("snaps"), 10 + KEEP_SECS + 1).unwrap();
        assert!(!t.join("snaps").join(&id).exists());
        for bad in ["../x", "f-../../etc", "1234-5", "f-ABC"] {
            assert!(!valid_id(bad), "{bad}");
        }
    }
}
