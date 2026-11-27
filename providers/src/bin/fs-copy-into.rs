//! Provider for `fs.copy_into`: copies the file whose handle it's given into a
//! location, under a new name. It never replaces anything, and removes a copy
//! that didn't finish.

use std::fs::File;

use rustix::fs::{AtFlags, FileType, Mode, OFlags};
use rustix::io::Errno;
use serde_json::json;
use wx_provider::{Error, failed, is_filename, serve};

const MAX_BYTES: i64 = 512 * 1024 * 1024;

fn main() -> std::process::ExitCode {
    serve(|mut request| {
        let location = request.str("/location")?.to_owned();
        let name = request.str("/name")?.to_owned();
        if !is_filename(&name) {
            return Err(Error::new(
                "bad_request",
                "the name must be a single file name",
            ));
        }
        let source = request.take_handle("/file")?;
        let st = rustix::fs::fstat(&source).map_err(failed)?;
        if FileType::from_raw_mode(st.st_mode) != FileType::RegularFile {
            return Err(Error::new(
                "not_a_file",
                "only ordinary files can be copied",
            ));
        }
        if st.st_size > MAX_BYTES {
            return Err(Error::new(
                "too_large",
                "files over 512 MiB can't be copied yet",
            ));
        }

        let dir = request.folder()?;
        let flags =
            OFlags::CREATE | OFlags::EXCL | OFlags::WRONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let fd = rustix::fs::openat(&dir, name.as_str(), flags, Mode::from_raw_mode(0o644))
            .map_err(|e| match e {
                Errno::EXIST => {
                    Error::new("exists", format!("something named {name} already exists"))
                }
                e => failed(e),
            })?;
        let copied = std::io::copy(&mut File::from(source), &mut File::from(fd));
        match copied {
            Ok(bytes) => Ok(
                json!({ "location": location, "path": request.display_path(&name), "bytes": bytes }),
            ),
            Err(e) => {
                let _ = rustix::fs::unlinkat(&dir, name.as_str(), AtFlags::empty());
                Err(failed(e))
            }
        }
    })
}
