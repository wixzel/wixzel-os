//! What every provider needs: read one request from `capd`, answer it, exit.
//!
//! `capd` starts each provider in a fresh sandbox with its standard input and
//! output connected to a socket. The request is `{"input", "handles"}`, where
//! `handles` maps an input pointer (such as `/file`) to a descriptor that came
//! with the message.

use std::collections::BTreeMap;
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::process::ExitCode;

use serde_json::{Value, json};

pub struct Request {
    pub input: Value,
    pub handles: BTreeMap<String, OwnedFd>,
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
    Ok(Request { input, handles })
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
