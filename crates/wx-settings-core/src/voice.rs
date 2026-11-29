//! The Voice page's choices, kept in `~/.config/wixzel/voice/settings`
//! (docs/milestones/m4-settings.md, "Sound and Voice, in detail"). One
//! `key=value` per line:
//!
//!   focused=type|do   a window in front: type the words into it, or treat
//!                     them as a request (read by
//!                     /usr/share/wixzel/hypr/voice-key.sh)
//!   cleanup=on|off    clean up what was heard with the local model (read by
//!                     wx-voice, crates/voice/src/settings.rs)
//!
//! A missing file, line or unknown value means the default: type, clean up.
//! Other lines are kept as they are when one is changed.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VoiceSettings {
    /// "Do it" instead of "Type it" when a window is in front.
    pub do_it: bool,
    pub cleanup: bool,
}

impl Default for VoiceSettings {
    fn default() -> Self {
        VoiceSettings {
            do_it: false,
            cleanup: true,
        }
    }
}

/// `$XDG_CONFIG_HOME/wixzel/voice/settings`, else under `~/.config`.
pub fn file() -> PathBuf {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config")
        });
    config.join("wixzel/voice/settings")
}

fn value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines().rev().find_map(|l| {
        let (k, v) = l.split_once('=')?;
        (k.trim() == key).then(|| v.trim())
    })
}

pub fn parse(text: &str) -> VoiceSettings {
    VoiceSettings {
        do_it: value(text, "focused") == Some("do"),
        cleanup: value(text, "cleanup") != Some("off"),
    }
}

pub fn load(path: &Path) -> VoiceSettings {
    std::fs::read_to_string(path)
        .map(|t| parse(&t))
        .unwrap_or_default()
}

/// `text` with `key` set to `value`: the line replaced where it is, or
/// added at the end. Every other line stays.
pub fn with(text: &str, key: &str, value: &str) -> String {
    let mut out = String::new();
    let mut done = false;
    for l in text.lines() {
        let ours = l.split_once('=').is_some_and(|(k, _)| k.trim() == key);
        if ours {
            if !done {
                out.push_str(&format!("{key}={value}\n"));
                done = true;
            }
        } else {
            out.push_str(l);
            out.push('\n');
        }
    }
    if !done {
        out.push_str(&format!("{key}={value}\n"));
    }
    out
}

/// Sets one choice in the file, making it (and its folder) if needed.
pub fn store(path: &Path, key: &str, value: &str) -> std::io::Result<()> {
    let old = std::fs::read_to_string(path).unwrap_or_default();
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    // Written beside and renamed, so the key script never reads half a file.
    let tmp = path.with_extension("new");
    std::fs::write(&tmp, with(&old, key, value))?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_means_type_and_clean_up() {
        assert_eq!(parse(""), VoiceSettings::default());
        assert_eq!(
            parse("focused=maybe\ncleanup=sometimes\n"),
            VoiceSettings::default()
        );
        assert_eq!(
            VoiceSettings::default(),
            VoiceSettings {
                do_it: false,
                cleanup: true
            }
        );
    }

    #[test]
    fn reads_the_choices() {
        let s = parse("# Voice\nfocused=do\n cleanup = off \n");
        assert!(s.do_it);
        assert!(!s.cleanup);
        // The last line for a key wins, as in the key script's grep.
        assert!(!parse("focused=do\nfocused=type\n").do_it);
    }

    #[test]
    fn changing_one_keeps_the_rest() {
        let t = "# kept\nfocused=type\nother=1\n";
        assert_eq!(with(t, "focused", "do"), "# kept\nfocused=do\nother=1\n");
        assert_eq!(
            with(t, "cleanup", "off"),
            "# kept\nfocused=type\nother=1\ncleanup=off\n"
        );
        assert_eq!(with("", "cleanup", "on"), "cleanup=on\n");
        // A key twice becomes one line.
        assert_eq!(
            with("cleanup=on\ncleanup=off\n", "cleanup", "on"),
            "cleanup=on\n"
        );
    }

    #[test]
    fn stores_and_loads() {
        let dir = std::env::temp_dir().join(format!("wx-settings-voice-{}", std::process::id()));
        let f = dir.join("voice/settings");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(load(&f), VoiceSettings::default());
        store(&f, "focused", "do").unwrap();
        store(&f, "cleanup", "off").unwrap();
        assert_eq!(
            load(&f),
            VoiceSettings {
                do_it: true,
                cleanup: false
            }
        );
        assert_eq!(
            std::fs::read_to_string(&f).unwrap(),
            "focused=do\ncleanup=off\n"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
