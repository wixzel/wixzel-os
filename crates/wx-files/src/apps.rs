//! Opening files with their default app, the freedesktop way: a file's type
//! from its name, the default from `mimeapps.list`, the app from its
//! `.desktop` file, run by its `Exec` line. This is what `xdg-open` does on a
//! desktop it doesn't know (Hyprland), without needing xdg-utils in the
//! image; when no app is found and `xdg-open` is installed, it gets a try.
//!
//! Finding the app is shared with Settings (wx-settings-core, ADR-0020);
//! running it is here.

use std::path::Path;

pub use wx_settings_core::apps::*;

/// The command line for an Exec value with one file: field codes replaced
/// (%f %F %u %U with the file, %c with the name, %% with %; the rest
/// dropped), split as the spec quotes it. None if it's empty.
pub fn command(exec: &str, file: &Path, app_name: &str) -> Option<Vec<String>> {
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut has = false;
    let mut file_used = false;
    let mut chars = exec.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                has = true;
            }
            '\\' if quoted => {
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            }
            ' ' | '\t' if !quoted => {
                if has || !cur.is_empty() {
                    args.push(std::mem::take(&mut cur));
                    has = false;
                }
            }
            '%' => match chars.next() {
                Some('f' | 'F') => {
                    cur.push_str(&file.to_string_lossy());
                    file_used = true;
                    has = true;
                }
                Some('u' | 'U') => {
                    cur.push_str(&format!(
                        "file://{}",
                        crate::ops::encode(&file.to_string_lossy())
                    ));
                    file_used = true;
                    has = true;
                }
                Some('c') => cur.push_str(app_name),
                Some('%') => cur.push('%'),
                _ => {}
            },
            c => cur.push(c),
        }
    }
    if has || !cur.is_empty() {
        args.push(cur);
    }
    if args.is_empty() {
        return None;
    }
    // An Exec with no field code still gets the file, as xdg-open does.
    if !file_used {
        args.push(file.to_string_lossy().into_owned());
    }
    Some(args)
}

/// Start a command in the background, detached from Files.
pub fn spawn(args: &[String]) -> std::io::Result<()> {
    let (cmd, rest) = args
        .split_first()
        .ok_or_else(|| std::io::Error::other("empty command"))?;
    std::process::Command::new(cmd)
        .args(rest)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        // Reap it when it exits, so no zombie is left behind.
        .map(|mut child| drop(std::thread::spawn(move || child.wait())))
}

/// Open `file` with `app`.
pub fn open_with(app: &App, file: &Path) -> std::io::Result<()> {
    let args = command(&app.exec, file, &app.name)
        .ok_or_else(|| std::io::Error::other("the app has no command"))?;
    spawn(&args)
}

/// Open a file with its default app; xdg-open if none is known and it's
/// installed. Err says why nothing opened, in the window's words.
pub fn open(dirs: &Dirs, file: &Path) -> Result<(), String> {
    let name = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let m = mime(&name, file.is_dir());
    if let Some(app) = default_app(dirs, m) {
        return open_with(&app, file).map_err(|e| format!("{} didn't start: {e}", app.name));
    }
    if Path::new("/usr/bin/xdg-open").is_file() {
        return spawn(&["xdg-open".into(), file.to_string_lossy().into_owned()])
            .map_err(|e| e.to_string());
    }
    Err(format!("No app here opens {} yet", kind_words(m)))
}

/// "PDFs", "pictures"… for "No app here opens … yet".
fn kind_words(mime: &str) -> &'static str {
    match mime {
        "application/pdf" => "PDFs",
        m if m.starts_with("image/") => "pictures",
        m if m.starts_with("audio/") => "music",
        m if m.starts_with("video/") => "videos",
        m if m.starts_with("text/") => "text files",
        "application/zip"
        | "application/gzip"
        | "application/x-xz"
        | "application/x-tar"
        | "application/x-7z-compressed" => "archives",
        _ => "files like this",
    }
}
