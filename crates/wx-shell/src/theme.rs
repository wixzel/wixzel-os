//! The stored light/dark choice and everything that follows it
//! (m4-toolkit.md, "Light and dark: one stored choice").
//!
//! The choice is one word, `light` or `dark`, in `~/.config/wixzel/theme`.
//! Light is the default. `wx-shell theme light|dark` stores it and updates
//! the rest of the desktop: foot's start file and running terminals, the
//! GTK icon theme, and Hyprland (`hyprctl reload`; its config reads the same
//! file). The dock and the desktop watch the file and flip live. Agents that
//! keep a light/dark setting get it through `wx agent theme`.

use std::{
    cell::Cell,
    io,
    path::{Path, PathBuf},
    process::Command,
    rc::Rc,
    time::Duration,
};

use slint::{ComponentHandle, Timer, TimerMode};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theme {
    Light,
    Dark,
}

impl Theme {
    pub fn parse(s: &str) -> Option<Theme> {
        match s.trim() {
            "light" => Some(Theme::Light),
            "dark" => Some(Theme::Dark),
            _ => None,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Theme::Light => "light",
            Theme::Dark => "dark",
        }
    }

    pub fn is_dark(self) -> bool {
        self == Theme::Dark
    }

    fn icons(self) -> &'static str {
        match self {
            Theme::Light => "Wixzel",
            Theme::Dark => "Wixzel-Dark",
        }
    }
}

/// `$XDG_CONFIG_HOME`, or `~/.config`.
pub fn config_dir() -> PathBuf {
    match std::env::var_os("XDG_CONFIG_HOME") {
        Some(d) if !d.is_empty() => PathBuf::from(d),
        _ => PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config"),
    }
}

fn choice_file(cfg: &Path) -> PathBuf {
    cfg.join("wixzel/theme")
}

/// The stored choice; anything but a readable `dark` is light.
pub fn read(cfg: &Path) -> Theme {
    std::fs::read_to_string(choice_file(cfg))
        .ok()
        .and_then(|s| Theme::parse(&s))
        .unwrap_or(Theme::Light)
}

/// `WX_THEME=light|dark` overrides the file (previews and tests).
fn env_override() -> Option<Theme> {
    std::env::var("WX_THEME")
        .ok()
        .and_then(|t| Theme::parse(&t))
}

/// The theme to draw in now.
pub fn current() -> Theme {
    env_override().unwrap_or_else(|| read(&config_dir()))
}

/// Write `text` to `path` so a reader sees the old file or the new one,
/// never half of it.
fn write_whole(path: &Path, text: &str) -> io::Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// Store the choice.
pub fn store(cfg: &Path, t: Theme) -> io::Result<()> {
    write_whole(&choice_file(cfg), &format!("{}\n", t.word()))
}

/// Set `keys` in `section` of an ini file's text, keeping every other line.
/// Adds the section if it's missing.
fn set_ini_keys(text: &str, section: &str, keys: &[(&str, &str)]) -> String {
    let head = format!("[{section}]");
    let mut out: Vec<String> = Vec::new();
    let mut done = vec![false; keys.len()];
    let mut in_sec = false;
    let mut seen_sec = false;
    // Add any keys not yet written at the end of our section.
    let flush = |out: &mut Vec<String>, done: &mut Vec<bool>| {
        // Before trailing blank lines, so the file keeps its shape.
        let mut at = out.len();
        while at > 0 && out[at - 1].trim().is_empty() {
            at -= 1;
        }
        for (i, (k, v)) in keys.iter().enumerate() {
            if !done[i] {
                out.insert(at, format!("{k}={v}"));
                at += 1;
                done[i] = true;
            }
        }
    };
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            if in_sec {
                flush(&mut out, &mut done);
            }
            in_sec = t == head;
            seen_sec |= in_sec;
            out.push(line.to_string());
            continue;
        }
        if in_sec {
            let key = t.split('=').next().unwrap_or("").trim();
            if let Some(i) = keys.iter().position(|(k, _)| *k == key) {
                if !done[i] {
                    out.push(format!("{}={}", keys[i].0, keys[i].1));
                    done[i] = true;
                }
                continue;
            }
        }
        out.push(line.to_string());
    }
    if in_sec {
        flush(&mut out, &mut done);
    }
    if !seen_sec {
        if out.last().is_some_and(|l| !l.trim().is_empty()) {
            out.push(String::new());
        }
        out.push(head);
        flush(&mut out, &mut done);
    }
    let mut s = out.join("\n");
    s.push('\n');
    s
}

/// The per-user files that follow the choice: foot's start theme and the
/// GTK icon theme. Returns the files written.
pub fn write_files(cfg: &Path, t: Theme) -> io::Result<Vec<PathBuf>> {
    let mut wrote = Vec::new();
    let foot = cfg.join("wixzel/foot-theme.ini");
    write_whole(
        &foot,
        &format!(
            "# Written by `wx-shell theme`; ~/.config/wixzel/theme is the choice.\n\
             initial-color-theme={}\n",
            t.word()
        ),
    )?;
    wrote.push(foot);
    let dark = if t.is_dark() { "true" } else { "false" };
    for v in ["gtk-3.0", "gtk-4.0"] {
        let p = cfg.join(v).join("settings.ini");
        let old = std::fs::read_to_string(&p).unwrap_or_default();
        let new = set_ini_keys(
            &old,
            "Settings",
            &[
                ("gtk-icon-theme-name", t.icons()),
                ("gtk-cursor-theme-name", "Wixzel"),
                ("gtk-application-prefer-dark-theme", dark),
                // Apps that draw their own title bar (Chromium, Electron
                // apps such as Claude) take their window buttons from this:
                // ours, in our order. GTK's default ("menu:close") gave them
                // a lone round close button (on the Pi, 2026-11-28).
                ("gtk-decoration-layout", DECORATION_LAYOUT),
            ],
        );
        if new != old {
            write_whole(&p, &new)?;
            wrote.push(p);
        }
    }
    // Those buttons styled like the title bar's tiles, in this theme.
    let p = cfg.join("gtk-3.0/gtk.css");
    let old = std::fs::read_to_string(&p).unwrap_or_default();
    let new = set_import(&old, &window_buttons_import(t));
    if new != old {
        write_whole(&p, &new)?;
        wrote.push(p);
    }
    Ok(wrote)
}

/// Window buttons, left of the colon and right of it, as GTK names them.
pub const DECORATION_LAYOUT: &str = ":minimize,maximize,close";

/// Where the generated window-button styles are (design/generated, see
/// crates/design).
const WINDOW_BUTTONS_CSS: &str = "/usr/share/wixzel/theme/gtk-window-buttons-";

fn window_buttons_import(t: Theme) -> String {
    let mode = if t.is_dark() { "dark" } else { "light" };
    format!("@import url(\"file://{WINDOW_BUTTONS_CSS}{mode}.css\");")
}

/// `css` with our import as its first line, replacing an earlier one of ours
/// and keeping everything the user wrote.
fn set_import(css: &str, import: &str) -> String {
    let mut out = vec![import.to_string()];
    out.extend(
        css.lines()
            .filter(|l| !l.contains(WINDOW_BUTTONS_CSS))
            .map(str::to_string),
    );
    let mut s = out.join("\n");
    s.push('\n');
    s
}

/// This user's foot processes, from /proc.
fn own_foot_pids() -> Vec<i32> {
    use std::os::unix::fs::MetadataExt;
    let me = rustix::process::getuid().as_raw();
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    dir.flatten()
        .filter_map(|e| {
            let pid: i32 = e.file_name().to_str()?.parse().ok()?;
            let owner = e.metadata().ok()?.uid();
            let comm = std::fs::read_to_string(e.path().join("comm")).ok()?;
            (owner == me && comm.trim_end() == "foot").then_some(pid)
        })
        .collect()
}

/// Tell what's already running: foot switches palette on SIGUSR1 (dark) or
/// SIGUSR2 (light), foot(1); Hyprland reruns its config, which reads the
/// choice. The dock and desktop need nothing: they watch the file.
fn poke_running(t: Theme) {
    use rustix::process::{Pid, Signal, kill_process};
    let sig = if t.is_dark() {
        Signal::USR1
    } else {
        Signal::USR2
    };
    for pid in own_foot_pids() {
        if let Some(p) = Pid::from_raw(pid) {
            let _ = kill_process(p, sig);
        }
    }
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
        match Command::new("hyprctl").arg("reload").output() {
            Ok(o) if o.status.success() => {}
            Ok(o) => eprintln!(
                "wx-shell: hyprctl reload: {}",
                String::from_utf8_lossy(&o.stderr).trim()
            ),
            Err(e) => eprintln!("wx-shell: hyprctl: {e}"),
        }
    }
}

/// `wx-shell theme [light|dark|--apply]`: print the choice; store it and
/// update the desktop; or (at login) only rewrite the per-user files.
pub fn cli(args: &[String]) -> crate::Result<()> {
    let cfg = config_dir();
    let t = match args.first().map(String::as_str) {
        None => {
            println!("{}", read(&cfg).word());
            return Ok(());
        }
        // At login: Hyprland has just read the choice, and nothing else runs.
        Some("--apply") => {
            let t = read(&cfg);
            write_files(&cfg, t)?;
            agents_follow(t);
            return Ok(());
        }
        Some(w) => {
            let t = Theme::parse(w)
                .ok_or_else(|| format!("theme {w:?}: use light or dark (or --apply)"))?;
            store(&cfg, t)?;
            t
        }
    };
    write_files(&cfg, t)?;
    poke_running(t);
    agents_follow(t);
    Ok(())
}

/// Agents' own theme settings follow too (m4-agents.md M6): `wx agent theme`
/// writes them into each agent's home layer. In the background, and a
/// missing `wx` changes nothing here.
fn agents_follow(t: Theme) {
    let _ = Command::new("wx")
        .args(["agent", "theme", t.word()])
        .stdin(std::process::Stdio::null())
        .spawn();
}

/// Keep `set` in step with the stored choice: it's called when the word
/// changes, checked every 500 ms. Keep the returned timer alive for as long
/// as the window lives. Nothing to watch when `WX_THEME` overrides the file.
pub fn follow<T: ComponentHandle + 'static>(
    w: slint::Weak<T>,
    set: impl Fn(&T, bool) + 'static,
) -> Option<Timer> {
    if env_override().is_some() {
        return None;
    }
    let cfg = config_dir();
    let last = Rc::new(Cell::new(read(&cfg)));
    let timer = Timer::default();
    timer.start(TimerMode::Repeated, Duration::from_millis(500), move || {
        let now = read(&cfg);
        if now != last.get() {
            last.set(now);
            if let Some(ui) = w.upgrade() {
                set(&ui, now.is_dark());
            }
        }
    });
    Some(timer)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("wx-theme-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn light_unless_the_file_says_dark() {
        let cfg = tmp("read");
        assert_eq!(read(&cfg), Theme::Light, "no file");
        for (text, want) in [
            ("dark\n", Theme::Dark),
            ("  dark  ", Theme::Dark),
            ("light", Theme::Light),
            ("Dark", Theme::Light),
            ("dim", Theme::Light),
            ("", Theme::Light),
            ("dark\nlight\n", Theme::Light),
        ] {
            std::fs::create_dir_all(cfg.join("wixzel")).unwrap();
            std::fs::write(cfg.join("wixzel/theme"), text).unwrap();
            assert_eq!(read(&cfg), want, "{text:?}");
        }
    }

    #[test]
    fn store_then_read_round_trips_and_leaves_no_temp_file() {
        let cfg = tmp("store");
        store(&cfg, Theme::Dark).unwrap();
        assert_eq!(read(&cfg), Theme::Dark);
        assert_eq!(
            std::fs::read_to_string(cfg.join("wixzel/theme")).unwrap(),
            "dark\n"
        );
        store(&cfg, Theme::Light).unwrap();
        assert_eq!(read(&cfg), Theme::Light);
        let names: Vec<_> = std::fs::read_dir(cfg.join("wixzel"))
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(names, ["theme"]);
    }

    #[test]
    fn writes_foot_and_gtk_files_for_the_choice() {
        let cfg = tmp("files");
        write_files(&cfg, Theme::Dark).unwrap();
        let foot = std::fs::read_to_string(cfg.join("wixzel/foot-theme.ini")).unwrap();
        assert!(foot.ends_with("initial-color-theme=dark\n"));
        for v in ["gtk-3.0", "gtk-4.0"] {
            let g = std::fs::read_to_string(cfg.join(v).join("settings.ini")).unwrap();
            assert_eq!(
                g,
                "[Settings]\ngtk-icon-theme-name=Wixzel-Dark\ngtk-cursor-theme-name=Wixzel\n\
                 gtk-application-prefer-dark-theme=true\n\
                 gtk-decoration-layout=:minimize,maximize,close\n"
            );
        }
        write_files(&cfg, Theme::Light).unwrap();
        let foot = std::fs::read_to_string(cfg.join("wixzel/foot-theme.ini")).unwrap();
        assert!(foot.ends_with("initial-color-theme=light\n"));
        let g = std::fs::read_to_string(cfg.join("gtk-4.0/settings.ini")).unwrap();
        assert!(g.contains("gtk-icon-theme-name=Wixzel\n"));
        assert!(g.contains("gtk-application-prefer-dark-theme=false\n"));
        let css = std::fs::read_to_string(cfg.join("gtk-3.0/gtk.css")).unwrap();
        assert_eq!(
            css,
            "@import url(\"file:///usr/share/wixzel/theme/gtk-window-buttons-light.css\");\n"
        );
    }

    #[test]
    fn keeps_the_users_own_gtk_css() {
        let old = "@import url(\"file:///usr/share/wixzel/theme/gtk-window-buttons-light.css\");\n\
                   window { font-size: 12px; }\n";
        let new = set_import(old, &window_buttons_import(Theme::Dark));
        assert_eq!(
            new,
            "@import url(\"file:///usr/share/wixzel/theme/gtk-window-buttons-dark.css\");\n\
             window { font-size: 12px; }\n"
        );
        assert_eq!(set_import(&new, &window_buttons_import(Theme::Dark)), new);
    }

    #[test]
    fn keeps_the_users_other_gtk_settings() {
        let old = "# mine\n[Settings]\ngtk-font-name=Inter 11\ngtk-icon-theme-name=Wixzel\n\n[Other]\na=b\n";
        let new = set_ini_keys(
            old,
            "Settings",
            &[
                ("gtk-icon-theme-name", "Wixzel-Dark"),
                ("gtk-application-prefer-dark-theme", "true"),
            ],
        );
        assert_eq!(
            new,
            "# mine\n[Settings]\ngtk-font-name=Inter 11\ngtk-icon-theme-name=Wixzel-Dark\n\
             gtk-application-prefer-dark-theme=true\n\n[Other]\na=b\n"
        );
        // Applying again changes nothing.
        let again = set_ini_keys(
            &new,
            "Settings",
            &[
                ("gtk-icon-theme-name", "Wixzel-Dark"),
                ("gtk-application-prefer-dark-theme", "true"),
            ],
        );
        assert_eq!(again, new);
        // A file without the section gets one at the end.
        assert_eq!(
            set_ini_keys("[Other]\na=b\n", "Settings", &[("k", "v")]),
            "[Other]\na=b\n\n[Settings]\nk=v\n"
        );
        // A key given twice in the file keeps only one line.
        assert_eq!(
            set_ini_keys("[Settings]\nk=1\nk=2\n", "Settings", &[("k", "v")]),
            "[Settings]\nk=v\n"
        );
    }

    #[test]
    fn only_light_and_dark_are_words() {
        assert_eq!(Theme::parse("dark"), Some(Theme::Dark));
        assert_eq!(Theme::parse("light\n"), Some(Theme::Light));
        assert_eq!(Theme::parse("auto"), None);
    }
}
