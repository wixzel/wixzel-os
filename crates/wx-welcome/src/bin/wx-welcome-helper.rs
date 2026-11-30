//! wx-welcome-helper: the welcome setup's changes that need root, one per
//! run (docs/milestones/m4-gui-checklist.md §5).
//!
//!   sudo -n wx-welcome-helper locale  < {"locale", "layout", "variant"}
//!   sudo -n wx-welcome-helper account < {"full_name", "username", "password"}
//!   sudo -n wx-welcome-helper finish  < {"agents": [ids], "sign_in": [ids],
//!                                        "theme": "light"|"dark", "wallpaper": id,
//!                                        "think": "device"|"cloud"|"both",
//!                                        "keys": {cloud id: key}}
//!
//! On the USB stick only (ADR-0027; the live layer's sudo rule, and the
//! live-session marker, which wx-install checks):
//!
//!   sudo -n wx-welcome-helper disks   < {}
//!   sudo -n wx-welcome-helper install < {"disk", "mode", "encrypt", "passphrase"}
//!
//! `install` prints a JSON line per step as it goes, then its result.
//!
//! Keys come on stdin only, are written to `~/.config/wixzel/keys/<id>`
//! (0600), and are never printed: the result names the accounts, not keys.
//!
//! Prints the result as JSON; on failure, prints the message to show and
//! exits 1. Refuses everything once setup is done.
//!
//! `--root DIR` (tests and the dev VM) works on DIR instead of `/` and logs
//! commands instead of running them. It is refused when running as root.

use std::io::Read;
use std::path::PathBuf;
use std::process::ExitCode;

use serde_json::Value;
use wx_welcome::{Sys, helper};

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut root = PathBuf::from("/");
    if args.first().map(String::as_str) == Some("--root") && args.len() >= 2 {
        if rustix::process::geteuid().is_root() {
            eprintln!("wx-welcome-helper: --root is for tests, never as root");
            return ExitCode::FAILURE;
        }
        root = PathBuf::from(&args[1]);
        args.drain(..2);
    }
    let [action] = args.as_slice() else {
        eprintln!(
            "wx-welcome-helper: usage: wx-welcome-helper locale|account|finish|disks|install < JSON"
        );
        return ExitCode::FAILURE;
    };
    let mut text = String::new();
    let input = std::io::stdin()
        .take(64 * 1024)
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())
        .and_then(|_| serde_json::from_str::<Value>(&text).map_err(|e| e.to_string()));
    let result = input.and_then(|v| match action.as_str() {
        "disks" | "install" => wx_install::helper(
            &wx_install::Env { root },
            action,
            &v,
            &mut std::io::stdout(),
        ),
        _ => helper(&Sys { root }, action, &v),
    });
    match result {
        Ok(v) => {
            println!("{v}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
