//! Screen brightness, when the screen has a backlight (a laptop or the Pi's
//! own touch display; an HDMI monitor has none). Read from
//! `/sys/class/backlight`, set through logind, which lets a session's owner
//! change their own screen without root.

use std::path::Path;

use crate::Run;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Backlight {
    /// Its name in /sys/class/backlight, as logind takes it.
    pub device: String,
    pub value: u64,
    pub max: u64,
}

impl Backlight {
    /// 0 to 100.
    pub fn percent(&self) -> u8 {
        ((self.value.min(self.max) * 100 + self.max / 2) / self.max) as u8
    }

    /// The raw value for a percentage, never 0 (a dark screen can't be
    /// turned back up by looking at it).
    pub fn value_for(&self, percent: u8) -> u64 {
        ((self.max * u64::from(percent.min(100)) + 50) / 100).max(1)
    }
}

/// Whether `name` can be a backlight's name: it's an argument to busctl.
pub fn is_device_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with(['-', '.'])
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':'))
}

/// The first backlight in `class` (`/sys/class/backlight`), by name.
pub fn find(class: &Path) -> Option<Backlight> {
    let mut names: Vec<String> = std::fs::read_dir(class)
        .ok()?
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| is_device_name(n))
        .collect();
    names.sort();
    names.into_iter().find_map(|device| {
        let num = |f: &str| -> Option<u64> {
            std::fs::read_to_string(class.join(&device).join(f))
                .ok()?
                .trim()
                .parse()
                .ok()
        };
        let max = num("max_brightness").filter(|m| *m > 0)?;
        let value = num("brightness")?;
        Some(Backlight { device, value, max })
    })
}

/// The session's object path in `busctl get-property … User Display`
/// output (`(so) "2" "/org/freedesktop/login1/session/_32"`).
pub fn parse_display(out: &str) -> Option<String> {
    let path = out
        .split_whitespace()
        .map(|w| w.trim_matches('"'))
        .find(|w| w.starts_with("/org/freedesktop/login1/session/"))?;
    let ok = path.len() <= 128
        && path
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '/'))
        && !path.ends_with('/');
    ok.then(|| path.to_owned())
}

/// Sets the brightness through the user's graphical session in logind.
pub fn set(run: &dyn Run, b: &Backlight, percent: u8) -> Result<(), String> {
    if !is_device_name(&b.device) {
        return Err("the backlight has an unexpected name".into());
    }
    let out = run.run(
        "busctl",
        &[
            "get-property",
            "org.freedesktop.login1",
            "/org/freedesktop/login1/user/self",
            "org.freedesktop.login1.User",
            "Display",
        ],
    )?;
    let session = parse_display(&out).ok_or("no desktop session to change the brightness of")?;
    let value = b.value_for(percent).to_string();
    run.run(
        "busctl",
        &[
            "call",
            "org.freedesktop.login1",
            &session,
            "org.freedesktop.login1.Session",
            "SetBrightness",
            "ssu",
            "backlight",
            &b.device,
            &value,
        ],
    )
    .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentages_round_and_never_go_dark() {
        let b = Backlight {
            device: "intel_backlight".into(),
            value: 960,
            max: 1920,
        };
        assert_eq!(b.percent(), 50);
        assert_eq!(b.value_for(60), 1152);
        assert_eq!(b.value_for(0), 1);
        assert_eq!(b.value_for(200), 1920);
    }

    #[test]
    fn reads_the_session_path() {
        assert_eq!(
            parse_display("(so) \"2\" \"/org/freedesktop/login1/session/_32\"\n").as_deref(),
            Some("/org/freedesktop/login1/session/_32")
        );
        assert_eq!(parse_display("(so) \"\" \"/\""), None);
        assert_eq!(
            parse_display("(so) \"2\" \"/org/freedesktop/login1/session/a;b\""),
            None
        );
    }

    #[test]
    fn reads_a_backlight_from_sys() {
        let dir = std::env::temp_dir().join(format!("wx-backlight-{}", std::process::id()));
        let dev = dir.join("rpi_backlight");
        std::fs::create_dir_all(&dev).unwrap();
        std::fs::write(dev.join("max_brightness"), "255\n").unwrap();
        std::fs::write(dev.join("brightness"), "128\n").unwrap();
        let b = find(&dir).unwrap();
        assert_eq!((b.device.as_str(), b.percent()), ("rpi_backlight", 50));
        assert!(find(&dir.join("missing")).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }
}
