//! `wx doctor`: says whether this computer has what agents need, and what to
//! do about what it hasn't. It only looks; it changes nothing, and a clean
//! report isn't a security claim.

use std::path::Path;

use serde_json::json;

use crate::{Result, agent, capd_client, default_models_socket, find_os_mcp, home};

/// Less free space than this in the home folder is worth saying.
const LOW_DISK: u64 = 2 << 30;

#[derive(Clone, Copy, Debug, PartialEq)]
enum State {
    Ok,
    /// Works without it, with less.
    Warn,
    /// Agents won't work properly without it.
    Fail,
    Info,
}

struct Check {
    state: State,
    name: &'static str,
    detail: String,
}

fn check(state: State, name: &'static str, detail: impl Into<String>) -> Check {
    Check {
        state,
        name,
        detail: detail.into(),
    }
}

pub fn cli(args: &[String]) -> Result<i32> {
    if !args.is_empty() {
        return Err("usage: wx doctor".into());
    }
    let checks = look()?;
    print!("{}", report(&checks));
    Ok(i32::from(checks.iter().any(|c| c.state == State::Fail)))
}

fn look() -> Result<Vec<Check>> {
    let home = home()?;
    let mut out = broker();
    out.push(if Path::new(wx_sandbox::BWRAP).is_file() {
        check(State::Ok, "sandbox", "bubblewrap is installed")
    } else {
        check(State::Fail, "sandbox", "install bubblewrap")
    });
    out.push(if !Path::new("/sys/fs/selinux/enforce").exists() {
        check(State::Info, "selinux", "not on this system")
    } else if wx_sandbox::agent_label().is_some() {
        check(State::Ok, "selinux", "the wixzel_agent module is loaded")
    } else {
        check(
            State::Warn,
            "selinux",
            "the wixzel_agent module isn't loaded: sandboxed agents run without that wall",
        )
    });
    out.push(match find_os_mcp(None) {
        Some(p) => check(State::Ok, "os-mcp", p.display().to_string()),
        None => check(
            State::Fail,
            "os-mcp",
            "not found: agents get no Wixzel tools",
        ),
    });
    let socket = default_models_socket();
    out.push(
        if std::os::unix::net::UnixStream::connect(&socket).is_ok() {
            check(State::Ok, "models", "the AI model service is running")
        } else {
            check(
                State::Warn,
                "models",
                "the AI model service isn't running: no local models",
            )
        },
    );

    let at = agent::Places { home: home.clone() };
    let catalogue = agent::catalogue(&agent::profile_dirs());
    if catalogue.is_empty() {
        out.push(check(
            State::Fail,
            "agents",
            "no agent profiles found (WX_PROFILES adds a folder)",
        ));
    } else {
        let installed: Vec<String> = catalogue
            .iter()
            .filter(|e| agent::installed(e, &at).is_some())
            .map(|e| {
                let sandbox = if agent::sandboxed(&e.id, &at) {
                    "on"
                } else {
                    "off"
                };
                format!("{} (sandbox {sandbox})", e.id)
            })
            .collect();
        out.push(if installed.is_empty() {
            check(State::Info, "agents", "none installed: wx agent list")
        } else {
            check(State::Info, "agents", installed.join(", "))
        });
    }

    if let Ok(s) = rustix::fs::statvfs(&home) {
        let free = s.f_bavail.saturating_mul(s.f_frsize);
        let state = if free < LOW_DISK {
            State::Warn
        } else {
            State::Ok
        };
        out.push(check(
            state,
            "disk",
            format!("{:.1} GB free in your home folder", free as f64 / 1e9),
        ));
    }
    Ok(out)
}

/// `capd`, its tools, and what waits for the user.
fn broker() -> Vec<Check> {
    let mut client = match capd_client() {
        Ok(c) => c,
        Err(e) => return vec![check(State::Fail, "capd", e)],
    };
    let mut out = vec![match client.request("capabilities.list", json!({}), &[]) {
        Ok(r) => {
            let n = r["capabilities"].as_array().map_or(0, Vec::len);
            let state = if n == 0 { State::Warn } else { State::Ok };
            check(state, "capd", format!("running, {n} tools for you"))
        }
        Err(e) => check(State::Fail, "capd", e.to_string()),
    }];
    if let Ok(r) = client.request("net.requests", json!({}), &[]) {
        let n = r["requests"].as_array().map_or(0, Vec::len);
        if n > 0 {
            out.push(check(
                State::Info,
                "requests",
                format!("{n} waiting for you: wx requests"),
            ));
        }
    }
    out
}

fn report(checks: &[Check]) -> String {
    let mut text = String::new();
    for c in checks {
        let mark = match c.state {
            State::Ok => "ok",
            State::Warn => "warn",
            State::Fail => "FAIL",
            State::Info => "-",
        };
        text.push_str(&format!("{mark:<5} {:<9} {}\n", c.name, c.detail));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_report_marks_each_check() {
        let text = report(&[
            check(State::Ok, "capd", "running"),
            check(State::Fail, "os-mcp", "not found"),
        ]);
        assert_eq!(text, "ok    capd      running\nFAIL  os-mcp    not found\n");
    }
}
