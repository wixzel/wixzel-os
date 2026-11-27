//! os-mcp, built in this package so the attack suite's tests can mount it.

fn main() -> std::process::ExitCode {
    let stdin = std::io::stdin().lock();
    let stdout = std::io::stdout().lock();
    match os_mcp::serve(capd::client::default_socket(), stdin, stdout) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("os-mcp: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}
