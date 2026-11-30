//! `wx update`: system updates.
//!
//! On a bootc system (x86-64, arm64-generic; ADR-0026, "the other devices")
//! it drives `bootc`, whose images must carry our cosign signature
//! (/etc/containers/policy.json).
//!
//! On the Pi, while its image is package-based (ADR-0026, option A),
//! checking runs `wixzel-update-fetch.service` (polkit lets an administrator
//! start it), which downloads a newer bundle as its own user; installing
//! hands the bundle to `sudo wx-sys update stage`, which checks the
//! signature and every file again, as root, and installs on the next
//! restart. `wx update status --json` is what Settings › Updates shows.

use std::io::{IsTerminal, Write};
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::{Value, json};

use crate::{Result, sys_command};

const USAGE: &str = "usage: wx update [check]
       wx update install [--from DIR] [--yes]
       wx update back [--yes]
       wx update restart
       wx update status [--json]";

/// Where wixzel-update-fetch.service keeps what it found.
const FETCHED: &str = "/var/lib/wixzel-update";

pub fn cli(args: &[String]) -> Result<i32> {
    if args.len() == 2 && args[0] == "status" && args[1] == "--json" {
        println!("{}", status_json());
        return Ok(0);
    }
    if Path::new("/run/ostree-booted").exists() {
        return bootc(args);
    }
    let yes = args.iter().any(|a| a == "--yes");
    let rest: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .filter(|a| *a != "--yes")
        .collect();
    match rest.as_slice() {
        [] | ["check"] => check(),
        ["install"] => install(&format!("{FETCHED}/bundle"), yes),
        ["install", "--from", dir] => install(dir, yes),
        ["back"] => back(yes),
        ["restart"] => restart(true),
        ["status"] => status(),
        _ => Err(USAGE.into()),
    }
}

fn ask(question: &str, yes: bool) -> Result<bool> {
    if yes {
        return Ok(true);
    }
    if !std::io::stdin().is_terminal() {
        return Err("this needs your terminal to confirm (or --yes)".into());
    }
    print!("{question} [y/N] ");
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    std::io::stdin()
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    Ok(matches!(line.trim(), "y" | "Y" | "yes"))
}

fn check() -> Result<i32> {
    println!(
        "Checking for updates (a new build is downloaded before it's offered, which can take a few minutes)…"
    );
    let _ = std::io::stdout().flush();
    let ok = Command::new("systemctl")
        .args(["start", "wixzel-update-fetch.service"])
        .stdin(Stdio::null())
        .status()
        .map_err(|e| format!("systemctl: {e}"))?
        .success();
    let found: Value = std::fs::read(format!("{FETCHED}/latest.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(Value::Null);
    match found["state"].as_str() {
        Some("up-to-date") => {
            println!("Up to date (build {}).", found["build"]);
            Ok(0)
        }
        Some("ready") => {
            println!(
                "Build {} ({}, built {}) is ready to install:\n{}\nInstall it with `wx update install`.",
                found["build"],
                found["version"].as_str().unwrap_or("?"),
                found["built"].as_str().unwrap_or("?"),
                found["notes"].as_str().unwrap_or("")
            );
            Ok(0)
        }
        _ => Err(format!(
            "couldn't check for updates{}",
            found["error"]
                .as_str()
                .map(|e| format!(": {e}"))
                .unwrap_or_else(|| if ok {
                    String::new()
                } else {
                    " (journalctl -u wixzel-update-fetch)".into()
                })
        )),
    }
}

/// What a bundle says it is, before it's checked (the check is wx-sys's).
fn describe(dir: &str) -> Result<String> {
    let bytes = std::fs::read(Path::new(dir).join("manifest.json"))
        .map_err(|_| format!("no update bundle in {dir}"))?;
    let m = wx_sys::update::parse_manifest(&bytes)?;
    Ok(format!(
        "Build {} ({}, built {}, commit {}):\n{}",
        m.build, m.version, m.built, m.commit, m.notes
    ))
}

fn staged(result: Value) -> Result<i32> {
    let packages: Vec<&str> = result["packages"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    println!(
        "Checked and ready. These install while the system restarts: {}",
        packages.join(", ")
    );
    restart(false)
}

fn install(dir: &str, yes: bool) -> Result<i32> {
    println!("{}", describe(dir)?);
    if !ask("Install this update (as root, with sudo)?", yes)? {
        println!("not installed");
        return Ok(0);
    }
    let dir = std::fs::canonicalize(dir).map_err(|e| format!("{dir}: {e}"))?;
    let dir = dir.to_str().ok_or("the folder's name isn't text")?;
    println!(
        "Checking the signature and every file, then preparing the install. \
         This takes a few minutes on the Pi (dnf reads Fedora's package lists); \
         nothing is changed until you restart…"
    );
    let _ = std::io::stdout().flush();
    match sys_command(&["update", "stage", dir], None)? {
        Ok(result) => staged(result),
        Err(e) => {
            println!("refused, nothing installed: {e}");
            Ok(1)
        }
    }
}

fn back(yes: bool) -> Result<i32> {
    let st = wx_sys::update::status(Path::new("/"))?;
    let Some(prev) = st["previous"].as_object() else {
        println!("There's no earlier version kept to go back to.");
        return Ok(1);
    };
    println!(
        "Go back from build {} to build {} ({})?",
        st["build"],
        prev["build"],
        prev["version"].as_str().unwrap_or("?")
    );
    if !ask("Go back (as root, with sudo)?", yes)? {
        return Ok(0);
    }
    match sys_command(&["update", "back"], None)? {
        Ok(result) => staged(result),
        Err(e) => {
            println!("couldn't go back: {e}");
            Ok(1)
        }
    }
}

fn restart(asked: bool) -> Result<i32> {
    if !asked && !ask("Restart now to install it?", false).unwrap_or(false) {
        println!("It installs the next time you restart (or run `wx update restart`).");
        return Ok(0);
    }
    match sys_command(&["update", "restart"], None)? {
        Ok(_) => Ok(0),
        Err(e) => {
            println!("couldn't restart into the update: {e}");
            Ok(1)
        }
    }
}

fn status() -> Result<i32> {
    let st = wx_sys::update::status(Path::new("/"))?;
    println!(
        "{} on the {} channel, build {}",
        st["target"].as_str().unwrap_or("?"),
        st["channel"].as_str().unwrap_or("?"),
        st["build"]
    );
    for (key, label) in [
        ("staged", "Installs on the next restart"),
        ("previous", "Kept to go back to"),
    ] {
        if st[key].is_object() {
            println!("{label}: build {}", st[key]["build"]);
        }
    }
    if let Some(e) = st["last_error"].as_str() {
        println!("The last update didn't install: {e}");
    }
    if st["keys"] == 0 {
        println!("This system has no update keys, so it refuses every update.");
    }
    Ok(0)
}

/// What this system's updates look like, for Settings › Updates: `mode`
/// is "packages" (the Pi, option A), "bootc", or "none" (no updates here,
/// with `error` saying why); for "packages", wx-sys's status plus `found`
/// (what the last check found: wixzel-update-fetch's latest.json) and
/// `checked` (when, in seconds since 1970).
pub fn status_json() -> Value {
    if Path::new("/run/ostree-booted").exists() {
        return json!({ "mode": "bootc" });
    }
    let mut st = match wx_sys::update::status(Path::new("/")) {
        Ok(st) => st,
        Err(e) => return json!({ "mode": "none", "error": e }),
    };
    let latest = Path::new(FETCHED).join("latest.json");
    st["mode"] = json!("packages");
    st["found"] = std::fs::read(&latest)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(Value::Null);
    st["checked"] = std::fs::metadata(&latest)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(Value::Null, |d| json!(d.as_secs()));
    st
}

/// Runs a command with the terminal attached; its exit code.
fn attached(program: &str, args: &[&str]) -> Result<i32> {
    let status = Command::new(program)
        .args(args)
        .status()
        .map_err(|e| format!("{program}: {e}"))?;
    Ok(status.code().unwrap_or(1))
}

/// `wx update` on a bootc system: bootc checks the signature, stages the
/// new image for the next restart, and keeps the previous one.
fn bootc(args: &[String]) -> Result<i32> {
    let yes = args.iter().any(|a| a == "--yes");
    let rest: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .filter(|a| *a != "--yes")
        .collect();
    match rest.as_slice() {
        [] | ["check"] => attached("sudo", &["bootc", "upgrade", "--check"]),
        ["install"] => {
            if !ask("Download and install the update (as root, with sudo)?", yes)? {
                return Ok(0);
            }
            let code = attached("sudo", &["bootc", "upgrade"])?;
            if code != 0 {
                return Ok(code);
            }
            println!("It installs when the system restarts.");
            restart_bootc()
        }
        ["back"] => {
            if !ask(
                "Go back to the previous system image (as root, with sudo)?",
                yes,
            )? {
                return Ok(0);
            }
            let code = attached("sudo", &["bootc", "rollback"])?;
            if code != 0 {
                return Ok(code);
            }
            restart_bootc()
        }
        ["restart"] => attached("systemctl", &["reboot"]),
        ["status"] => attached("sudo", &["bootc", "status"]),
        _ => Err("usage: wx update [check] | install | back | restart | status".into()),
    }
}

fn restart_bootc() -> Result<i32> {
    if ask("Restart now?", false).unwrap_or(false) {
        attached("systemctl", &["reboot"])
    } else {
        println!("It takes effect the next time you restart.");
        Ok(0)
    }
}
