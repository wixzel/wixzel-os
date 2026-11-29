//! Agent sessions that outlast their window (docs/milestones/m4-agents.md,
//! Part 2 item 8).
//!
//! `wx agent start` opens the Terminal on `wx session open NAME -- wx agent
//! launch …`. The first `open` starts a small holder, `wx session serve`, in
//! a session of its own (`setsid -f`): it owns a pseudo-terminal with the
//! agent on it and a socket, `$XDG_RUNTIME_DIR/wixzel/sessions/NAME.sock`,
//! that the window's `open` attaches to. Closing the window ends only the
//! attach; the agent keeps running, and `wx session show NAME` (the dock)
//! opens a window on it again, or brings the one that's open forward.
//!
//! The holder keeps `NAME.json` beside the socket: who the agent is, its
//! project, when it last wrote to the screen, whether it rang the bell, how
//! many windows are on it, and its exit. `wx session list --json` turns that
//! into working (output in the last few seconds), idle (quiet), waiting
//! (the bell rang since the last key: the one sign that it needs you) or
//! done. Quiet alone isn't waiting: an agent sitting at its prompt reads as
//! idle (R2.52). That's a guess from the screen, not the agent telling us;
//! it's marked so in the plan.
//!
//! Only this user reaches the sockets: the folder is 0700, the holder checks
//! each peer's uid, and agents' sandboxes don't have `/run/user` at all.

use std::fs::File;
use std::io::{Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rustix::termios::{self, OptionalActions, Winsize};
use serde_json::{Value, json};

use crate::Result;

/// How much of the screen's output a new window is shown first.
const TAIL: usize = 64 * 1024;
/// Quiet this long and the agent is taken to be waiting on you.
pub const QUIET_MS: u64 = 5000;
/// A finished session someone didn't see stays listed this long.
const DONE_KEPT_MS: u64 = 24 * 3600 * 1000;

const INPUT: u8 = 0;
const RESIZE: u8 = 1;

const USAGE: &str = "usage: wx session list [--json] | show NAME | close NAME\n       \
                     wx session open NAME [--title T] [--agent ID] [--project DIR] [-- COMMAND...]";

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// A session name: lower-case letters, digits and dashes.
pub fn plain(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Where the sockets and status files are.
pub fn dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .unwrap_or_else(std::env::temp_dir)
        .join("wixzel/sessions")
}

fn ensure_dir() -> Result<PathBuf> {
    let d = dir();
    std::fs::create_dir_all(&d).map_err(|e| format!("{}: {e}", d.display()))?;
    std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700))
        .map_err(|e| format!("{}: {e}", d.display()))?;
    Ok(d)
}

/// The Terminal window's app id for a session, to find it again.
pub fn app_id(name: &str) -> String {
    format!("wixzel-session-{name}")
}

/// The first `<agent>-<n>` that isn't in use.
pub fn new_name(agent: &str) -> String {
    let d = dir();
    (1u32..)
        .map(|n| format!("{agent}-{n}"))
        .find(|n| !d.join(format!("{n}.json")).exists() && !d.join(format!("{n}.sock")).exists())
        .unwrap_or_else(|| agent.to_owned())
}

/// Picks out bells that aren't the end of an escape sequence (a window
/// title ends with BEL too, and agents set theirs all the time).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Scan {
    #[default]
    Text,
    Esc,
    Osc,
    OscEsc,
}

impl Scan {
    /// Reads `data`; true when it rang the bell.
    pub fn feed(&mut self, data: &[u8]) -> bool {
        let mut bell = false;
        for &b in data {
            *self = match (*self, b) {
                (Scan::Text, 0x1b) => Scan::Esc,
                (Scan::Text, 0x07) => {
                    bell = true;
                    Scan::Text
                }
                (Scan::Text, _) => Scan::Text,
                (Scan::Esc, b']') => Scan::Osc,
                (Scan::Esc, 0x1b) => Scan::Esc,
                (Scan::Esc, _) => Scan::Text,
                (Scan::Osc, 0x07) => Scan::Text,
                (Scan::Osc, 0x1b) => Scan::OscEsc,
                (Scan::Osc, _) => Scan::Osc,
                (Scan::OscEsc, b'\\') => Scan::Text,
                (Scan::OscEsc, 0x1b) => Scan::OscEsc,
                (Scan::OscEsc, _) => Scan::Osc,
            };
        }
        bell
    }
}

/// What the session is doing, from its status file.
pub fn state(v: &Value, now: u64) -> &'static str {
    if !v["exited"].is_null() {
        return "done";
    }
    if v["bell"].as_bool() == Some(true) {
        return "waiting";
    }
    let last = v["last_output"].as_u64().unwrap_or(0);
    if now.saturating_sub(last) < QUIET_MS {
        "working"
    } else {
        // Quiet isn't a sign that it needs you (R2.52).
        "idle"
    }
}

/// The last part of the output a new window starts with: whole lines once
/// the start has been cut.
pub fn replay(tail: &[u8]) -> &[u8] {
    if tail.len() < TAIL {
        return tail;
    }
    match tail.iter().position(|&b| b == b'\n') {
        Some(i) => &tail[i + 1..],
        None => tail,
    }
}

fn frame(kind: u8, data: &[u8]) -> Vec<u8> {
    let mut f = Vec::with_capacity(3 + data.len());
    f.push(kind);
    f.extend_from_slice(&(data.len().min(u16::MAX as usize) as u16).to_be_bytes());
    f.extend_from_slice(&data[..data.len().min(u16::MAX as usize)]);
    f
}

fn pid_alive(pid: Option<u64>) -> bool {
    pid.and_then(|p| i32::try_from(p).ok())
        .and_then(rustix::process::Pid::from_raw)
        .is_some_and(|p| rustix::process::test_kill_process(p).is_ok())
}

fn read_status(path: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

fn write_status(path: &Path, v: &Value) {
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, v.to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

// ---- the holder -------------------------------------------------------------

/// The windows' pids, for the status.
fn pids(clients: &[(u64, UnixStream, u32)]) -> Vec<u32> {
    clients.iter().map(|(_, _, p)| *p).collect()
}

struct Holder {
    status: PathBuf,
    info: Mutex<Value>,
    dirty: AtomicBool,
    tail: Mutex<Vec<u8>>,
    /// Each window on it: its id, its socket, and the pid of its `wx
    /// session open` (`viewers` in the status, to find its window).
    clients: Mutex<Vec<(u64, UnixStream, u32)>>,
    next_client: AtomicU64,
    master: File,
}

impl Holder {
    fn set(&self, f: impl FnOnce(&mut Value)) {
        f(&mut lock(&self.info));
        self.dirty.store(true, Ordering::Relaxed);
    }

    fn save(&self) {
        let v = lock(&self.info).clone();
        write_status(&self.status, &v);
    }

    fn output(&self, data: &[u8], bell: bool) {
        self.set(|v| {
            v["last_output"] = now_ms().into();
            if bell {
                v["bell"] = true.into();
            }
        });
        let mut tail = lock(&self.tail);
        tail.extend_from_slice(data);
        if tail.len() > TAIL {
            let cut = tail.len() - TAIL;
            tail.drain(..cut);
        }
        let mut clients = lock(&self.clients);
        let before = clients.len();
        clients.retain_mut(|(_, c, _)| c.write_all(data).is_ok());
        let after = clients.len();
        let viewers = pids(&clients);
        drop(clients);
        drop(tail);
        if after != before {
            self.set(|v| {
                v["attached"] = after.into();
                v["viewers"] = viewers.into();
            });
        }
    }

    fn attach(&self, c: &UnixStream, pid: u32) -> Option<u64> {
        let copy = c.try_clone().ok()?;
        let id = self.next_client.fetch_add(1, Ordering::Relaxed);
        let tail = lock(&self.tail);
        let mut w = c;
        if w.write_all(replay(&tail)).is_err() {
            return None;
        }
        let mut clients = lock(&self.clients);
        clients.push((id, copy, pid));
        let n = clients.len();
        let viewers = pids(&clients);
        drop(clients);
        drop(tail);
        self.set(|v| {
            v["attached"] = n.into();
            v["viewers"] = viewers.into();
        });
        Some(id)
    }

    fn detach(&self, id: u64) {
        let mut clients = lock(&self.clients);
        clients.retain(|(i, _, _)| *i != id);
        let n = clients.len();
        let viewers = pids(&clients);
        drop(clients);
        self.set(|v| {
            v["attached"] = n.into();
            v["viewers"] = viewers.into();
        });
    }

    fn resize(&self, rows: u16, cols: u16, nudge: bool) {
        let size = |rows, cols| Winsize {
            ws_row: rows,
            ws_col: cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        if rows == 0 || cols == 0 {
            return;
        }
        // A window coming back: a size change makes the agent draw its
        // screen again, even when the size is the same as before.
        if nudge && cols > 1 {
            let _ = termios::tcsetwinsize(&self.master, size(rows, cols - 1));
            std::thread::sleep(Duration::from_millis(30));
        }
        let _ = termios::tcsetwinsize(&self.master, size(rows, cols));
    }

    /// One window's keys and size, until it closes.
    fn input(&self, id: u64, mut c: UnixStream) {
        let mut first = true;
        loop {
            let mut head = [0u8; 3];
            if c.read_exact(&mut head).is_err() {
                break;
            }
            let mut data = vec![0u8; u16::from_be_bytes([head[1], head[2]]) as usize];
            if c.read_exact(&mut data).is_err() {
                break;
            }
            match (head[0], data.as_slice()) {
                (INPUT, keys) => {
                    if (&self.master).write_all(keys).is_err() {
                        break;
                    }
                    self.set(|v| {
                        v["last_input"] = now_ms().into();
                        v["bell"] = false.into();
                    });
                }
                (RESIZE, [r0, r1, c0, c1]) => {
                    self.resize(
                        u16::from_be_bytes([*r0, *r1]),
                        u16::from_be_bytes([*c0, *c1]),
                        first,
                    );
                    first = false;
                }
                _ => break,
            }
        }
        self.detach(id);
    }
}

struct Meta {
    title: String,
    agent: String,
    project: String,
}

fn serve(name: &str, meta: &Meta, cmd: &[String]) -> Result<i32> {
    use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
    let d = ensure_dir()?;
    let sock = d.join(format!("{name}.sock"));
    let _ = std::fs::remove_file(&sock);
    let listener = UnixListener::bind(&sock).map_err(|e| format!("{}: {e}", sock.display()))?;

    let pty = |e: rustix::io::Errno| format!("pseudo-terminal: {e}");
    let master =
        openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC).map_err(pty)?;
    grantpt(&master).map_err(pty)?;
    unlockpt(&master).map_err(pty)?;
    let pts = ptsname(&master, Vec::new()).map_err(pty)?;
    let master = File::from(master);
    let _ = termios::tcsetwinsize(
        &master,
        Winsize {
            ws_row: 24,
            ws_col: 80,
            ws_xpixel: 0,
            ws_ypixel: 0,
        },
    );
    let slave = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(rustix::fs::OFlags::NOCTTY.bits() as i32)
        .open(std::ffi::OsStr::from_bytes(pts.as_bytes()))
        .map_err(|e| format!("pseudo-terminal: {e}"))?;
    let io = |f: &File| f.try_clone().map_err(|e| e.to_string());
    // `setsid --ctty` gives the agent the terminal as its own, so it hears
    // about size changes and Ctrl+C the way it would in a plain Terminal.
    // WIXZEL_SESSION tells `wx agent launch` it's already in one.
    let mut child = Command::new("setsid")
        .args(["--ctty", "--wait", "--"])
        .args(cmd)
        .env("WIXZEL_SESSION", name)
        .stdin(Stdio::from(io(&slave)?))
        .stdout(Stdio::from(io(&slave)?))
        .stderr(Stdio::from(slave))
        .spawn()
        .map_err(|e| format!("setsid: {e}"))?;

    let holder = Arc::new(Holder {
        status: d.join(format!("{name}.json")),
        info: Mutex::new(json!({
            "name": name,
            "agent": meta.agent,
            "title": meta.title,
            "project": meta.project,
            "pid": child.id(),
            "holder": std::process::id(),
            "started": now_ms(),
            "last_output": now_ms(),
            "last_input": 0,
            "bell": false,
            "attached": 0,
            "exited": null,
            "seen": false,
        })),
        dirty: AtomicBool::new(false),
        tail: Mutex::new(Vec::new()),
        clients: Mutex::new(Vec::new()),
        next_client: AtomicU64::new(0),
        master,
    });
    holder.save();

    // The screen: what the agent writes goes to every window and the tail.
    let mut reader = holder.master.try_clone().map_err(|e| e.to_string())?;
    let h = Arc::clone(&holder);
    std::thread::spawn(move || {
        let mut scan = Scan::default();
        let mut buf = [0u8; 8192];
        while let Ok(n) = reader.read(&mut buf) {
            if n == 0 {
                break;
            }
            let bell = scan.feed(&buf[..n]);
            h.output(&buf[..n], bell);
        }
    });

    // The status file, at most once a second.
    let h = Arc::clone(&holder);
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_secs(1));
            if h.dirty.swap(false, Ordering::Relaxed) {
                h.save();
            }
        }
    });

    // The end: the agent exits, the windows close, the status says done.
    let h = Arc::clone(&holder);
    let sock_path = sock.clone();
    std::thread::spawn(move || {
        let code = child.wait().ok().and_then(|s| s.code()).unwrap_or(-1);
        // What it wrote last reaches the windows first.
        std::thread::sleep(Duration::from_millis(300));
        let _ = std::fs::remove_file(&sock_path);
        let seen = !lock(&h.clients).is_empty();
        h.set(|v| {
            v["exited"] = code.into();
            v["ended"] = now_ms().into();
            v["seen"] = seen.into();
        });
        h.save();
        for (_, c, _) in lock(&h.clients).iter() {
            let _ = c.shutdown(std::net::Shutdown::Both);
        }
        std::process::exit(0);
    });

    let me = rustix::process::getuid();
    for conn in listener.incoming() {
        let Ok(c) = conn else { continue };
        let Ok(peer) = rustix::net::sockopt::socket_peercred(&c) else {
            continue;
        };
        if peer.uid != me {
            continue;
        }
        let _ = c.set_write_timeout(Some(Duration::from_secs(2)));
        let pid = peer.pid.as_raw_nonzero().get() as u32;
        let Some(id) = holder.attach(&c, pid) else {
            continue;
        };
        let h = Arc::clone(&holder);
        std::thread::spawn(move || h.input(id, c));
    }
    Ok(0)
}

// ---- a window on it ---------------------------------------------------------

struct Restore(Option<termios::Termios>);

impl Drop for Restore {
    fn drop(&mut self) {
        if let Some(t) = &self.0 {
            let _ = termios::tcsetattr(std::io::stdin(), OptionalActions::Now, t);
        }
    }
}

fn send(w: &Mutex<UnixStream>, kind: u8, data: &[u8]) -> std::io::Result<()> {
    lock(w).write_all(&frame(kind, data))
}

/// This Terminal, attached to the session behind `sock` until either ends.
fn attach(sock: &Path) -> Result<i32> {
    let s = UnixStream::connect(sock).map_err(|e| format!("{}: {e}", sock.display()))?;
    let saved = termios::tcgetattr(std::io::stdin()).ok();
    if let Some(t) = &saved {
        let mut raw = t.clone();
        raw.make_raw();
        let _ = termios::tcsetattr(std::io::stdin(), OptionalActions::Now, &raw);
    }
    let _restore = Restore(saved);
    let w = Arc::new(Mutex::new(s.try_clone().map_err(|e| e.to_string())?));

    let keys = Arc::clone(&w);
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        let mut stdin = std::io::stdin().lock();
        while let Ok(n) = stdin.read(&mut buf) {
            if n == 0 || send(&keys, INPUT, &buf[..n]).is_err() {
                break;
            }
        }
    });

    let sizes = Arc::clone(&w);
    std::thread::spawn(move || {
        let mut last = None;
        loop {
            let now = termios::tcgetwinsize(std::io::stdout())
                .ok()
                .map(|z| (z.ws_row, z.ws_col));
            if now != last {
                if let Some((r, c)) = now {
                    let mut data = r.to_be_bytes().to_vec();
                    data.extend_from_slice(&c.to_be_bytes());
                    if send(&sizes, RESIZE, &data).is_err() {
                        break;
                    }
                }
                last = now;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    });

    let mut s = s;
    let mut out = std::io::stdout().lock();
    let mut buf = [0u8; 8192];
    while let Ok(n) = s.read(&mut buf) {
        if n == 0 || out.write_all(&buf[..n]).is_err() {
            break;
        }
        let _ = out.flush();
    }
    Ok(0)
}

fn live(d: &Path, name: &str) -> bool {
    d.join(format!("{name}.sock")).exists()
        && read_status(&d.join(format!("{name}.json")))
            .is_some_and(|v| v["exited"].is_null() && pid_alive(v["holder"].as_u64()))
}

fn open(name: &str, meta: &Meta, cmd: &[String]) -> Result<i32> {
    let d = dir();
    let sock = d.join(format!("{name}.sock"));
    if live(&d, name) {
        return attach(&sock);
    }
    if cmd.is_empty() {
        return Err(format!("{name} has ended"));
    }
    ensure_dir()?;
    let _ = std::fs::remove_file(&sock);
    let wx = std::env::current_exe().map_err(|e| e.to_string())?;
    Command::new("setsid")
        .arg("-f")
        .arg(&wx)
        .args(["session", "serve", name, "--title", &meta.title])
        .args(["--agent", &meta.agent, "--project", &meta.project, "--"])
        .args(cmd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("setsid: {e}"))?;
    for _ in 0..100 {
        if sock.exists() {
            return attach(&sock);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err(format!("{name} didn't start"))
}

// ---- the list, and the dock's click -----------------------------------------

/// Every session, with its state; finished ones that were seen, or are old,
/// are cleared away.
pub fn sessions() -> Vec<Value> {
    let d = dir();
    let now = now_ms();
    let Ok(entries) = std::fs::read_dir(&d) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for e in entries.flatten() {
        let path = e.path();
        if path.extension().and_then(|x| x.to_str()) != Some("json") {
            continue;
        }
        let Some(mut v) = read_status(&path) else {
            continue;
        };
        if !plain(v["name"].as_str().unwrap_or("")) {
            continue;
        }
        // A holder that died without saying so has ended.
        if v["exited"].is_null() && !pid_alive(v["holder"].as_u64()) {
            v["exited"] = (-1).into();
            v["ended"] = now.into();
            write_status(&path, &v);
        }
        if !v["exited"].is_null() {
            let ended = v["ended"].as_u64().unwrap_or(0);
            if v["seen"].as_bool() == Some(true) || now.saturating_sub(ended) > DONE_KEPT_MS {
                let _ = std::fs::remove_file(&path);
                continue;
            }
        }
        v["state"] = state(&v, now).into();
        out.push(v);
    }
    out.sort_by_key(|v| v["started"].as_u64().unwrap_or(0));
    out
}

// ---- agents running outside a session ----------------------------------------
//
// An agent started some other way (its own path, an IDE, a script) is
// listed too, found by its process (ADR-0022): `pid-PID`, with its folder,
// and working or waiting from when its terminal was last written to (the
// kernel updates that every few seconds, so it's a rougher guess than a
// session's). Open brings its window forward; Close hangs it up.

/// A process, as the list needs it.
#[derive(Debug, Clone, PartialEq)]
pub struct Proc {
    pub pid: u32,
    pub ppid: u32,
    /// `/proc/PID/comm`: the name it runs as, at most 15 bytes.
    pub comm: String,
    pub argv: Vec<String>,
    pub cwd: String,
    /// Whether it reads from a terminal: agents do, and that keeps a
    /// daemon that happens to share a name (`agent`, `pi`) out.
    pub tty: bool,
    /// When it started and its terminal was last written to, in ms.
    pub started: u64,
    pub last_output: u64,
}

/// The prefix of a listed process's name.
const LOOSE: &str = "pid-";

/// Whether `p` is the program `program`: by the name it runs as, its
/// command, or the script a runtime runs (Codex and Gemini are Node).
fn runs(p: &Proc, program: &str) -> bool {
    let base = |a: &str| {
        let b = a.rsplit('/').next().unwrap_or(a).to_owned();
        b.strip_suffix(".js").map(str::to_owned).unwrap_or(b)
    };
    let short = &program.as_bytes()[..program.len().min(15)];
    if p.comm.as_bytes() == short {
        return true;
    }
    match p.argv.as_slice() {
        [a, ..] if base(a) == program => true,
        [a, script, ..]
            if ["node", "bun", "deno", "python3", "python"].contains(&base(a).as_str()) =>
        {
            base(script) == program
        }
        _ => false,
    }
}

/// The catalogued agents among `procs` that no session holds: `programs`
/// is (id, title, program), `held` the sessions' holders and agents. Only
/// the topmost of an agent's processes is listed.
pub fn find_loose(
    procs: &[Proc],
    programs: &[(String, String, String)],
    held: &[u32],
    now: u64,
) -> Vec<Value> {
    let by_pid: std::collections::HashMap<u32, &Proc> = procs.iter().map(|p| (p.pid, p)).collect();
    let agent_of = |p: &Proc| programs.iter().find(|(_, _, prog)| runs(p, prog));
    let mut out = Vec::new();
    for p in procs {
        let Some((id, title, _)) = agent_of(p).filter(|_| p.tty) else {
            continue;
        };
        // Up the tree: a session's, or part of an agent already listed.
        let mut up = by_pid.get(&p.ppid).copied();
        // The agent a session started can be the very process it holds.
        let mut inside = held.contains(&p.pid);
        for _ in 0..32 {
            let Some(q) = up else { break };
            if held.contains(&q.pid) || held.contains(&q.ppid) || agent_of(q).is_some() {
                inside = true;
                break;
            }
            up = by_pid.get(&q.ppid).copied();
        }
        if inside {
            continue;
        }
        let mut v = json!({
            "name": format!("{LOOSE}{}", p.pid),
            "agent": id,
            "title": title,
            "project": p.cwd,
            "pid": p.pid,
            "started": p.started,
            "last_output": p.last_output,
            "bell": false,
            "exited": null,
            "loose": true,
        });
        v["state"] = state(&v, now).into();
        out.push(v);
    }
    out
}

/// This user's processes, from /proc.
fn procs() -> Vec<Proc> {
    use std::os::unix::fs::MetadataExt;
    let me = rustix::process::getuid().as_raw();
    // Start times are in clock ticks since boot; Linux uses 100 a second
    // on the machines Wixzel runs on.
    let boot_ms = std::fs::read_to_string("/proc/stat")
        .ok()
        .and_then(|s| {
            s.lines()
                .find_map(|l| l.strip_prefix("btime "))
                .and_then(|b| b.trim().parse::<u64>().ok())
        })
        .unwrap_or(0)
        * 1000;
    let ms = |t: SystemTime| {
        t.duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    };
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for e in entries.flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else {
            continue;
        };
        let d = e.path();
        if !std::fs::metadata(&d).is_ok_and(|m| m.uid() == me) {
            continue;
        }
        let Ok(stat) = std::fs::read_to_string(d.join("stat")) else {
            continue;
        };
        let Some(ppid) = ppid(&stat) else { continue };
        // Field 22, counted from the last bracket as ppid() does.
        let ticks = stat[stat.rfind(')').unwrap_or(0) + 1..]
            .split_whitespace()
            .nth(19)
            .and_then(|t| t.parse::<u64>().ok())
            .unwrap_or(0);
        let started = boot_ms + ticks * 10;
        let argv: Vec<String> = std::fs::read(d.join("cmdline"))
            .unwrap_or_default()
            .split(|&b| b == 0)
            .filter(|a| !a.is_empty())
            .map(|a| String::from_utf8_lossy(a).into_owned())
            .collect();
        let tty = std::fs::metadata(d.join("fd/0"))
            .ok()
            .filter(|m| {
                use std::os::unix::fs::FileTypeExt;
                m.file_type().is_char_device()
            })
            .and_then(|m| m.modified().ok())
            .map(ms);
        out.push(Proc {
            pid,
            ppid,
            comm: std::fs::read_to_string(d.join("comm"))
                .unwrap_or_default()
                .trim_end()
                .to_owned(),
            argv,
            tty: tty.is_some(),
            cwd: std::fs::read_link(d.join("cwd"))
                .map(|c| c.display().to_string())
                .unwrap_or_default(),
            started,
            last_output: tty.unwrap_or(started).max(started),
        });
    }
    out
}

/// The sessions, then the agents running outside one.
pub fn everything() -> Vec<Value> {
    let mut list = sessions();
    let held: Vec<u32> = list
        .iter()
        .filter(|v| v["exited"].is_null())
        .flat_map(|v| [v["holder"].as_u64(), v["pid"].as_u64()])
        .flatten()
        .filter_map(|p| u32::try_from(p).ok())
        .chain([std::process::id()])
        .collect();
    let cat = crate::agent::catalogue(&crate::agent::profile_dirs());
    let programs: Vec<(String, String, String)> = cat
        .iter()
        .filter(|e| !e.program.is_empty())
        .map(|e| (e.id.clone(), e.title.clone(), e.program.clone()))
        .collect();
    list.extend(find_loose(&procs(), &programs, &held, now_ms()));
    list
}

/// A listed process's pid, from its name.
fn loose_pid(name: &str) -> Option<u32> {
    name.strip_prefix(LOOSE)?.parse().ok()
}

/// The window on `name`, by its app id, from `hyprctl clients -j`.
pub fn window_address(clients: &Value, name: &str) -> Option<String> {
    let id = app_id(name);
    clients
        .as_array()?
        .iter()
        .find(|c| c["class"].as_str() == Some(id.as_str()))
        .and_then(|c| c["address"].as_str())
        .map(str::to_owned)
}

/// The window on a session: by its app id, or else the window whose
/// process started one of its viewers (`wx session open` run in a Terminal
/// someone typed an agent's name in). `parent` gives a pid's parent.
pub fn window_for(
    clients: &Value,
    name: &str,
    viewers: &[u32],
    parent: impl Fn(u32) -> Option<u32>,
) -> Option<String> {
    if let Some(a) = window_address(clients, name) {
        return Some(a);
    }
    let list = clients.as_array()?;
    for &v in viewers {
        // Up the tree from the viewer: its shell, then the Terminal.
        let mut pid = Some(v);
        for _ in 0..16 {
            let Some(p) = pid.filter(|p| *p > 1) else {
                break;
            };
            if let Some(a) = list
                .iter()
                .find(|c| c["pid"].as_u64() == Some(u64::from(p)))
                .and_then(|c| c["address"].as_str())
            {
                return Some(a.to_owned());
            }
            pid = parent(p);
        }
    }
    None
}

/// A process's parent, from `/proc/PID/stat`.
fn parent_of(pid: u32) -> Option<u32> {
    ppid(&std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)
}

/// The parent pid in a `/proc/PID/stat` line. The name before it is in
/// brackets and may hold spaces or brackets itself, so read from the last.
fn ppid(stat: &str) -> Option<u32> {
    let rest = &stat[stat.rfind(')')? + 1..];
    rest.split_whitespace().nth(1)?.parse().ok()
}

/// The dock's click: the window that's open on the session comes forward,
/// else a new one opens on it. A finished one is marked seen.
fn show(name: &str) -> Result<i32> {
    let d = dir();
    let status = d.join(format!("{name}.json"));
    let Some(mut v) = read_status(&status) else {
        return match loose_pid(name) {
            Some(pid) => show_loose(name, pid),
            None => Err(format!("no session {name}")),
        };
    };
    if !live(&d, name) {
        v["seen"] = true.into();
        write_status(&status, &v);
        return Ok(0);
    }
    if v["attached"].as_u64().unwrap_or(0) > 0
        && let Ok(out) = Command::new("hyprctl").args(["clients", "-j"]).output()
        && let Some(addr) = serde_json::from_slice(&out.stdout)
            .ok()
            .and_then(|c: Value| {
                let viewers: Vec<u32> = v["viewers"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|p| p.as_u64().and_then(|p| u32::try_from(p).ok()))
                    .collect();
                window_for(&c, name, &viewers, parent_of)
            })
    {
        focus(&addr);
        return Ok(0);
    }
    let wx = std::env::current_exe().map_err(|e| e.to_string())?;
    let title = v["title"].as_str().unwrap_or(name);
    let mut foot = Command::new("foot");
    foot.arg(format!("--app-id={}", app_id(name)))
        .arg(format!("--title={title}"));
    if let Some(p) = v["project"].as_str().filter(|p| Path::new(p).is_dir()) {
        foot.arg(format!("--working-directory={p}"));
    }
    foot.arg("--")
        .arg(&wx)
        .args(["session", "open", name])
        .spawn()
        .map_err(|e| format!("foot: {e}"))?;
    Ok(0)
}

/// Ends a running session (the agent gets a hang-up, as when a Terminal
/// closes) or clears a finished one.
fn close(name: &str) -> Result<i32> {
    let d = dir();
    let status = d.join(format!("{name}.json"));
    let Some(v) = read_status(&status) else {
        return match loose_pid(name) {
            Some(pid) => hang_up(name, pid),
            None => Err(format!("no session {name}")),
        };
    };
    if live(&d, name) {
        let pid = v["pid"]
            .as_u64()
            .and_then(|p| i32::try_from(p).ok())
            .and_then(rustix::process::Pid::from_raw)
            .ok_or("the session has no agent")?;
        rustix::process::kill_process(pid, rustix::process::Signal::HUP)
            .map_err(|e| format!("{name}: {e}"))?;
    } else {
        let _ = std::fs::remove_file(&status);
    }
    Ok(0)
}

/// The window an agent outside a session is in, brought forward.
fn show_loose(name: &str, pid: u32) -> Result<i32> {
    let clients: Value = Command::new("hyprctl")
        .args(["clients", "-j"])
        .output()
        .ok()
        .and_then(|o| serde_json::from_slice(&o.stdout).ok())
        .unwrap_or(Value::Null);
    let addr = window_for(&clients, name, &[pid], parent_of)
        .ok_or_else(|| format!("{name} isn't in a window"))?;
    focus(&addr);
    Ok(0)
}

/// Hangs up an agent outside a session, as closing its Terminal would. Only
/// a catalogued agent of this user's that's still listed.
fn hang_up(name: &str, pid: u32) -> Result<i32> {
    if !everything()
        .iter()
        .any(|v| v["name"].as_str() == Some(name))
    {
        return Err(format!("no agent {name}"));
    }
    let p = i32::try_from(pid)
        .ok()
        .and_then(rustix::process::Pid::from_raw)
        .ok_or("not a process")?;
    rustix::process::kill_process(p, rustix::process::Signal::HUP)
        .map_err(|e| format!("{name}: {e}"))?;
    Ok(0)
}

fn focus(addr: &str) {
    let expr = format!(
        "hl.dsp.focus({{ window = \"address:{}\" }})",
        addr.replace(['"', '\\'], "")
    );
    let _ = Command::new("hyprctl").args(["dispatch", &expr]).status();
    let _ = Command::new("hyprctl")
        .args(["dispatch", "hl.dsp.window.bring_to_top()"])
        .status();
}

pub fn cli(args: &[String]) -> Result<i32> {
    let name = |n: &String| -> Result<String> {
        if plain(n) {
            Ok(n.clone())
        } else {
            Err(format!("{n:?} isn't a session name"))
        }
    };
    match args {
        [c] if c == "list" => {
            for v in everything() {
                println!(
                    "{:<20} {:<8} {:<16} {}",
                    v["name"].as_str().unwrap_or(""),
                    v["state"].as_str().unwrap_or(""),
                    v["title"].as_str().unwrap_or(""),
                    v["project"].as_str().unwrap_or("")
                );
            }
            Ok(0)
        }
        [c, j] if c == "list" && j == "--json" => {
            println!("{}", Value::Array(everything()));
            Ok(0)
        }
        [c, n] if c == "show" => show(&name(n)?),
        [c, n] if c == "close" => close(&name(n)?),
        [c, n, rest @ ..] if c == "open" || c == "serve" => {
            let n = name(n)?;
            let (head, cmd) = match rest.iter().position(|a| a == "--") {
                Some(i) => (&rest[..i], &rest[i + 1..]),
                None => (rest, &[][..]),
            };
            let mut meta = Meta {
                title: n.clone(),
                agent: String::new(),
                project: String::new(),
            };
            let mut it = head.iter();
            while let Some(a) = it.next() {
                let v = it.next().ok_or(USAGE)?.clone();
                match a.as_str() {
                    "--title" => meta.title = v,
                    "--agent" => meta.agent = v,
                    "--project" => meta.project = v,
                    _ => return Err(USAGE.into()),
                }
            }
            if c == "serve" {
                if cmd.is_empty() {
                    return Err(USAGE.into());
                }
                serve(&n, &meta, cmd)
            } else {
                open(&n, &meta, cmd)
            }
        }
        _ => Err(USAGE.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_isnt_a_bell_and_a_bell_is() {
        let mut s = Scan::default();
        assert!(!s.feed(b"\x1b]0;Claude Code\x07working..."));
        assert!(!s.feed(b"\x1b]2;x\x1b\\"));
        assert!(s.feed(b"done\x07"));
        // A title split across two reads.
        assert!(!s.feed(b"\x1b]0;half"));
        assert!(!s.feed(b" a title\x07"));
        assert_eq!(s, Scan::Text);
        assert!(s.feed(b"\x1b[1m\x07"));
    }

    #[test]
    fn the_state_comes_from_the_screen() {
        let now = 100_000;
        let v = |out: u64, bell: bool, exited: Value| json!({"last_output": out, "bell": bell, "exited": exited});
        assert_eq!(state(&v(now - 1000, false, Value::Null), now), "working");
        assert_eq!(state(&v(now - QUIET_MS, false, Value::Null), now), "idle");
        assert_eq!(state(&v(now, true, Value::Null), now), "waiting");
        assert_eq!(state(&v(now, false, json!(0)), now), "done");
    }

    #[test]
    fn a_full_tail_starts_at_a_line() {
        assert_eq!(replay(b"abc\ndef"), b"abc\ndef");
        let mut big = vec![b'x'; TAIL - 4];
        big.extend_from_slice(b"\nend");
        assert_eq!(replay(&big), b"end");
    }

    #[test]
    fn frames_and_names() {
        assert_eq!(frame(RESIZE, &[0, 24, 0, 80]), [1, 0, 4, 0, 24, 0, 80]);
        assert!(plain("claude-2"));
        for bad in ["", "../x", "A", "-x", "a/b"] {
            assert!(!plain(bad), "{bad}");
        }
        let clients = json!([
            {"class": "foot", "address": "0x1"},
            {"class": "wixzel-session-codex-1", "address": "0x2"}
        ]);
        assert_eq!(window_address(&clients, "codex-1").as_deref(), Some("0x2"));
        assert_eq!(window_address(&clients, "codex-2"), None);
    }

    #[test]
    fn a_session_typed_in_a_terminal_is_found_by_its_window_process() {
        let clients = json!([
            {"class": "foot", "address": "0x1", "pid": 400},
            {"class": "wixzel-session-codex-1", "address": "0x2", "pid": 500},
            {"class": "chromium", "address": "0x3", "pid": 600}
        ]);
        // 900 (wx session open) <- 800 (shell) <- 400 (foot).
        let parent = |p: u32| match p {
            900 => Some(800),
            800 => Some(400),
            400 => Some(1),
            _ => None,
        };
        assert_eq!(
            window_for(&clients, "claude-3", &[900], parent).as_deref(),
            Some("0x1")
        );
        // The app id still comes first.
        assert_eq!(
            window_for(&clients, "codex-1", &[900], parent).as_deref(),
            Some("0x2")
        );
        // No viewers, or none under a window: nothing.
        assert_eq!(window_for(&clients, "claude-3", &[], parent), None);
        assert_eq!(window_for(&clients, "claude-3", &[42], parent), None);
        // A process name with spaces and brackets in it.
        assert_eq!(ppid("900 (wx (x) y) S 800 900 800 0 -1"), Some(800));
        assert_eq!(ppid("garbage"), None);
    }

    fn p(pid: u32, ppid: u32, comm: &str, argv: &[&str]) -> Proc {
        Proc {
            pid,
            ppid,
            comm: comm.into(),
            argv: argv.iter().map(|a| a.to_string()).collect(),
            cwd: "/home/a/shop".into(),
            tty: true,
            started: 1000,
            last_output: 9000,
        }
    }

    #[test]
    fn agents_outside_a_session_are_listed_once_each() {
        let programs = [
            (
                "claude".to_owned(),
                "Claude Code".to_owned(),
                "claude".to_owned(),
            ),
            ("codex".to_owned(), "Codex".to_owned(), "codex".to_owned()),
            ("cursor".to_owned(), "Cursor".to_owned(), "agent".to_owned()),
        ];
        let mut daemon = p(70, 1, "agent", &["/usr/libexec/agent"]);
        daemon.tty = false;
        let procs = [
            p(10, 1, "foot", &["foot"]),
            p(11, 10, "bash", &["bash"]),
            // Typed in a Terminal, and one of its own helpers.
            p(12, 11, "claude", &["/home/a/.local/bin/claude"]),
            p(13, 12, "claude", &["/home/a/.local/bin/claude", "--mcp"]),
            // Node runs Codex; the script names it.
            p(
                20,
                11,
                "node",
                &["node", "/usr/lib/node_modules/@openai/codex/bin/codex.js"],
            ),
            // Held by a session (holder 30, agent 31).
            p(30, 1, "wx", &["wx", "session", "serve", "claude-1"]),
            p(31, 30, "setsid", &["setsid"]),
            p(32, 31, "claude", &["claude"]),
            p(33, 1, "codex", &["codex"]),
            // Not an agent, and a daemon that shares a name.
            p(40, 11, "vim", &["vim", "claude.md"]),
            daemon,
        ];
        let list = find_loose(&procs, &programs, &[30, 31, 33], 10_000);
        let names: Vec<&str> = list.iter().map(|v| v["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["pid-12", "pid-20"]);
        assert_eq!(list[0]["agent"], "claude");
        assert_eq!(list[0]["title"], "Claude Code");
        assert_eq!(list[0]["project"], "/home/a/shop");
        assert_eq!(list[0]["state"], "working");
        assert_eq!(list[1]["agent"], "codex");
        // Quiet a while: idle, not waiting on you (R2.52).
        assert_eq!(
            find_loose(&procs, &programs, &[30, 31], 60_000)[0]["state"],
            "idle"
        );
        assert_eq!(loose_pid("pid-12"), Some(12));
        assert_eq!(loose_pid("claude-1"), None);
        assert!(plain("pid-12"));
    }
}
