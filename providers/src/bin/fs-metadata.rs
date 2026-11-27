//! Provider for `os.fs.metadata.read`: the kind, size and modification time of
//! the one file whose handle it's given. It never sees a path.

use serde_json::json;
use wx_provider::{failed, kind, serve};

fn main() -> std::process::ExitCode {
    serve(|mut request| {
        let file = request.take_handle("/file")?;
        let st = rustix::fs::fstat(&file).map_err(failed)?;
        Ok(json!({ "kind": kind(st.st_mode), "size": st.st_size, "modified_unix": st.st_mtime }))
    })
}
