//! Appearance: dark or light (`~/.config/wixzel/theme`, which `wx-shell
//! theme` stores and spreads), and the wallpaper (`~/.config/wixzel/wallpaper`,
//! which the desktop config starts `swaybg` with).
//!
//! An agent's change is applied by the compositor (`hypr::exec_in_session`)
//! with one of the fixed commands below: both outlive the provider's
//! one-shot sandbox, and `wx-shell theme` also updates running terminals and
//! agents. The only variable part is a wallpaper name from [`WALLPAPERS`].

use std::path::PathBuf;

/// The shipped wallpapers, in Settings' order (app.slint `Thumbs`); the
/// first is the desktop's default.
pub const WALLPAPERS: &[&str] = &[
    "pastel-sea",
    "lilac-peaks",
    "blue-ridges",
    "golden-fog",
    "haze-valley",
    "white-sands",
    "dusk-shore",
    "pink-dune",
];

pub fn theme_file() -> PathBuf {
    crate::config_dir().join("wixzel/theme")
}

pub fn wallpaper_file() -> PathBuf {
    crate::config_dir().join("wixzel/wallpaper")
}

/// Whether the stored choice is dark; anything but a readable `dark` is
/// light, as `wx-shell theme` reads it.
pub fn is_dark() -> bool {
    std::fs::read_to_string(theme_file()).is_ok_and(|t| t.trim() == "dark")
}

/// The chosen wallpaper's name: one of [`WALLPAPERS`], the default when
/// none is chosen, or `None` for something else.
pub fn wallpaper() -> Option<&'static str> {
    let word = std::fs::read_to_string(wallpaper_file()).unwrap_or_default();
    let word = word.trim();
    if word.is_empty() {
        return Some(WALLPAPERS[0]);
    }
    WALLPAPERS.iter().copied().find(|w| *w == word)
}

/// What the session runs to switch: ends "Match the time of day" (as
/// Settings does, or the dock would switch it back) and runs `wx-shell
/// theme`.
pub fn theme_command(dark: bool) -> &'static str {
    if dark {
        "sh -c 'rm -f $HOME/.config/wixzel/theme-auto; exec wx-shell theme dark'"
    } else {
        "sh -c 'rm -f $HOME/.config/wixzel/theme-auto; exec wx-shell theme light'"
    }
}

/// What the session runs to change the wallpaper, as Settings does: store
/// the choice, start the new `swaybg`, then stop the old one so there's no
/// gap. `None` unless `name` is a shipped wallpaper.
pub fn wallpaper_command(name: &str) -> Option<String> {
    let name = WALLPAPERS.iter().find(|w| **w == name)?;
    Some(format!(
        "sh -c 'mkdir -p $HOME/.config/wixzel && echo {name} > $HOME/.config/wixzel/wallpaper; \
         old=$(pgrep -u $(id -u) -x swaybg); \
         swaybg -m fill -i /usr/share/backgrounds/wixzel/{name}.jpg & sleep 0.5; kill $old'"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hypr::exec_call;

    #[test]
    fn only_shipped_wallpapers_make_a_command() {
        let c = wallpaper_command("dusk-shore").unwrap();
        assert!(
            c.contains("/usr/share/backgrounds/wixzel/dusk-shore.jpg"),
            "{c}"
        );
        for bad in [
            "",
            "../../etc/passwd",
            "dusk-shore; rm -rf ~",
            "dusk-shore.jpg",
            "$(reboot)",
        ] {
            assert!(wallpaper_command(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn every_command_fits_in_a_dispatch() {
        for dark in [true, false] {
            assert!(exec_call(theme_command(dark)).is_some());
        }
        for w in WALLPAPERS {
            assert!(exec_call(&wallpaper_command(w).unwrap()).is_some(), "{w}");
        }
    }
}
