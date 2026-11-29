//! Hyprland, the compositor: `hyprctl` for this session's instance, and the
//! few things only the session itself can run (the theme, the wallpaper).

use std::path::Path;

use crate::Run;

/// Whether `s` can be an instance signature (`<hash>_<time>_<n>`): it's a
/// folder name and an argument, so nothing else is let through.
pub fn is_signature(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && !s.starts_with(['-', '.'])
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

/// This session's instance: `$HYPRLAND_INSTANCE_SIGNATURE`, else the newest
/// folder in `$XDG_RUNTIME_DIR/hypr` with a socket in it (the provider's
/// sandbox has that folder but not the variable).
pub fn instance() -> Option<String> {
    if let Ok(s) = std::env::var("HYPRLAND_INSTANCE_SIGNATURE")
        && is_signature(&s)
    {
        return Some(s);
    }
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")?;
    newest(&Path::new(&runtime).join("hypr"))
}

fn newest(dir: &Path) -> Option<String> {
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            if !is_signature(&name) {
                return None;
            }
            let when = std::fs::metadata(e.path().join(".socket.sock"))
                .ok()?
                .modified()
                .ok()?;
            Some((when, name))
        })
        .max()
        .map(|(_, name)| name)
}

/// `hyprctl ARGS` for this session's instance: its output.
pub fn hyprctl(run: &dyn Run, args: &[&str]) -> Result<String, String> {
    let sig = instance().ok_or("the desktop (Hyprland) isn't running")?;
    let mut all = vec!["--instance", sig.as_str()];
    all.extend_from_slice(args);
    run.run("hyprctl", &all)
}

/// `hyprctl ARGS` for a command that answers `ok`; anything else is why not
/// (hyprctl says so on its output, with success).
pub fn hyprctl_ok(run: &dyn Run, args: &[&str]) -> Result<(), String> {
    let out = hyprctl(run, args)?;
    match out.trim() {
        "ok" | "" => Ok(()),
        other => Err(crate::first_line(other)),
    }
}

/// Whether `command` can go inside the Lua string of a dispatch: printable
/// ASCII without a quote or a backslash, so it can't end the string early.
pub fn is_plain_command(command: &str) -> bool {
    !command.is_empty()
        && command.len() <= 1024
        && command
            .chars()
            .all(|c| c.is_ascii() && !c.is_ascii_control() && c != '"' && c != '\\')
}

/// The dispatch that runs `command` in the session, as a key binding does.
pub fn exec_call(command: &str) -> Option<String> {
    is_plain_command(command).then(|| format!("hl.dsp.exec_cmd(\"{command}\")"))
}

/// Asks the compositor to run `command` in the session. Only this crate's
/// fixed commands come here (`appearance`); anything that could leave the
/// Lua string is refused.
pub fn exec_in_session(run: &dyn Run, command: &str) -> Result<(), String> {
    let call = exec_call(command).ok_or("refused a command that isn't plain text")?;
    hyprctl_ok(run, &["dispatch", &call])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signatures_are_plain_names() {
        assert!(is_signature(
            "4520b30d498daca8079365bdb909a8dea38e8d55_1732812345_123"
        ));
        for bad in ["", "-i", ".", "..", "a/b", "a b", "a;b", "$(x)"] {
            assert!(!is_signature(bad), "{bad}");
        }
    }

    #[test]
    fn a_dispatch_can_carry_only_plain_text() {
        assert_eq!(
            exec_call("wx-shell theme dark").unwrap(),
            r#"hl.dsp.exec_cmd("wx-shell theme dark")"#
        );
        for bad in [
            "",
            "x\") os.execute(\"rm -rf ~",
            "a\\\"b",
            "line\nbreak",
            "caf\u{e9}",
        ] {
            assert!(exec_call(bad).is_none(), "{bad:?}");
        }
    }
}
