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
    /// A model task's socket, bound at [`MODEL_SOCKET`]. No network.
    pub model: Option<PathBuf>,
    /// The user's desktop session, for the everyday settings (ADR-0020).
    pub session: Option<Session>,
    /// Each directory handle's real path (handle name → path), sent with
    /// the handles for the provider to write down, never to open: the
    /// sandbox has none of them (ADR-0024).
    pub paths: BTreeMap<String, String>,
}

/// What a provider with a `session` resource gets (ADR-0020): the session's
/// sockets, a read-only `/sys`, and the settings files below, at their real
/// paths. No network, and nothing else of the home: not the rest of
/// `~/.config/wixzel` (policy, keys, models, agents, accounts), nor anything
/// any other app keeps there.
#[derive(Debug)]
pub struct Session {
    pub home: PathBuf,
    /// `$XDG_RUNTIME_DIR`, when the session has one.
    pub runtime: Option<PathBuf>,
    /// Whether the settings files are writable.
    pub write: bool,
}

/// Files in the home a session provider reads, and writes with `write`.
/// `capd` makes the first two, empty, when they're missing, so they can be
/// bound in; writing them never replaces the file, so it stays a file.
pub const SESSION_FILES: &[&str] = &[
    ".config/mimeapps.list",
    ".config/wixzel/display",
    ".config/hyprland-mimeapps.list",
];
/// How many of [`SESSION_FILES`] `capd` makes when they're missing.
pub const SESSION_FILES_MADE: usize = 2;
/// Folders in the home a session provider reads, and writes with `write`.
pub const SESSION_DIRS: &[&str] = &[".config/wixzel/voice"];
/// What a session provider only ever reads in the home.
pub const SESSION_READ: &[&str] = &[
    ".config/wixzel/theme",
    ".config/wixzel/wallpaper",
    ".local/share/applications",
];
/// In the session's runtime folder: PipeWire's sockets and Hyprland's.
const SESSION_SOCKETS: &[&str] = &["pipewire-0", "pipewire-0-manager", "hypr"];
/// The system D-Bus (NetworkManager, BlueZ, logind).
const SYSTEM_BUS: &str = "/run/dbus/system_bus_socket";
/// What programs need from `/etc`: who the user is, PipeWire's and the
/// desktop's defaults, the OS's name.
const SESSION_ETC: &[&str] = &[
    "/etc/passwd",
    "/etc/group",
    "/etc/nsswitch.conf",
    "/etc/machine-id",
    "/etc/os-release",
    "/etc/localtime",
    "/etc/pipewire",
    "/etc/xdg",
];

/// The arguments that give a provider the session.
fn session_args(s: &Session) -> Vec<String> {
    let mut args: Vec<String> = Vec::new();
    let mut add = |a: &str, from: &Path, to: &Path| {
        args.extend([
            a.to_owned(),
            from.display().to_string(),
            to.display().to_string(),
        ]);
    };
    add("--ro-bind", Path::new("/sys"), Path::new("/sys"));
    for f in SESSION_ETC {
        add("--ro-bind-try", Path::new(f), Path::new(f));
    }
    add(
        "--ro-bind-try",
        Path::new(SYSTEM_BUS),
        Path::new(SYSTEM_BUS),
    );
    if let Some(rt) = &s.runtime {
        for name in SESSION_SOCKETS {
            let p = rt.join(name);
            add("--ro-bind-try", &p, &p);
        }
    }
    let rw = if s.write {
        "--bind-try"
    } else {
        "--ro-bind-try"
    };
    for f in SESSION_FILES.iter().chain(SESSION_DIRS) {
        let p = s.home.join(f);
        add(rw, &p, &p);
    }
    for f in SESSION_READ {
        let p = s.home.join(f);
        add("--ro-bind-try", &p, &p);
    }
    let home = s.home.display().to_string();
    let mut env = vec![
        ("HOME", home.clone()),
        ("XDG_CONFIG_HOME", format!("{home}/.config")),
        ("XDG_DATA_HOME", format!("{home}/.local/share")),
        ("XDG_CURRENT_DESKTOP", "Hyprland".to_owned()),
        ("PATH", "/usr/bin".to_owned()),
        ("LC_ALL", "C".to_owned()),
        ("DBUS_SYSTEM_BUS_ADDRESS", format!("unix:path={SYSTEM_BUS}")),
    ];
    if let Some(rt) = &s.runtime {
        env.push(("XDG_RUNTIME_DIR", rt.display().to_string()));
    }
    for (k, v) in env {
        args.extend(["--setenv".to_owned(), k.to_owned(), v]);
    }
    args
}

/// Makes what a writing session provider needs bound in: the settings
/// files, empty, and the voice folder. Nothing that's there is touched.
pub fn prepare_session(s: &Session) {
    if !s.write {
        return;
    }
    for f in &SESSION_FILES[..SESSION_FILES_MADE] {
        let p = s.home.join(f);
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&p);
    }
    for d in SESSION_DIRS {
        let _ = std::fs::create_dir_all(s.home.join(d));
    }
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
/// Where a provider with a `model` resource finds its model task.
pub const MODEL_SOCKET: &str = "/run/wx/model.sock";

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
    if let Some(session) = &extras.session {
        args.extend(session_args(session));
    }
    if let Some(model) = &extras.model {
        args.extend([
            "--ro-bind".to_owned(),
            model.display().to_string(),
            MODEL_SOCKET.to_owned(),
        ]);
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

    let result = exchange(&ours, input, handles, &extras.paths, timeout);
    finish(&mut child, result.is_err());
    result
}

fn exchange(
    sock: &OwnedFd,
    input: &Value,
    handles: BTreeMap<String, OwnedFd>,
    paths: &BTreeMap<String, String>,
    timeout: Duration,
) -> Result<Value, Failure> {
    let index: BTreeMap<&String, usize> = handles.keys().enumerate().map(|(i, k)| (k, i)).collect();
    let request = json!({ "input": input, "handles": index, "paths": paths }).to_string();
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

/// Most a gateway server may write before its answer, in bytes.
pub const MCP_OUTPUT_LIMIT: usize = 64 * 1024;
/// Most of the answer's text passed on to the agent.
const MCP_TEXT_LIMIT: usize = 48 * 1024;

/// Calls `tool` on a third-party MCP server, started once in the provider
/// sandbox with `args` (m2-os-mcp.md). Only the answer to our own request
/// counts; the output is `{"text", "is_error"}`.
pub fn run_mcp(
    exec: &Path,
    args: &[String],
    tool: &str,
    input: &Value,
    extras: &Extras,
    timeout: Duration,
) -> Result<Value, Failure> {
    use std::io::{BufRead, BufReader, Read, Write};
    let mut child = Command::new(BWRAP)
        .args(bwrap_args(exec, extras))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| Failure::Sandbox(format!("can't start {BWRAP}: {e}")))?;
    let messages = [
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": { "name": "wixzel-capd", "version": crate::VERSION } } }),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call",
                "params": { "name": tool, "arguments": input } }),
    ];
    let mut stdin = child.stdin.take().expect("piped");
    let mut text = String::new();
    for m in messages {
        text.push_str(&m.to_string());
        text.push('\n');
    }
    // Written from a thread, so a server that doesn't read can't block us.
    // stdin comes back to stay open until the call's done: some servers
    // stop at end of input before they answer.
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(text.as_bytes());
        stdin
    });

    // Lines from the server, at most MCP_OUTPUT_LIMIT bytes in all.
    let stdout = child.stdout.take().expect("piped");
    let (tx, rx) = std::sync::mpsc::channel::<Result<String, String>>();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout.take(MCP_OUTPUT_LIMIT as u64 + 1));
        let mut used = 0;
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) => {
                    let _ = tx.send(Err(if used > MCP_OUTPUT_LIMIT {
                        "the server wrote too much".into()
                    } else {
                        "the server exited without answering".into()
                    }));
                    return;
                }
                Ok(n) => {
                    used += n;
                    if used > MCP_OUTPUT_LIMIT {
                        let _ = tx.send(Err("the server wrote too much".into()));
                        return;
                    }
                    if tx.send(Ok(line)).is_err() {
                        return;
                    }
                }
                Err(_) => {
                    let _ = tx.send(Err("the server's output isn't text".into()));
                    return;
                }
            }
        }
    });

    let deadline = Instant::now() + timeout;
    let result = loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let line = match rx.recv_timeout(left) {
            Ok(Ok(line)) => line,
            Ok(Err(e)) => break Err(Failure::BadReply(e)),
            Err(_) => break Err(Failure::Timeout),
        };
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            continue; // not JSON-RPC: ignored, like a log line
        };
        // Only a response (no method) to our tools/call counts.
        if message.get("method").is_some() || message.get("id") != Some(&json!(2)) {
            continue;
        }
        break mcp_result(&message);
    };
    finish(&mut child, true);
    drop(writer.join());
    result
}

fn mcp_result(message: &Value) -> Result<Value, Failure> {
    if let Some(err) = message.get("error") {
        let text: String = err["message"]
            .as_str()
            .unwrap_or("error")
            .chars()
            .take(200)
            .collect();
        return Err(Failure::Provider {
            code: "mcp_error".into(),
            message: text,
        });
    }
    let result = message
        .get("result")
        .ok_or_else(|| Failure::BadReply("the answer has no result".into()))?;
    let mut text = String::new();
    for part in result["content"].as_array().into_iter().flatten() {
        if part["type"] == "text"
            && let Some(t) = part["text"].as_str()
        {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(t);
        }
    }
    if text.len() > MCP_TEXT_LIMIT {
        let mut cut = MCP_TEXT_LIMIT;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
        text.push_str("\n[truncated]");
    }
    Ok(json!({ "text": text, "is_error": result["isError"] == true }))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_gets_its_sockets_and_settings_files_only() {
        let extras = Extras {
            session: Some(Session {
                home: PathBuf::from("/home/u"),
                runtime: Some(PathBuf::from("/run/user/1000")),
                write: true,
            }),
            ..Extras::default()
        };
        let args = bwrap_args(Path::new("/store/settings"), &extras);
        let joined = args.join(" ");
        assert!(args.iter().any(|a| a == "--unshare-all"));
        assert!(!args.iter().any(|a| a == "--share-net"), "{joined}");
        for want in [
            "--ro-bind /sys /sys",
            "--ro-bind-try /run/user/1000/pipewire-0 /run/user/1000/pipewire-0",
            "--ro-bind-try /run/user/1000/hypr /run/user/1000/hypr",
            "--ro-bind-try /run/dbus/system_bus_socket /run/dbus/system_bus_socket",
            "--bind-try /home/u/.config/mimeapps.list /home/u/.config/mimeapps.list",
            "--bind-try /home/u/.config/wixzel/voice /home/u/.config/wixzel/voice",
            "--ro-bind-try /home/u/.config/wixzel/theme /home/u/.config/wixzel/theme",
            "--setenv HOME /home/u",
            "--setenv XDG_RUNTIME_DIR /run/user/1000",
        ] {
            assert!(joined.contains(want), "{want} missing from {joined}");
        }
        // Never the folders that hold the guardrails and the secrets.
        let bound: Vec<&str> = args
            .windows(2)
            .filter(|w| w[0].contains("bind"))
            .map(|w| w[1].as_str())
            .collect();
        for never in [
            "/home/u",
            "/home/u/.config",
            "/home/u/.config/wixzel",
            "/home/u/.ssh",
        ] {
            assert!(!bound.contains(&never), "{never} is bound: {joined}");
        }
        assert!(
            bound
                .iter()
                .all(|p| !p.contains("policy") && !p.contains("keys")),
            "{joined}"
        );
        // Reading only: nothing in the home is writable.
        let read = Extras {
            session: Some(Session {
                home: PathBuf::from("/home/u"),
                runtime: None,
                write: false,
            }),
            ..Extras::default()
        };
        let joined = bwrap_args(Path::new("/store/settings"), &read).join(" ");
        assert!(!joined.contains("--bind-try"), "{joined}");
    }

    #[test]
    fn a_model_task_comes_without_the_network() {
        let extras = Extras {
            model: Some(PathBuf::from("/state/models/reader-1.sock")),
            ..Extras::default()
        };
        let args = bwrap_args(Path::new("/store/reader-extract"), &extras);
        assert!(args.iter().any(|a| a == "--unshare-all"));
        assert!(!args.iter().any(|a| a == "--share-net"));
        let joined = args.join(" ");
        assert!(
            joined.contains("--ro-bind /state/models/reader-1.sock /run/wx/model.sock"),
            "{joined}"
        );
        assert!(!joined.contains("/home"), "{joined}");
    }
}
