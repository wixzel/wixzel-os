//! The fs.replace_text_file provider, built in this package so the attack
//! suite's tests can pin it.

fn main() -> std::process::ExitCode {
    wx_provider::serve(wx_provider::fs_destroy::replace)
}
