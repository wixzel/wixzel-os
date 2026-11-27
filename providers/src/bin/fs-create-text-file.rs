//! Provider for `fs.create_text_file`: writes a new text file in a location,
//! or in one folder inside it. It never replaces or writes through anything
//! that's already there.

use std::fs::File;
use std::io::Write;

use rustix::fs::{Mode, OFlags};
use rustix::io::Errno;
use serde_json::json;
use wx_provider::{Error, failed, is_filename, serve};

fn main() -> std::process::ExitCode {
    serve(|mut request| {
        let location = request.str("/location")?.to_owned();
        let name = request.str("/name")?.to_owned();
        let text = request.str("/text")?.to_owned();
        if !is_filename(&name) {
            return Err(Error::new(
                "bad_request",
                "the name must be a single file name",
            ));
        }
        let dir = request.folder()?;
        // EXCL: fail if anything exists, including a symlink planted there.
        let flags =
            OFlags::CREATE | OFlags::EXCL | OFlags::WRONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let fd = rustix::fs::openat(&dir, name.as_str(), flags, Mode::from_raw_mode(0o644))
            .map_err(|e| match e {
                Errno::EXIST => {
                    Error::new("exists", format!("something named {name} already exists"))
                }
                e => failed(e),
            })?;
        if let Err(e) = File::from(fd).write_all(text.as_bytes()) {
            let _ = rustix::fs::unlinkat(&dir, name.as_str(), rustix::fs::AtFlags::empty());
            return Err(failed(e));
        }
        Ok(
            json!({ "location": location, "path": request.display_path(&name), "bytes": text.len() }),
        )
    })
}
