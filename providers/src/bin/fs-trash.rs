//! Provider for `fs.trash`: moves one file or folder to the Trash (ADR-0024).

fn main() -> std::process::ExitCode {
    wx_provider::serve(wx_provider::fs_trash::trash)
}
