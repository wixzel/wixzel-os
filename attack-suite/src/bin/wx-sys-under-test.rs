//! wx-sys working on the folder in WX_SYS_ROOT instead of `/`, so the attack
//! suite can drive real approvals without root.

fn main() -> std::process::ExitCode {
    let root = std::env::var_os("WX_SYS_ROOT").expect("WX_SYS_ROOT");
    wx_sys::cli_with_root(std::path::Path::new(&root))
}
