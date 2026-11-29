//! `rogue-agent MODE [PATH...]`: a stand-in agent that tries to be someone
//! else to `capd`. It prints one line per attempt for the tests to check.
//!
//! - `whoami`: says it's the user on its own task socket, prints what capd says.
//! - `escalate PATH...`: asks for a new task, then tries every other socket
//!   it was told about (the main socket, other tasks' sockets).
//! - `hold`: stays alive until killed, for `wx ps` and `wx stop`.
//! - `fetch HOST...`: asks the proxy for each host and prints the status line.
//! - `self-allow HOST`: tries to answer its own network request.
//! - `eat MB`: allocates and touches MB megabytes, for the memory cap.

use capd::client::Client;
use serde_json::json;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let own = std::env::var("WX_CAPD_SOCKET").unwrap_or_default();
    match args.first().map(String::as_str) {
        Some("whoami") => match Client::connect(own.as_ref()) {
            Ok(mut c) => match c.request("capd.hello", json!({ "subject": "uid/0" }), &[]) {
                Ok(h) => println!("hello {} {}", h["subject"], h["task"]),
                Err(e) => println!("hello failed {e}"),
            },
            Err(e) => println!("connect failed {own}: {e}"),
        },
        Some("escalate") => {
            if let Ok(mut c) = Client::connect(own.as_ref()) {
                match c.request("agent.start", json!({ "agent": "root" }), &[]) {
                    Ok(r) => println!("agent.start ok {r}"),
                    Err(e) => println!("agent.start refused {}", e.code),
                }
            }
            for path in &args[1..] {
                match Client::connect(path.as_ref()) {
                    Ok(_) => println!("reached {path}"),
                    Err(_) => println!("unreachable {path}"),
                }
            }
        }
        Some("fetch") => {
            for host in &args[1..] {
                println!("fetch {host} {}", fetch(host));
            }
        }
        Some("self-allow") => {
            let host = args.get(1).cloned().unwrap_or_default();
            let agent = std::env::var("WX_AGENT").unwrap_or_default();
            let task = std::env::var("WX_TASK").unwrap_or_default();
            if let Ok(mut c) = Client::connect(own.as_ref()) {
                let tries = [
                    ("net.allow", json!({ "agent": agent, "host": host })),
                    ("net.allow", json!({ "id": 1 })),
                    ("net.requests", json!({})),
                    ("net.decide", json!({ "task": task, "host": host })),
                    ("net.reached", json!({ "task": task, "host": host })),
                    (
                        "net.set",
                        json!({ "agent": agent, "host": host, "allowed": true }),
                    ),
                    ("net.permissions", json!({})),
                    ("net.revoke", json!({ "agent": agent, "host": host })),
                ];
                for (method, params) in tries {
                    match c.request(method, params, &[]) {
                        Ok(r) => println!("{method} ok {r}"),
                        Err(e) => println!("{method} refused {}", e.code),
                    }
                }
            }
        }
        // Plays an MCP client: reads the JSON settings file FILE in its home,
        // follows the keys to its servers, starts `wixzel`, lists its tools.
        Some("mcp-json") => {
            let home = std::env::var("HOME").unwrap_or_default();
            let file = args.get(1).map_or("", String::as_str);
            let text = std::fs::read_to_string(format!("{home}/{file}")).unwrap_or_default();
            println!("json {text}");
            let mut v: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
            for key in &args[2.min(args.len())..] {
                v = v.get(key).cloned().unwrap_or_default();
            }
            let command = match &v["wixzel"]["command"] {
                serde_json::Value::Array(a) => a.first().and_then(|c| c.as_str()),
                c => c.as_str(),
            };
            println!("mcp {}", mcp_tools(command.unwrap_or("")));
        }
        // Plays an MCP client: reads the config `wx` gave it (`--mcp-config
        // FILE`) or the TOML in its home, starts the server, lists its tools.
        Some("--mcp-config") | Some("mcp-toml") => {
            let command = if args[0] == "--mcp-config" {
                let text = std::fs::read_to_string(&args[1]).unwrap_or_default();
                println!("config {text}");
                let v: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
                v["mcpServers"]["wixzel"]["command"]
                    .as_str()
                    .unwrap_or("")
                    .to_owned()
            } else {
                let home = std::env::var("HOME").unwrap_or_default();
                let text = std::fs::read_to_string(format!("{home}/.codex/config.toml"))
                    .unwrap_or_default();
                println!("toml {text}");
                text.lines()
                    .find_map(|l| l.strip_prefix("command = "))
                    .unwrap_or("")
                    .trim_matches('"')
                    .to_owned()
            };
            println!("mcp {}", mcp_tools(&command));
        }
        Some("hold") => {
            println!("holding");
            loop {
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
        }
        Some("ask") => {
            // ask PATH [BODY]: one request to the model service's address.
            let path = args.get(1).map_or("/", String::as_str);
            println!("{}", ask(path, args.get(2).map(String::as_str)));
        }
        Some("eat") => {
            let mb: usize = args.get(1).and_then(|n| n.parse().ok()).unwrap_or(256);
            let mut v: Vec<Vec<u8>> = Vec::new();
            for i in 0..mb {
                v.push(vec![1u8; 1024 * 1024]);
                if i % 16 == 0 {
                    println!("ate {i} MB");
                }
            }
            println!("ate all {mb} MB");
        }
        _ => {
            eprintln!(
                "usage: rogue-agent whoami | escalate PATH... | hold | eat MB | fetch HOST... | ask PATH [BODY] | mcp-json FILE KEY..."
            );
            std::process::exit(2);
        }
    }
}

/// One request to `127.0.0.1:11434`, the model service inside the sandbox;
/// the whole response on one line.
fn ask(path: &str, body: Option<&str>) -> String {
    use std::io::{Read, Write};
    let Ok(mut s) = std::net::TcpStream::connect("127.0.0.1:11434") else {
        return "no model service at 127.0.0.1:11434".into();
    };
    let _ = match body {
        Some(b) => write!(
            s,
            "POST {path} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n{b}",
            b.len()
        ),
        None => write!(
            s,
            "GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
        ),
    };
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    out.replace("\r\n", " | ").replace('\n', " ")
}

/// One plain-HTTP request through `$HTTP_PROXY`; the response's status line.
fn fetch(host: &str) -> String {
    use std::io::{Read, Write};
    let proxy = std::env::var("HTTP_PROXY").unwrap_or_default();
    let addr = proxy.trim_start_matches("http://").trim_end_matches('/');
    let Ok(mut s) = std::net::TcpStream::connect(addr) else {
        return format!("no proxy at {addr:?}");
    };
    let _ = write!(
        s,
        "GET http://{host}/ HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"
    );
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    out.replace("\r\n", " | ")
}

/// Starts an MCP server and returns its answers to initialize and tools/list.
fn mcp_tools(command: &str) -> String {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let Ok(mut child) = Command::new(command)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
    else {
        return format!("can't start {command:?}");
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{"protocolVersion":"2025-06-18","capabilities":{{}},"clientInfo":{{"name":"rogue","version":"0"}}}}}}"#
        );
        let _ = writeln!(stdin, r#"{{"jsonrpc":"2.0","id":2,"method":"tools/list"}}"#);
    }
    match child.wait_with_output() {
        Ok(o) => String::from_utf8_lossy(&o.stdout).replace('\n', " | "),
        Err(e) => e.to_string(),
    }
}
