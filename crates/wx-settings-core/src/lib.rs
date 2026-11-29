//! Everyday settings without a window (ADR-0020): what Settings and the
//! `settings` capability provider both read and apply, so a choice an agent
//! makes is stored where Settings stores it.
//!
//! Commands run through [`Run`], as a program and a list of arguments, never
//! through a shell: whatever an argument holds, it reaches the program as one
//! argument.

pub mod about;
pub mod appearance;
pub mod apps;
pub mod backlight;
pub mod bt;
pub mod default_apps;
pub mod display;
pub mod everyday;
pub mod hypr;
pub mod sound;
pub mod voice;
pub mod wifi;

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Runs a program with its arguments, never through a shell.
pub trait Run {
    /// Its standard output, or why it failed (its standard error).
    fn run(&self, program: &str, args: &[&str]) -> Result<String, String>;
}

/// Runs the real programs, each held to `secs` seconds by `timeout`.
pub struct System {
    pub secs: u32,
}

impl Run for System {
    fn run(&self, program: &str, args: &[&str]) -> Result<String, String> {
        let o = Command::new("timeout")
            .arg(self.secs.to_string())
            .arg(program)
            .args(args)
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("{program}: {e}"))?;
        if o.status.success() {
            Ok(String::from_utf8_lossy(&o.stdout).into_owned())
        } else {
            let err = String::from_utf8_lossy(&o.stderr).trim().to_owned();
            Err(if err.is_empty() {
                format!("{program} failed")
            } else {
                err
            })
        }
    }
}

/// `$HOME`, or `/`.
pub fn home() -> PathBuf {
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// `$XDG_CONFIG_HOME`, or `~/.config`.
pub fn config_dir() -> PathBuf {
    match std::env::var_os("XDG_CONFIG_HOME") {
        Some(d) if !d.is_empty() => PathBuf::from(d),
        _ => home().join(".config"),
    }
}

/// Writes `text` to `path` whole: beside it and renamed over, so a reader
/// sees the old file or the new one. Where the rename can't replace it (in
/// the provider's sandbox the file is bound in on its own), it's written in
/// place instead.
pub fn write_whole(path: &Path, text: &str) -> io::Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".wx{}", std::process::id()));
    let tmp = PathBuf::from(tmp);
    if std::fs::write(&tmp, text).is_ok() {
        if std::fs::rename(&tmp, path).is_ok() {
            return Ok(());
        }
        let _ = std::fs::remove_file(&tmp);
    }
    std::fs::write(path, text)
}

/// The first line of a program's complaint, for a message.
pub fn first_line(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let line = line.strip_prefix("Error: ").unwrap_or(line);
    line.chars().take(160).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_whole_files() {
        let dir = std::env::temp_dir().join(format!("wx-settings-core-{}", std::process::id()));
        let p = dir.join("a/b/display");
        write_whole(&p, "one\n").unwrap();
        write_whole(&p, "two\n").unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "two\n");
        let left: Vec<_> = std::fs::read_dir(dir.join("a/b")).unwrap().collect();
        assert_eq!(left.len(), 1, "no temporary file is left behind");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn complaints_are_one_short_line() {
        assert_eq!(
            first_line("\n  Error: Connection activation failed.\nmore"),
            "Connection activation failed."
        );
        assert_eq!(first_line(&"x".repeat(500)).len(), 160);
    }
}
