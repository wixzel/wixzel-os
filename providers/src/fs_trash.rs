//! `fs.trash` (ADR-0024): moves one file, folder or symlink from a location,
//! or one folder inside it, to the user's home Trash, the way the Files app
//! does (the freedesktop.org Trash spec): a `.trashinfo` claimed first in
//! `info/`, then a rename into `files/` that never replaces anything. It
//! works only through the two handles `capd` passes; the paths it writes
//! down come from `capd` too.

use std::fs::File;
use std::io::Write;
use std::os::fd::OwnedFd;
use std::time::{SystemTime, UNIX_EPOCH};

use rustix::fs::{AtFlags, Mode, OFlags, RenameFlags};
use rustix::io::Errno;
use serde_json::{Value, json};

use crate::{Error, Request, failed, is_filename, kind};

/// The handle `capd` passes the Trash as (capd's `TRASH_HANDLE`).
pub const TRASH: &str = "trash";
/// Most names tried for one item ("notes.txt", "notes.txt.2", …).
const TRIES: u32 = 1000;

/// A path as the Trash spec writes it: percent-encoded, `/` kept.
pub fn encode(path: &str) -> String {
    let mut out = String::new();
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `YYYY-MM-DDThh:mm:ss` in UTC: the provider's sandbox has no time zone.
pub fn deletion_date(t: SystemTime) -> String {
    let secs = t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let (days, rest) = ((secs / 86_400) as i64, secs % 86_400);
    // Howard Hinnant's days-to-civil.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}",
        rest / 3600,
        rest / 60 % 60,
        rest % 60
    )
}

fn sub(trash: &OwnedFd, name: &str) -> Result<OwnedFd, Error> {
    let flags = OFlags::DIRECTORY | OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    rustix::fs::openat(trash, name, flags, Mode::empty())
        .map_err(|e| Error::new("failed", format!("the Trash's {name} folder: {e}")))
}

/// Moves `/name` to the Trash.
pub fn trash(mut request: Request) -> Result<Value, Error> {
    let location = request.str("/location")?.to_owned();
    let name = request.str("/name")?.to_owned();
    if !is_filename(&name) {
        return Err(Error::new("bad_request", "the name must be a single name"));
    }
    let base = request
        .paths
        .get("/location")
        .cloned()
        .ok_or_else(|| Error::new("failed", "capd sent no path for the location"))?;
    let real = match request.opt_str("/folder") {
        Some(folder) => format!("{base}/{folder}/{name}"),
        None => format!("{base}/{name}"),
    };
    let shown = request.display_path(&name);
    let dir = request.folder()?;
    let stat =
        rustix::fs::statat(&dir, name.as_str(), AtFlags::SYMLINK_NOFOLLOW).map_err(
            |e| match e {
                Errno::NOENT => Error::new("not_found", format!("there's nothing named {shown}")),
                e => failed(e),
            },
        )?;
    let what = kind(stat.st_mode);
    let trash = request.take_handle(TRASH)?;
    let (files, info) = (sub(&trash, "files")?, sub(&trash, "info")?);
    let body = format!(
        "[Trash Info]\nPath={}\nDeletionDate={}\n",
        encode(&real),
        deletion_date(SystemTime::now())
    );
    for n in 1..=TRIES {
        let candidate = if n == 1 {
            name.clone()
        } else {
            format!("{name}.{n}")
        };
        let entry = format!("{candidate}.trashinfo");
        // Claimed with create-new: two at once can't take the same name.
        let fd = match rustix::fs::openat(
            &info,
            entry.as_str(),
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::from_raw_mode(0o600),
        ) {
            Ok(fd) => fd,
            Err(Errno::EXIST) => continue,
            Err(e) => return Err(failed(e)),
        };
        let mut f = File::from(fd);
        let drop_entry = || {
            let _ = rustix::fs::unlinkat(&info, entry.as_str(), AtFlags::empty());
        };
        if let Err(e) = f.write_all(body.as_bytes()).and_then(|()| f.sync_all()) {
            drop_entry();
            return Err(failed(e));
        }
        match rustix::fs::renameat_with(
            &dir,
            name.as_str(),
            &files,
            candidate.as_str(),
            RenameFlags::NOREPLACE,
        ) {
            Ok(()) => {
                return Ok(json!({
                    "location": location,
                    "path": shown,
                    "kind": what,
                    "trashed_as": candidate,
                    "summary": format!("Moved {shown} to the Trash. It can be put back from the Trash in Files."),
                }));
            }
            // A stray item in files/ with no entry: the next name.
            Err(Errno::EXIST) => drop_entry(),
            Err(Errno::XDEV) => {
                drop_entry();
                return Err(Error::new(
                    "other_drive",
                    format!("{shown} is on another drive than the Trash; nothing was moved"),
                ));
            }
            Err(Errno::NOENT) => {
                drop_entry();
                return Err(Error::new(
                    "not_found",
                    format!("there's nothing named {shown}"),
                ));
            }
            Err(e) => {
                drop_entry();
                return Err(failed(e));
            }
        }
    }
    Err(Error::new(
        "failed",
        format!("the Trash already holds {TRIES} items named {name}"),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn paths_are_encoded_as_the_spec_says() {
        assert_eq!(
            encode("/home/u/Desktop/best folder/ü%.txt"),
            "/home/u/Desktop/best%20folder/%C3%BC%25.txt"
        );
    }

    #[test]
    fn dates_are_civil_utc() {
        assert_eq!(deletion_date(UNIX_EPOCH), "1970-01-01T00:00:00");
        let t = UNIX_EPOCH + Duration::from_secs(1_795_862_500);
        assert_eq!(deletion_date(t), "2026-11-28T10:41:40");
        let leap = UNIX_EPOCH + Duration::from_secs(951_782_400);
        assert_eq!(deletion_date(leap), "2000-02-29T00:00:00");
    }
}
