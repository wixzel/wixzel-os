//! The one Voice choice the engine reads: "Clean up what I say" in Settings
//! (docs/milestones/m4-settings.md, "Sound and Voice, in detail"). Settings
//! writes `cleanup=off` to `~/.config/wixzel/voice/settings` (its writer is
//! crates/wx-settings/src/voice.rs); wx-voice then skips the cleanup as if
//! `--no-cleanup` had been given. Anything else in the file, or no file,
//! leaves the cleanup on.

use std::path::PathBuf;

/// `$XDG_CONFIG_HOME/wixzel/voice/settings`, else under `~/.config`.
pub fn file() -> PathBuf {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config")
        });
    config.join("wixzel/voice/settings")
}

/// Whether the file's text leaves the cleanup on: the last `cleanup=` line
/// isn't `off`.
pub fn cleanup_on(text: &str) -> bool {
    text.lines()
        .rev()
        .find_map(|l| {
            let (k, v) = l.split_once('=')?;
            (k.trim() == "cleanup").then(|| v.trim())
        })
        .is_none_or(|v| v != "off")
}

/// The same, read from [`file`].
pub fn cleanup_on_here() -> bool {
    std::fs::read_to_string(file())
        .ok()
        .is_none_or(|t| cleanup_on(&t))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_cleanup_off_turns_it_off() {
        assert!(cleanup_on(""));
        assert!(cleanup_on("focused=do\n"));
        assert!(cleanup_on("cleanup=on\n"));
        assert!(cleanup_on("cleanup=maybe\n"));
        assert!(!cleanup_on("focused=type\ncleanup=off\n"));
        assert!(!cleanup_on(" cleanup = off "));
        assert!(cleanup_on("cleanup=off\ncleanup=on\n"));
    }
}
