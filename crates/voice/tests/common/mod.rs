//! Shared by the voice tests: where the models and the names set are, and a
//! stand-in for the model service.

#![allow(dead_code)]

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

use serde_json::{Value, json};

pub const MODEL: &str = "moonshine-tiny";

/// The models folder, if the CI model and the VAD are there. Missing models
/// skip the test, unless WX_VOICE_REQUIRE_MODELS is set (as in CI).
pub fn models() -> Option<PathBuf> {
    let dir = wx_voice::models::models_dir();
    let ok = dir.join(MODEL).join("test_wavs/0.wav").is_file()
        && dir.join(wx_voice::models::VAD).is_file();
    required(ok, &format!("models missing from {}", dir.display()))?;
    Some(dir)
}

/// The names set (dev/voice-names-set.sh), from $WX_VOICE_NAMES or
/// local/voice-names in the repository.
pub fn names_set() -> Option<PathBuf> {
    let dir = std::env::var_os("WX_VOICE_NAMES").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/voice-names"),
        PathBuf::from,
    );
    let ok = dir.join("n01.wav").is_file() && dir.join("commands/cmd-send.wav").is_file();
    required(ok, "the names set is missing: run dev/voice-names-set.sh")?;
    Some(dir)
}

fn required(ok: bool, why: &str) -> Option<()> {
    if ok {
        return Some(());
    }
    assert!(
        std::env::var_os("WX_VOICE_REQUIRE_MODELS").is_none(),
        "{why}"
    );
    eprintln!("skipped: {why}");
    None
}

/// A stand-in for a model task socket: answers each chat request with
/// `answer(heard)` as the message content, and sends each request body to
/// the test.
pub fn stand_in(
    dir: &Path,
    answer: impl Fn(&str) -> String + Send + 'static,
) -> (PathBuf, mpsc::Receiver<Value>) {
    let socket = dir.join("task.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        while let Ok((conn, _)) = listener.accept() {
            let mut reader = BufReader::new(conn);
            let mut length = 0;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 {
                    break;
                }
                if line == "\r\n" {
                    break;
                }
                if let Some(v) = line.to_lowercase().strip_prefix("content-length:") {
                    length = v.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let request: Value = serde_json::from_slice(&body).unwrap();
            let heard = request["messages"][1]["content"]
                .as_str()
                .unwrap_or("")
                .to_owned();
            let _ = tx.send(request);
            let reply = json!({ "choices": [{ "message": { "role": "assistant",
                                                           "content": answer(&heard) } }] })
            .to_string();
            let mut conn = reader.into_inner();
            let _ = write!(
                conn,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
                 Connection: close\r\n\r\n{reply}",
                reply.len()
            );
        }
    });
    (socket, rx)
}

/// What an honest cleanup does to a plain sentence: a capital and a full
/// stop, as `{"text": ...}`.
pub fn honest(heard: &str) -> String {
    let t = heard.trim().trim_end_matches(['.', '!', '?']);
    let mut c = t.chars();
    let text = match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str() + ".",
        None => String::new(),
    };
    json!({ "text": text }).to_string()
}
