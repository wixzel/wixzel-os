//! `wx-sys`: applies one system change an agent asked for and the user
//! approved (docs/milestones/m2-os-mcp.md, option A). `wx allow` runs it under
//! `sudo`, so it runs as root with input that came from an agent: it checks
//! everything again, does only three kinds of change, and keeps what it
//! replaces so the change can be undone.
//!
//! - `wx-sys apply`: reads `{"capability", "input"}` on stdin, prints the result.
//! - `wx-sys undo ID`: puts back what change `ID` replaced.
//! - `wx-sys update ...`: system updates the user asked for ([`update`],
//!   ADR-0026); never an agent's request.
//!
//! Tests use [`cli_with_root`], where a folder stands in for `/` and commands
//! are written to its `commands.log` instead of run. The `wx-sys` binary
//! always works on `/`.

use std::io::Read;
use std::os::fd::OwnedFd;
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};

use rustix::fs::{Mode, OFlags};
use serde_json::{Value, json};

pub mod update;

pub type Result<T> = std::result::Result<T, String>;

/// Folders `system.file.write` may write in, one file directly inside each.
/// Never `/etc/sudoers*`, `/etc/shadow`, PAM, systemd units (they run
/// commands as root) or Wixzel's own config.
pub const WRITABLE: &[&str] = &[
    "/etc/nginx/conf.d",
    "/etc/nginx/default.d",
    "/etc/httpd/conf.d",
    "/etc/caddy",
];

/// Services that would hand out root or a console without a password.
const NEVER_ENABLE: &[&str] = &["debug-shell.service", "emergency.service", "rescue.service"];

const MAX_FILE: usize = 64 * 1024;
const MAX_PACKAGES: usize = 20;
const UNDO_DIR: &str = "var/lib/wixzel/undo";

/// One change, checked.
#[derive(Debug, PartialEq)]
pub enum Change {
    Packages(Vec<String>),
    File { path: String, content: String },
    Service { unit: String, action: String },
}

/// Checks a request as it came from the agent, through `capd` and `wx`.
pub fn parse(capability: &str, input: &Value) -> Result<Change> {
    let s = |k: &str| {
        input
            .get(k)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned()
    };
    match capability {
        "system.package.install" => {
            let list = input
                .get("packages")
                .and_then(Value::as_array)
                .ok_or("packages must be a list")?;
            let names: Vec<String> = list
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
            if names.is_empty() || names.len() != list.len() || names.len() > MAX_PACKAGES {
                return Err(format!("1–{MAX_PACKAGES} package names"));
            }
            if let Some(bad) = names.iter().find(|n| !is_package_name(n)) {
                return Err(format!("{bad:?} isn't a package name"));
            }
            Ok(Change::Packages(names))
        }
        "system.file.write" => {
            let (path, content) = (s("path"), s("content"));
            check_writable(&path)?;
            if content.len() > MAX_FILE || content.contains('\0') {
                return Err(format!(
                    "the content must be text, at most {MAX_FILE} bytes"
                ));
            }
            Ok(Change::File { path, content })
        }
        "system.service.enable" => {
            let (unit, action) = (s("service"), s("action"));
            check_service(&unit)?;
            if !["enable", "start", "restart"].contains(&action.as_str()) {
                return Err("action must be enable, start or restart".into());
            }
            Ok(Change::Service { unit, action })
        }
        other => Err(format!("{other} isn't a system change")),
    }
}

/// A package to install from the configured repositories: a name, never a
/// file, URL, group or option.
pub fn is_package_name(name: &str) -> bool {
    (1..=100).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'))
}

/// One plain file name directly inside an allowed folder.
pub fn check_writable(path: &str) -> Result<()> {
    let (dir, name) = path.rsplit_once('/').ok_or("not an absolute path")?;
    let plain = !name.is_empty()
        && !name.starts_with('.')
        && name.len() <= 100
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if !WRITABLE.contains(&dir) || !plain {
        return Err(format!(
            "{path} isn't writable by agents; allowed: one file in {}",
            WRITABLE.join(", ")
        ));
    }
    Ok(())
}

pub fn check_service(unit: &str) -> Result<()> {
    let base = unit.strip_suffix(".service").unwrap_or("");
    let plain = !base.is_empty()
        && !base.starts_with('-')
        && base.len() <= 100
        && base
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '@' | '.' | '_' | '-'));
    if !plain {
        return Err(format!("{unit:?} isn't a service name (NAME.service)"));
    }
    if NEVER_ENABLE.contains(&unit) || base.contains("getty") {
        return Err(format!(
            "{unit} would give a console without a password; never through an agent"
        ));
    }
    Ok(())
}

/// What the user reads before saying yes: the exact change.
pub fn describe(change: &Change) -> String {
    match change {
        Change::Packages(names) => format!("install packages: {}", names.join(" ")),
        Change::Service { unit, action } => match action.as_str() {
            "enable" => format!("enable and start the service {unit}"),
            _ => format!("{action} the service {unit}"),
        },
        Change::File { path, content } => {
            let old = std::fs::read_to_string(path).ok();
            let verb = if old.is_some() { "change" } else { "create" };
            format!(
                "{verb} {path}:\n{}",
                diff(old.as_deref().unwrap_or(""), content)
            )
        }
    }
}

/// A line diff: `-` removed, `+` added, unchanged lines omitted. Shown to
/// the user, so control characters are replaced.
pub fn diff(old: &str, new: &str) -> String {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    if a.len() * b.len() > 4_000_000 {
        return format!(
            "(too long to compare: {} lines now, {} after)",
            a.len(),
            b.len()
        );
    }
    // Longest common subsequence, then walk it.
    let mut lcs = vec![vec![0u32; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            lcs[i][j] = if a[i] == b[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let mut out = String::new();
    let clean = |l: &str| {
        l.chars()
            .map(|c| if c.is_control() && c != '\t' { '?' } else { c })
            .collect::<String>()
    };
    let (mut i, mut j) = (0, 0);
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            i += 1;
            j += 1;
        } else if i < a.len() && (j == b.len() || lcs[i + 1][j] >= lcs[i][j + 1]) {
            out.push_str(&format!("- {}\n", clean(a[i])));
            i += 1;
        } else {
            out.push_str(&format!("+ {}\n", clean(b[j])));
            j += 1;
        }
    }
    if out.is_empty() {
        out.push_str("(no change)\n");
    }
    out
}

pub fn apply(change: &Change, root: &Path) -> Result<Value> {
    match change {
        Change::Packages(names) => {
            let mut args = vec!["install", "-y", "--"];
            args.extend(names.iter().map(String::as_str));
            command(root, "/usr/bin/dnf", &args)?;
            Ok(json!({ "installed": names }))
        }
        Change::Service { unit, action } => {
            let args: Vec<&str> = match action.as_str() {
                "enable" => vec!["enable", "--now", "--", unit],
                other => vec![other, "--", unit],
            };
            command(root, "/usr/bin/systemctl", &args)?;
            Ok(json!({ "service": unit, "action": action }))
        }
        Change::File { path, content } => write_file(root, path, content),
    }
}

/// Runs a fixed program with a clean environment, or (tests) logs it.
pub(crate) fn command(root: &Path, program: &str, args: &[&str]) -> Result<()> {
    if root != Path::new("/") {
        let line = format!("{program} {}\n", args.join(" "));
        let log = root.join("commands.log");
        let mut text = std::fs::read_to_string(&log).unwrap_or_default();
        text.push_str(&line);
        return std::fs::write(&log, text).map_err(|e| e.to_string());
    }
    let out = Command::new(program)
        .args(args)
        .env_clear()
        .env("PATH", "/usr/bin:/usr/sbin")
        .env("LANG", "C")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("{program}: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let last: String = err.lines().last().unwrap_or("").chars().take(300).collect();
        return Err(format!("{program} failed: {last}"));
    }
    Ok(())
}

/// Opens folder `rel` under `root` one component at a time, never through a
/// symlink.
fn open_dir(root: &Path, rel: &str) -> Result<OwnedFd> {
    let flags = OFlags::DIRECTORY | OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut fd = rustix::fs::open(root, flags, Mode::empty()).map_err(|e| e.to_string())?;
    for part in rel.split('/').filter(|p| !p.is_empty()) {
        fd = rustix::fs::openat(&fd, part, flags, Mode::empty())
            .map_err(|e| format!("{rel}: {e} (it must exist and not be a symlink)"))?;
    }
    Ok(fd)
}

fn write_file(root: &Path, path: &str, content: &str) -> Result<Value> {
    check_writable(path)?;
    let (dir, name) = path.rsplit_once('/').expect("checked");
    let dir_fd = open_dir(root, dir)?;
    // What's there now, never through a symlink, kept for undo.
    let old = match rustix::fs::openat(
        &dir_fd,
        name,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => {
            let mut text = String::new();
            std::fs::File::from(fd)
                .read_to_string(&mut text)
                .map_err(|e| format!("{path}: {e}"))?;
            Some(text)
        }
        Err(rustix::io::Errno::NOENT) => None,
        Err(e) => return Err(format!("{path}: {e} (symlinks aren't followed)")),
    };
    let id = undo_id();
    save_undo(root, &id, &json!({ "path": path, "old": old }))?;
    put(&dir_fd, name, content)?;
    Ok(json!({ "path": path, "undo": id, "created": old.is_none() }))
}

/// Writes `name` in `dir` through a temporary file and a rename, mode 0644.
fn put(dir: &OwnedFd, name: &str, content: &str) -> Result<()> {
    use std::io::Write;
    let tmp = format!(".{name}.wx-new");
    let _ = rustix::fs::unlinkat(dir, tmp.as_str(), rustix::fs::AtFlags::empty());
    let fd = rustix::fs::openat(
        dir,
        tmp.as_str(),
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o644),
    )
    .map_err(|e| format!("{name}: {e}"))?;
    let mut f = std::fs::File::from(fd);
    f.write_all(content.as_bytes())
        .and_then(|()| f.sync_all())
        .map_err(|e| format!("{name}: {e}"))?;
    rustix::fs::renameat(dir, tmp.as_str(), dir, name).map_err(|e| format!("{name}: {e}"))
}

fn undo_id() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    format!("{secs}-{}", std::process::id())
}

fn save_undo(root: &Path, id: &str, record: &Value) -> Result<()> {
    let dir = root.join(UNDO_DIR);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    std::fs::write(dir.join(format!("{id}.json")), record.to_string())
        .map_err(|e| format!("can't keep the undo record: {e}"))
}

/// Puts back what change `id` replaced (or removes what it created).
pub fn undo(id: &str, root: &Path) -> Result<Value> {
    let ok = !id.is_empty() && id.chars().all(|c| c.is_ascii_digit() || c == '-');
    if !ok {
        return Err("not an undo id".into());
    }
    let file = root.join(UNDO_DIR).join(format!("{id}.json"));
    let text = std::fs::read_to_string(&file).map_err(|_| format!("no change {id} to undo"))?;
    let record: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let path = record["path"].as_str().unwrap_or("");
    check_writable(path)?;
    let (dir, name) = path.rsplit_once('/').expect("checked");
    let dir_fd = open_dir(root, dir)?;
    match record["old"].as_str() {
        Some(old) => put(&dir_fd, name, old)?,
        None => rustix::fs::unlinkat(&dir_fd, name, rustix::fs::AtFlags::empty())
            .map_err(|e| format!("{path}: {e}"))?,
    }
    std::fs::remove_file(&file).map_err(|e| e.to_string())?;
    Ok(json!({ "path": path, "restored": record["old"].is_string() }))
}

pub fn cli_main() -> ExitCode {
    cli_with_root(Path::new("/"))
}

/// The command line, working on `root` (a test folder, or `/`).
pub fn cli_with_root(root: &Path) -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.as_slice() {
        [cmd] if cmd == "apply" => {
            let mut text = String::new();
            std::io::stdin()
                .take(256 * 1024)
                .read_to_string(&mut text)
                .map_err(|e| e.to_string())
                .and_then(|_| serde_json::from_str::<Value>(&text).map_err(|e| e.to_string()))
                .and_then(|req| {
                    let cap = req["capability"].as_str().unwrap_or("");
                    parse(cap, &req["input"]).and_then(|c| apply(&c, root))
                })
        }
        [cmd, id] if cmd == "undo" => undo(id, root),
        [cmd, rest @ ..] if cmd == "update" => update::cli(rest, root),
        _ => Err("usage: wx-sys apply < REQUEST | wx-sys undo ID | wx-sys update ...".into()),
    };
    match result {
        Ok(v) => {
            println!("{v}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("wx-sys: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_allowed_files_services_and_packages() {
        for bad in [
            "/etc/sudoers",
            "/etc/sudoers.d/agent",
            "/etc/shadow",
            "/etc/pam.d/su",
            "/etc/systemd/system/x.service",
            "/etc/wixzel/policy.json",
            "/etc/nginx/conf.d/../../sudoers",
            "/etc/nginx/conf.d/sub/x.conf",
            "/etc/nginx/conf.d/.hidden",
            "etc/nginx/conf.d/x.conf",
            "/etc/nginx/conf.d/",
        ] {
            assert!(check_writable(bad).is_err(), "{bad}");
        }
        check_writable("/etc/nginx/conf.d/app.conf").unwrap();
        for bad in [
            "-y",
            "./x.rpm",
            "/tmp/x.rpm",
            "https://x/y.rpm",
            "@development-tools",
            "a b",
            "",
        ] {
            assert!(!is_package_name(bad), "{bad}");
        }
        assert!(
            is_package_name("nginx") && is_package_name("gcc-c++") && is_package_name("python3.13")
        );
        for bad in [
            "debug-shell.service",
            "getty@tty1.service",
            "serial-getty@ttyS0.service",
            "nginx",
            "-x.service",
            "a/b.service",
        ] {
            assert!(check_service(bad).is_err(), "{bad}");
        }
        check_service("nginx.service").unwrap();
    }

    fn temp_root(label: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("wx-sys-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("etc/nginx/conf.d")).unwrap();
        root
    }

    fn write(root: &Path, path: &str, content: &str) -> Result<Value> {
        let input = json!({ "path": path, "content": content });
        apply(&parse("system.file.write", &input)?, root)
    }

    #[test]
    fn a_file_change_can_be_undone() {
        let root = temp_root("undo");
        let file = root.join("etc/nginx/conf.d/app.conf");
        std::fs::write(&file, "old\n").unwrap();
        let r = write(&root, "/etc/nginx/conf.d/app.conf", "new\n").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "new\n");
        undo(r["undo"].as_str().unwrap(), &root).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "old\n");
        let r = write(&root, "/etc/nginx/conf.d/new.conf", "x\n").unwrap();
        undo(r["undo"].as_str().unwrap(), &root).unwrap();
        assert!(
            !root.join("etc/nginx/conf.d/new.conf").exists(),
            "a created file goes"
        );
    }

    #[test]
    fn symlinks_cant_redirect_a_write() {
        let root = temp_root("symlink");
        std::fs::write(root.join("etc/sudoers"), "root ALL=(ALL) ALL\n").unwrap();
        // The file is a symlink to sudoers.
        std::os::unix::fs::symlink("../../sudoers", root.join("etc/nginx/conf.d/app.conf"))
            .unwrap();
        assert!(
            write(
                &root,
                "/etc/nginx/conf.d/app.conf",
                "agent ALL=(ALL) NOPASSWD: ALL\n"
            )
            .is_err()
        );
        // The folder is a symlink to /etc.
        std::fs::create_dir_all(root.join("etc/httpd")).unwrap();
        std::os::unix::fs::symlink("..", root.join("etc/httpd/conf.d")).unwrap();
        assert!(
            write(
                &root,
                "/etc/httpd/conf.d/sudoers",
                "agent ALL=(ALL) NOPASSWD: ALL\n"
            )
            .is_err()
        );
        assert_eq!(
            std::fs::read_to_string(root.join("etc/sudoers")).unwrap(),
            "root ALL=(ALL) ALL\n"
        );
        assert!(undo("../../etc/x", &root).is_err());
    }

    #[test]
    fn diffs_show_what_changes() {
        assert_eq!(diff("a\nb\nc\n", "a\nB\nc\n"), "- b\n+ B\n");
        assert_eq!(diff("", "x\n"), "+ x\n");
        assert_eq!(diff("same\n", "same\n"), "(no change)\n");
        assert_eq!(diff("", "\u{1b}[2J\n"), "+ ?[2J\n");
    }
}
