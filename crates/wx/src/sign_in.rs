//! Signing in to a new account through a private browser window
//! (docs/milestones/m4-agents.md, M4).
//!
//! Adding an account starts the agent's own sign-in command (from the
//! vendor's docs) with the new account's folder, in its usual sandbox. The
//! sandbox has no display and no session bus, so the agent can't open a
//! browser by itself: a sign-in run gets one more socket
//! (`wx_sandbox::INSIDE_SIGN_IN`) and an `xdg-open`/`BROWSER` that hands the
//! page to it. Here, outside, the page is checked (https, and a host the
//! agent's profile already lets it reach) and opened with
//! `/usr/libexec/wixzel/private-browser`: Chromium, incognito, in a profile
//! of its own that's deleted when the window closes, so the browser's usual
//! sign-ins aren't there to be picked up.
//!
//! Both agents' pages send the browser back to `http://localhost:PORT/…` when
//! the user has signed in. That port is the agent's, inside the sandbox's
//! own network, so while the run lasts this listens on 127.0.0.1:PORT (the
//! port named in the page's `redirect_uri`, and nothing else) and joins each
//! connection to the agent's port through the sandbox's relay, which keeps a
//! connection waiting on the socket for it.

use std::collections::{HashSet, VecDeque};
use std::io::{self, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use wx_sandbox::{SIGN_IN_LINE_MAX, read_line};

use crate::Result;

/// The image's private browser window (image/rootfs).
pub const PRIVATE_BROWSER: &str = "/usr/libexec/wixzel/private-browser";

/// The most windows one sign-in run opens.
const MAX_WINDOWS: usize = 4;

/// The agent's own sign-in command, after its program, for the agents whose
/// docs give one and say it signs in through the browser:
/// - Claude Code: `claude auth login` (code.claude.com/docs/en/cli-reference,
///   "Sign in to your Anthropic account"; docs/en/authentication: it opens
///   a browser window, and a code shown in the browser can be pasted back).
/// - Codex: `codex login` (learn.chatgpt.com/docs/auth: "complete the
///   browser flow", with a localhost callback server, 1455 by default).
///
/// Neither documents how it picks the browser; a sign-in run sets both
/// `BROWSER` and an `xdg-open` first on `PATH`, the two ways programs on
/// Linux open one. Other agents sign in the first time they start.
pub fn login_args(agent: &str) -> Option<&'static [&'static str]> {
    match agent {
        "claude" => Some(&["auth", "login"]),
        "codex" => Some(&["login"]),
        _ => None,
    }
}

/// A sign-in page that may be opened, and the localhost port its redirect
/// comes back to, if it names one.
#[derive(Debug, PartialEq)]
pub struct Page {
    pub url: String,
    pub callback: Option<u16>,
}

/// Checks a page the agent asked to open: an https address on a host the
/// profile lets the agent reach (`example.com`, or `*.example.com` for its
/// subdomains; full access's `*` doesn't count), with no user name or
/// password in it.
pub fn check_url(url: &str, hosts: &[String]) -> Result<Page> {
    if url.len() > SIGN_IN_LINE_MAX || url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("not a plain address".into());
    }
    let rest = url
        .strip_prefix("https://")
        .ok_or("only https pages open for signing in")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    if authority.contains('@') {
        return Err("an address with a user name in it".into());
    }
    let host = match authority.rsplit_once(':') {
        Some((h, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => h,
        Some(_) => return Err("not a plain address".into()),
        None => authority,
    };
    let host = host.to_ascii_lowercase();
    if host.is_empty() || !host_allowed(&host, hosts) {
        return Err(format!("{host} isn't one of the agent's sign-in hosts"));
    }
    let callback = query(&rest[end..], "redirect_uri").and_then(|r| local_port(&r));
    Ok(Page {
        url: url.to_owned(),
        callback,
    })
}

fn host_allowed(host: &str, hosts: &[String]) -> bool {
    hosts.iter().any(|rule| match rule.strip_prefix("*.") {
        Some(domain) => host
            .strip_suffix(domain)
            .is_some_and(|sub| sub.ends_with('.') && sub.len() > 1),
        None => rule != "*" && rule == host,
    })
}

/// A query parameter's value, percent-decoded. `tail` starts at the path.
fn query(tail: &str, key: &str) -> Option<String> {
    let q = tail.split('#').next()?.split_once('?')?.1;
    q.split('&')
        .find_map(|kv| kv.split_once('=').filter(|(k, _)| *k == key))
        .and_then(|(_, v)| percent_decode(v))
}

fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' => {
                let hex = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
                out.push(u8::from_str_radix(hex, 16).ok()?);
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

/// The port of an `http://localhost:PORT/…` (or 127.0.0.1) redirect, from
/// 1024 up.
fn local_port(redirect: &str) -> Option<u16> {
    let rest = redirect
        .strip_prefix("http://localhost:")
        .or_else(|| redirect.strip_prefix("http://127.0.0.1:"))?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    wx_sandbox::callback_port(&rest[..end])
}

type Waiting = Arc<(Mutex<VecDeque<UnixStream>>, Condvar)>;

/// A sign-in run's side of the socket, for as long as it's kept.
pub struct Server {
    dir: PathBuf,
    pub socket: PathBuf,
    browsers: Arc<Mutex<Vec<Child>>>,
}

impl Server {
    /// Listens in a folder only this user can enter, in the runtime folder.
    pub fn start(hosts: Vec<String>) -> Result<Server> {
        let base = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .unwrap_or_else(std::env::temp_dir);
        let dir = (0..100u32)
            .map(|n| base.join(format!("wx-sign-in-{}-{n}", std::process::id())))
            .find(|d| std::fs::create_dir(d).is_ok())
            .ok_or("can't make the sign-in folder")?;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("{}: {e}", dir.display()))?;
        let socket = dir.join("sign-in.sock");
        let listener =
            UnixListener::bind(&socket).map_err(|e| format!("{}: {e}", socket.display()))?;
        let browsers = Arc::new(Mutex::new(Vec::new()));
        let state = State {
            hosts,
            waiting: Arc::new((Mutex::new(VecDeque::new()), Condvar::new())),
            ports: Arc::new(Mutex::new(HashSet::new())),
            browsers: Arc::clone(&browsers),
            browser: PRIVATE_BROWSER.into(),
        };
        std::thread::spawn(move || {
            for s in listener.incoming().flatten() {
                let st = state.clone();
                std::thread::spawn(move || st.serve(s));
            }
        });
        Ok(Server {
            dir,
            socket,
            browsers,
        })
    }
}

impl Drop for Server {
    /// The sign-in is over: its browser windows close (the wrapper deletes
    /// their profile), and the socket goes.
    fn drop(&mut self) {
        let mut b = self.browsers.lock().unwrap_or_else(|p| p.into_inner());
        for c in b.iter_mut() {
            if let Some(pid) = rustix::process::Pid::from_raw(c.id() as i32) {
                let _ = rustix::process::kill_process(pid, rustix::process::Signal::TERM);
            }
            let _ = c.wait();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[derive(Clone)]
struct State {
    hosts: Vec<String>,
    waiting: Waiting,
    ports: Arc<Mutex<HashSet<u16>>>,
    browsers: Arc<Mutex<Vec<Child>>>,
    browser: PathBuf,
}

impl State {
    fn serve(&self, mut s: UnixStream) {
        let Ok(line) = read_line(&mut s, SIGN_IN_LINE_MAX + 8) else {
            return;
        };
        if line == "wait" {
            let (q, ready) = &*self.waiting;
            q.lock().unwrap_or_else(|p| p.into_inner()).push_back(s);
            ready.notify_one();
            return;
        }
        let answer = match line.strip_prefix("open ") {
            Some(url) => match self.open(url) {
                Ok(()) => "ok".to_owned(),
                Err(e) => format!("no {e}"),
            },
            None => "no unknown request".to_owned(),
        };
        let _ = s.write_all(format!("{answer}\n").as_bytes());
    }

    fn open(&self, url: &str) -> Result<()> {
        let page = check_url(url, &self.hosts)?;
        // A sign-in opens a page or two (a retry); not a stream of windows.
        if self
            .browsers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .len()
            >= MAX_WINDOWS
        {
            return Err("enough windows are open for this sign-in".into());
        }
        if let Some(port) = page.callback {
            self.forward(port)?;
        }
        let child = Command::new(&self.browser)
            .arg(&page.url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("the private browser window: {e}"))?;
        self.browsers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(child);
        Ok(())
    }

    /// Listens on 127.0.0.1:PORT (once per port) and joins each connection
    /// to the agent's PORT. If something else here has the port, the page
    /// isn't opened: its redirect would go to that program instead.
    fn forward(&self, port: u16) -> Result<()> {
        let mut ports = self.ports.lock().unwrap_or_else(|p| p.into_inner());
        if ports.contains(&port) {
            return Ok(());
        }
        let listener = TcpListener::bind(("127.0.0.1", port))
            .map_err(|_| format!("port {port}, where the sign-in comes back, is in use"))?;
        ports.insert(port);
        let waiting = Arc::clone(&self.waiting);
        std::thread::spawn(move || {
            for tcp in listener.incoming().flatten() {
                let waiting = Arc::clone(&waiting);
                std::thread::spawn(move || {
                    if let Some(up) = take_waiting(&waiting, port, Duration::from_secs(15)) {
                        pipe(tcp, up);
                    }
                });
            }
        });
        Ok(())
    }
}

/// A connection the sandbox's relay keeps waiting, told the port.
fn take_waiting(waiting: &Waiting, port: u16, within: Duration) -> Option<UnixStream> {
    let (q, ready) = &**waiting;
    let until = Instant::now() + within;
    let mut q = q.lock().unwrap_or_else(|p| p.into_inner());
    loop {
        while let Some(mut s) = q.pop_front() {
            if s.write_all(format!("{port}\n").as_bytes()).is_ok() {
                return Some(s);
            }
        }
        let left = until.checked_duration_since(Instant::now())?;
        q = ready
            .wait_timeout(q, left)
            .unwrap_or_else(|p| p.into_inner())
            .0;
    }
}

fn pipe(tcp: TcpStream, unix: UnixStream) {
    let (Ok(mut tcp_r), Ok(mut unix_w)) = (tcp.try_clone(), unix.try_clone()) else {
        return;
    };
    let t = std::thread::spawn(move || {
        let _ = io::copy(&mut tcp_r, &mut unix_w);
        let _ = unix_w.shutdown(std::net::Shutdown::Write);
    });
    let (mut unix_r, mut tcp_w) = (unix, tcp);
    let _ = io::copy(&mut unix_r, &mut tcp_w);
    let _ = tcp_w.shutdown(std::net::Shutdown::Write);
    let _ = t.join();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    fn hosts(h: &[&str]) -> Vec<String> {
        h.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn only_documented_sign_ins() {
        assert_eq!(login_args("claude"), Some(&["auth", "login"][..]));
        assert_eq!(login_args("codex"), Some(&["login"][..]));
        for other in ["grok", "gemini", "copilot", "kimi", "kiro", "pi", ""] {
            assert_eq!(login_args(other), None, "{other}");
        }
    }

    #[test]
    fn pages_on_the_agents_hosts_open_and_their_return_port_is_found() {
        let h = hosts(&["auth.openai.com", "claude.ai", "*.claude.com", "*"]);
        let p = check_url(
            "https://auth.openai.com/oauth/authorize?response_type=code&client_id=x\
             &redirect_uri=http%3A%2F%2Flocalhost%3A1455%2Fauth%2Fcallback&state=s",
            &h,
        )
        .unwrap();
        assert_eq!(p.callback, Some(1455));
        let p = check_url(
            "https://platform.claude.com/oauth/authorize?code=true\
             &redirect_uri=http%3A%2F%2Flocalhost%3A54545%2Fcallback",
            &h,
        )
        .unwrap();
        assert_eq!(p.callback, Some(54545));
        let p = check_url(
            "https://CLAUDE.ai/oauth?redirect_uri=https%3A%2F%2Fx%2Fcb",
            &h,
        )
        .unwrap();
        assert_eq!(
            p.callback, None,
            "a redirect elsewhere isn't joined to anything"
        );
        assert_eq!(
            check_url("https://claude.ai:443/x", &h).unwrap().callback,
            None
        );
    }

    #[test]
    fn other_pages_are_refused() {
        let h = hosts(&["auth.openai.com", "*.claude.com", "*"]);
        for bad in [
            "http://auth.openai.com/x",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "https://evil.example/x",
            "https://claude.com/x",
            "https://auth.openai.com.evil.example/x",
            "https://auth.openai.com@evil.example/x",
            "https://user:pw@auth.openai.com/x",
            "https://auth.openai.com:x/",
            "https://auth.openai.com/a b",
            "https://auth.openai.com/\n--incognito=no",
            "--user-data-dir=/home/u/.config/chromium",
            "https:///x",
        ] {
            assert!(check_url(bad, &h).is_err(), "{bad}");
        }
        assert!(check_url(&format!("https://auth.openai.com/{}", "a".repeat(9000)), &h).is_err());
    }

    #[test]
    fn only_a_local_redirect_from_1024_names_a_port() {
        assert_eq!(
            local_port("http://localhost:1455/auth/callback"),
            Some(1455)
        );
        assert_eq!(local_port("http://127.0.0.1:40000"), Some(40000));
        for bad in [
            "http://localhost:80/",
            "http://localhost:22/x",
            "http://localhost/x",
            "http://localhost:1455@evil/x",
            "https://localhost:1455/x",
            "http://evil:1455/x",
            "http://localhost.evil:1455/x",
        ] {
            assert_eq!(local_port(bad), None, "{bad}");
        }
        assert_eq!(percent_decode("a%2Fb+c").as_deref(), Some("a/b c"));
        assert_eq!(percent_decode("%zz"), None);
    }

    #[test]
    fn a_waiting_connection_is_told_the_port_and_carries_the_redirect() {
        let waiting: Waiting = Arc::new((Mutex::new(VecDeque::new()), Condvar::new()));
        assert!(take_waiting(&waiting, 1455, Duration::from_millis(10)).is_none());
        let (outside, mut inside) = UnixStream::pair().unwrap();
        {
            let (q, ready) = &*waiting;
            q.lock().unwrap().push_back(outside);
            ready.notify_one();
        }
        let mut up = take_waiting(&waiting, 1455, Duration::from_secs(1)).unwrap();
        assert_eq!(read_line(&mut inside, 16).unwrap(), "1455");
        up.write_all(b"GET /auth/callback?code=c HTTP/1.1\r\n")
            .unwrap();
        drop(up);
        let mut got = String::new();
        inside.read_to_string(&mut got).unwrap();
        assert!(got.starts_with("GET /auth/callback?code=c"));
    }

    #[test]
    fn the_socket_opens_checked_pages_only() {
        let d = capd::dev::temp_dir("sign-in");
        // A stand-in browser that notes what it was given.
        let note = d.join("opened");
        let browser = d.join("browser");
        std::fs::write(
            &browser,
            format!("#!/bin/sh\nprintf '%s\\n' \"$1\" >> {}\n", note.display()),
        )
        .unwrap();
        std::fs::set_permissions(&browser, std::fs::Permissions::from_mode(0o755)).unwrap();
        let state = State {
            hosts: hosts(&["auth.openai.com"]),
            waiting: Arc::new((Mutex::new(VecDeque::new()), Condvar::new())),
            ports: Arc::new(Mutex::new(HashSet::new())),
            browsers: Arc::new(Mutex::new(Vec::new())),
            browser,
        };
        let ask = |line: &str| {
            let (mut a, b) = UnixStream::pair().unwrap();
            let st = state.clone();
            let t = std::thread::spawn(move || st.serve(b));
            a.write_all(format!("{line}\n").as_bytes()).unwrap();
            let answer = read_line(&mut a, 512).unwrap();
            t.join().unwrap();
            answer
        };
        assert!(ask("open https://evil.example/").starts_with("no "));
        assert!(ask("open http://auth.openai.com/").starts_with("no "));
        assert!(ask("run sh").starts_with("no "));
        assert_eq!(ask("open https://auth.openai.com/device"), "ok");
        for c in state.browsers.lock().unwrap().iter_mut() {
            c.wait().unwrap();
        }
        assert_eq!(
            std::fs::read_to_string(&note).unwrap(),
            "https://auth.openai.com/device\n"
        );
    }
}
