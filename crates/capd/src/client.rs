//! Client side of the broker protocol, used by `wxctl`, tests and `os-mcp`.

use std::os::fd::{BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::rpc;

pub struct Client {
    sock: OwnedFd,
    next_id: u64,
}

/// Where `capd` listens unless told otherwise.
pub fn default_socket() -> PathBuf {
    if let Some(path) = std::env::var_os("WX_CAPD_SOCKET") {
        return PathBuf::from(path);
    }
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(format!("/run/user/{}", rustix::process::getuid().as_raw()))
        });
    runtime.join("wixzel").join("capd.sock")
}

impl Client {
    pub fn connect(socket: &Path) -> std::io::Result<Client> {
        Ok(Client {
            sock: wx_ipc::connect(socket)?,
            next_id: 1,
        })
    }

    /// Sends one request with `handles` attached and waits for its reply.
    pub fn request(
        &mut self,
        method: &str,
        params: Value,
        handles: &[BorrowedFd<'_>],
    ) -> Result<Value, rpc::Error> {
        let id = self.next_id;
        self.next_id += 1;
        let request = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        let io = |e: std::io::Error| rpc::Error::new(rpc::INTERNAL, format!("capd: {e}"));
        wx_ipc::send(&self.sock, request.to_string().as_bytes(), handles).map_err(io)?;
        let reply = wx_ipc::recv(&self.sock)
            .map_err(io)?
            .ok_or_else(|| rpc::Error::new(rpc::INTERNAL, "capd closed the connection"))?;
        let reply: Value = serde_json::from_slice(&reply.bytes)
            .map_err(|_| rpc::Error::new(rpc::INTERNAL, "capd sent something that isn't JSON"))?;
        if reply.get("id") != Some(&json!(id)) {
            return Err(rpc::Error::new(
                rpc::INTERNAL,
                "capd answered a different request",
            ));
        }
        if let Some(err) = reply.get("error") {
            return Err(rpc::Error {
                code: err
                    .get("code")
                    .and_then(Value::as_i64)
                    .unwrap_or(rpc::INTERNAL),
                message: err
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                data: err.get("data").cloned(),
            });
        }
        Ok(reply.get("result").cloned().unwrap_or(Value::Null))
    }

    /// Calls a capability.
    pub fn call(
        &mut self,
        capability: &str,
        input: Value,
        handles: &[BorrowedFd<'_>],
    ) -> Result<Value, rpc::Error> {
        self.request(
            "capabilities.call",
            json!({ "capability": capability, "input": input }),
            handles,
        )
    }
}
