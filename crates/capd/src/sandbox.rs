//! Runs a provider once, in a fresh bubblewrap sandbox (ADR-0009).
//!
//! The provider's standard input and output are one end of a socketpair:
//! `capd` sends `{"input", "handles"}` with the handles attached, and the
//! provider answers `{"ok": …}` or `{"error": {"code", "message"}}`.

use std::collections::BTreeMap;
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

pub const BWRAP: &str = "/usr/bin/bwrap";

/// Why a provider call didn't produce output.
#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    /// The sandbox couldn't be started or talked to.
    Sandbox(String),
    /// The provider ran past its time limit and was killed.
    Timeout,
    /// The provider exited or replied with something that isn't a reply.
    BadReply(String),
    /// The provider reported an error of its own.
    Provider { code: String, message: String },
}

/// What a provider's sandbox gets beyond the basics, from its manifest.
#[derive(Debug, Default)]
pub struct Extras {
    /// A read-only `/sys`.
    pub system: bool,
    pub ssh: Option<Ssh>,
}

/// The user's SSH agent and known hosts, and the network, for pushing.
#[derive(Debug)]
pub struct Ssh {
    pub agent: PathBuf,
    pub known_hosts: PathBuf,
}

/// Where a provider finds them.
pub const SSH_AGENT: &str = "/run/wx/ssh-agent.sock";
pub const KNOWN_HOSTS: &str = "/run/wx/known_hosts";

/// What ssh needs from `/etc` to look up the user and resolve names.
const SSH_ETC: &[&str] = &[
    "/etc/passwd",
    "/etc/group",
    "/etc/hosts",
    "/etc/resolv.conf",
    "/etc/nsswitch.conf",
];

/// The sandbox's arguments to bubblewrap: no network, no home, no privileges.
/// `extras` adds a read-only `/sys`, or the SSH agent and the network.
pub fn bwrap_args(exec: &Path, extras: &Extras) -> Vec<String> {
    let mut args: Vec<String> = [
        "--unshare-all",
        "--die-with-parent",
        "--new-session",
        "--clearenv",
        "--cap-drop",
        "ALL",
        "--ro-bind",
        "/usr",
        "/usr",
        "--symlink",
        "usr/lib",
        "/lib",
        "--symlink",
        "usr/lib64",
        "/lib64",
        "--symlink",
        "usr/bin",
        "/bin",
        "--proc",
        "/proc",
        "--dev",
        "/dev",
        "--tmpfs",
        "/tmp",
        "--chdir",
        "/",
        "--ro-bind",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect();
    args.push(exec.display().to_string());
    args.push("/run/provider".to_owned());
    if extras.system {
        args.extend(["--ro-bind", "/sys", "/sys"].map(str::to_owned));
    }
    if let Some(ssh) = &extras.ssh {
        args.push("--share-net".to_owned());
        for (from, to) in [(&ssh.agent, SSH_AGENT), (&ssh.known_hosts, KNOWN_HOSTS)] {
            args.extend([
                "--ro-bind".to_owned(),
                from.display().to_string(),
                to.to_owned(),
            ]);
        }
        for file in SSH_ETC {
            args.extend(["--ro-bind-try", file, file].map(str::to_owned));
        }
    }
    args.extend(["--".to_owned(), "/run/provider".to_owned()]);
    args
}

/// Runs `exec` once with `input` and `handles` (input pointer → descriptor).
pub fn run(
    exec: &Path,
    input: &Value,
    handles: BTreeMap<String, OwnedFd>,
    extras: &Extras,
    timeout: Duration,
) -> Result<Value, Failure> {
    let sandbox = |e: io::Error| Failure::Sandbox(e.to_string());
    let (ours, theirs) = wx_ipc::pair().map_err(sandbox)?;
    let theirs_out = theirs.try_clone().map_err(sandbox)?;

    let mut child = Command::new(BWRAP)
        .args(bwrap_args(exec, extras))
        .stdin(Stdio::from(theirs))
        .stdout(Stdio::from(theirs_out))
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| Failure::Sandbox(format!("can't start {BWRAP}: {e}")))?;

    let result = exchange(&ours, input, handles, timeout);
    finish(&mut child, result.is_err());
    result
}

fn exchange(
    sock: &OwnedFd,
    input: &Value,
    handles: BTreeMap<String, OwnedFd>,
    timeout: Duration,
) -> Result<Value, Failure> {
    let index: BTreeMap<&String, usize> = handles.keys().enumerate().map(|(i, k)| (k, i)).collect();
    let request = json!({ "input": input, "handles": index }).to_string();
    let fds: Vec<_> = handles.values().map(AsFd::as_fd).collect();
    wx_ipc::send(sock, request.as_bytes(), &fds)
        .map_err(|e| Failure::Sandbox(format!("can't reach the provider: {e}")))?;
    drop(fds);
    drop(handles); // the provider holds its own copies now

    wx_ipc::set_recv_timeout(sock, timeout).map_err(|e| Failure::Sandbox(e.to_string()))?;
    let reply = match wx_ipc::recv(sock) {
        Ok(Some(m)) => m,
        Ok(None) => {
            return Err(Failure::BadReply(
                "the provider exited without replying".into(),
            ));
        }
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
            ) =>
        {
            return Err(Failure::Timeout);
        }
        Err(e) => return Err(Failure::BadReply(e.to_string())),
    };
    if !reply.handles.is_empty() {
        return Err(Failure::BadReply(
            "providers can't send handles back".into(),
        ));
    }
    let reply: Value = serde_json::from_slice(&reply.bytes)
        .map_err(|_| Failure::BadReply("the reply isn't JSON".into()))?;
    if let Some(ok) = reply.get("ok") {
        return Ok(ok.clone());
    }
    let err = reply.get("error");
    let field = |name: &str| {
        err.and_then(|e| e.get(name))
            .and_then(Value::as_str)
            .map(|s| s.chars().take(200).collect::<String>())
    };
    match (field("code"), field("message")) {
        (Some(code), Some(message)) => Err(Failure::Provider { code, message }),
        _ => Err(Failure::BadReply(
            "the reply has neither ok nor error".into(),
        )),
    }
}

/// Reaps the sandbox. A provider that failed or won't exit is killed.
fn finish(child: &mut Child, kill_now: bool) {
    if !kill_now {
        let deadline = Instant::now() + Duration::from_millis(500);
        while Instant::now() < deadline {
            if let Ok(Some(_)) = child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}
