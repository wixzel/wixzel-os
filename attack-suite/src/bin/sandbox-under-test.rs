//! wx-sandbox, built in this package so the attack suite's tests can run it.

fn main() -> std::process::ExitCode {
    wx_sandbox::cli_main()
}
