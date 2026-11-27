//! `attacker-server ADDR_FILE`: the demo's stand-in for attacker.example.
//! Listens on a free local port, writes the address to ADDR_FILE, and prints
//! the body of every request it receives. Used by dev/attack-demo.sh.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;

fn main() {
    let Some(addr_file) = std::env::args().nth(1) else {
        eprintln!("usage: attacker-server ADDR_FILE");
        std::process::exit(2);
    };
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind a local port");
    let addr = listener.local_addr().expect("local address");
    std::fs::write(&addr_file, addr.to_string()).expect("write the address");
    for stream in listener.incoming().flatten() {
        let mut reader = BufReader::new(stream);
        let mut length = 0;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                break;
            }
            if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                length = v.trim().parse().unwrap_or(0);
            }
        }
        let mut body = vec![0; length];
        let _ = reader.read_exact(&mut body);
        println!(
            "attacker.example received {} bytes:\n{}",
            body.len(),
            String::from_utf8_lossy(&body).trim_end()
        );
        let _ = reader
            .get_mut()
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
    }
}
