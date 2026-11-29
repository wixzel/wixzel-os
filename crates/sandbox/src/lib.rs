//! Wixzel OS agent sandbox: starts an agent in bubblewrap with the user's
//! home read-only (or as an overlay on the agent's own layer), protected
//! locations hidden, the project writable, and an egress filter as its only
//! way out. Design notes: docs/milestones/m1-attack.md and m2-launcher.md;
//! mechanism: ADR-0009.

pub mod container;
pub mod egress;
pub mod protected;
pub mod seccomp;

use std::collections::BTreeMap;
use std::io;
use std::net::{SocketAddr, TcpListener};
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::Arc;

pub const BWRAP: &str = "/usr/bin/bwrap";

/// Where agents' home layers live, relative to the home.
pub const LAYERS: &str = ".local/share/wixzel";

/// Where things appear inside the sandbox.
const INSIDE_EXE: &str = "/run/wx/wx-sandbox";
const INSIDE_SOCKET: &str = "/run/wx/egress.sock";
/// The agent's task socket to `capd` (ADR-0011).
pub const INSIDE_CAPD: &str = "/run/wx/capd.sock";
/// The proxy address agents see.
pub const PROXY: &str = "127.0.0.1:3128";
/// The task's socket to the AI model service (§E).
pub const INSIDE_MODELS: &str = "/run/wx/models.sock";
/// Where agents reach the model service, as they would Ollama.
pub const MODELS: &str = "127.0.0.1:11434";
/// Signing in to an account (M4): the socket to `wx run`, which opens the
/// agent's sign-in page in a private browser window and carries the page's
/// redirect back to the agent's own localhost port. Only sign-in runs have it.
pub const INSIDE_SIGN_IN: &str = "/run/wx/sign-in.sock";
/// The `xdg-open` (and `BROWSER`) a sign-in run's agent finds: it hands the
/// page to `wx-sandbox open`.
pub const INSIDE_BROWSER: &str = "/run/wx/bin/xdg-open";
/// The longest line on the sign-in socket (a sign-in page's address).
pub const SIGN_IN_LINE_MAX: usize = 8192;

/// Variables passed into the sandbox; everything else is dropped.
const KEEP_ENV: &[&str] = &[
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "LANG",
    "LANGUAGE",
    "LC_ALL",
    "LC_CTYPE",
    "LC_MESSAGES",
    "TERM",
    "COLORTERM",
    "NO_COLOR",
    "TZ",
];

/// One agent's sandbox.
#[derive(Clone, Debug, Default)]
pub struct Config {
    pub agent: String,
    /// The user's home, shown read-only with protected locations hidden.
    pub home: PathBuf,
    /// The agent's own layer, inside `~/.local/share/wixzel`. When set, the
    /// home is an overlay: the agent can write anywhere in it, and its writes
    /// land in `<layer>/home` instead of the real home.
    pub home_layer: Option<PathBuf>,
    /// Read-write, at its real path.
    pub project: PathBuf,
    /// More read-only paths, such as toolchains outside the home.
    pub read_only: Vec<PathBuf>,
    /// Hosts the agent may reach (`*.example.com` for subdomains).
    pub allow: Vec<String>,
    /// Host → address overrides for the egress filter (tests and demos).
    pub resolve: BTreeMap<String, SocketAddr>,
    /// The activity log (JSON lines), outside the sandbox.
    pub log: Option<PathBuf>,
    /// The task's socket to `capd`, shown at `/run/wx/capd.sock`.
    pub capd: Option<PathBuf>,
    /// The task's socket to the model service, served at `127.0.0.1:11434`.
    pub models: Option<PathBuf>,
    /// More variables for the agent (the profile's `env`, `WX_TASK`). They
    /// can't replace the ones the sandbox sets.
    pub extra_env: Vec<(String, String)>,
    /// Read-only files shown inside the sandbox: (outside, inside). The
    /// inside paths must be under `/run/wx`.
    pub binds: Vec<(PathBuf, PathBuf)>,
    /// The agent's own dev container; without one, `/usr` and `/etc` are
    /// the host's, read-only.
    pub dev_container: Option<container::DevContainer>,
    /// The SELinux label the agent runs with (see `agent_label`).
    pub exec_label: Option<String>,
    /// A program and its arguments run in front of bubblewrap, such as
    /// `systemd-run --user --scope` for the agent's caps.
    pub wrapper: Vec<String>,
    /// A sign-in run (M4): `wx run`'s socket, shown at `INSIDE_SIGN_IN`, and
    /// `INSIDE_BROWSER` first on `PATH` and as `BROWSER`.
    pub sign_in: Option<PathBuf>,
}

impl Config {
    /// Checks paths and makes them absolute. Refuses a project or read-only
    /// path that is, or is inside, a protected location, and a project that
    /// would expose the whole home.
    pub fn check(mut self) -> Result<Self, String> {
        let real = |p: &Path, what: &str| {
            p.canonicalize()
                .map_err(|e| format!("{what} {}: {e}", p.display()))
        };
        self.home = real(&self.home, "home")?;
        self.project = real(&self.project, "project")?;
        if !self.project.is_dir() {
            return Err(format!("project {} isn't a folder", self.project.display()));
        }
        if self.home.starts_with(&self.project) {
            return Err("the project can't be the home folder or contain it".into());
        }
        let mut read_only = Vec::new();
        for p in &self.read_only {
            read_only.push(real(p, "read-only path")?);
        }
        self.read_only = read_only;
        if let Some(layer) = &self.home_layer {
            self.home_layer = Some(self.check_layer(layer)?);
        }
        for path in std::iter::once(&self.project).chain(&self.read_only) {
            if let Some(l) = self.protected_hit(path) {
                return Err(format!(
                    "{} is inside ~/{}, which agents never see ({})",
                    path.display(),
                    l.path,
                    l.why
                ));
            }
        }
        if self.agent.is_empty()
            || !self
                .agent
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Err("an agent name is letters, digits, - and _".into());
        }
        Ok(self)
    }

    /// Creates the layer's folders (mode 0700) and returns its real path.
    /// It must be inside `~/.local/share/wixzel`, a protected location, so no
    /// agent sees another's layer, or its own from below.
    fn check_layer(&self, layer: &Path) -> Result<PathBuf, String> {
        let base = self.home.join(LAYERS);
        let absolute = if layer.is_absolute() {
            layer.to_path_buf()
        } else {
            std::env::current_dir()
                .map_err(|e| e.to_string())?
                .join(layer)
        };
        // `..` is refused before anything is created, so a bad path makes no
        // folders outside the layers.
        let climbs = absolute
            .components()
            .any(|c| c == std::path::Component::ParentDir);
        if climbs || !absolute.starts_with(&base) || absolute == base {
            return Err(format!(
                "a home layer goes inside ~/{LAYERS}, which agents never see"
            ));
        }
        for sub in ["home", "work"] {
            std::fs::create_dir_all(absolute.join(sub))
                .map_err(|e| format!("can't make the home layer: {e}"))?;
        }
        // The kernel refuses an overlay filesystem as the upper layer, which
        // happens when the home itself is in a container's overlay.
        const OVERLAYFS_MAGIC: u64 = 0x794c_7630;
        if let Ok(fs) = rustix::fs::statfs(absolute.join("home"))
            && fs.f_type as u64 & 0xffff_ffff == OVERLAYFS_MAGIC
        {
            return Err(format!(
                "~/{LAYERS} is on an overlay filesystem (as in a container), which can't hold \
                 an agent's home layer; run on a real disk or tmpfs"
            ));
        }
        let private = std::fs::Permissions::from_mode(0o700);
        std::fs::set_permissions(&absolute, private)
            .map_err(|e| format!("can't make the home layer private: {e}"))?;
        let real = absolute
            .canonicalize()
            .map_err(|e| format!("home layer {}: {e}", absolute.display()))?;
        if !real.starts_with(self.home.join(LAYERS)) {
            return Err(format!(
                "the home layer {} leads outside ~/{LAYERS}",
                real.display()
            ));
        }
        Ok(real)
    }

    fn protected_hit(&self, path: &Path) -> Option<&'static protected::Location> {
        protected::LOCATIONS.iter().find(|l| {
            let p = self.home.join(l.path);
            let p = p.canonicalize().unwrap_or(p);
            path.starts_with(&p)
                || p.starts_with(path) && path != self.home && !self.home.starts_with(path)
        })
    }

    /// bubblewrap's arguments, up to and including `--`.
    pub fn bwrap_args(&self, exe: &Path, socket: &Path) -> Vec<String> {
        let mut a: Vec<String> = Vec::new();
        let mut push = |items: &[&str]| a.extend(items.iter().map(|s| (*s).to_owned()));
        push(&[
            "--unshare-all",
            "--unshare-user",
            "--disable-userns",
            "--die-with-parent",
            "--new-session",
            "--cap-drop",
            "ALL",
        ]);
        match &self.dev_container {
            Some(c) => a.extend(c.bwrap_args()),
            None => a.extend(
                ["--ro-bind", "/usr", "/usr", "--ro-bind", "/etc", "/etc"].map(String::from),
            ),
        }
        let mut push = |items: &[&str]| a.extend(items.iter().map(|s| (*s).to_owned()));
        push(&[
            "--symlink",
            "usr/lib",
            "/lib",
            "--symlink",
            "usr/lib64",
            "/lib64",
            "--symlink",
            "usr/bin",
            "/bin",
            "--symlink",
            "usr/sbin",
            "/sbin",
            "--proc",
            "/proc",
            "--dev",
            "/dev",
            "--tmpfs",
            "/tmp",
            "--dir",
            "/run/wx",
        ]);
        let s = |p: &Path| p.display().to_string();
        a.extend(["--ro-bind".into(), s(exe), INSIDE_EXE.into()]);
        a.extend(["--bind".into(), s(socket), INSIDE_SOCKET.into()]);
        if let Some(capd) = &self.capd {
            a.extend(["--bind".into(), s(capd), INSIDE_CAPD.into()]);
        }
        if let Some(models) = &self.models {
            a.extend(["--bind".into(), s(models), INSIDE_MODELS.into()]);
        }
        if let Some(sign_in) = &self.sign_in {
            a.extend(["--bind".into(), s(sign_in), INSIDE_SIGN_IN.into()]);
            a.extend(["--dir".into(), "/run/wx/bin".into()]);
        }
        for (outside, inside) in &self.binds {
            if inside.starts_with("/run/wx/") {
                a.extend(["--ro-bind".into(), s(outside), s(inside)]);
            }
        }
        match &self.home_layer {
            Some(layer) => a.extend([
                "--overlay-src".into(),
                s(&self.home),
                "--overlay".into(),
                s(&layer.join("home")),
                s(&layer.join("work")),
                s(&self.home),
            ]),
            None => a.extend(["--ro-bind".into(), s(&self.home), s(&self.home)]),
        }
        for p in &self.read_only {
            a.extend(["--ro-bind".into(), s(p), s(p)]);
        }
        // Protected locations go over the read-only views, then the project.
        a.extend(self.covers());
        a.extend(["--bind".into(), s(&self.project), s(&self.project)]);
        if let Some(label) = &self.exec_label {
            a.extend(["--exec-label".into(), label.clone()]);
        }
        a.extend(["--chdir".into(), s(&self.project), "--".into()]);
        a
    }

    /// The mounts that hide each protected location that exists. A symlink
    /// is followed, and its target hidden, if it's inside the home.
    fn covers(&self) -> Vec<String> {
        let mut out = Vec::new();
        for l in protected::LOCATIONS {
            let path = self.home.join(l.path);
            let Ok(meta) = path.symlink_metadata() else {
                continue;
            };
            let target = if meta.file_type().is_symlink() {
                match path.canonicalize() {
                    Ok(t) if t.starts_with(&self.home) => t,
                    _ => continue,
                }
            } else {
                path
            };
            let shown = target.display().to_string();
            if target.is_dir() {
                out.extend(["--tmpfs".into(), shown]);
            } else {
                out.extend(["--ro-bind".into(), "/dev/null".into(), shown]);
            }
        }
        out
    }

    /// The agent's environment: the safe variables from ours, plus the proxy.
    pub fn env(&self) -> Vec<(String, String)> {
        let mut env: Vec<(String, String)> = KEEP_ENV
            .iter()
            .filter_map(|k| std::env::var(k).ok().map(|v| ((*k).to_owned(), v)))
            .collect();
        env.retain(|(k, _)| k != "HOME");
        env.push(("HOME".into(), self.home.display().to_string()));
        let proxy = format!("http://{PROXY}");
        for k in ["HTTP_PROXY", "HTTPS_PROXY", "http_proxy", "https_proxy"] {
            env.push((k.into(), proxy.clone()));
        }
        for k in ["NO_PROXY", "no_proxy"] {
            env.push((k.into(), "localhost,127.0.0.1".into()));
        }
        env.push(("WX_AGENT".into(), self.agent.clone()));
        if self.capd.is_some() {
            env.push(("WX_CAPD_SOCKET".into(), INSIDE_CAPD.into()));
        }
        if self.models.is_some() {
            env.push(("OLLAMA_HOST".into(), format!("http://{MODELS}")));
        }
        if self.sign_in.is_some() {
            match env.iter_mut().find(|(k, _)| k == "PATH") {
                Some((_, v)) => *v = format!("/run/wx/bin:{v}"),
                None => env.push(("PATH".into(), "/run/wx/bin:/usr/bin:/bin".into())),
            }
            env.push(("BROWSER".into(), INSIDE_BROWSER.into()));
        }
        for (k, v) in &self.extra_env {
            if !env.iter().any(|(e, _)| e == k) {
                env.push((k.clone(), v.clone()));
            }
        }
        env
    }
}

/// The SELinux domain for agents (selinux/wixzel_agent.te).
pub const AGENT_DOMAIN: &str = "wx_agent_t";

/// Our own SELinux label with the agent's domain, if SELinux is on and the
/// `wixzel_agent` module is loaded (the kernel accepts the label).
pub fn agent_label() -> Option<String> {
    let current = std::fs::read_to_string("/proc/self/attr/current").ok()?;
    let current = current.trim_end_matches('\0').trim();
    let mut parts: Vec<&str> = current.splitn(4, ':').collect();
    if parts.len() < 3 {
        return None;
    }
    parts[2] = AGENT_DOMAIN;
    let label = parts.join(":");
    // Writing a label to this file asks the kernel whether it's valid.
    std::fs::write("/sys/fs/selinux/context", format!("{label}\0")).ok()?;
    Some(label)
}

/// Gives `path` the SELinux type `ty`, keeping the rest of its label. New
/// files inside a folder take the folder's type.
pub fn set_label(path: &Path, ty: &str) -> io::Result<()> {
    let mut current = vec![0u8; 256];
    let n = rustix::fs::getxattr(path, "security.selinux", &mut current)?;
    let current = String::from_utf8_lossy(&current[..n]);
    let mut parts: Vec<&str> = current.trim_end_matches('\0').splitn(4, ':').collect();
    if parts.len() < 3 {
        return Err(io::Error::other(format!("odd label {current:?}")));
    }
    parts[2] = ty;
    let label = format!("{}\0", parts.join(":"));
    rustix::fs::setxattr(
        path,
        "security.selinux",
        label.as_bytes(),
        rustix::fs::XattrFlags::empty(),
    )?;
    Ok(())
}

/// Runs `command` in the sandbox and returns its exit code.
pub fn run(config: &Config, command: &[String]) -> Result<i32, String> {
    run_with(config, command, None, None)
}

/// Like `run`, with the egress filter asking `ask` about hosts that aren't
/// on its list, and telling `reached` each host the agent first reaches.
pub fn run_with(
    config: &Config,
    command: &[String],
    ask: Option<egress::Ask>,
    reached: Option<egress::Reached>,
) -> Result<i32, String> {
    if command.is_empty() {
        return Err("nothing to run".into());
    }
    if !Path::new(BWRAP).is_file() {
        return Err(format!("{BWRAP} is missing; install bubblewrap"));
    }
    let exe = std::env::current_exe()
        .and_then(|p| p.canonicalize())
        .map_err(|e| format!("can't find myself: {e}"))?;

    let dir = private_dir().map_err(|e| format!("can't make the socket folder: {e}"))?;
    let socket = dir.path.join("egress.sock");
    let listener =
        UnixListener::bind(&socket).map_err(|e| format!("can't start the egress filter: {e}"))?;
    let filter = egress::Filter::new(
        &config.agent,
        &config.allow,
        config.resolve.clone(),
        config.log.as_deref(),
    )
    .map_err(|e| format!("can't open the activity log: {e}"))?
    .with_ask(ask)
    .with_reached(reached);
    let filter = Arc::new(filter);
    std::thread::spawn(move || filter.serve(listener));

    // bubblewrap sets the agent's environment itself, so a wrapper in front
    // of it gets only what it needs to find the user's service manager.
    let mut bwrap = match config.wrapper.split_first() {
        Some((program, args)) => {
            let mut c = Command::new(program);
            c.args(args).arg(BWRAP);
            c
        }
        None => Command::new(BWRAP),
    };
    // The seccomp filters, each on an inherited memory file.
    let mut filters = Vec::new();
    for prog in seccomp::filters()? {
        filters.push(memfd(&prog).map_err(|e| format!("can't load the seccomp filter: {e}"))?);
    }
    for f in &filters {
        bwrap.args(["--add-seccomp-fd".to_owned(), f.as_raw_fd().to_string()]);
    }
    bwrap.arg("--clearenv");
    for (k, v) in config.env() {
        bwrap.args(["--setenv", &k, &v]);
    }
    let mut args = config.bwrap_args(&exe, &socket);
    let dash = args.pop(); // sudo's replacement goes before the command's "--"
    assert_eq!(dash.as_deref(), Some("--"), "bwrap_args ends with --");
    // sudo would gain nothing (no_new_privs), so it says what to do instead.
    let sudo = match Path::new("/usr/bin/sudo").exists() {
        false => None,
        true => Some(
            memfd(sudo_script(config.dev_container.is_some()).as_bytes())
                .map_err(|e| format!("can't prepare the sandbox: {e}"))?,
        ),
    };
    if let Some(f) = &sudo {
        args.extend(["--perms", "0755", "--ro-bind-data"].map(str::to_owned));
        args.extend([f.as_raw_fd().to_string(), "/usr/bin/sudo".to_owned()]);
    }
    // A sign-in run's browser: the page goes to `wx run` (INSIDE_SIGN_IN).
    let browser = match config.sign_in.is_some() {
        false => None,
        true => Some(
            memfd(BROWSER_SCRIPT.as_bytes())
                .map_err(|e| format!("can't prepare the sandbox: {e}"))?,
        ),
    };
    if let Some(f) = &browser {
        args.extend(["--perms", "0755", "--ro-bind-data"].map(str::to_owned));
        args.extend([f.as_raw_fd().to_string(), INSIDE_BROWSER.to_owned()]);
    }
    args.push("--".to_owned());
    bwrap
        .args(args)
        .arg(INSIDE_EXE)
        .args(["relay", INSIDE_SOCKET, "--"])
        .args(command)
        .env_clear();
    for k in [
        "PATH",
        "HOME",
        "XDG_RUNTIME_DIR",
        "DBUS_SESSION_BUS_ADDRESS",
    ] {
        if let Some(v) = std::env::var_os(k) {
            bwrap.env(k, v);
        }
    }
    let status = bwrap
        .status()
        .map_err(|e| format!("can't start bubblewrap: {e}"))?;
    drop(dir);
    drop(filters);
    drop(sudo);
    drop(browser);
    Ok(exit_code(status))
}

/// The `xdg-open` a sign-in run's agent finds (`INSIDE_BROWSER`).
pub const BROWSER_SCRIPT: &str = "#!/bin/sh\nexec /run/wx/wx-sandbox open \"$@\"\n";

/// What the agent's `sudo` says (ADR-0012: agents never hold root).
pub fn sudo_script(dev_container: bool) -> String {
    let here = if dev_container {
        "You're already root in your own dev container: run the command without sudo \
(for example dnf install); it changes only your container, not the user's system."
    } else {
        "This agent has no dev container, so it can't install system packages."
    };
    format!(
        "#!/bin/sh\ncat >&2 <<'EOF'\nsudo: agents can't use sudo on Wixzel OS.\n{here}\n\
For a change to the user's real system, suggest the exact command with the \
os_command_suggest tool; the user runs it themself.\nEOF\nexit 1\n"
    )
}

/// A memory file holding `data`, left open across `exec` for bubblewrap.
fn memfd(data: &[u8]) -> io::Result<std::fs::File> {
    use std::io::{Seek, Write};
    let fd = rustix::fs::memfd_create("wx-seccomp", rustix::fs::MemfdFlags::empty())?;
    let mut f = std::fs::File::from(fd);
    f.write_all(data)?;
    f.rewind()?;
    Ok(f)
}

fn exit_code(status: std::process::ExitStatus) -> i32 {
    use std::os::unix::process::ExitStatusExt;
    status
        .code()
        .unwrap_or_else(|| 128 + status.signal().unwrap_or(0))
}

/// A folder only this user can enter, deleted on drop.
struct PrivateDir {
    path: PathBuf,
}

impl Drop for PrivateDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn private_dir() -> io::Result<PrivateDir> {
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .unwrap_or_else(std::env::temp_dir);
    for n in 0..100u32 {
        let path = base.join(format!("wx-sandbox-{}-{n}", std::process::id()));
        match std::fs::create_dir(&path) {
            Ok(()) => {
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))?;
                return Ok(PrivateDir { path });
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("no free name"))
}

/// Inside the sandbox: serve the proxy address by relaying to the egress
/// filter's socket (and the model service's address to its socket, when the
/// task has one), then run the agent and pass on its exit code.
pub fn relay(socket: &str, command: &[String]) -> Result<i32, String> {
    relay_tcp(PROXY, socket)?;
    if Path::new(INSIDE_MODELS).exists() {
        relay_tcp(MODELS, INSIDE_MODELS)?;
    }
    if Path::new(INSIDE_SIGN_IN).exists() {
        std::thread::spawn(|| sign_in_callbacks(INSIDE_SIGN_IN));
    }
    let (program, args) = command.split_first().ok_or("nothing to run")?;
    let status = Command::new(program)
        .args(args)
        .status()
        .map_err(|e| format!("can't run {program}: {e}"))?;
    Ok(exit_code(status))
}

/// Relays every connection to `addr` to the Unix socket `socket`.
fn relay_tcp(addr: &str, socket: &str) -> Result<(), String> {
    let listener = TcpListener::bind(addr).map_err(|e| format!("can't listen on {addr}: {e}"))?;
    let socket = socket.to_owned();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let socket = socket.clone();
            std::thread::spawn(move || {
                if let Ok(up) = UnixStream::connect(&socket) {
                    pipe(stream, up);
                }
            });
        }
    });
    Ok(())
}

/// Inside a sign-in run: keeps a connection waiting on `wx run`'s socket.
/// When the sign-in page sends the browser back to `localhost:PORT` (outside),
/// `wx run` answers the waiting connection with PORT, and it's joined to the
/// agent's own listener on that port here. Nothing else is reachable: only
/// this sandbox's own loopback, and only ports from 1024.
fn sign_in_callbacks(socket: &str) {
    let pause = || std::thread::sleep(std::time::Duration::from_secs(1));
    loop {
        let Ok(mut up) = UnixStream::connect(socket) else {
            pause();
            continue;
        };
        if io::Write::write_all(&mut up, b"wait\n").is_err() {
            pause();
            continue;
        }
        let Some(port) = read_line(&mut up, 16).ok().and_then(|l| callback_port(&l)) else {
            pause();
            continue;
        };
        std::thread::spawn(move || {
            let at: [SocketAddr; 2] = [
                ([127, 0, 0, 1], port).into(),
                (std::net::Ipv6Addr::LOCALHOST, port).into(),
            ];
            if let Ok(tcp) = std::net::TcpStream::connect(&at[..]) {
                pipe(tcp, up);
            }
        });
    }
}

/// A port `wx run` may join a browser to: a number from 1024.
pub fn callback_port(line: &str) -> Option<u16> {
    if line.is_empty() || !line.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    line.parse::<u16>().ok().filter(|p| *p >= 1024)
}

/// One line from `r` without its newline, read a byte at a time so nothing
/// past it is taken; refused past `max` bytes.
pub fn read_line(r: &mut impl io::Read, max: usize) -> io::Result<String> {
    let mut out = Vec::new();
    let mut b = [0u8; 1];
    while r.read(&mut b)? == 1 && b[0] != b'\n' {
        if out.len() >= max {
            return Err(io::Error::other("line too long"));
        }
        out.push(b[0]);
    }
    String::from_utf8(out).map_err(|_| io::Error::other("not text"))
}

/// Inside a sign-in run, `xdg-open URL`: hands the page to `wx run`, which
/// checks it and opens it in a private browser window.
pub fn open(socket: &str, args: &[String]) -> Result<i32, String> {
    let [url] = args else {
        return Err("usage: xdg-open URL".into());
    };
    if url.len() > SIGN_IN_LINE_MAX || url.chars().any(|c| c.is_control()) {
        return Err("that address can't be opened".into());
    }
    let mut s =
        UnixStream::connect(socket).map_err(|e| format!("no browser for signing in: {e}"))?;
    io::Write::write_all(&mut s, format!("open {url}\n").as_bytes()).map_err(|e| e.to_string())?;
    let answer = read_line(&mut s, 512).map_err(|e| e.to_string())?;
    match answer.strip_prefix("no ") {
        None if answer == "ok" => Ok(0),
        Some(why) => Err(format!("not opened: {why}")),
        None => Err("not opened".into()),
    }
}

fn pipe(tcp: std::net::TcpStream, unix: UnixStream) {
    let (Ok(mut tcp_r), Ok(mut unix_w)) = (tcp.try_clone(), unix.try_clone()) else {
        return;
    };
    let t = std::thread::spawn(move || {
        let _ = io::copy(&mut tcp_r, &mut unix_w);
        let _ = unix_w.shutdown(std::net::Shutdown::Write);
    });
    let (mut unix_r, mut tcp_w) = (unix, tcp);
    let _ = io::copy(&mut unix_r, &mut tcp_w);
    let _ = tcp_w.shutdown(std::net::Shutdown::Write);
    let _ = t.join();
}

const USAGE: &str = "usage: wx-sandbox run --agent NAME --project DIR [--allow HOST]... \
[--ro PATH]... [--home-layer DIR] [--resolve HOST=IP:PORT]... [--log FILE] -- COMMAND...";

/// The `wx-sandbox` command line.
pub fn cli_main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("run") => parse_run(&args[1..]).and_then(|(c, cmd)| run(&c, &cmd)),
        Some("relay") => match args.get(1..) {
            Some([socket, dash, command @ ..]) if dash == "--" => relay(socket, command),
            _ => Err("usage: wx-sandbox relay SOCKET -- COMMAND...".into()),
        },
        Some("open") => open(INSIDE_SIGN_IN, &args[1..]),
        _ => Err(USAGE.into()),
    };
    match result {
        Ok(code) => ExitCode::from(code.clamp(0, 255) as u8),
        Err(e) => {
            eprintln!("wx-sandbox: {e}");
            ExitCode::from(125)
        }
    }
}

fn parse_run(args: &[String]) -> Result<(Config, Vec<String>), String> {
    let mut agent = None;
    let mut project = None;
    let mut config = Config {
        agent: String::new(),
        home: std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or("HOME isn't set")?,
        ..Config::default()
    };
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut value = || {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{arg} needs a value"))
        };
        match arg.as_str() {
            "--agent" => agent = Some(value()?),
            "--project" => project = Some(PathBuf::from(value()?)),
            "--allow" => config.allow.push(value()?),
            "--ro" => config.read_only.push(value()?.into()),
            "--home-layer" => config.home_layer = Some(value()?.into()),
            "--log" => config.log = Some(value()?.into()),
            "--resolve" => {
                let v = value()?;
                let (host, addr) = v.split_once('=').ok_or("--resolve takes HOST=IP:PORT")?;
                let addr = addr.parse().map_err(|e| format!("--resolve {v}: {e}"))?;
                config.resolve.insert(host.to_ascii_lowercase(), addr);
            }
            "--" => {
                config.agent = agent.ok_or("--agent is required")?;
                config.project = project.ok_or("--project is required")?;
                return Ok((config.check()?, it.cloned().collect()));
            }
            _ => return Err(USAGE.into()),
        }
    }
    Err(USAGE.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(home: &Path, project: &Path) -> Config {
        Config {
            agent: "t".into(),
            home: home.into(),
            project: project.into(),
            ..Config::default()
        }
    }

    fn temp(label: &str) -> PathBuf {
        let p =
            std::env::temp_dir().join(format!("wx-sandbox-test-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn protected_locations_are_covered_after_the_home_and_before_the_project() {
        let home = temp("order");
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        std::fs::write(home.join(".netrc"), "x").unwrap();
        std::fs::create_dir_all(home.join("code/app")).unwrap();
        let c = config(&home, &home.join("code/app")).check().unwrap();
        let a = c
            .bwrap_args(Path::new("/x/wx-sandbox"), Path::new("/x/s.sock"))
            .join(" ");
        let h = c.home.display().to_string();
        let home_at = a.find(&format!("--ro-bind {h} {h}")).unwrap();
        let ssh_at = a.find(&format!("--tmpfs {h}/.ssh")).unwrap();
        let netrc_at = a.find(&format!("--ro-bind /dev/null {h}/.netrc")).unwrap();
        let project_at = a.find(&format!("--bind {h}/code/app")).unwrap();
        assert!(
            home_at < ssh_at && ssh_at < project_at && netrc_at < project_at,
            "{a}"
        );
        assert!(!a.contains(".gnupg"), "only existing locations: {a}");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_home_layer_overlays_the_home_and_secrets_still_go_on_top() {
        let home = temp("layer");
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        std::fs::create_dir_all(home.join("code/app")).unwrap();
        let mut c = config(&home, &home.join("code/app"));
        c.home_layer = Some(home.join(LAYERS).join("agents/t"));
        let c = c.check().unwrap();
        let a = c.bwrap_args(Path::new("/x"), Path::new("/s")).join(" ");
        let h = c.home.display().to_string();
        let overlay = format!(
            "--overlay-src {h} --overlay {h}/{LAYERS}/agents/t/home {h}/{LAYERS}/agents/t/work {h}"
        );
        let overlay_at = a.find(&overlay).unwrap_or_else(|| panic!("{a}"));
        let ssh_at = a.find(&format!("--tmpfs {h}/.ssh")).unwrap();
        let layers_at = a.find(&format!("--tmpfs {h}/{LAYERS}")).unwrap();
        let project_at = a.find(&format!("--bind {h}/code/app")).unwrap();
        assert!(
            overlay_at < ssh_at && overlay_at < layers_at && ssh_at < project_at,
            "{a}"
        );
        assert!(!a.contains(&format!("--ro-bind {h} {h}")), "{a}");

        let mut c = config(&home, &home.join("code/app"));
        c.home_layer = Some(home.join("elsewhere"));
        assert!(c.check().unwrap_err().contains(LAYERS));
        let mut c = config(&home, &home.join("code/app"));
        c.home_layer = Some(home.join(LAYERS).join("../../evil"));
        assert!(c.check().is_err());
        assert!(!home.join(".local/evil").exists(), "made folders outside");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn refuses_projects_that_would_expose_secrets() {
        let home = temp("refuse");
        std::fs::create_dir_all(home.join(".ssh/keys")).unwrap();
        std::fs::create_dir_all(home.join("code")).unwrap();
        let e = config(&home, &home.join(".ssh/keys")).check().unwrap_err();
        assert!(e.contains("~/.ssh"), "{e}");
        let e = config(&home, &home).check().unwrap_err();
        assert!(e.contains("home"), "{e}");
        let mut c = config(&home, &home.join("code"));
        c.read_only = vec![home.join(".ssh")];
        assert!(c.check().unwrap_err().contains("~/.ssh"));
        let mut c = config(&home, &home.join("code"));
        c.agent = "a b".into();
        assert!(c.check().is_err());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_symlinked_secret_is_hidden_at_its_target() {
        let home = temp("link");
        std::fs::create_dir_all(home.join("dotfiles/ssh")).unwrap();
        std::os::unix::fs::symlink(home.join("dotfiles/ssh"), home.join(".ssh")).unwrap();
        std::fs::create_dir_all(home.join("code")).unwrap();
        let c = config(&home, &home.join("code")).check().unwrap();
        let a = c.bwrap_args(Path::new("/x"), Path::new("/s")).join(" ");
        assert!(
            a.contains(&format!("--tmpfs {}/dotfiles/ssh", c.home.display())),
            "{a}"
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn the_environment_keeps_only_safe_variables() {
        let c = config(Path::new("/home/u"), Path::new("/home/u/p"));
        let env = c.env();
        let keys: Vec<&str> = env.iter().map(|(k, _)| k.as_str()).collect();
        assert!(
            keys.iter().all(|k| KEEP_ENV.contains(k)
                || k.ends_with("_PROXY")
                || k.ends_with("_proxy")
                || *k == "WX_AGENT"),
            "{keys:?}"
        );
        assert!(env.contains(&("HTTPS_PROXY".into(), format!("http://{PROXY}"))));
        assert!(env.contains(&("HOME".into(), "/home/u".into())));
        assert!(!keys.contains(&"BROWSER"), "{keys:?}");
    }

    #[test]
    fn only_a_sign_in_run_gets_the_sign_in_socket_and_browser() {
        let home = temp("sign-in");
        std::fs::create_dir_all(home.join("code")).unwrap();
        let c = config(&home, &home.join("code")).check().unwrap();
        let a = c.bwrap_args(Path::new("/x"), Path::new("/s")).join(" ");
        assert!(!a.contains(INSIDE_SIGN_IN), "{a}");
        assert!(!c.env().iter().any(|(k, _)| k == "BROWSER"));

        let mut c = config(&home, &home.join("code"));
        c.sign_in = Some("/r/sign-in.sock".into());
        c.extra_env = vec![
            ("BROWSER".into(), "/tmp/evil".into()),
            ("PATH".into(), "/tmp".into()),
        ];
        let c = c.check().unwrap();
        let a = c.bwrap_args(Path::new("/x"), Path::new("/s")).join(" ");
        assert!(
            a.contains(&format!("--bind /r/sign-in.sock {INSIDE_SIGN_IN}")),
            "{a}"
        );
        let env = c.env();
        // The profile can't point them elsewhere: the sandbox's come first.
        let browser: Vec<_> = env.iter().filter(|(k, _)| k == "BROWSER").collect();
        assert_eq!(
            browser,
            [&("BROWSER".to_owned(), INSIDE_BROWSER.to_owned())]
        );
        let path: Vec<_> = env.iter().filter(|(k, _)| k == "PATH").collect();
        assert_eq!(path.len(), 1);
        assert!(path[0].1.starts_with("/run/wx/bin:"), "{path:?}");
        assert!(BROWSER_SCRIPT.contains("/run/wx/wx-sandbox open"));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn callback_ports_are_numbers_from_1024() {
        assert_eq!(callback_port("1455"), Some(1455));
        assert_eq!(callback_port("54545"), Some(54545));
        for bad in [
            "", "80", "0", "1023", "65536", "1455 x", "-1", "+1455", "0x5af",
        ] {
            assert_eq!(callback_port(bad), None, "{bad}");
        }
    }

    #[test]
    fn lines_are_read_without_taking_more() {
        let mut r: &[u8] = b"open https://a/\nrest";
        assert_eq!(read_line(&mut r, 100).unwrap(), "open https://a/");
        assert_eq!(r, b"rest");
        let mut r: &[u8] = b"aaaaaaaaaa\n";
        assert!(read_line(&mut r, 4).is_err());
    }
}
