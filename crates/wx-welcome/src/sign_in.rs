//! Signing in to OpenRouter on "Where should Wixzel think?"
//! (docs/milestones/m4-agents.md, Screens > Setup > Signing in).
//!
//! OpenRouter's OAuth PKCE flow (openrouter.ai/docs, "OAuth PKCE") ends in
//! an ordinary API key, so a sign-in gives the model service exactly what a
//! pasted key does:
//!
//! 1. Setup listens on 127.0.0.1 (and ::1) at a free port and opens
//!    `https://openrouter.ai/auth?callback_url=http://localhost:PORT/callback
//!    &code_challenge=…&code_challenge_method=S256&state=…` in the private
//!    browser window.
//! 2. The browser comes back to `/callback?code=…&state=…`.
//! 3. `code`, `code_verifier` and `code_challenge_method` are POSTed to
//!    `/api/v1/auth/keys`, which answers `{"key": …, "user_id": …}`.
//!
//! The code, the verifier and the key are never logged or put on a command
//! line: curl reads its whole request, body included, from standard input.

use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::Result;

/// The image's private browser window (image/rootfs), the one agents'
/// sign-ins use: Chromium, incognito, in a throwaway profile.
pub const PRIVATE_BROWSER: &str = "/usr/libexec/wixzel/private-browser";
/// Where the browser signs in.
pub const AUTH_URL: &str = "https://openrouter.ai/auth";
/// Where the code is exchanged for a key.
pub const KEYS_URL: &str = "https://openrouter.ai/api/v1/auth/keys";
/// The label the new key gets in the OpenRouter account's key list.
pub const KEY_LABEL: &str = "Wixzel OS";
/// The callback's path on the local listener.
pub const CALLBACK_PATH: &str = "/callback";
/// OpenRouter's codes expire after 10 minutes, so the sign-in does too.
pub const SIGN_IN_TIME: Duration = Duration::from_secs(10 * 60);
/// The most of a callback request that's read.
const HEAD_MAX: usize = 8 * 1024;
/// The longest a code may be.
const CODE_MAX: usize = 512;

/// RFC 4648 base64url, without padding (RFC 7636's encoding).
pub fn base64url(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..=chunk.len() {
            out.push(A[((n >> (18 - 6 * i)) & 63) as usize] as char);
        }
    }
    out
}

/// A PKCE pair: the verifier kept here, the challenge sent to the browser.
#[derive(Debug, PartialEq)]
pub struct Pkce {
    pub verifier: String,
    pub challenge: String,
}

impl Pkce {
    /// From 32 random bytes: a 43-character verifier (RFC 7636 asks for
    /// 43 to 128 unreserved characters) and its S256 challenge.
    pub fn from_bytes(random: &[u8; 32]) -> Pkce {
        let verifier = base64url(random);
        let challenge = base64url(&Sha256::digest(verifier.as_bytes()));
        Pkce {
            verifier,
            challenge,
        }
    }
}

/// `N` bytes from the kernel's random source.
pub fn random<const N: usize>() -> io::Result<[u8; N]> {
    let mut b = [0u8; N];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut b)?;
    Ok(b)
}

/// Percent-encodes everything but RFC 3986's unreserved characters.
fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The page that signs in, coming back to `port` on this device.
pub fn auth_url(port: u16, challenge: &str, state: &str) -> String {
    let callback = format!("http://localhost:{port}{CALLBACK_PATH}");
    format!(
        "{AUTH_URL}?callback_url={}&code_challenge={}&code_challenge_method=S256&state={}&key_label={}",
        encode(&callback),
        encode(challenge),
        encode(state),
        encode(KEY_LABEL),
    )
}

/// Decodes `%XX` and `+` in a query value; None if it isn't valid UTF-8 or
/// has a broken escape.
fn decode(s: &str) -> Option<String> {
    let mut out = Vec::with_capacity(s.len());
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' => {
                let hex = s.get(i + 1..i + 3)?;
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

/// What a request to the local listener was.
#[derive(Debug, PartialEq)]
pub enum Callback {
    /// The sign-in's code, its `state` matching.
    Code(String),
    /// The callback, but without a usable code: declined, or a `state`
    /// that isn't this sign-in's. The message is shown in setup.
    Failed(String),
    /// Something else (the browser's favicon, say): answered 404.
    Other,
}

/// Reads a request's head: `GET /callback?code=…&state=… HTTP/1.1`.
pub fn parse_callback(head: &str, state: &str) -> Callback {
    let line = head.lines().next().unwrap_or("");
    let mut parts = line.split(' ');
    let (Some("GET"), Some(target)) = (parts.next(), parts.next()) else {
        return Callback::Other;
    };
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    if path != CALLBACK_PATH {
        return Callback::Other;
    }
    let mut code = None;
    let mut got_state = None;
    for pair in query.split('&') {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        match k {
            "code" => code = decode(v),
            "state" => got_state = decode(v),
            _ => {}
        }
    }
    if got_state.as_deref() != Some(state) {
        return Callback::Failed(
            "The sign-in page answered for another sign-in. Try again.".into(),
        );
    }
    match code {
        Some(c) if plain_code(&c) => Callback::Code(c),
        _ => Callback::Failed("OpenRouter didn't sign you in. Try again, or use a key.".into()),
    }
}

/// A code as it may go into the exchange's body: short, and only
/// characters that need no escaping.
fn plain_code(c: &str) -> bool {
    !c.is_empty()
        && c.len() <= CODE_MAX
        && c.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
}

/// The little page the browser shows after coming back.
fn answer(stream: &mut TcpStream, status: &str, words: &str) {
    let body = format!(
        "<!doctype html><meta charset=utf-8><title>Wixzel OS</title>\
         <body style=\"font-family:sans-serif;margin:3em\"><p>{words}</p>"
    );
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.flush();
}

/// A request's head, up to its blank line (or [`HEAD_MAX`] bytes).
fn read_head(stream: &mut TcpStream) -> String {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut head = Vec::new();
    let mut buf = [0u8; 1024];
    while head.len() < HEAD_MAX && !head.windows(4).any(|w| w == b"\r\n\r\n") {
        match stream.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => head.extend_from_slice(&buf[..n]),
        }
    }
    String::from_utf8_lossy(&head).into_owned()
}

/// Waits on `listeners` (127.0.0.1, and ::1 when it could listen there:
/// the browser may try either for `localhost`) for the callback:
/// Ok(Some(code)), Ok(None) when `gave_up` says so (the window closed) or
/// the time is up, or Err with what went wrong.
pub fn wait_for_code(
    listeners: &[&TcpListener],
    state: &str,
    until: Instant,
    mut gave_up: impl FnMut() -> bool,
) -> Result<Option<String>> {
    for l in listeners {
        l.set_nonblocking(true).map_err(|e| e.to_string())?;
    }
    if listeners.is_empty() {
        return Ok(None);
    }
    let mut turn = 0usize;
    while Instant::now() < until {
        let listener = listeners[turn % listeners.len()];
        turn += 1;
        match listener.accept() {
            Ok((mut stream, _)) => {
                let _ = stream.set_nonblocking(false);
                match parse_callback(&read_head(&mut stream), state) {
                    Callback::Code(c) => {
                        answer(
                            &mut stream,
                            "200 OK",
                            "Signed in. You can go back to setup.",
                        );
                        return Ok(Some(c));
                    }
                    Callback::Failed(why) => {
                        answer(
                            &mut stream,
                            "200 OK",
                            "That didn't sign you in. Go back to setup to try again.",
                        );
                        return Err(why);
                    }
                    Callback::Other => answer(&mut stream, "404 Not Found", "Not here."),
                }
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                if gave_up() {
                    return Ok(None);
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(None)
}

/// A value for curl's config file, quoted.
fn quoted(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// curl's config for the exchange (fed on its standard input): the code
/// and verifier are in the body, which never reaches a command line.
pub fn exchange_config(url: &str, code: &str, verifier: &str) -> String {
    let body = json!({
        "code": code,
        "code_verifier": verifier,
        "code_challenge_method": "S256",
    })
    .to_string();
    format!(
        "url = {}\nrequest = \"POST\"\nheader = \"Content-Type: application/json\"\ndata-binary = {}\n",
        quoted(url),
        quoted(&body)
    )
}

/// The exchange's answer: the key, checked like a pasted one.
pub fn parse_exchange(status: &str, body: &str) -> Result<String> {
    match status.trim() {
        "200" | "201" => {}
        "400" | "403" => {
            return Err("OpenRouter didn't accept the sign-in. Try again, or use a key.".into());
        }
        "000" | "" => return Err("Couldn't reach OpenRouter. Check the connection.".into()),
        s => return Err(format!("OpenRouter answered {s}. Try again, or use a key.")),
    }
    let v: Value = serde_json::from_str(body)
        .map_err(|_| "OpenRouter's answer didn't make sense. Try again.".to_owned())?;
    let key = v["key"]
        .as_str()
        .ok_or("OpenRouter didn't send a key. Try again.")?;
    crate::check_key(key)
        .map_err(|_| "OpenRouter's key didn't look right. Try again.".to_owned())?;
    Ok(key.trim().to_owned())
}

/// POSTs the code and verifier to `url` with `curl`, and returns the key.
/// `https_only` is off only for a test's stand-in server.
pub fn exchange(
    curl: &str,
    url: &str,
    code: &str,
    verifier: &str,
    https_only: bool,
) -> Result<String> {
    let mut cmd = Command::new(curl);
    cmd.args(["-sS", "--max-time", "30", "-w", "\n%{http_code}", "-K", "-"]);
    if https_only {
        cmd.args(["--proto", "=https"]);
    }
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "Setup couldn't reach OpenRouter (no curl).".to_owned())?;
    if let Some(mut i) = child.stdin.take() {
        i.write_all(exchange_config(url, code, verifier).as_bytes())
            .map_err(|e| e.to_string())?;
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let out = String::from_utf8_lossy(&out.stdout);
    let (body, status) = out.rsplit_once('\n').unwrap_or(("", &out));
    parse_exchange(status, body)
}

/// Closes the private browser window: the wrapper deletes its profile on
/// TERM.
fn close(browser: &mut Child) {
    if let Some(pid) = rustix::process::Pid::from_raw(browser.id() as i32) {
        let _ = rustix::process::kill_process(pid, rustix::process::Signal::TERM);
    }
    let _ = browser.wait();
}

/// The whole sign-in: listen, open the page with `browser`, wait for the
/// callback, close the window, exchange the code. Ok(None) when the window
/// was closed or the time ran out, with nothing changed.
pub fn sign_in(browser: &Path) -> Result<Option<String>> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .map_err(|_| "Setup couldn't listen for the sign-in. Try again.".to_owned())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    // The same port on ::1 too, if it's free: Chromium may try it first.
    let v6 = TcpListener::bind((Ipv6Addr::LOCALHOST, port)).ok();
    let mut listening = vec![&listener];
    listening.extend(v6.as_ref());
    let pkce = Pkce::from_bytes(&random::<32>().map_err(|e| e.to_string())?);
    let state = base64url(&random::<16>().map_err(|e| e.to_string())?);
    let mut child = Command::new(browser)
        .arg(auth_url(port, &pkce.challenge, &state))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "Setup couldn't open a browser to sign in. Use a key instead.".to_owned())?;
    let code = wait_for_code(&listening, &state, Instant::now() + SIGN_IN_TIME, || {
        !matches!(child.try_wait(), Ok(None))
    });
    drop(listening);
    drop((listener, v6));
    close(&mut child);
    match code? {
        Some(code) => exchange("curl", KEYS_URL, &code, &pkce.verifier, true).map(Some),
        None => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64url_matches_rfc_4648() {
        // RFC 4648 §10's vectors, without padding.
        for (plain, want) in [
            ("", ""),
            ("f", "Zg"),
            ("fo", "Zm8"),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg"),
            ("fooba", "Zm9vYmE"),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64url(plain.as_bytes()), want, "{plain}");
        }
        // The URL-safe alphabet: - and _ instead of + and /.
        assert_eq!(base64url(&[0xfb, 0xff]), "-_8");
    }

    #[test]
    fn the_pkce_challenge_is_rfc_7636s_s256() {
        // RFC 7636 Appendix B's example.
        let random: [u8; 32] = [
            116, 24, 223, 180, 151, 153, 224, 37, 79, 250, 96, 125, 216, 173, 187, 186, 22, 212,
            37, 77, 105, 214, 191, 240, 91, 88, 5, 88, 83, 132, 141, 121,
        ];
        let p = Pkce::from_bytes(&random);
        assert_eq!(p.verifier, "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk");
        assert_eq!(p.challenge, "E9Melhoa2OwvFoEMtgCaJvSBrE8JIDHrH0x_xKsqvrY");
        assert_eq!(p.verifier.len(), 43);
    }

    #[test]
    fn the_sign_in_page_comes_back_to_this_device() {
        let u = auth_url(51423, "E9Me-_x", "st+/=");
        assert_eq!(
            u,
            "https://openrouter.ai/auth?callback_url=http%3A%2F%2Flocalhost%3A51423%2Fcallback\
             &code_challenge=E9Me-_x&code_challenge_method=S256&state=st%2B%2F%3D&key_label=Wixzel%20OS"
        );
        // The private browser opens https pages only.
        assert!(u.starts_with("https://"));
    }

    #[test]
    fn the_callback_gives_the_code_only_for_this_sign_in() {
        let req = |target: &str| format!("GET {target} HTTP/1.1\r\nHost: localhost\r\n\r\n");
        assert_eq!(
            parse_callback(&req("/callback?code=abc-123_X.y~&state=s1"), "s1"),
            Callback::Code("abc-123_X.y~".into())
        );
        // In any order, with others around, escapes decoded.
        assert_eq!(
            parse_callback(&req("/callback?x=1&state=s%2B1&code=a%2Db"), "s+1"),
            Callback::Code("a-b".into())
        );
        // Another sign-in's state, or none: refused.
        assert!(matches!(
            parse_callback(&req("/callback?code=abc&state=s2"), "s1"),
            Callback::Failed(_)
        ));
        assert!(matches!(
            parse_callback(&req("/callback?code=abc"), "s1"),
            Callback::Failed(_)
        ));
        // Declined (no code), or a code that would need escaping.
        assert!(matches!(
            parse_callback(&req("/callback?state=s1"), "s1"),
            Callback::Failed(_)
        ));
        for bad in ["a%22b", "a%5Cb", "a%20b", "", "a%zz"] {
            assert!(
                matches!(
                    parse_callback(&req(&format!("/callback?code={bad}&state=s1")), "s1"),
                    Callback::Failed(_)
                ),
                "{bad}"
            );
        }
        let long = "a".repeat(CODE_MAX + 1);
        assert!(matches!(
            parse_callback(&req(&format!("/callback?code={long}&state=s1")), "s1"),
            Callback::Failed(_)
        ));
        // Anything else is someone else's request.
        assert_eq!(parse_callback(&req("/favicon.ico"), "s1"), Callback::Other);
        assert_eq!(
            parse_callback(&req("/callbackx?code=a&state=s1"), "s1"),
            Callback::Other
        );
        assert_eq!(
            parse_callback("POST /callback?code=a&state=s1 HTTP/1.1\r\n\r\n", "s1"),
            Callback::Other
        );
        assert_eq!(parse_callback("", "s1"), Callback::Other);
    }

    #[test]
    fn the_listener_waits_for_the_callback_and_answers_the_browser() {
        let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = l.local_addr().unwrap().port();
        let browser = std::thread::spawn(move || {
            let get = |target: &str| {
                let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
                write!(s, "GET {target} HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
                let mut back = String::new();
                let _ = s.read_to_string(&mut back);
                back
            };
            (get("/favicon.ico"), get("/callback?code=the-code&state=st"))
        });
        let code = wait_for_code(
            &[&l],
            "st",
            Instant::now() + Duration::from_secs(10),
            || false,
        );
        assert_eq!(code, Ok(Some("the-code".into())));
        let (favicon, back) = browser.join().unwrap();
        assert!(favicon.starts_with("HTTP/1.1 404"), "{favicon}");
        assert!(back.starts_with("HTTP/1.1 200"), "{back}");
        assert!(back.contains("Signed in"));
        // The page never shows the code.
        assert!(!back.contains("the-code"));
        // The window closed: given up, nothing changed.
        assert_eq!(
            wait_for_code(
                &[&l],
                "st",
                Instant::now() + Duration::from_secs(10),
                || true
            ),
            Ok(None)
        );
        // Time's up.
        assert_eq!(
            wait_for_code(&[&l], "st", Instant::now(), || false),
            Ok(None)
        );
    }

    #[test]
    fn the_exchange_keeps_the_code_off_the_command_line() {
        let c = exchange_config(KEYS_URL, "the-code", "the-verifier");
        assert!(c.contains("url = \"https://openrouter.ai/api/v1/auth/keys\"\n"));
        assert!(c.contains("request = \"POST\"\n"));
        assert!(c.contains("header = \"Content-Type: application/json\"\n"));
        let body = c
            .lines()
            .find_map(|l| l.strip_prefix("data-binary = "))
            .unwrap();
        // curl's quoting undone gives the JSON back.
        let body = body[1..body.len() - 1].replace("\\\"", "\"");
        let v: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(
            v,
            json!({ "code": "the-code", "code_verifier": "the-verifier", "code_challenge_method": "S256" })
        );
    }

    #[test]
    fn the_exchanges_answer_gives_a_usable_key_or_says_why_not() {
        assert_eq!(
            parse_exchange(
                "200",
                r#"{"key": "sk-or-v1-0123456789abcdef", "user_id": "user_1"}"#
            ),
            Ok("sk-or-v1-0123456789abcdef".into())
        );
        // user_id may be null; only the key matters.
        assert!(
            parse_exchange("200", r#"{"key": "sk-or-v1-0123456789", "user_id": null}"#).is_ok()
        );
        for (status, body) in [
            ("403", r#"{"error": "Invalid code or code_verifier"}"#),
            ("400", r#"{"error": "Invalid code_challenge_method"}"#),
            ("000", ""),
            ("500", "oops"),
            ("200", "not json"),
            ("200", r#"{"user_id": "user_1"}"#),
            ("200", r#"{"key": "short"}"#),
            ("200", r#"{"key": "has a space in it"}"#),
        ] {
            let e = parse_exchange(status, body).unwrap_err();
            assert!(
                !e.is_empty() && !e.contains("short") && !e.contains("space"),
                "{e}"
            );
        }
    }

    /// The exchange against a stand-in for OpenRouter on this device: what
    /// curl sends, and the key that comes back.
    #[test]
    fn the_code_is_exchanged_for_a_key_with_a_stand_in_server() {
        let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = l.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for answer in [
                (
                    "200 OK",
                    r#"{"key":"sk-or-v1-from-the-stand-in","user_id":"user_1"}"#,
                ),
                (
                    "403 Forbidden",
                    r#"{"error":"Invalid code or code_verifier"}"#,
                ),
            ] {
                let (mut s, _) = l.accept().unwrap();
                s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
                let mut req = Vec::new();
                let mut buf = [0u8; 4096];
                // The head, then the body by its length.
                let body_at = loop {
                    let n = s.read(&mut buf).unwrap();
                    assert!(n > 0, "the request ended early");
                    req.extend_from_slice(&buf[..n]);
                    if let Some(i) = req.windows(4).position(|w| w == b"\r\n\r\n") {
                        break i + 4;
                    }
                };
                let head = String::from_utf8_lossy(&req[..body_at]).to_lowercase();
                let len: usize = head
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length:"))
                    .unwrap()
                    .trim()
                    .parse()
                    .unwrap();
                while req.len() < body_at + len {
                    let n = s.read(&mut buf).unwrap();
                    req.extend_from_slice(&buf[..n]);
                }
                seen.push((head, String::from_utf8_lossy(&req[body_at..]).into_owned()));
                let (status, body) = answer;
                write!(
                    s,
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
            seen
        });
        let url = format!("http://127.0.0.1:{port}/api/v1/auth/keys");
        assert_eq!(
            exchange("curl", &url, "the-code", "the-verifier", false),
            Ok("sk-or-v1-from-the-stand-in".into())
        );
        assert!(exchange("curl", &url, "the-code", "the-verifier", false).is_err());
        let seen = server.join().unwrap();
        let (head, body) = &seen[0];
        assert!(
            head.starts_with("post /api/v1/auth/keys http/1.1"),
            "{head}"
        );
        assert!(head.contains("content-type: application/json"), "{head}");
        let v: Value = serde_json::from_str(body).unwrap();
        assert_eq!(
            v,
            json!({ "code": "the-code", "code_verifier": "the-verifier", "code_challenge_method": "S256" })
        );
        // Over plain http only for the test: the real exchange is https only.
        assert!(exchange("curl", &url, "c", "v", true).is_err());
    }
}
