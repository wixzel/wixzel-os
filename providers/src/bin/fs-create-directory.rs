//! Provider for `fs.create_directory`: makes one folder, by name, inside the
//! location folder whose handle it's given. `capd` has already checked the
//! name; it's checked again here because providers don't trust their input.

use rustix::fs::Mode;
use rustix::io::Errno;
use serde_json::json;
use wx_provider::{Error, serve};

fn is_filename(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && name != "."
        && name != ".."
        && !name.contains(['/', '\0'])
}

fn main() -> std::process::ExitCode {
    serve(|mut request| {
        let location = request.str("/location")?.to_owned();
        let name = request.str("/name")?.to_owned();
        if !is_filename(&name) {
            return Err(Error::new(
                "bad_request",
                "the name must be a single folder name",
            ));
        }
        let dir = request.take_handle("/location")?;
        match rustix::fs::mkdirat(&dir, name.as_str(), Mode::from_raw_mode(0o755)) {
            Ok(()) => Ok(json!({ "location": location, "name": name })),
            Err(Errno::EXIST) => Err(Error::new(
                "exists",
                format!("a folder or file named {name} already exists"),
            )),
            Err(e) => Err(Error::new("failed", e.to_string())),
        }
    })
}
