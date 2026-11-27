//! Provider for `fs.read_text`: the text of the one file whose handle it's
//! given, up to a limit. Its output is labelled untrusted: file text can carry
//! instructions aimed at an AI (prompt injection).

use std::fs::File;
use std::io::Read;

use rustix::fs::FileType;
use serde_json::json;
use wx_provider::{Error, OUTPUT_BUDGET, failed, serve};

const MAX_BYTES: usize = 32 * 1024;

fn main() -> std::process::ExitCode {
    serve(|mut request| {
        let fd = request.take_handle("/file")?;
        let st = rustix::fs::fstat(&fd).map_err(failed)?;
        if FileType::from_raw_mode(st.st_mode) != FileType::RegularFile {
            return Err(Error::new(
                "not_a_file",
                "only ordinary files can be read as text",
            ));
        }

        let mut bytes = Vec::with_capacity(MAX_BYTES + 1);
        File::from(fd)
            .take(MAX_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(failed)?;
        let mut truncated = bytes.len() > MAX_BYTES;
        bytes.truncate(MAX_BYTES);

        // A cut can split a character at the end; anything else invalid isn't text.
        let valid = match std::str::from_utf8(&bytes) {
            Ok(_) => bytes.len(),
            Err(e) if truncated && bytes.len() - e.valid_up_to() < 4 => e.valid_up_to(),
            Err(_) => return Err(Error::new("not_text", "the file isn't UTF-8 text")),
        };
        let mut text = String::from_utf8_lossy(&bytes[..valid]).into_owned();
        if text.contains('\0') {
            return Err(Error::new("not_text", "the file looks binary"));
        }
        // Escaping can make JSON much longer than the text; keep within budget.
        while serde_json::to_string(&text).map_or(0, |j| j.len()) > OUTPUT_BUDGET {
            let mut cut = text.len() / 2;
            while !text.is_char_boundary(cut) {
                cut -= 1;
            }
            text.truncate(cut);
            truncated = true;
        }
        Ok(json!({ "text": text, "truncated": truncated, "size": st.st_size.max(0) }))
    })
}
