//! Provider for `fs.rename`: renames one thing inside a location or one folder
//! in it. It never replaces what's at the new name, and can't move anything
//! to another folder.

use rustix::fs::RenameFlags;
use rustix::io::Errno;
use serde_json::json;
use wx_provider::{Error, failed, is_filename, serve};

fn main() -> std::process::ExitCode {
    serve(|mut request| {
        let location = request.str("/location")?.to_owned();
        let from = request.str("/from")?.to_owned();
        let to = request.str("/to")?.to_owned();
        if !is_filename(&from) || !is_filename(&to) {
            return Err(Error::new("bad_request", "names must be single names"));
        }
        let dir = request.folder()?;
        rustix::fs::renameat_with(
            &dir,
            from.as_str(),
            &dir,
            to.as_str(),
            RenameFlags::NOREPLACE,
        )
        .map_err(|e| match e {
            Errno::NOENT => Error::new("not_found", format!("there's nothing named {from}")),
            Errno::EXIST => Error::new("exists", format!("something named {to} already exists")),
            e => failed(e),
        })?;
        Ok(json!({
            "location": location,
            "from": request.display_path(&from),
            "to": request.display_path(&to),
        }))
    })
}
