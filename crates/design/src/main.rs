//! `wx-design`: write the generated themes, or with `--check` fail if any
//! is stale.

use std::process::ExitCode;

fn main() -> ExitCode {
    let check = std::env::args().any(|a| a == "--check");
    let root = wx_design::repo_root();
    let outs = match wx_design::load(&root).and_then(|t| wx_design::generate(&t)) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("wx-design: {e}");
            return ExitCode::FAILURE;
        }
    };
    let mut stale = false;
    for o in outs {
        let p = root.join(o.path);
        let have = std::fs::read_to_string(&p).unwrap_or_default();
        if have == o.text {
            continue;
        }
        if check {
            eprintln!("wx-design: {} is stale", o.path);
            stale = true;
            continue;
        }
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Err(e) = std::fs::write(&p, &o.text) {
            eprintln!("wx-design: {}: {e}", p.display());
            return ExitCode::FAILURE;
        }
        println!("wrote {}", o.path);
    }
    if stale {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
