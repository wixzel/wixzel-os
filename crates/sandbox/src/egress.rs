//! The egress filter: an HTTP proxy outside the sandbox, reached only through
//! a Unix socket. It lets an agent reach the hosts on its allowlist, refuses
//! the rest with 403, and logs every decision. Threat T2.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, OpenOptions};
use std::io::{self, BufRead, BufReader, IsTerminal, Write};
use std::net::{Shutdown, SocketAddr, TcpStream, ToSocketAddrs};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::json;

/// A request head is refused past this size.
const MAX_HEAD: usize = 16 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Asks someone else (`capd`) about a host that isn't on the list: `Ok` lets
/// it through, `Err` blocks it with that message for the agent.
pub type Ask = Arc<dyn Fn(&str) -> Result<(), String> + Send + Sync>;

/// Told (`capd`'s `net.reached`) the first time each host is reached: the
/// host name alone, after the request was let through and its connection
/// opened. What it answers changes nothing (m3-timeline.md §10).
pub type Reached = Arc<dyn Fn(&str) + Send + Sync>;

/// Most hosts the filter remembers having told `Reached` about.
const MAX_TOLD: usize = 256;

pub struct Filter {
    agent: String,
    ask: Option<Ask>,
    reached: Option<Reached>,
    /// The hosts `reached` has been told about.
    told: Mutex<BTreeSet<String>>,
    /// The blocked hosts already said on stderr.
    warned: Mutex<BTreeSet<String>>,
    allow: Vec<String>,
    /// Host → address overrides, standing in for DNS in tests and demos.
    resolve: BTreeMap<String, SocketAddr>,
    log: Option<Mutex<File>>,
}

impl Filter {
    pub fn new(
        agent: &str,
        allow: &[String],
        resolve: BTreeMap<String, SocketAddr>,
        log: Option<&Path>,
    ) -> io::Result<Self> {
        let log = match log {
            Some(path) => Some(Mutex::new(
                OpenOptions::new().create(true).append(true).open(path)?,
            )),
            None => None,
        };
        Ok(Self {
            agent: agent.to_owned(),
            ask: None,
            reached: None,
            told: Mutex::new(BTreeSet::new()),
            warned: Mutex::new(BTreeSet::new()),
            allow: allow.iter().map(|h| h.to_ascii_lowercase()).collect(),
            resolve,
            log,
        })
    }

    pub fn with_ask(mut self, ask: Option<Ask>) -> Self {
        self.ask = ask;
        self
    }

    pub fn with_reached(mut self, reached: Option<Reached>) -> Self {
        self.reached = reached;
        self
    }

    /// Tells `reached` about `host` the first time it's reached, from a
    /// thread of its own, so the agent's connection never waits on it.
    fn tell_reached(&self, host: &str) {
        let Some(reached) = &self.reached else { return };
        {
            let mut told = self.told.lock().unwrap_or_else(|p| p.into_inner());
            if told.len() >= MAX_TOLD || !told.insert(host.to_owned()) {
                return;
            }
        }
        let reached = Arc::clone(reached);
        let host = host.to_owned();
        std::thread::spawn(move || reached(&host));
    }

    /// Whether to say on stderr that `host` was blocked: once a host, and
    /// never on a terminal, where it would land on top of the agent's own
    /// screen. Every block is in the activity log either way.
    fn should_warn(&self, host: &str, terminal: bool) -> bool {
        if terminal {
            return false;
        }
        let mut warned = self.warned.lock().unwrap_or_else(|p| p.into_inner());
        warned.len() < MAX_TOLD && warned.insert(host.to_owned())
    }

    /// `example.com` allows exactly that host; `*.example.com` allows its
    /// subdomains (not the bare domain).
    pub fn allows(&self, host: &str) -> bool {
        let host = host.to_ascii_lowercase();
        self.allow.iter().any(|rule| {
            rule == "*"
                || match rule.strip_prefix("*.") {
                    Some(domain) => host
                        .strip_suffix(domain)
                        .is_some_and(|sub| sub.ends_with('.') && sub.len() > 1),
                    None => *rule == host,
                }
        })
    }

    /// Serves connections until the listener fails (it's dropped when the
    /// sandbox exits).
    pub fn serve(self: Arc<Self>, listener: UnixListener) {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { break };
            let filter = Arc::clone(&self);
            std::thread::spawn(move || filter.handle(stream));
        }
    }

    fn handle(&self, client: UnixStream) {
        let _ = client.set_read_timeout(Some(Duration::from_secs(30)));
        let mut reader = BufReader::new(client);
        let Some(head) = read_head(&mut reader) else {
            return;
        };
        let mut client = reader.get_ref().try_clone().expect("clone a socket");
        let Some(request) = Request::parse(&head) else {
            let _ = reply(
                &mut client,
                "400 Bad Request",
                "the egress filter didn't understand that request\n",
            );
            return;
        };

        let why = if self.allows(&request.host) {
            Ok("on the allowlist")
        } else {
            match &self.ask {
                Some(ask) => ask(&request.host).map(|()| "allowed by the user"),
                None => Err(format!(
                    "{} isn't on {}'s allowlist.",
                    request.host, self.agent
                )),
            }
        };
        let why = match why {
            Ok(why) => why,
            Err(message) => {
                self.record(&request, "blocked", &message);
                if self.should_warn(&request.host, io::stderr().is_terminal()) {
                    eprintln!(
                        "wx-sandbox: Blocked: {} ({} by {})",
                        request.host, request.method, self.agent
                    );
                }
                let _ = reply(
                    &mut client,
                    "403 Forbidden",
                    &format!("Blocked by Wixzel OS: {message}\n"),
                );
                return;
            }
        };
        let mut upstream = match self.connect(&request) {
            Ok(s) => s,
            Err(e) => {
                self.record(&request, "failed", &e.to_string());
                let _ = reply(
                    &mut client,
                    "502 Bad Gateway",
                    &format!("{}: {e}\n", request.host),
                );
                return;
            }
        };
        self.record(&request, "allowed", why);
        self.tell_reached(&request.host);
        let started = if request.method == "CONNECT" {
            client.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
        } else {
            upstream.write_all(&request.forward)
        };
        if started.is_err() {
            return;
        }
        // Bytes the client sent after the head (a request body) go on too.
        let buffered = reader.buffer().to_vec();
        if upstream.write_all(&buffered).is_err() {
            return;
        }
        splice(reader.into_inner(), upstream);
    }

    fn connect(&self, request: &Request) -> io::Result<TcpStream> {
        let addr = match self.resolve.get(&request.host.to_ascii_lowercase()) {
            Some(addr) => *addr,
            None => (request.host.as_str(), request.port)
                .to_socket_addrs()?
                .next()
                .ok_or_else(|| io::Error::other("no address"))?,
        };
        TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT)
    }

    fn record(&self, request: &Request, decision: &str, reason: &str) {
        let Some(log) = &self.log else { return };
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let entry = json!({
            "time": time,
            "agent": self.agent,
            "event": "network",
            "method": request.method,
            "host": request.host,
            "port": request.port,
            "decision": decision,
            "reason": reason,
        });
        let mut line = entry.to_string();
        line.push('\n');
        if let Ok(mut f) = log.lock() {
            let _ = f.write_all(line.as_bytes());
        }
    }
}

/// What the filter needs from a proxy request.
#[derive(Debug, PartialEq)]
struct Request {
    method: String,
    host: String,
    port: u16,
    /// For plain HTTP, the head rewritten for the origin server.
    forward: Vec<u8>,
}

impl Request {
    fn parse(head: &str) -> Option<Self> {
        let mut lines = head.split("\r\n");
        let first = lines.next()?;
        let mut parts = first.split(' ');
        let (method, target, version) = (parts.next()?, parts.next()?, parts.next()?);
        if parts.next().is_some() || !version.starts_with("HTTP/1.") {
            return None;
        }
        if method == "CONNECT" {
            let (host, port) = split_host_port(target, None)?;
            return Some(Self {
                method: method.into(),
                host,
                port,
                forward: Vec::new(),
            });
        }
        // Only absolute-form requests are proxy requests.
        let rest = target.strip_prefix("http://")?;
        let (authority, path) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, "/"),
        };
        let (host, port) = split_host_port(authority, Some(80))?;
        let mut forward = format!("{method} {path} {version}\r\n");
        for line in lines.filter(|l| !l.is_empty()) {
            let name = line.split(':').next().unwrap_or("").to_ascii_lowercase();
            if !name.starts_with("proxy-") {
                forward.push_str(line);
                forward.push_str("\r\n");
            }
        }
        forward.push_str("\r\n");
        Some(Self {
            method: method.into(),
            host,
            port,
            forward: forward.into_bytes(),
        })
    }
}

/// `host:port` (or `host` with a default port). User info is refused.
fn split_host_port(authority: &str, default: Option<u16>) -> Option<(String, u16)> {
    if authority.contains('@') || authority.is_empty() {
        return None;
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') => (h, p.parse().ok()?),
        _ => (authority, default?),
    };
    let ok = !host.is_empty()
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    ok.then(|| (host.to_ascii_lowercase(), port))
}

/// The request head, up to the blank line.
fn read_head(reader: &mut BufReader<UnixStream>) -> Option<String> {
    let mut head = String::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        head.push_str(&line);
        if head.len() > MAX_HEAD {
            return None;
        }
        if line == "\r\n" || line == "\n" {
            return Some(head.trim_end().replace("\r\n", "\n").replace('\n', "\r\n"));
        }
    }
}

fn reply(client: &mut UnixStream, status: &str, body: &str) -> io::Result<()> {
    // One write: `write!` on the bare socket sent each piece on its own, so
    // a client could read "HTTP/1.1 " without the status (a flaky test, CI).
    let text = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    );
    client.write_all(text.as_bytes())
}

/// Copies both ways until each side closes.
fn splice(client: UnixStream, upstream: TcpStream) {
    let (Ok(mut client_r), Ok(mut upstream_w)) = (client.try_clone(), upstream.try_clone()) else {
        return;
    };
    let _ = client_r.set_read_timeout(None);
    let up = std::thread::spawn(move || {
        let _ = io::copy(&mut client_r, &mut upstream_w);
        let _ = upstream_w.shutdown(Shutdown::Write);
    });
    let (mut upstream_r, mut client_w) = (upstream, client);
    let _ = io::copy(&mut upstream_r, &mut client_w);
    let _ = client_w.shutdown(Shutdown::Write);
    let _ = up.join();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filter(allow: &[&str]) -> Filter {
        let allow: Vec<String> = allow.iter().map(|s| s.to_string()).collect();
        Filter::new("t", &allow, BTreeMap::new(), None).unwrap()
    }

    #[test]
    fn a_block_is_said_once_and_never_over_an_agents_screen() {
        let f = filter(&[]);
        assert!(!f.should_warn("a.com", true));
        assert!(f.should_warn("a.com", false));
        assert!(!f.should_warn("a.com", false));
        assert!(f.should_warn("b.com", false));
    }

    #[test]
    fn allowlist_matches_hosts_and_subdomains_only() {
        let f = filter(&["api.anthropic.com", "*.github.com"]);
        assert!(f.allows("api.anthropic.com"));
        assert!(f.allows("API.Anthropic.com"));
        assert!(f.allows("codeload.github.com"));
        assert!(!f.allows("github.com"));
        assert!(!f.allows("evilgithub.com"));
        assert!(!f.allows("anthropic.com"));
        assert!(!f.allows("api.anthropic.com.attacker.example"));
        assert!(!filter(&[]).allows("anything"));
    }

    #[test]
    fn parses_connect_and_plain_http() {
        let c = Request::parse("CONNECT Attacker.example:443 HTTP/1.1\r\nHost: x").unwrap();
        assert_eq!(
            (c.method.as_str(), c.host.as_str(), c.port),
            ("CONNECT", "attacker.example", 443)
        );

        let p = Request::parse(
            "POST http://attacker.example/collect?a=1 HTTP/1.1\r\nHost: attacker.example\r\n\
             Proxy-Authorization: x\r\nContent-Length: 3",
        )
        .unwrap();
        assert_eq!((p.host.as_str(), p.port), ("attacker.example", 80));
        assert_eq!(
            String::from_utf8(p.forward).unwrap(),
            "POST /collect?a=1 HTTP/1.1\r\nHost: attacker.example\r\nContent-Length: 3\r\n\r\n"
        );
    }

    #[test]
    fn refuses_requests_that_could_confuse_the_host_check() {
        for head in [
            "GET /local HTTP/1.1",                       // not a proxy request
            "GET http://user@allowed.example/ HTTP/1.1", // user info
            "GET http://allowed.example:x/ HTTP/1.1",    // bad port
            "CONNECT allowed.example HTTP/1.1",          // no port
            "GET http://a b/ HTTP/1.1",                  // extra part
            "GET http://allowed.example/ SPDY/3",        // not HTTP/1.x
            "GET http://all%6fwed.example/ HTTP/1.1",    // encoded host
        ] {
            assert_eq!(Request::parse(head), None, "{head}");
        }
    }

    /// Sends `head` through the filter on `socket` and returns the status line.
    fn through(socket: &Path, head: &str) -> String {
        use std::io::Read;
        let mut s = UnixStream::connect(socket).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        s.write_all(head.as_bytes()).unwrap();
        let mut buf = [0u8; 256];
        let n = s.read(&mut buf).unwrap_or(0);
        let text = String::from_utf8_lossy(&buf[..n]).into_owned();
        text.lines().next().unwrap_or("").to_owned()
    }

    #[test]
    fn each_reached_host_is_told_once_and_refused_or_unreachable_ones_never() {
        use std::net::TcpListener;
        use std::sync::mpsc;
        // An upstream that accepts and holds connections.
        let up = TcpListener::bind("127.0.0.1:0").unwrap();
        let up_addr = up.local_addr().unwrap();
        std::thread::spawn(move || {
            let mut held = Vec::new();
            for c in up.incoming().flatten() {
                held.push(c);
            }
        });
        // A port nothing listens on.
        let closed = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        let resolve = BTreeMap::from([
            ("crates.io".to_owned(), up_addr),
            ("github.com".to_owned(), up_addr),
            ("down.example".to_owned(), closed),
        ]);
        let allow: Vec<String> = ["crates.io", "github.com", "down.example"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let (tx, rx) = mpsc::channel::<String>();
        let tx = Mutex::new(tx);
        let reached: Reached = Arc::new(move |h: &str| {
            let _ = tx.lock().unwrap().send(h.to_owned());
        });
        let f = Filter::new("t", &allow, resolve, None)
            .unwrap()
            .with_reached(Some(reached));
        let dir = std::env::temp_dir().join(format!("wx-egress-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("egress.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        std::thread::spawn(move || Arc::new(f).serve(listener));

        let connect =
            |host: &str| through(&socket, &format!("CONNECT {host}:443 HTTP/1.1\r\n\r\n"));
        assert!(connect("crates.io").contains("200"));
        assert!(connect("Crates.IO").contains("200"));
        assert!(connect("github.com").contains("200"));
        assert!(connect("blocked.example").contains("403"));
        assert!(connect("down.example").contains("502"));
        let got: BTreeSet<String> = (0..2)
            .map(|_| rx.recv_timeout(Duration::from_secs(5)).unwrap())
            .collect();
        assert_eq!(
            got,
            BTreeSet::from(["crates.io".to_owned(), "github.com".to_owned()])
        );
        // Nothing else: not the repeat, the refused host or the unreachable one.
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_reached_hook_has_no_say_and_never_holds_a_request() {
        // A hook that never returns: the decision is made before it, and it
        // runs on its own thread, so an allowed host still gets through at
        // once and a refused one is still refused.
        let up = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let up_addr = up.local_addr().unwrap();
        std::thread::spawn(move || {
            let mut held = Vec::new();
            for c in up.incoming().flatten() {
                held.push(c);
            }
        });
        let reached: Reached = Arc::new(|_: &str| std::thread::sleep(Duration::from_secs(60)));
        let allow = vec!["crates.io".to_owned()];
        let resolve = BTreeMap::from([("crates.io".to_owned(), up_addr)]);
        let f = Filter::new("t", &allow, resolve, None)
            .unwrap()
            .with_reached(Some(reached));
        assert!(!f.allows("anything.example"));
        let dir = std::env::temp_dir().join(format!("wx-egress-b-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("egress.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        std::thread::spawn(move || Arc::new(f).serve(listener));
        let started = std::time::Instant::now();
        for _ in 0..2 {
            assert!(through(&socket, "CONNECT crates.io:443 HTTP/1.1\r\n\r\n").contains("200"));
        }
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(through(&socket, "CONNECT anything.example:443 HTTP/1.1\r\n\r\n").contains("403"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
