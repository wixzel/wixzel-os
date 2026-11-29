//! `wx agent`: the agent catalogue, installs on first launch, the default
//! agent and Super+A (docs/milestones/m4-agents.md, M1 and M2).
//!
//! The catalogue is the profiles: each `profiles/<id>.json` also says who
//! makes the agent, one line about it, and how it's installed. Installs go
//! into the user's home, never system-wide, so nothing asks for a password.
//! An npm agent gets a Node that's fetched once, pinned and hash-checked.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value;

use crate::{PROFILES, Profile, Result, home};

const USAGE: &str = "\
usage: wx agent COMMAND

  list                 the agents Wixzel knows, and which are installed
  install ID           install one into your home (no password)
  update [ID]          update one, or every installed one
  remove ID            uninstall one
  default [ID]         print, or set, the agent Super+A opens
  folder [DIR]         print, or set, where agents start when there's no
                       project (default ~/Projects; never your whole home)
  start [ID] [--in DIR] [--prompt TEXT]
                       open it in a new Terminal, in DIR (default: the last
                       project, else the start folder), installing it first
  launch ID [-- ARGS]  run it here, installing it first: as you, or
                       through wx run when its sandbox is on
  sandbox ID [on|off]  print, or set, whether it runs in the sandbox
                       (off unless you turn it on; ADR-0022)
  pick                 choose the default from a list, then start it
  account ID [add NAME | use NAME | usual | rename OLD NEW | remove NAME
             | sign-in NAME]
                       more than one account: each its own sign-in, and
                       new sessions start with the one in use. Adding one
                       signs in to it (Claude Code, Codex: their page opens
                       in a private browser window; others: on first start)
  theme [light|dark]   put agents in Wixzel's light or dark (default: the
                       stored choice); `wx-shell theme` runs it";

/// Node for npm agents: the LTS release, and the SHA-256 of each tarball
/// (nodejs.org/dist/<version>/SHASUMS256.txt).
const NODE_VERSION: &str = "v26.13.1";
const NODE_SHA256: &[(&str, &str)] = &[
    (
        "arm64",
        "89e1853138db51e8b82d3e98ba9c0d3f2956a28e5e55ea1b7e12d25aae92d5dd",
    ),
    (
        "x64",
        "5c063e46bab0fbc1c17cc445d7ff129cbdcd0471be6ed83b6ab864f8143bc864",
    ),
];

/// How an agent is installed.
#[derive(Debug, Clone, PartialEq)]
pub enum Install {
    /// The vendor's own installer, run as the user. `bin` is where it puts
    /// the program, inside the home; `paths` is what `remove` deletes;
    /// `env` is set for the installer (its documented switches).
    Script {
        url: String,
        shell: String,
        bin: String,
        paths: Vec<String>,
        env: Vec<(String, String)>,
    },
    /// An npm package, with our Node, into the agent's own folder.
    Npm { package: String, bin: String },
    /// Installed some other way (or by hand); `wx` only finds it on PATH.
    None,
}

/// One catalogue entry, read from a profile.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub id: String,
    pub title: String,
    pub maker: String,
    pub about: String,
    /// Other ids for it (setup's, such as `claude-code` for `claude`).
    pub aliases: Vec<String>,
    /// The program's name, from the profile's command.
    pub program: String,
    /// The rest of the profile's command (Ori's `code`), before any others.
    pub command_args: Vec<String>,
    pub install: Install,
    /// How a starting task is given, with `{task}` for it (`["{task}"]`,
    /// `["-i", "{task}"]`); empty when it can't be.
    pub prompt: Vec<String>,
    /// Where it keeps its light or dark theme, if Wixzel sets it (M6).
    pub theme: Option<crate::theme::ThemeSetting>,
    /// The agent's own no-questions switches (`--yolo` and the like), added
    /// by `launch`: the sandbox is what keeps it in bounds, so the agent
    /// doesn't stop to ask (Part 2 item 5).
    pub free: Vec<String>,
    /// Whether it can keep accounts apart (a profile's `accounts`, M4).
    pub accounts: bool,
}

/// A path inside the home: relative, with no `..`.
fn home_relative(p: &str) -> bool {
    let p = Path::new(p);
    !p.as_os_str().is_empty()
        && p.is_relative()
        && p.components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
}

fn plain_name(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
        && !s.starts_with('.')
}

/// An npm package name: `name` or `@scope/name`, lowercase.
fn npm_name(s: &str) -> bool {
    let parts: Vec<&str> = match s.strip_prefix('@') {
        Some(rest) => rest.split('/').collect(),
        None => vec![s],
    };
    ((parts.len() == 1 && !s.starts_with('@')) || parts.len() == 2)
        && parts.iter().all(|p| {
            !p.is_empty()
                && !p.starts_with('.')
                && p.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "-_.".contains(c))
        })
}

impl Entry {
    /// Reads the catalogue fields of a profile. Errors name the field.
    pub fn parse(text: &str) -> Result<Entry> {
        let profile = Profile::parse(text)?;
        let v: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let s = |k: &str| v[k].as_str().unwrap_or_default().to_owned();
        let program = profile
            .command
            .first()
            .and_then(|c| Path::new(c).file_name())
            .and_then(|n| n.to_str())
            .filter(|n| plain_name(n))
            .ok_or("command: needs a plain program name")?
            .to_owned();
        let strings = |val: &Value, key: &str| -> Result<Vec<String>> {
            match val {
                Value::Null => Ok(Vec::new()),
                Value::Array(a) => a
                    .iter()
                    .map(|x| {
                        x.as_str()
                            .map(str::to_owned)
                            .ok_or(format!("{key}: not a string"))
                    })
                    .collect(),
                _ => Err(format!("{key}: not a list")),
            }
        };
        let i = &v["install"];
        let install = match i["kind"].as_str() {
            None => Install::None,
            Some("script") => {
                let url = i["url"].as_str().ok_or("install.url is missing")?;
                if !url.starts_with("https://") || url.contains(char::is_whitespace) {
                    return Err("install.url must be an https address".into());
                }
                let shell = i["shell"].as_str().unwrap_or("sh");
                if shell != "sh" && shell != "bash" {
                    return Err("install.shell must be sh or bash".into());
                }
                let bin = i["bin"].as_str().ok_or("install.bin is missing")?;
                if !home_relative(bin) {
                    return Err("install.bin must be a path inside the home".into());
                }
                let paths = strings(&i["paths"], "install.paths")?;
                if let Some(p) = paths.iter().find(|p| !home_relative(p)) {
                    return Err(format!("install.paths: {p:?} isn't inside the home"));
                }
                let env = match &i["env"] {
                    Value::Null => Vec::new(),
                    Value::Object(m) => m
                        .iter()
                        .map(|(k, v)| match v.as_str() {
                            Some(v)
                                if !k.is_empty()
                                    && k.chars().all(|c| {
                                        c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'
                                    })
                                    && !["HOME", "PATH", "LD_PRELOAD", "LD_LIBRARY_PATH"]
                                        .contains(&k.as_str()) =>
                            {
                                Ok((k.clone(), v.to_owned()))
                            }
                            _ => Err(format!("install.env.{k}: not a plain setting")),
                        })
                        .collect::<Result<_>>()?,
                    _ => return Err("install.env: not an object".into()),
                };
                Install::Script {
                    url: url.to_owned(),
                    shell: shell.to_owned(),
                    bin: bin.to_owned(),
                    paths,
                    env,
                }
            }
            Some("npm") => {
                let package = i["package"].as_str().ok_or("install.package is missing")?;
                if !npm_name(package) {
                    return Err(format!("install.package {package:?} isn't an npm name"));
                }
                let bin = i["bin"].as_str().unwrap_or(&program).to_owned();
                if !plain_name(&bin) {
                    return Err("install.bin must be a plain name".into());
                }
                Install::Npm {
                    package: package.to_owned(),
                    bin,
                }
            }
            Some(k) => return Err(format!("install.kind {k:?} isn't script or npm")),
        };
        let aliases = strings(&v["aliases"], "aliases")?;
        let free = strings(&v["free"], "free")?;
        if let Some(f) = free.iter().find(|f| {
            !f.starts_with('-')
                || f.len() < 2
                || f.chars().any(|c| c.is_whitespace() || c.is_control())
        }) {
            return Err(format!("free: {f:?} isn't a flag"));
        }
        let prompt = strings(&v["prompt"], "prompt")?;
        if !prompt.is_empty() && prompt.iter().filter(|a| *a == "{task}").count() != 1 {
            return Err("prompt: needs \"{task}\" exactly once".into());
        }
        let title = match s("title") {
            t if t.is_empty() => profile.name.clone(),
            t => t,
        };
        Ok(Entry {
            id: profile.name,
            title,
            maker: s("maker"),
            about: s("about"),
            aliases,
            program,
            command_args: profile.command[1..].to_vec(),
            install,
            prompt,
            accounts: profile.accounts.is_some(),
            theme: profile.theme,
            free,
        })
    }

    fn is(&self, id: &str) -> bool {
        self.id == id || self.aliases.iter().any(|a| a == id)
    }
}

/// Every profile directory, the user's first (`WX_PROFILES`).
pub(crate) fn profile_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![PathBuf::from(PROFILES)];
    if let Some(extra) = std::env::var_os("WX_PROFILES") {
        dirs.insert(0, extra.into());
    }
    dirs
}

/// The catalogue, sorted by title; an id seen twice keeps the first.
pub fn catalogue(dirs: &[PathBuf]) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    for d in dirs {
        let Ok(entries) = std::fs::read_dir(d) else {
            continue;
        };
        let mut files: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "json"))
            .collect();
        files.sort();
        for f in files {
            let Ok(text) = std::fs::read_to_string(&f) else {
                continue;
            };
            match Entry::parse(&text) {
                Ok(e) if !out.iter().any(|o| o.id == e.id) => out.push(e),
                Ok(_) => {}
                Err(err) => eprintln!("wx: {}: {err}", f.display()),
            }
        }
    }
    out.sort_by_key(|e| e.title.to_lowercase());
    out
}

fn find<'a>(cat: &'a [Entry], id: &str) -> Result<&'a Entry> {
    cat.iter()
        .find(|e| e.is(id))
        .ok_or_else(|| format!("no agent {id:?}; `wx agent list` shows them"))
}

/// Where things live in the home.
pub struct Places {
    pub home: PathBuf,
}

impl Places {
    fn agents(&self) -> PathBuf {
        self.home.join(".local/share/wixzel/agents")
    }
    fn node(&self) -> PathBuf {
        self.home
            .join(".local/share/wixzel/node")
            .join(NODE_VERSION)
    }
    fn default_file(&self) -> PathBuf {
        self.home.join(".config/wixzel/default-agent")
    }
    fn picked_file(&self) -> PathBuf {
        self.home.join(".config/wixzel/agents.json")
    }
    /// The agents the user runs in the sandbox (ADR-0022), one id a line.
    fn sandboxed_file(&self) -> PathBuf {
        self.home.join(".config/wixzel/sandboxed")
    }
    fn folder_file(&self) -> PathBuf {
        self.home.join(".config/wixzel/agent-folder")
    }
    fn last_project(&self) -> PathBuf {
        self.home.join(".local/state/wixzel/last-project")
    }
    fn wrappers(&self) -> PathBuf {
        self.home.join(wx_sandbox::LAYERS).join("bin")
    }
    /// The npm agent's working copy: its launcher.
    fn npm_launcher(&self, e: &Entry) -> PathBuf {
        self.agents()
            .join(&e.id)
            .join("current/launch")
            .join(&e.program)
    }
}

/// The program on PATH, skipping our own wrappers (in `skip`, or anywhere
/// `wx install-wrappers` put them: they'd run `wx agent launch` again).
fn on_path(program: &str, skip: &Path) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .filter(|d| d != skip)
            .map(|d| d.join(program))
            .find(|p| is_executable(p) && !is_wrapper(p))
    })
}

/// Whether `p` is one of `wx install-wrappers`' shims.
fn is_wrapper(p: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 256];
    let n = std::fs::File::open(p)
        .and_then(|mut f| f.read(&mut head))
        .unwrap_or(0);
    head[..n]
        .windows(crate::WRAPPER_MARK.len())
        .any(|w| w == crate::WRAPPER_MARK.as_bytes())
}

fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Where the agent's program is, if it's installed.
pub fn installed(e: &Entry, at: &Places) -> Option<PathBuf> {
    let ours = match &e.install {
        Install::Script { bin, .. } => Some(at.home.join(bin)),
        Install::Npm { .. } => Some(at.npm_launcher(e)),
        Install::None => None,
    };
    ours.filter(|p| is_executable(p))
        .or_else(|| on_path(&e.program, &at.wrappers()))
}

fn log_line(at: &Places, line: &str) {
    use std::io::Write;
    let dir = at.home.join(".cache/wixzel");
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("agent-install.log"))
    {
        let _ = writeln!(f, "{line}");
    }
}

fn status(cmd: &mut Command, what: &str) -> Result<()> {
    let s = cmd
        .status()
        .map_err(|e| format!("{what}: couldn't run it ({e})"))?;
    if s.success() {
        Ok(())
    } else {
        Err(format!("{what} failed ({s})"))
    }
}

/// Like `status`, but when `quiet` is off and stderr is a terminal, shows
/// the time so far every few seconds: vendors' installers can download for
/// minutes without a word, which looks frozen (and a session that says
/// nothing for 5 s reads as waiting on you).
fn status_ticking(cmd: &mut Command, what: &str, quiet: bool) -> Result<()> {
    use std::io::{IsTerminal, Write};
    if quiet || !std::io::stderr().is_terminal() {
        return status(cmd, what);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("{what}: couldn't run it ({e})"))?;
    let start = std::time::Instant::now();
    let mut shown = 0;
    let s = loop {
        if let Some(s) = child.try_wait().map_err(|e| e.to_string())? {
            break s;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
        let secs = start.elapsed().as_secs();
        if secs >= shown + 3 {
            shown = secs;
            let mut err = std::io::stderr().lock();
            let _ = write!(err, "\r\x1b[K  {}:{:02} so far", secs / 60, secs % 60);
            let _ = err.flush();
        }
    };
    if shown > 0 {
        eprint!("\r\x1b[K");
    }
    if s.success() {
        Ok(())
    } else {
        Err(format!("{what} failed ({s})"))
    }
}

/// Holds the agent's install lock: one install at a time per agent, whether
/// it's setup's background install, the daily update or a first launch (two
/// at once shared one script file and the vendor's own lock, and hung).
fn install_lock(e: &Entry, at: &Places, quiet: bool) -> Result<std::fs::File> {
    let dir = at.agents().join(&e.id);
    std::fs::create_dir_all(&dir).map_err(|err| format!("{}: {err}", dir.display()))?;
    let path = dir.join(".install.lock");
    let f = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .map_err(|err| format!("{}: {err}", path.display()))?;
    match f.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => {
            if !quiet {
                eprintln!("{} is already being installed; waiting for it…", e.title);
            }
            f.lock()
                .map_err(|err| format!("{}: {err}", path.display()))?;
        }
        Err(std::fs::TryLockError::Error(err)) => {
            return Err(format!("{}: {err}", path.display()));
        }
    }
    Ok(f)
}

/// Downloads `url` to `to`, with curl's progress bar when `quiet` is off.
fn fetch(url: &str, to: &Path, quiet: bool) -> Result<()> {
    let mut c = Command::new("curl");
    c.args([
        "-fL",
        "--proto",
        "=https",
        "--tlsv1.2",
        "--retry",
        "3",
        "-o",
    ])
    .arg(to)
    .arg(url);
    c.arg(if quiet { "-sS" } else { "-#" });
    status(&mut c, &format!("downloading {url}"))
}

fn sha256(file: &Path) -> Result<String> {
    let out = Command::new("sha256sum")
        .arg(file)
        .output()
        .map_err(|e| format!("sha256sum: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout);
    text.split_whitespace()
        .next()
        .map(str::to_owned)
        .ok_or("sha256sum gave nothing".into())
}

/// Node's architecture name for this machine.
fn node_arch() -> Result<&'static str> {
    match std::env::consts::ARCH {
        "aarch64" => Ok("arm64"),
        "x86_64" => Ok("x64"),
        a => Err(format!("no Node for {a}")),
    }
}

/// Our Node, fetched and checked the first time an npm agent needs it.
/// Returns its bin folder.
fn ensure_node(at: &Places, quiet: bool) -> Result<PathBuf> {
    let dir = at.node();
    let bin = dir.join("bin");
    if is_executable(&bin.join("node")) {
        return Ok(bin);
    }
    let arch = node_arch()?;
    let want = NODE_SHA256
        .iter()
        .find(|(a, _)| *a == arch)
        .map(|(_, h)| *h)
        .ok_or("no Node checksum for this machine")?;
    if want.bytes().all(|b| b == b'0') {
        return Err("this wx has no Node checksum yet; npm agents can't be installed".into());
    }
    let parent = dir.parent().ok_or("bad Node path")?;
    std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    let name = format!("node-{NODE_VERSION}-linux-{arch}.tar.xz");
    let tar = parent.join(format!(".{name}.part"));
    if !quiet {
        eprintln!("Getting Node {NODE_VERSION}, which this agent runs on…");
    }
    fetch(
        &format!("https://nodejs.org/dist/{NODE_VERSION}/{name}"),
        &tar,
        quiet,
    )?;
    let got = sha256(&tar)?;
    if got != want {
        let _ = std::fs::remove_file(&tar);
        return Err(format!(
            "Node's download doesn't match its checksum ({got}); nothing was installed"
        ));
    }
    let tmp = parent.join(format!(".{NODE_VERSION}.tmp"));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
    let unpacked = status(
        Command::new("tar")
            .arg("-xJf")
            .arg(&tar)
            .arg("-C")
            .arg(&tmp)
            .arg("--strip-components=1")
            .arg("--no-same-owner"),
        "unpacking Node",
    );
    let _ = std::fs::remove_file(&tar);
    unpacked?;
    std::fs::rename(&tmp, &dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(bin)
}

/// The launcher an npm agent runs through: our Node first on PATH.
pub fn npm_launcher_script(node_bin: &Path, program: &Path) -> String {
    format!(
        "#!/bin/sh\n\
         # Wixzel OS: runs {} with the Node wx installed. Made by `wx agent install`.\n\
         PATH='{}':\"$PATH\"\n\
         export PATH\n\
         exec '{}' \"$@\"\n",
        program
            .file_name()
            .map(|n| n.to_string_lossy())
            .unwrap_or_default(),
        node_bin.display(),
        program.display(),
    )
}

fn write_executable(path: &Path, text: &str) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
        .map_err(|e| format!("{}: {e}", path.display()))
}

fn stamp() -> String {
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("{t}-{}", std::process::id())
}

/// Installs (or updates) the agent. An npm install goes into a new folder
/// and `current` moves to it only when it worked.
pub fn install(e: &Entry, at: &Places, quiet: bool) -> Result<PathBuf> {
    let _lock = install_lock(e, at, quiet)?;
    install_locked(e, at, quiet)
}

/// Installs the agent unless it's there by the time no other install is
/// under way (setup's may have just finished it).
pub fn install_if_missing(e: &Entry, at: &Places, quiet: bool) -> Result<PathBuf> {
    let _lock = install_lock(e, at, quiet)?;
    match installed(e, at) {
        Some(p) => Ok(p),
        None => install_locked(e, at, quiet),
    }
}

fn install_locked(e: &Entry, at: &Places, quiet: bool) -> Result<PathBuf> {
    log_line(at, &format!("{}: installing", e.id));
    let r = install_inner(e, at, quiet);
    match &r {
        Ok(p) => log_line(at, &format!("{}: installed at {}", e.id, p.display())),
        Err(err) => log_line(at, &format!("{}: failed: {err}", e.id)),
    }
    r
}

fn install_inner(e: &Entry, at: &Places, quiet: bool) -> Result<PathBuf> {
    match &e.install {
        Install::None => Err(format!(
            "{} isn't installed, and Wixzel doesn't know how to install it",
            e.title
        )),
        Install::Script {
            url,
            shell,
            bin,
            env,
            ..
        } => {
            let dir = at.agents().join(&e.id);
            std::fs::create_dir_all(&dir).map_err(|err| format!("{}: {err}", dir.display()))?;
            let script = dir.join(".install.sh");
            fetch(url, &script, true)?;
            let mut c = Command::new(format!("/usr/bin/{shell}"));
            c.arg(&script)
                .envs(env.iter().map(|(k, v)| (k, v)))
                .env("HOME", &at.home)
                .current_dir(&at.home);
            if quiet {
                c.stdout(Stdio::null());
            }
            let ran = status_ticking(&mut c, &format!("{}'s installer", e.title), quiet);
            let _ = std::fs::remove_file(&script);
            ran?;
            let p = at.home.join(bin);
            if is_executable(&p) {
                Ok(p)
            } else {
                Err(format!(
                    "{}'s installer finished, but {} isn't there",
                    e.title,
                    p.display()
                ))
            }
        }
        Install::Npm { package, bin } => {
            let node = ensure_node(at, quiet)?;
            let base = at.agents().join(&e.id);
            let new = base.join(stamp());
            std::fs::create_dir_all(&new).map_err(|err| format!("{}: {err}", new.display()))?;
            let path = match std::env::var_os("PATH") {
                Some(p) => {
                    let mut v = vec![node.clone()];
                    v.extend(std::env::split_paths(&p));
                    std::env::join_paths(v).map_err(|err| err.to_string())?
                }
                None => node.clone().into_os_string(),
            };
            let mut c = Command::new(node.join("npm"));
            c.args(["install", "--global", "--no-fund", "--no-audit", "--prefix"])
                .arg(&new)
                .arg(package)
                .env("PATH", path)
                .env("HOME", &at.home)
                .env("npm_config_update_notifier", "false");
            if quiet {
                c.stdout(Stdio::null());
            }
            if let Err(err) = status_ticking(&mut c, &format!("installing {package}"), quiet) {
                let _ = std::fs::remove_dir_all(&new);
                return Err(err);
            }
            let real = new.join("bin").join(bin);
            if !real.exists() {
                let _ = std::fs::remove_dir_all(&new);
                return Err(format!("{package} has no {bin} program"));
            }
            write_executable(
                &new.join("launch").join(&e.program),
                &npm_launcher_script(&node, &real),
            )?;
            // Move `current` in one step, then drop the old copies.
            let link = base.join("current");
            let tmp = base.join(".current.new");
            let _ = std::fs::remove_file(&tmp);
            std::os::unix::fs::symlink(new.file_name().ok_or("bad path")?, &tmp)
                .map_err(|err| format!("{}: {err}", tmp.display()))?;
            std::fs::rename(&tmp, &link).map_err(|err| format!("{}: {err}", link.display()))?;
            if let Ok(entries) = std::fs::read_dir(&base) {
                for old in entries.flatten() {
                    let p = old.path();
                    let name = old.file_name();
                    let name = name.to_string_lossy();
                    if p != new && !name.starts_with('.') && name != "current" && p.is_dir() {
                        let _ = std::fs::remove_dir_all(&p);
                    }
                }
            }
            Ok(at.npm_launcher(e))
        }
    }
}

/// Uninstalls what `install` put in the home.
fn remove(e: &Entry, at: &Places) -> Result<()> {
    match &e.install {
        Install::Script { bin, paths, .. } => {
            for p in std::iter::once(bin).chain(paths) {
                let p = at.home.join(p);
                let _ = if p.is_dir() && !p.is_symlink() {
                    std::fs::remove_dir_all(&p)
                } else {
                    std::fs::remove_file(&p)
                };
            }
        }
        Install::Npm { .. } => {}
        Install::None => return Err(format!("{} wasn't installed by Wixzel", e.title)),
    }
    let dir = at.agents().join(&e.id);
    match std::fs::remove_dir_all(&dir) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(format!("{}: {err}", dir.display())),
    }
}

/// The default agent: the one set, else the first picked in setup, else
/// the only installed one.
pub fn default_agent(cat: &[Entry], at: &Places) -> Option<String> {
    let known = |id: &str| cat.iter().find(|e| e.is(id)).map(|e| e.id.clone());
    if let Ok(t) = std::fs::read_to_string(at.default_file())
        && let Some(id) = known(t.trim())
    {
        return Some(id);
    }
    if let Ok(t) = std::fs::read_to_string(at.picked_file())
        && let Ok(v) = serde_json::from_str::<Value>(&t)
        && let Some(id) = v["picked"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .find_map(known)
    {
        return Some(id);
    }
    let mut installed_ones = cat.iter().filter(|e| installed(e, at).is_some());
    match (installed_ones.next(), installed_ones.next()) {
        (Some(e), None) => Some(e.id.clone()),
        _ => None,
    }
}

fn set_default(id: &str, at: &Places) -> Result<()> {
    let f = at.default_file();
    if let Some(d) = f.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    std::fs::write(&f, format!("{id}\n")).map_err(|e| format!("{}: {e}", f.display()))
}

/// The newest session of `agent` that hasn't ended, from `wx session list`.
fn open_session_of(sessions: &[Value], agent: &str) -> Option<String> {
    sessions
        .iter()
        .rev()
        .find(|v| v["agent"] == agent && v["exited"].is_null())
        .and_then(|v| v["name"].as_str())
        .map(str::to_owned)
}

/// Whether an agent may have `dir` as its project: never the home folder
/// or a folder that holds it (the sandbox refuses those, crates/sandbox).
fn usable_project(dir: &Path, at: &Places) -> bool {
    dir.is_absolute() && !at.home.starts_with(dir)
}

/// Where an agent works when there's no project yet: the folder chosen in
/// Settings > Agents (`wx agent folder DIR`) if it's still there, else
/// `~/Projects`, made if it isn't there.
fn default_project(at: &Places) -> PathBuf {
    let chosen = std::fs::read_to_string(at.folder_file())
        .ok()
        .map(|t| PathBuf::from(t.trim_end_matches('\n')))
        .filter(|p| p.is_dir() && usable_project(p, at));
    chosen.unwrap_or_else(|| {
        let p = at.home.join("Projects");
        let _ = std::fs::create_dir_all(&p);
        p
    })
}

/// `wx agent folder DIR`: agents start there when there's no project, and
/// the next start opens there.
fn set_folder(dir: &Path, at: &Places) -> Result<PathBuf> {
    let dir = std::fs::canonicalize(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    if !dir.is_dir() {
        return Err(format!("{} isn't a folder", dir.display()));
    }
    if !usable_project(&dir, at) {
        return Err("an agent can't have your whole home folder; pick a folder inside it".into());
    }
    let f = at.folder_file();
    if let Some(d) = f.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    std::fs::write(&f, format!("{}\n", dir.display()))
        .map_err(|e| format!("{}: {e}", f.display()))?;
    note_project(&dir, at);
    Ok(dir)
}

/// The folder `start` opens in: the one given, else the last project if
/// it's still there, else `~/Projects`. The home folder (or one holding it)
/// is never a project, so it also becomes `~/Projects`.
pub fn start_folder(given: Option<&Path>, at: &Places) -> PathBuf {
    if let Some(g) = given {
        return if usable_project(g, at) {
            g.to_path_buf()
        } else {
            default_project(at)
        };
    }
    std::fs::read_to_string(at.last_project())
        .ok()
        .map(|t| PathBuf::from(t.trim_end_matches('\n')))
        .filter(|p| p.is_dir() && usable_project(p, at))
        .unwrap_or_else(|| default_project(at))
}

fn note_project(dir: &Path, at: &Places) {
    let f = at.last_project();
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(&f, format!("{}\n", dir.display()));
}

/// A desktop notification, through the shell's notification service.
fn notify(title: &str, body: &str) {
    let _ = Command::new("gdbus")
        .args([
            "call",
            "--session",
            "--dest",
            "org.freedesktop.Notifications",
            "--object-path",
            "/org/freedesktop/Notifications",
            "--method",
            "org.freedesktop.Notifications.Notify",
            "Wixzel",
            "0",
            "",
            title,
            body,
            "[]",
            "{}",
            "5000",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

fn copy_to_clipboard(text: &str) -> bool {
    use std::io::Write;
    let Ok(mut child) = Command::new("wl-copy").stdin(Stdio::piped()).spawn() else {
        return false;
    };
    let wrote = child
        .stdin
        .take()
        .is_some_and(|mut s| s.write_all(text.as_bytes()).is_ok());
    wrote && child.wait().is_ok_and(|s| s.success())
}

/// The Terminal command `start` runs: foot in `dir`, on the session `name`
/// (crate::session, so the agent outlasts the window), which runs
/// `wx agent launch` (with the task as its argument when the agent takes one).
pub fn terminal_command(
    wx: &Path,
    e: &Entry,
    dir: &Path,
    prompt: Option<&str>,
    name: &str,
) -> Vec<String> {
    let w = wx.display().to_string();
    let d = dir.display().to_string();
    let mut c: Vec<String> = [
        "foot".to_owned(),
        format!("--app-id={}", crate::session::app_id(name)),
        format!("--working-directory={d}"),
        format!("--title={}", e.title),
        "--".to_owned(),
        w.clone(),
        "session".to_owned(),
        "open".to_owned(),
        name.to_owned(),
        "--title".to_owned(),
        e.title.clone(),
        "--agent".to_owned(),
        e.id.clone(),
        "--project".to_owned(),
        d.clone(),
        "--".to_owned(),
        w,
        "agent".to_owned(),
        "launch".to_owned(),
        e.id.clone(),
        "--in".to_owned(),
        d,
    ]
    .into();
    if let Some(p) = prompt.filter(|p| !e.prompt.is_empty() && !p.is_empty()) {
        c.push("--".to_owned());
        c.extend(e.prompt.iter().map(|a| {
            if a == "{task}" {
                p.to_owned()
            } else {
                a.clone()
            }
        }));
    }
    c
}

/// After `account ID add NAME`: the agent's own sign-in for the new account,
/// with its page in a private browser window (crate::sign_in). Here when
/// there's a terminal to answer in; otherwise (Settings' Add account) in a
/// new Terminal window. Agents without a documented sign-in command sign in
/// the first time they start, as before.
fn open_sign_in(e: &Entry, at: &Places, name: &str) -> Result<()> {
    use std::io::IsTerminal;
    if crate::sign_in::login_args(&e.id).is_none() {
        println!("sign in when {} starts", e.title);
        return Ok(());
    }
    if std::io::stdin().is_terminal() && std::io::stdout().is_terminal() {
        sign_in(e, at, name, false)?;
        return Ok(());
    }
    let wx = wx_path()?;
    let window = Command::new("foot")
        .arg(format!("--title=Sign in to {}", e.title))
        .arg(format!("--working-directory={}", at.home.display()))
        .arg("--")
        .arg(&wx)
        .args(sign_in_args(&e.id, name))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    match window {
        Ok(_) => println!("sign in to {name} in the window that opened"),
        Err(_) => println!("sign in when {} starts", e.title),
    }
    Ok(())
}

/// `wx`'s arguments for the sign-in window.
fn sign_in_args(id: &str, name: &str) -> Vec<String> {
    ["agent", "account", id, "sign-in", name, "--window"]
        .map(str::to_owned)
        .into()
}

/// Where sign-ins run: an empty folder of Wixzel's own, so there's no
/// project to trust and nothing of the user's in reach.
fn sign_in_folder(at: &Places) -> PathBuf {
    at.home.join(".cache/wixzel/sign-in")
}

/// The command a sign-in runs in the sandbox: the agent's program and its
/// documented sign-in arguments, without the no-questions switches.
fn sign_in_command(e: &Entry, program: &Path, login: &[&str]) -> Vec<String> {
    let mut c = vec![program.display().to_string()];
    c.extend(e.command_args.iter().cloned());
    c.extend(login.iter().map(|s| (*s).to_owned()));
    c
}

/// `account ID sign-in NAME [--window]`: the agent's own sign-in command
/// with that account's folder, through `wx run --sign-in`, installing the
/// agent first. In its own window, a failure stays on screen until read.
fn sign_in(e: &Entry, at: &Places, name: &str, window: bool) -> Result<i32> {
    let login = crate::sign_in::login_args(&e.id)
        .ok_or_else(|| format!("{} signs in the first time it starts", e.title))?;
    if !crate::accounts::list(&at.home, &e.id)
        .iter()
        .any(|n| n == name)
    {
        return Err(format!("{} has no account {name}", e.title));
    }
    let hold = |why: &str| {
        eprintln!("{why}");
        if window {
            eprintln!("Press Enter to close.");
            let mut line = String::new();
            let _ = std::io::stdin().read_line(&mut line);
        }
    };
    let program = match installed(e, at) {
        Some(p) => p,
        None => {
            eprintln!("Installing {}…", e.title);
            match install_if_missing(e, at, false) {
                Ok(p) => p,
                Err(err) => {
                    hold(&format!("Couldn't install {}: {err}", e.title));
                    return Ok(1);
                }
            }
        }
    };
    let dir = sign_in_folder(at);
    std::fs::create_dir_all(&dir).map_err(|err| format!("{}: {err}", dir.display()))?;
    let dir = dir.canonicalize().map_err(|err| err.to_string())?;
    // Wixzel made the folder for this; no question about it.
    crate::trust_project(&crate::settings_dir(&at.home), &e.id, &dir, true)?;
    println!(
        "Signing in to {} for the account {name}. Its page opens in a private window.",
        e.title
    );
    let status = Command::new(wx_path()?)
        .args(["run", "--account", name, "--sign-in", e.id.as_str()])
        .arg(&dir)
        .arg("--")
        .args(sign_in_command(e, &program, login))
        .status()
        .map_err(|err| format!("wx run: {err}"))?;
    if !status.success() {
        hold(&format!("{} didn't finish signing in.", e.title));
        return Ok(status.code().unwrap_or(1));
    }
    Ok(0)
}

fn wx_path() -> Result<PathBuf> {
    std::env::current_exe().map_err(|e| e.to_string())
}

pub(crate) fn start(cat: &[Entry], at: &Places, args: &[String]) -> Result<i32> {
    let mut id = None;
    let mut dir = None;
    let mut prompt = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--in" => dir = Some(PathBuf::from(it.next().ok_or("--in needs a folder")?)),
            "--prompt" => prompt = Some(it.next().ok_or("--prompt needs text")?.clone()),
            a if a.starts_with('-') => return Err(USAGE.into()),
            a if id.is_none() => id = Some(a.to_owned()),
            _ => return Err(USAGE.into()),
        }
    }
    let wx = wx_path()?;
    let id = id.or_else(|| default_agent(cat, at));
    let Some(id) = id else {
        // No default yet: the picker (wx-shell pick-agent), or a pick list
        // in the Terminal where the shell isn't there.
        if Command::new("wx-shell").arg("pick-agent").spawn().is_ok() {
            return Ok(0);
        }
        Command::new("foot")
            .arg(format!("--working-directory={}", at.home.display()))
            .arg("--title=Pick an agent")
            .arg("--")
            .arg(&wx)
            .args(["agent", "pick"])
            .spawn()
            .map_err(|e| format!("foot: {e}"))?;
        return Ok(0);
    };
    let e = find(cat, &id)?;
    // Not installed yet and a window is already on it (installing, or
    // waiting for setup's install): bring that one forward instead of a
    // second window. Super+A, Home, the picker and the dock all come here.
    if installed(e, at).is_none()
        && let Some(name) = open_session_of(&crate::session::sessions(), &e.id)
    {
        Command::new(&wx)
            .args(["session", "show", &name])
            .spawn()
            .map_err(|err| format!("wx session show: {err}"))?;
        return Ok(0);
    }
    let dir = start_folder(dir.as_deref(), at);
    if let Some(p) = prompt
        .as_deref()
        .filter(|p| e.prompt.is_empty() && !p.is_empty())
        && copy_to_clipboard(p)
    {
        notify(
            &format!("Your task is copied for {}", e.title),
            "Paste it in when it opens.",
        );
    }
    let c = terminal_command(
        &wx,
        e,
        &dir,
        prompt.as_deref(),
        &crate::session::new_name(&e.id),
    );
    Command::new(&c[0])
        .args(&c[1..])
        .spawn()
        .map_err(|err| format!("{}: {err}", c[0]))?;
    Ok(0)
}

/// Whether agent `id` runs in the sandbox: only when the user turned it on
/// (ADR-0022).
pub(crate) fn sandboxed(id: &str, at: &Places) -> bool {
    std::fs::read_to_string(at.sandboxed_file())
        .unwrap_or_default()
        .lines()
        .any(|l| l.trim() == id)
}

fn set_sandboxed(id: &str, on: bool, at: &Places) -> Result<()> {
    let file = at.sandboxed_file();
    let mut ids: Vec<String> = std::fs::read_to_string(&file)
        .unwrap_or_default()
        .lines()
        .map(|l| l.trim().to_owned())
        .filter(|l| !l.is_empty() && l != id)
        .collect();
    if on {
        ids.push(id.to_owned());
    }
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    let text: String = ids.iter().map(|i| format!("{i}\n")).collect();
    std::fs::write(&file, text).map_err(|e| format!("{}: {e}", file.display()))
}

/// The command that runs `launch` again inside a new session, in this
/// Terminal, when it isn't in one already and has a Terminal to show it in.
fn as_session(wx: &Path, e: &Entry, dir: &Path, rest: &[String]) -> Option<Vec<String>> {
    use std::io::IsTerminal;
    let inside = std::env::var_os("WIXZEL_SESSION").is_some_and(|v| !v.is_empty());
    let tty = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    (!inside && tty).then(|| session_command(wx, e, dir, rest, &crate::session::new_name(&e.id)))
}

/// `wx session open NAME … -- wx agent launch ID --in DIR -- ARGS`.
fn session_command(wx: &Path, e: &Entry, dir: &Path, rest: &[String], name: &str) -> Vec<String> {
    let w = wx.display().to_string();
    let d = dir.display().to_string();
    let mut c: Vec<String> = vec![
        w.clone(),
        "session".into(),
        "open".into(),
        name.into(),
        "--title".into(),
        e.title.clone(),
        "--agent".into(),
        e.id.clone(),
        "--project".into(),
        d.clone(),
        "--".into(),
        w,
        "agent".into(),
        "launch".into(),
        e.id.clone(),
        "--in".into(),
        d,
    ];
    if !rest.is_empty() {
        c.push("--".into());
        c.extend(rest.iter().cloned());
    }
    c
}

/// Runs the agent here through `wx run`, installing it first if needed.
fn launch(cat: &[Entry], at: &Places, args: &[String]) -> Result<i32> {
    let (head, rest) = match args.iter().position(|a| a == "--") {
        Some(i) => (&args[..i], &args[i + 1..]),
        None => (args, &[][..]),
    };
    let (id, dir) = match head {
        [id] => (id, None),
        [id, flag, d] if flag == "--in" => (id, Some(PathBuf::from(d))),
        _ => return Err("usage: wx agent launch ID [--in DIR] [-- ARGS...]".into()),
    };
    let e = find(cat, id)?;
    let program = match installed(e, at) {
        Some(p) => p,
        None => {
            eprintln!("Installing {}…", e.title);
            match install_if_missing(e, at, false) {
                Ok(p) => {
                    eprintln!("{} is installed.", e.title);
                    p
                }
                Err(err) => {
                    // The window closes when this exits: keep the reason on
                    // screen until it's read.
                    eprintln!("Couldn't install {}: {err}", e.title);
                    eprintln!("Press Enter to close.");
                    let mut line = String::new();
                    let _ = std::io::stdin().read_line(&mut line);
                    return Ok(1);
                }
            }
        }
    };
    let dir = match dir {
        Some(d) => d,
        None => std::env::current_dir().map_err(|err| err.to_string())?,
    };
    let boxed = sandboxed(&e.id, at);
    // Only the sandbox can't have the whole home folder (ADR-0022).
    let dir = if !boxed || usable_project(&dir, at) {
        dir
    } else {
        let p = default_project(at);
        eprintln!(
            "{} can't have your whole home folder, so it works in {}.",
            e.title,
            p.display()
        );
        p
    };
    note_project(&dir, at);
    let wx = wx_path()?;
    // Typed in a Terminal (`claude`, through the wrappers): run it as a
    // session, as Super+A does, so the dock and the Agents popover list it
    // and it outlives the window (R2.44). Inside one, WIXZEL_SESSION is set.
    if let Some(c) = as_session(&wx, e, &dir, rest) {
        use std::os::unix::process::CommandExt;
        let err = Command::new(&c[0]).args(&c[1..]).exec();
        return Err(format!("wx session open: {err}"));
    }
    if !boxed {
        // As the user, the way Omarchy runs agents (ADR-0022).
        use std::os::unix::process::CommandExt;
        let env = crate::unboxed_env(&profile_dirs(), &at.home, &e.id)?;
        let err = Command::new(&program)
            .envs(env)
            .args(&e.command_args)
            .args(&e.free)
            .args(rest)
            .current_dir(&dir)
            .exec();
        return Err(format!("{}: {err}", program.display()));
    }
    let err = {
        use std::os::unix::process::CommandExt;
        Command::new(&wx)
            .arg("run")
            .arg(&e.id)
            .arg(&dir)
            .arg("--")
            .arg(&program)
            .args(&e.command_args)
            .args(&e.free)
            .args(rest)
            .exec()
    };
    Err(format!("wx run: {err}"))
}

/// `wx agent list --json`: what the screens show (the picker, Settings,
/// the popover).
pub fn list_json(cat: &[Entry], at: &Places) -> Value {
    let default = default_agent(cat, at);
    Value::Array(
        cat.iter()
            .map(|e| {
                serde_json::json!({
                    "id": e.id,
                    "title": e.title,
                    "maker": e.maker,
                    "about": e.about,
                    "installed": installed(e, at).is_some(),
                    "installs_on_first_use": e.install != Install::None,
                    "default": default.as_deref() == Some(e.id.as_str()),
                    "sandboxed": sandboxed(&e.id, at),
                    "accounts_supported": e.accounts,
                    "accounts": crate::accounts::list(&at.home, &e.id),
                    "account": crate::accounts::active(&at.home, &e.id),
                })
            })
            .collect(),
    )
}

fn list(cat: &[Entry], at: &Places) -> i32 {
    let default = default_agent(cat, at);
    for e in cat {
        let state = if installed(e, at).is_some() {
            "installed"
        } else if e.install == Install::None {
            "not installed"
        } else {
            "installs on first use"
        };
        let mark = if default.as_deref() == Some(e.id.as_str()) {
            " (default)"
        } else {
            ""
        };
        println!(
            "{:<12} {}{mark}, {}: {}. {state}",
            e.id, e.title, e.maker, e.about
        );
    }
    0
}

fn pick(cat: &[Entry], at: &Places) -> Result<i32> {
    use std::io::BufRead;
    println!("Which agent should Super+A open?\n");
    for (n, e) in cat.iter().enumerate() {
        println!("  {:>2}. {} ({})", n + 1, e.title, e.maker);
    }
    println!();
    let stdin = std::io::stdin();
    loop {
        print!("Number: ");
        use std::io::Write;
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        if stdin
            .lock()
            .read_line(&mut line)
            .map_err(|e| e.to_string())?
            == 0
        {
            return Ok(1);
        }
        if let Some(e) = line
            .trim()
            .parse::<usize>()
            .ok()
            .and_then(|n| n.checked_sub(1))
            .and_then(|i| cat.get(i))
        {
            set_default(&e.id, at)?;
            return launch(
                cat,
                at,
                &[e.id.clone(), "--in".into(), at.home.display().to_string()],
            );
        }
    }
}

pub fn cli(args: &[String]) -> Result<i32> {
    let at = Places { home: home()? };
    let cat = catalogue(&profile_dirs());
    match args {
        [c] if c == "list" => Ok(list(&cat, &at)),
        [c, j] if c == "list" && j == "--json" => {
            println!("{}", list_json(&cat, &at));
            Ok(0)
        }
        [c, id, rest @ ..] if c == "account" => {
            let e = find(&cat, id)?;
            match rest {
                [s, name, more @ ..] if s == "sign-in" && more.len() <= 1 => {
                    let window = match more {
                        [] => false,
                        [w] if w == "--window" => true,
                        _ => return Err(USAGE.into()),
                    };
                    sign_in(e, &at, name, window)
                }
                _ => {
                    let code = crate::accounts::cli(&at.home, &e.id, e.accounts, rest)?;
                    if let [a, name] = rest
                        && a == "add"
                    {
                        open_sign_in(e, &at, name)?;
                    }
                    Ok(code)
                }
            }
        }
        [c, rest @ ..] if c == "theme" && rest.len() <= 1 => {
            let dark = match rest.first().map(String::as_str) {
                None => crate::theme::dark_now(&at.home),
                Some("dark") => true,
                Some("light") => false,
                Some(w) => return Err(format!("theme {w:?}: use light or dark")),
            };
            let with: Vec<(String, crate::theme::ThemeSetting)> = cat
                .iter()
                .filter_map(|e| Some((e.id.clone(), e.theme.clone()?)))
                .collect();
            Ok(if crate::theme::apply_all(&at.home, &with, dark) > 0 {
                1
            } else {
                0
            })
        }
        [c, id] if c == "install" => {
            let e = find(&cat, id)?;
            let p = install(e, &at, false)?;
            println!("{} is installed: {}", e.title, p.display());
            Ok(0)
        }
        [c, rest @ ..] if c == "update" && rest.len() <= 1 => {
            let quiet = rest.is_empty();
            let picked: Vec<&Entry> = match rest {
                [id] => vec![find(&cat, id)?],
                _ => cat
                    .iter()
                    .filter(|e| e.install != Install::None && installed(e, &at).is_some())
                    .collect(),
            };
            let mut failed = 0;
            for e in picked {
                match install(e, &at, quiet) {
                    Ok(_) => println!("{}: up to date", e.title),
                    Err(err) => {
                        eprintln!("{}: {err}; the installed copy is kept", e.title);
                        failed += 1;
                    }
                }
            }
            Ok(if failed > 0 { 1 } else { 0 })
        }
        [c, id] if c == "remove" => {
            let e = find(&cat, id)?;
            remove(e, &at)?;
            println!("{} is removed", e.title);
            Ok(0)
        }
        [c] if c == "default" => match default_agent(&cat, &at) {
            Some(id) => {
                println!("{id}");
                Ok(0)
            }
            None => {
                eprintln!("no default agent yet; set one with `wx agent default ID`");
                Ok(1)
            }
        },
        [c, id] if c == "default" => {
            let e = find(&cat, id)?;
            set_default(&e.id, &at)?;
            println!("Super+A opens {}", e.title);
            Ok(0)
        }
        [c] if c == "folder" => {
            println!("{}", default_project(&at).display());
            Ok(0)
        }
        [c, dir] if c == "folder" => {
            let d = set_folder(Path::new(dir), &at)?;
            println!("Agents start in {}", d.display());
            Ok(0)
        }
        [c, id] if c == "sandbox" => {
            let e = find(&cat, id)?;
            println!("{}", if sandboxed(&e.id, &at) { "on" } else { "off" });
            Ok(0)
        }
        [c, id, v] if c == "sandbox" && (v == "on" || v == "off") => {
            let e = find(&cat, id)?;
            set_sandboxed(&e.id, v == "on", &at)?;
            println!(
                "{} {}",
                e.title,
                if v == "on" {
                    "runs in its sandbox"
                } else {
                    "runs as you, outside the sandbox"
                }
            );
            Ok(0)
        }
        [c, rest @ ..] if c == "usage" => crate::usage::cli(&cat, &at, rest),
        [c, rest @ ..] if c == "start" => start(&cat, &at, rest),
        [c, rest @ ..] if c == "launch" => launch(&cat, &at, rest),
        [c] if c == "pick" => pick(&cat, &at),
        _ => Err(USAGE.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("wx-agent-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    const BASE: &str = r#""limits": {"memory_mb": 1024, "cpu_percent": 100, "tasks": 64}"#;

    fn profile(extra: &str) -> String {
        format!(
            r#"{{"name": "gemini", "title": "Gemini CLI", "command": ["gemini"], {BASE}{extra}}}"#
        )
    }

    #[test]
    fn a_sign_in_runs_the_documented_command_for_the_named_account() {
        let dir = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../profiles"));
        let cat = catalogue(&[dir]);
        for (id, want) in [("claude", "claude auth login"), ("codex", "codex login")] {
            let e = find(&cat, id).unwrap();
            assert!(e.accounts, "{id} keeps accounts apart");
            let login = crate::sign_in::login_args(id).unwrap();
            let c = sign_in_command(e, Path::new(&e.program), login);
            assert_eq!(c.join(" "), want);
            // No no-questions switches for a sign-in.
            assert!(e.free.iter().all(|f| !c.contains(f)), "{c:?}");
        }
        assert_eq!(
            sign_in_args("codex", "work"),
            ["agent", "account", "codex", "sign-in", "work", "--window"]
        );
        let at = Places {
            home: "/home/u".into(),
        };
        assert_eq!(
            sign_in_folder(&at),
            Path::new("/home/u/.cache/wixzel/sign-in")
        );
    }

    #[test]
    fn every_shipped_profile_is_a_catalogue_entry() {
        let dir = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../profiles"));
        let mut n = 0;
        for f in std::fs::read_dir(&dir).unwrap().flatten() {
            let p = f.path();
            if p.extension().is_none_or(|x| x != "json") {
                continue;
            }
            let text = std::fs::read_to_string(&p).unwrap();
            let e = Entry::parse(&text).unwrap_or_else(|err| panic!("{}: {err}", p.display()));
            assert_eq!(
                Some(e.id.as_str()),
                p.file_stem().and_then(|s| s.to_str()),
                "{}",
                p.display()
            );
            assert!(!e.maker.is_empty() && !e.about.is_empty(), "{}", e.id);
            assert_ne!(e.install, Install::None, "{} has no install", e.id);
            n += 1;
        }
        assert!(n >= 2, "only {n} profiles");
        let cat = catalogue(&[dir]);
        assert_eq!(cat.len(), n);
        assert!(
            find(&cat, "claude-code").is_ok(),
            "setup's id for Claude Code"
        );
    }

    #[test]
    fn script_and_npm_installs_parse() {
        let e = Entry::parse(&profile(
            r#", "maker": "Google", "about": "x", "prompt": ["-i", "{task}"], "aliases": ["gemini-cli"],
              "install": {"kind": "npm", "package": "@google/gemini-cli", "bin": "gemini"}"#,
        ))
        .unwrap();
        assert_eq!(
            e.install,
            Install::Npm {
                package: "@google/gemini-cli".into(),
                bin: "gemini".into()
            }
        );
        assert_eq!(e.prompt, ["-i", "{task}"]);
        assert!(e.is("gemini-cli") && e.is("gemini") && !e.is("gem"));
        let e = Entry::parse(&profile(
            r#", "install": {"kind": "script", "url": "https://example.com/i.sh", "shell": "bash",
              "bin": ".local/bin/gemini", "paths": [".local/share/gemini"], "env": {"X_TELEMETRY": "0"}}"#,
        ))
        .unwrap();
        assert!(
            matches!(e.install, Install::Script { ref shell, ref env, .. }
            if shell == "bash" && env == &[("X_TELEMETRY".to_owned(), "0".to_owned())])
        );
        assert!(e.prompt.is_empty());
    }

    #[test]
    fn free_switches_are_plain_flags() {
        let e = Entry::parse(&profile(r#", "free": ["--yolo"]"#)).unwrap();
        assert_eq!(e.free, ["--yolo"]);
        for bad in [
            r#"["yolo"]"#,
            r#"["-"]"#,
            r#"["--a b"]"#,
            r#"["--a\n"]"#,
            r#""--yolo""#,
        ] {
            assert!(
                Entry::parse(&profile(&format!(r#", "free": {bad}"#))).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn unsafe_install_fields_are_refused() {
        for bad in [
            r#""install": {"kind": "script", "url": "http://example.com/i.sh", "bin": "x"}"#,
            r#""install": {"kind": "script", "url": "https://e.com/i.sh", "bin": "/usr/bin/x"}"#,
            r#""install": {"kind": "script", "url": "https://e.com/i.sh", "bin": "../x"}"#,
            r#""install": {"kind": "script", "url": "https://e.com/i.sh", "bin": "x", "paths": ["a/../../b"]}"#,
            r#""install": {"kind": "script", "url": "https://e.com/i.sh", "shell": "zsh", "bin": "x"}"#,
            r#""install": {"kind": "npm", "package": "foo; rm -rf ~"}"#,
            r#""install": {"kind": "npm", "package": "@a/b/c"}"#,
            r#""install": {"kind": "npm", "package": "x", "bin": "../node"}"#,
            r#""install": {"kind": "pip", "package": "x"}"#,
            r#""prompt": ["--task"]"#,
            r#""prompt": ["{task}", "{task}"]"#,
            r#""install": {"kind": "script", "url": "https://e.com/i.sh", "bin": "x", "env": {"LD_PRELOAD": "/tmp/x.so"}}"#,
            r#""install": {"kind": "script", "url": "https://e.com/i.sh", "bin": "x", "env": {"a b": "1"}}"#,
        ] {
            assert!(
                Entry::parse(&profile(&format!(", {bad}"))).is_err(),
                "accepted {bad}"
            );
        }
    }

    #[test]
    fn the_default_is_set_then_picked_then_the_only_one() {
        let home = tmp("default");
        let at = Places { home: home.clone() };
        let script = |id: &str, alias: &str| Entry {
            id: id.into(),
            title: id.into(),
            maker: "m".into(),
            about: "a".into(),
            aliases: vec![alias.into()],
            program: format!("{id}-prog-not-on-path"),
            command_args: vec![],
            install: Install::Script {
                url: "https://e.com".into(),
                shell: "sh".into(),
                bin: format!("bin/{id}"),
                paths: vec![],
                env: vec![],
            },
            prompt: vec![],
            theme: None,
            free: vec![],
            accounts: false,
        };
        let cat = vec![
            script("claude", "claude-code"),
            script("codex", "codex-cli"),
        ];
        assert_eq!(default_agent(&cat, &at), None);
        // Only one installed: that one.
        write_executable(&home.join("bin/codex"), "#!/bin/sh\n").unwrap();
        assert_eq!(default_agent(&cat, &at).as_deref(), Some("codex"));
        // Setup's picks, by setup's ids, win over that.
        std::fs::create_dir_all(home.join(".config/wixzel")).unwrap();
        std::fs::write(
            home.join(".config/wixzel/agents.json"),
            r#"{"picked": ["nope", "claude-code", "codex"]}"#,
        )
        .unwrap();
        assert_eq!(default_agent(&cat, &at).as_deref(), Some("claude"));
        // A chosen default wins over both; an unknown one is ignored.
        set_default("codex", &at).unwrap();
        assert_eq!(default_agent(&cat, &at).as_deref(), Some("codex"));
        std::fs::write(at.default_file(), "gone\n").unwrap();
        assert_eq!(default_agent(&cat, &at).as_deref(), Some("claude"));
    }

    #[test]
    fn start_opens_in_the_last_project_that_still_exists_never_the_home() {
        let home = tmp("folder");
        let at = Places { home: home.clone() };
        let projects = home.join("Projects");
        assert_eq!(start_folder(None, &at), projects);
        assert!(projects.is_dir());
        // The home folder, or one holding it, is never a project.
        assert_eq!(start_folder(Some(&home), &at), projects);
        assert_eq!(start_folder(Some(Path::new("/")), &at), projects);
        note_project(&home, &at);
        assert_eq!(start_folder(None, &at), projects);
        let proj = home.join("work/app");
        std::fs::create_dir_all(&proj).unwrap();
        note_project(&proj, &at);
        assert_eq!(start_folder(None, &at), proj);
        assert_eq!(
            start_folder(Some(Path::new("/srv")), &at),
            PathBuf::from("/srv")
        );
        std::fs::remove_dir_all(&proj).unwrap();
        assert_eq!(start_folder(None, &at), projects);

        // A folder chosen in Settings: the fallback, and the next start.
        let work = home.join("Work");
        std::fs::create_dir_all(&work).unwrap();
        let work = std::fs::canonicalize(&work).unwrap();
        assert_eq!(set_folder(&work, &at).unwrap(), work);
        assert_eq!(start_folder(None, &at), work);
        assert_eq!(start_folder(Some(&home), &at), work);
        assert!(set_folder(&home, &at).is_err());
        assert!(set_folder(&home.join("missing"), &at).is_err());
        // Gone: back to ~/Projects.
        std::fs::remove_dir_all(&work).unwrap();
        assert_eq!(start_folder(None, &at), projects);
    }

    #[test]
    fn a_second_open_while_installing_finds_the_open_window() {
        let list: Vec<Value> = serde_json::from_str(
            r#"[
              {"name": "claude-1", "agent": "claude", "exited": 0},
              {"name": "codex-1", "agent": "codex", "exited": null},
              {"name": "claude-2", "agent": "claude", "exited": null},
              {"name": "claude-3", "agent": "claude"}
            ]"#,
        )
        .unwrap();
        assert_eq!(
            open_session_of(&list, "claude").as_deref(),
            Some("claude-3")
        );
        assert_eq!(open_session_of(&list[..2], "claude"), None);
        assert_eq!(open_session_of(&list, "gemini"), None);
    }

    #[test]
    fn agents_run_outside_the_sandbox_until_it_is_turned_on() {
        let at = Places {
            home: tmp("sandboxed"),
        };
        assert!(!sandboxed("claude", &at));
        set_sandboxed("claude", true, &at).unwrap();
        set_sandboxed("codex", true, &at).unwrap();
        assert!(sandboxed("claude", &at));
        assert!(!sandboxed("claud", &at));
        set_sandboxed("claude", false, &at).unwrap();
        assert!(!sandboxed("claude", &at));
        assert!(sandboxed("codex", &at));
        // Twice on is still one line.
        set_sandboxed("codex", true, &at).unwrap();
        let text = std::fs::read_to_string(at.sandboxed_file()).unwrap();
        assert_eq!(text, "codex\n");
    }

    #[test]
    fn an_agent_typed_in_a_terminal_runs_again_inside_a_session() {
        let e = Entry::parse(&profile("")).unwrap();
        let wx = Path::new("/usr/bin/wx");
        let dir = Path::new("/home/a/p");
        let c = session_command(wx, &e, dir, &["--resume".to_owned()], "gemini-2");
        let mut want: Vec<String> = [
            "/usr/bin/wx",
            "session",
            "open",
            "gemini-2",
            "--title",
            e.title.as_str(),
            "--agent",
            e.id.as_str(),
            "--project",
            "/home/a/p",
            "--",
            "/usr/bin/wx",
            "agent",
            "launch",
            e.id.as_str(),
            "--in",
            "/home/a/p",
            "--",
            "--resume",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(c, want);
        // Nothing after the agent: no trailing "--".
        want.truncate(want.len() - 2);
        assert_eq!(session_command(wx, &e, dir, &[], "gemini-2"), want);
    }

    #[test]
    fn the_terminal_gets_the_task_only_when_the_agent_takes_one() {
        let mut e = Entry::parse(&profile(r#", "prompt": ["-i", "{task}"]"#)).unwrap();
        let wx = Path::new("/usr/bin/wx");
        let c = terminal_command(
            wx,
            &e,
            Path::new("/home/a/p"),
            Some("fix the tests"),
            "gemini-1",
        );
        assert_eq!(
            c,
            [
                "foot",
                "--app-id=wixzel-session-gemini-1",
                "--working-directory=/home/a/p",
                "--title=Gemini CLI",
                "--",
                "/usr/bin/wx",
                "session",
                "open",
                "gemini-1",
                "--title",
                "Gemini CLI",
                "--agent",
                "gemini",
                "--project",
                "/home/a/p",
                "--",
                "/usr/bin/wx",
                "agent",
                "launch",
                "gemini",
                "--in",
                "/home/a/p",
                "--",
                "-i",
                "fix the tests"
            ]
        );
        e.prompt.clear();
        let c = terminal_command(
            wx,
            &e,
            Path::new("/home/a/p"),
            Some("fix the tests"),
            "gemini-1",
        );
        assert_eq!(c.last().map(String::as_str), Some("/home/a/p"));
    }

    #[test]
    fn an_npm_launcher_puts_our_node_first() {
        let s = npm_launcher_script(
            Path::new("/home/a/.local/share/wixzel/node/v1/bin"),
            Path::new("/home/a/.local/share/wixzel/agents/gemini/1/bin/gemini"),
        );
        assert!(s.starts_with("#!/bin/sh\n"));
        assert!(s.contains("PATH='/home/a/.local/share/wixzel/node/v1/bin':\"$PATH\"\n"));
        assert!(
            s.ends_with("exec '/home/a/.local/share/wixzel/agents/gemini/1/bin/gemini' \"$@\"\n")
        );
    }

    #[test]
    fn installed_finds_our_copy_and_skips_our_wrappers() {
        let home = tmp("installed");
        let at = Places { home: home.clone() };
        let e = Entry::parse(&profile(
            r#", "install": {"kind": "npm", "package": "@google/gemini-cli", "bin": "gemini"}"#,
        ))
        .unwrap();
        assert_eq!(installed(&e, &at), None);
        // A wrapper of ours isn't the program.
        write_executable(&at.wrappers().join("gemini"), "#!/bin/sh\n").unwrap();
        assert_eq!(installed(&e, &at), None);
        write_executable(&at.npm_launcher(&e), "#!/bin/sh\n").unwrap();
        assert_eq!(installed(&e, &at), Some(at.npm_launcher(&e)));
    }

    #[test]
    fn removing_a_script_agent_deletes_only_its_paths() {
        let home = tmp("remove");
        let at = Places { home: home.clone() };
        let e = Entry::parse(&profile(
            r#", "install": {"kind": "script", "url": "https://e.com/i.sh",
              "bin": ".local/bin/gemini", "paths": [".local/share/gemini"]}"#,
        ))
        .unwrap();
        write_executable(&home.join(".local/bin/gemini"), "#!/bin/sh\n").unwrap();
        write_executable(&home.join(".local/bin/other"), "#!/bin/sh\n").unwrap();
        std::fs::create_dir_all(home.join(".local/share/gemini/v1")).unwrap();
        remove(&e, &at).unwrap();
        assert!(!home.join(".local/bin/gemini").exists());
        assert!(!home.join(".local/share/gemini").exists());
        assert!(home.join(".local/bin/other").exists());
    }
}
