//! Provider for `fs.rename`: renames one thing inside a location or one folder
//! in it, or moves it into one folder in the same location (`to_folder`). It
//! never replaces what's at the new name, never follows a symlinked folder,
//! and can't move anything out of the location.

use rustix::fs::RenameFlags;
use rustix::io::Errno;
use serde_json::json;
use wx_provider::{Error, failed, is_filename, open_folder, serve};

fn main() -> std::process::ExitCode {
    serve(|mut request| {
        let location = request.str("/location")?.to_owned();
        let from = request.str("/from")?.to_owned();
        let to = request.str("/to")?.to_owned();
        let to_folder = request.opt_str("/to_folder").map(str::to_owned);
        if !is_filename(&from) || !is_filename(&to) {
            return Err(Error::new("bad_request", "names must be single names"));
        }
        let place = request.take_handle("/location")?;
        let source = match request.opt_str("/folder") {
            Some(name) => Some(open_folder(&place, name)?),
            None => None,
        };
        let target = match &to_folder {
            Some(name) => Some(open_folder(&place, name)?),
            None => None,
        };
        let from_dir = source.as_ref().unwrap_or(&place);
        let to_dir = target.as_ref().unwrap_or(from_dir);
        rustix::fs::renameat_with(
            from_dir,
            from.as_str(),
            to_dir,
            to.as_str(),
            RenameFlags::NOREPLACE,
        )
        .map_err(|e| match e {
            Errno::NOENT => Error::new("not_found", format!("there's nothing named {from}")),
            Errno::EXIST => Error::new("exists", format!("something named {to} already exists")),
            Errno::INVAL => Error::new("bad_request", "a folder can't be moved into itself"),
            e => failed(e),
        })?;
        let shown_to = match &to_folder {
            Some(folder) => format!("{folder}/{to}"),
            None => request.display_path(&to),
        };
        Ok(json!({
            "location": location,
            "from": request.display_path(&from),
            "to": shown_to,
        }))
    })
}
