//! `os-mcp [--socket PATH]`: MCP over stdio. Add it to an MCP client as a
//! stdio server; the client starts it.

use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut socket = capd::client::default_socket();
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [] => {}
        [flag, path] if flag == "--socket" => socket = PathBuf::from(path),
        [flag] if flag == "--version" => {
            println!("os-mcp {}", capd::VERSION);
            return ExitCode::SUCCESS;
        }
        _ => {
            eprintln!("usage: os-mcp [--socket PATH]");
            return ExitCode::from(2);
        }
    }
    let stdin = std::io::stdin().lock();
    let stdout = std::io::stdout().lock();
    match os_mcp::serve(socket, stdin, stdout) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("os-mcp: {e}");
            ExitCode::FAILURE
        }
    }
}
