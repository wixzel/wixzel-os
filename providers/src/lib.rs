//! What every provider needs: read one request from `capd`, answer it, exit.
//!
//! `capd` starts each provider in a fresh sandbox with its standard input and
//! output connected to a socket. The request is `{"input", "handles"}`, where
//! `handles` maps an input pointer (such as `/file`) to a descriptor that came
//! with the message. `paths` gives some handles' real paths, to write down
//! (a trash entry's), never to open: the sandbox has none of them.

pub mod fs_destroy;
pub mod fs_trash;
pub mod git_push;
pub mod reader;

use std::collections::BTreeMap;
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::process::ExitCode;

use rustix::fs::{FileType, Mode, OFlags};
use rustix::io::Errno;
use serde_json::{Value, json};

pub struct Request {
    pub input: Value,
    pub handles: BTreeMap<String, OwnedFd>,
    pub paths: BTreeMap<String, String>,
}

/// An error the provider reports to `capd`: a short code and a plain message.
pub struct Error {
    pub code: &'static str,
    pub message: String,
}

impl Error {
    pub fn new(code: &'static str, message: impl Into<String>) -> Error {
        Error {
            code,
            message: message.into(),
        }
    }
}

impl Request {
    /// The handle for input pointer `pointer`.
    pub fn take_handle(&mut self, pointer: &str) -> Result<OwnedFd, Error> {
        self.handles
            .remove(pointer)
            .ok_or_else(|| Error::new("bad_request", format!("no handle for {pointer}")))
    }

    /// The string at input pointer `pointer`.
    pub fn str(&self, pointer: &str) -> Result<&str, Error> {
        self.input
            .pointer(pointer)
            .and_then(Value::as_str)
            .ok_or_else(|| Error::new("bad_request", format!("{pointer} must be a string")))
    }

    /// The string at `pointer`, if the caller gave one.
    pub fn opt_str(&self, pointer: &str) -> Option<&str> {
        self.input.pointer(pointer).and_then(Value::as_str)
    }

    /// The location folder (`/location`), or the optional `/folder` inside it.
    pub fn folder(&mut self) -> Result<OwnedFd, Error> {
        let location = self.take_handle("/location")?;
        match self.opt_str("/folder").map(str::to_owned) {
            None => Ok(location),
            Some(name) => open_folder(&location, &name),
        }
    }

    /// `name`, or `folder/name` when a folder was given: for outputs.
    pub fn display_path(&self, name: &str) -> String {
        match self.opt_str("/folder") {
            Some(folder) => format!("{folder}/{name}"),
            None => name.to_owned(),
        }
    }
}

/// Room for a provider's output: well under the 64 KiB message limit, leaving
/// space for `capd`'s reply around it.
pub const OUTPUT_BUDGET: usize = 48 * 1024;

/// Longest `summary` a listing returns: it fits in a new text file
/// (`fs.create_text_file` takes up to 16,384 characters).
pub const SUMMARY_MAX: usize = 16_000;

/// Lines as one text, a line each, for a listing's `summary`: the string a
/// plan's later step can use. Stops before `SUMMARY_MAX` and says so, as it
/// does when `more` (the listing itself stopped early).
pub fn summary(lines: &[String], more: bool, empty: &str) -> String {
    const NOTE: &str = "(more not shown)\n";
    if lines.is_empty() && !more {
        return format!("{empty}\n");
    }
    let mut text = String::new();
    let mut cut = more;
    for line in lines {
        if text.len() + line.len() + 1 > SUMMARY_MAX - NOTE.len() {
            cut = true;
            break;
        }
        text.push_str(line);
        text.push('\n');
    }
    if cut {
        text.push_str(NOTE);
    }
    text
}

/// A size in plain words: "4 bytes", "1.2 KB", "3.4 MB", "2.1 GB".
pub fn size_text(bytes: u64) -> String {
    let b = bytes as f64;
    match bytes {
        0..1_000 => format!("{bytes} bytes"),
        1_000..1_000_000 => format!("{:.1} KB", b / 1e3),
        1_000_000..1_000_000_000 => format!("{:.1} MB", b / 1e6),
        _ => format!("{:.1} GB", b / 1e9),
    }
}

/// Whether `name` is a single, ordinary file name. `capd` checks this too;
/// providers check again because they don't trust their input.
pub fn is_filename(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && name != "."
        && name != ".."
        && !name.contains(['/', '\0'])
}

/// Opens folder `name` inside `parent`, never through a symlink.
pub fn open_folder(parent: &OwnedFd, name: &str) -> Result<OwnedFd, Error> {
    if !is_filename(name) {
        return Err(Error::new("bad_request", "a folder must be a single name"));
    }
    let flags = OFlags::DIRECTORY | OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    rustix::fs::openat(parent, name, flags, Mode::empty()).map_err(|e| match e {
        Errno::NOENT => Error::new("not_found", format!("there's no folder named {name}")),
        Errno::NOTDIR | Errno::LOOP => Error::new(
            "not_a_folder",
            format!("{name} isn't a folder (symlinks aren't followed)"),
        ),
        e => Error::new("failed", format!("{name}: {e}")),
    })
}

/// The kind of file a `stat` mode describes, as the schemas name it.
pub fn kind(mode: u32) -> &'static str {
    match FileType::from_raw_mode(mode) {
        FileType::RegularFile => "file",
        FileType::Directory => "directory",
        FileType::Symlink => "symlink",
        _ => "other",
    }
}

/// Maps a system error to a provider error.
pub fn failed(e: impl std::fmt::Display) -> Error {
    Error::new("failed", e.to_string())
}

fn receive() -> io::Result<Request> {
    let bad = |m: &str| io::Error::new(io::ErrorKind::InvalidData, m.to_owned());
    let message = wx_ipc::recv(io::stdin().as_fd())?.ok_or_else(|| bad("no request"))?;
    let request: Value = serde_json::from_slice(&message.bytes).map_err(|_| bad("not JSON"))?;
    let mut fds: Vec<Option<OwnedFd>> = message.handles.into_iter().map(Some).collect();
    let mut handles = BTreeMap::new();
    if let Some(map) = request.get("handles").and_then(Value::as_object) {
        for (pointer, index) in map {
            let fd = index
                .as_u64()
                .and_then(|i| fds.get_mut(usize::try_from(i).ok()?))
                .and_then(Option::take)
                .ok_or_else(|| bad("handle index out of range"))?;
            handles.insert(pointer.clone(), fd);
        }
    }
    let input = request.get("input").cloned().unwrap_or(Value::Null);
    let paths = request
        .get("paths")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
        .collect();
    Ok(Request {
        input,
        handles,
        paths,
    })
}

/// Runs `handler` on the request from `capd` and sends back its answer.
pub fn serve(handler: impl FnOnce(Request) -> Result<Value, Error>) -> ExitCode {
    let reply = match receive() {
        Ok(request) => match handler(request) {
            Ok(output) => json!({ "ok": output }),
            Err(e) => json!({ "error": { "code": e.code, "message": e.message } }),
        },
        Err(e) => json!({ "error": { "code": "bad_request", "message": e.to_string() } }),
    };
    match wx_ipc::send(io::stdout().as_fd(), reply.to_string().as_bytes(), &[]) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_summary_is_a_line_each_and_says_when_its_cut() {
        let lines = vec!["Projects/".to_owned(), "todo.txt (4 bytes)".to_owned()];
        assert_eq!(
            summary(&lines, false, "Empty."),
            "Projects/\ntodo.txt (4 bytes)\n"
        );
        assert_eq!(
            summary(&lines, true, "Empty."),
            "Projects/\ntodo.txt (4 bytes)\n(more not shown)\n"
        );
        assert_eq!(
            summary(&[], false, "The folder is empty."),
            "The folder is empty.\n"
        );
        let many = vec!["x".repeat(100); 400];
        let text = summary(&many, false, "");
        assert!(text.len() <= SUMMARY_MAX && text.ends_with("(more not shown)\n"));
    }

    #[test]
    fn sizes_read_plainly() {
        assert_eq!(size_text(4), "4 bytes");
        assert_eq!(size_text(1_234), "1.2 KB");
        assert_eq!(size_text(3_400_000), "3.4 MB");
        assert_eq!(size_text(2_100_000_000), "2.1 GB");
    }
}
