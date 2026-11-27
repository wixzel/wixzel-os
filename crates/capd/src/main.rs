//! `capd --manifests DIR --policy FILE --state DIR [--socket PATH]`

use std::path::PathBuf;
use std::process::ExitCode;

use capd::server::{Config, Homes, Server};

const USAGE: &str = "usage: capd --manifests DIR --policy FILE --state DIR [--socket PATH]";

fn main() -> ExitCode {
    let mut socket = capd::client::default_socket();
    let (mut manifests, mut policy, mut state) = (None, None, None);
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().map(PathBuf::from);
        match arg.as_str() {
            "--manifests" => manifests = value(),
            "--policy" => policy = value(),
            "--state" => state = value(),
            "--socket" => {
                let Some(path) = value() else {
                    eprintln!("{USAGE}");
                    return ExitCode::from(2);
                };
                socket = path;
            }
            "--version" => {
                println!("capd {}", capd::VERSION);
                return ExitCode::SUCCESS;
            }
            _ => {
                eprintln!("{USAGE}");
                return ExitCode::from(2);
            }
        }
    }
    let (Some(manifests), Some(policy), Some(state)) = (manifests, policy, state) else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };

    let tasks = socket
        .parent()
        .map_or_else(|| PathBuf::from("tasks"), |dir| dir.join("tasks"));
    let config = Config {
        tasks,
        socket,
        manifests,
        policy,
        state,
        homes: Homes::Passwd,
        // For pushing (git.push): the session's agent, as systemd passes it on.
        ssh_agent: std::env::var_os("SSH_AUTH_SOCK").map(PathBuf::from),
        confirm_wait: std::time::Duration::from_secs(10),
    };
    let server = match Server::bind(&config) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("capd: {e}");
            return ExitCode::FAILURE;
        }
    };
    for reason in server.refused() {
        eprintln!("capd: refused manifest {reason}");
    }
    let loaded: Vec<&str> = server.loaded().collect();
    eprintln!(
        "capd {}: listening on {} with {} capabilities ({})",
        capd::VERSION,
        config.socket.display(),
        loaded.len(),
        loaded.join(", ")
    );
    server.run();
    ExitCode::SUCCESS
}
