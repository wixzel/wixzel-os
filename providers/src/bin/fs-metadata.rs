//! Provider for `os.fs.metadata.read`: the kind, size and modification time of
//! the one file whose handle it's given. It never sees a path.

use rustix::fs::FileType;
use serde_json::json;
use wx_provider::{Error, serve};

fn main() -> std::process::ExitCode {
    serve(|mut request| {
        let file = request.take_handle("/file")?;
        let st = rustix::fs::fstat(&file).map_err(|e| Error::new("failed", e.to_string()))?;
        let kind = match FileType::from_raw_mode(st.st_mode) {
            FileType::RegularFile => "file",
            FileType::Directory => "directory",
            FileType::Symlink => "symlink",
            _ => "other",
        };
        Ok(json!({ "kind": kind, "size": st.st_size, "modified_unix": st.st_mtime }))
    })
}
