//! `fs.delete` and `fs.replace_text_file`: the two providers that destroy a
//! user's file. `capd` keeps a copy before either runs, when the location is
//! outside the project (docs/milestones/m2-guardrails.md §3); these only
//! refuse anything that isn't a plain file, and never follow a symlink.

use std::fs::File;
use std::io::Write;
use std::os::fd::OwnedFd;

use rustix::fs::{AtFlags, FileType, Mode, OFlags};
use rustix::io::Errno;
use serde_json::{Value, json};

use crate::{Error, Request, failed, is_filename};

/// The file `name` in `dir` must be a plain file (not a folder or symlink).
fn plain_file(dir: &OwnedFd, name: &str) -> Result<rustix::fs::Stat, Error> {
    if !is_filename(name) {
        return Err(Error::new(
            "bad_request",
            "the name must be a single file name",
        ));
    }
    let stat = rustix::fs::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW).map_err(|e| match e {
        Errno::NOENT => Error::new("not_found", format!("there's nothing named {name}")),
        e => failed(e),
    })?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
        return Err(Error::new(
            "not_a_file",
            format!("{name} isn't a file (folders and symlinks aren't changed this way)"),
        ));
    }
    Ok(stat)
}

/// Deletes one file. `capd` adds the snapshot's ID to the output.
pub fn delete(mut request: Request) -> Result<Value, Error> {
    let location = request.str("/location")?.to_owned();
    let name = request.str("/name")?.to_owned();
    let dir = request.folder()?;
    plain_file(&dir, &name)?;
    rustix::fs::unlinkat(&dir, name.as_str(), AtFlags::empty()).map_err(failed)?;
    Ok(json!({ "location": location, "path": request.display_path(&name) }))
}

pub fn replace(mut request: Request) -> Result<Value, Error> {
    let location = request.str("/location")?.to_owned();
    let name = request.str("/name")?.to_owned();
    let text = request.str("/text")?.to_owned();
    let dir = request.folder()?;
    let stat = plain_file(&dir, &name)?;
    let tmp = format!(".{name}.wx-new");
    let _ = rustix::fs::unlinkat(&dir, tmp.as_str(), AtFlags::empty());
    let fd = rustix::fs::openat(
        &dir,
        tmp.as_str(),
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::from_raw_mode(stat.st_mode & 0o777),
    )
    .map_err(failed)?;
    let mut f = File::from(fd);
    let written = f.write_all(text.as_bytes()).and_then(|()| f.sync_all());
    let renamed = written.map_err(failed).and_then(|()| {
        rustix::fs::renameat(&dir, tmp.as_str(), &dir, name.as_str()).map_err(failed)
    });
    if let Err(e) = renamed {
        let _ = rustix::fs::unlinkat(&dir, tmp.as_str(), AtFlags::empty());
        return Err(e);
    }
    Ok(json!({ "location": location, "path": request.display_path(&name), "bytes": text.len() }))
}
