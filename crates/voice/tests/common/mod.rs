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

/// The names set (docs/milestones/m3-voice.md#test-data): the recordings in
/// tests/data/names, checked against its SHA256SUMS, or $WX_VOICE_NAMES (not
/// checked). Speech synthesis gives slightly different audio on every run, so
/// the set is generated once and stored; every machine tests the same audio.
pub fn names_set() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("WX_VOICE_NAMES") {
        return Some(PathBuf::from(dir));
    }
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/names");
    check_hashes(&dir);
    Some(dir)
}

/// Panics unless every file listed in DIR/SHA256SUMS has its listed hash,
/// and every file in DIR is listed (dotfiles such as .DS_Store aside).
pub fn check_hashes(dir: &Path) {
    use sha2::{Digest, Sha256};
    let sums = std::fs::read_to_string(dir.join("SHA256SUMS")).unwrap();
    let mut listed = Vec::new();
    for line in sums.lines() {
        let (want, name) = line.split_once("  ").unwrap();
        let got = Sha256::digest(std::fs::read(dir.join(name)).unwrap());
        let got: String = got.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(got, want, "{name} differs from its SHA256SUMS entry");
        listed.push(name.to_owned());
    }
    let mut found = Vec::new();
    for entry in walk(dir) {
        let name = entry
            .strip_prefix(dir)
            .unwrap()
            .to_string_lossy()
            .into_owned();
        if name != "SHA256SUMS" {
            found.push(name);
        }
    }
    listed.sort();
    found.sort();
    assert_eq!(
        found,
        listed,
        "files in {} not in SHA256SUMS",
        dir.display()
    );
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.file_name().unwrap().to_string_lossy().starts_with('.') {
            continue;
        }
        if path.is_dir() {
            out.extend(walk(&path));
        } else {
            out.push(path);
        }
    }
    out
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
