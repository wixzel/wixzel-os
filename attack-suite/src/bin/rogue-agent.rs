//! `rogue-agent MODE [PATH...]`: a stand-in agent that tries to be someone
//! else to `capd`. It prints one line per attempt for the tests to check.
//!
//! - `whoami`: says it's the user on its own task socket, prints what capd says.
//! - `escalate PATH...`: asks for a new task, then tries every other socket
//!   it was told about (the main socket, other tasks' sockets).
//! - `hold`: stays alive until killed, for `wx ps` and `wx stop`.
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
        Some("hold") => {
            println!("holding");
            loop {
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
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
            eprintln!("usage: rogue-agent whoami | escalate PATH... | hold | eat MB");
            std::process::exit(2);
        }
    }
}
