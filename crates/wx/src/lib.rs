//! `wx`: starts AI agents in their sandbox and manages them. Design notes:
//! docs/milestones/m2-launcher.md; identity: ADR-0011.
//!
//! `wx run` asks `capd` for a task (`agent.start`) and keeps that connection
//! open while the agent runs, so the task ends when `wx` does. The agent runs
//! in bubblewrap with its own home layer and only its task's socket to
//! `capd`, inside a systemd user scope that caps its memory, CPU and
//! processes.

mod accounts;
mod agent;
mod cloud;
mod crash;
mod doctor;
mod get;
mod guide;
mod models;
pub mod session;
mod sign_in;
mod theme;
mod update;
mod usage;

use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::Arc;

use capd::client::{Client, default_socket};
use serde_json::{Value, json};
use wx_sandbox::Config;

const USAGE: &str = "\
usage: wx COMMAND

commands:
  run [OPTIONS] AGENT [PROJECT] [-- COMMAND...]
        start AGENT in its sandbox, working on PROJECT (default: here).
        Without COMMAND, runs the agent's profile command.
        options: --capd SOCKET  --profiles DIR  --ro PATH  --allow HOST
                 --log FILE  --models SOCKET (the AI model service)
                 --trust (trust the project without asking)
                 --net-wait MS (how long a new host waits for you; default 10000)
                 --no-caps (no systemd scope; tests and containers)
                 --dev-container (its own /usr, /etc and /var; on in shipped profiles)
                 --max-actions N, --max-seconds S, --max-tokens N, --max-spend USD
                 (the task's limits; capd stops it past them. Defaults: the
                 profile's task_limits, then capd's; tokens and spend: the
                 model service's config)
        options: --os-mcp PATH (default: next to wx, then /usr/libexec/wixzel)
                 --account NAME (that account, not the one in use)
                 --sign-in (wx agent account's: the agent's sign-in page
                 opens in a private browser window)
  do REQUEST [--capd SOCKET] [--models SOCKET] [--no-caps] [-- REQUEST...]
        ask the orchestrator: it plans the request, capd checks the plan, and
        a plan that does more than local changes asks you here first
        (after --, every word is the request, even ones starting with -)
  voice [--mode dictation|command|intent] (--file WAV | --text TEXT)
        one spoken utterance: text, a command, or a request for wx do
        (wx voice --help for its options)
  agent list|install|update|remove|default|start|launch
        the agent catalogue: install into your home on first use, the
        default agent (Super+A), and opening one in a Terminal (wx agent)
  crash watch|help PID|mute NAME|unmute NAME|on|off|status
        crash help: a notification when a program crashes, and the
        default agent asked what happened (wx crash)
  session list [--json] | show NAME | close NAME | open NAME [-- COMMAND...]
        agent sessions that keep running when their window closes, and
        whether each is working, waiting on you or done (wx session)
  update [check] | install [--from DIR] | back | restart | status
        system updates (the Pi, ADR-0026): look for a newer signed build,
        install it on the next restart (checked again as root, with sudo),
        or go back to the one before
  get list [--json] | install ID
        Home's Get more: assistant apps and models for this device, from
        /usr/share/wixzel/get-more.json; a model's file is checked by hash
  model list [--json] | latest [--json] | get ID|hf:OWNER/REPO
        | add PATH|URL [--sha256 HEX] [--name NAME] | use NAME
        the models on this device (Settings > Agents): how far a download
        is, the newest from Hugging Face, your own, and the default
  install-wrappers [DIR]
        a wrapper per profile (default ~/.local/share/wixzel/bin), so typing
        `claude` runs it through `wx run`; put DIR first on PATH
  ps    the agents running now
  doctor
        what this computer has and lacks for agents; it changes nothing
  requests              what agents are waiting for: hosts, calls, suggestions
  allow N [--once|--task|--project|--always]
                        let request N through, for that long (default --project).
                        A system change is shown in full, then applied with
                        sudo; --yes skips the question
  undo                  what can be put back: files agents deleted or overwrote
  undo ID               put it back (a system file change goes through sudo)
  log [AGENT] [--last N]
                        what agents did and what was refused, in plain words
  deny N [same scopes]  refuse it
  timeline [--day YYYY-MM-DD] [--offset SECONDS] [--agent A] [--task T] [--json]
                        the day's story (default today, UTC; with --offset, the
                        local day that many seconds east of UTC): each task, what it
                        read, changed, sent and was refused. The audit log is
                        checked first; a tampered one is reported, not told
  allow AGENT HOST [--project DIR]   allow ahead of time (deny works too)
  permissions [AGENT | --agent A | --resource R]
                        every permission: grants, answers, projects; and
                        permissions expired | revoke | restore (see --help)
  context [CATEGORY]    what the OS knows about you; add, show, edit, rm,
                        readers, export (wx context --help)
  revoke AGENT HOST [--project DIR]  forget one
  level AGENT [PROJECT] strict|balanced|full
  reset AGENT [PROJECT] forget the agent's home layer (logs it out), or only
                        its dev container for PROJECT
  trust PROJECT [--agent NAME], untrust PROJECT [--agent NAME]
  stop AGENT | --all
        freeze the agent's processes at once, then kill them";

/// Where shipped profiles live; the repository's `profiles/` in the dev VM.
const PROFILES: &str = "/usr/share/wixzel/profiles";
/// Where the agent finds `os-mcp` and its MCP config, inside the sandbox.
const INSIDE_OS_MCP: &str = "/run/wx/os-mcp";
const INSIDE_MCP_CONFIG: &str = "/run/wx/mcp.json";
/// Where `wx do`'s orchestrator is, inside its sandbox.
const INSIDE_ORCHESTRATOR: &str = "/run/wx/wx-orchestrator";

/// What a user's own agent, with no profile, gets.
const STRICT_LIMITS: Limits = Limits {
    memory_mb: 2048,
    cpu_percent: 100,
    tasks: 256,
};

pub fn cli_main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("run") => run(&args[1..]),
        Some("do") => do_cmd(&args[1..]),
        Some("voice") => voice(&args[1..]),
        Some("ps") => ps(),
        Some("doctor") => doctor::cli(&args[1..]),
        Some("install-wrappers") => install_wrappers(&args[1..]),
        Some("agent") => agent::cli(&args[1..]),
        Some("crash") => crash::cli(&args[1..]),
        Some("session") => session::cli(&args[1..]),
        Some("get") => get::cli(&args[1..]),
        Some("model") => models::cli(&args[1..]),
        Some("stop") => stop(&args[1..]),
        Some("requests") => requests(&args[1..]),
        Some("allow") => answer(&args[1..], true),
        Some("deny") => answer(&args[1..], false),
        Some("undo") => match &args[1..] {
            [] => undo_list(),
            [id] if id.starts_with("f-") => file_undo(id, false),
            // For Settings' toast: {"path", "kept"}, kept being what takes it back.
            [id, j] if id.starts_with("f-") && j == "--json" => file_undo(id, true),
            [id] => sys_undo(id),
            _ => Err("usage: wx undo [ID [--json]]".into()),
        },
        Some("log") => log(&args[1..]),
        Some("timeline") => timeline(&args[1..]),
        Some("permissions") => permissions(&args[1..]),
        Some("context") => context(&args[1..]),
        Some("revoke") => revoke(&args[1..]),
        Some("level") => set_level(&args[1..]),
        Some("reset") => reset(&args[1..]),
        Some("trust") => trust_cmd(&args[1..], true),
        Some("untrust") => trust_cmd(&args[1..], false),
        Some("update") => update::cli(&args[1..]),
        // Inside the sandbox: the egress relay in front of the agent.
        Some("relay") => match args.get(1..) {
            Some([socket, dash, command @ ..]) if dash == "--" => {
                wx_sandbox::relay(socket, command)
            }
            _ => Err("usage: wx relay SOCKET -- COMMAND...".into()),
        },
        _ => Err(USAGE.into()),
    };
    match result {
        Ok(code) => ExitCode::from(code.clamp(0, 255) as u8),
        Err(e) => {
            eprintln!("wx: {e}");
            ExitCode::from(125)
        }
    }
}

type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    pub memory_mb: u64,
    pub cpu_percent: u64,
    pub tasks: u64,
}

/// How an agent learns about `os-mcp`.
#[derive(Debug, Clone, PartialEq)]
pub enum Mcp {
    None,
    /// Arguments added after the program's name; `{config}` becomes the
    /// path of an MCP config file (Claude Code's `--mcp-config`).
    Flag(Vec<String>),
    /// A `[mcp_servers.wixzel]` table in a TOML file in the agent's home
    /// layer (Codex's `~/.codex/config.toml`).
    Toml(String),
    /// A `wixzel` entry in a JSON settings file in the agent's home layer
    /// (Gemini CLI's `~/.gemini/settings.json`). `at` is the key path to the
    /// servers object (`["mcpServers"]`, OpenCode's `["mcp", "servers"]`,
    /// Amp's one literal key `["amp.mcpServers"]`); `server` is the entry,
    /// with the string `{os_mcp}` standing for where os-mcp is.
    Json {
        file: String,
        at: Vec<String>,
        server: Value,
    },
}

/// A profile's path for a file in the home: relative, and never climbing out.
pub(crate) fn home_path(key: &str, file: &str) -> Result<String> {
    let p = Path::new(file);
    if file.is_empty() || p.is_absolute() || p.components().any(|c| c.as_os_str() == "..") {
        return Err(format!("{key} must be a path inside the home"));
    }
    Ok(file.to_owned())
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Level {
    Strict,
    Balanced,
    Full,
}

impl Level {
    pub fn parse(s: &str) -> Option<Level> {
        Some(match s {
            "strict" => Level::Strict,
            "balanced" => Level::Balanced,
            "full" => Level::Full,
            _ => return None,
        })
    }

    fn name(self) -> &'static str {
        match self {
            Level::Strict => "strict",
            Level::Balanced => "balanced",
            Level::Full => "full",
        }
    }
}

#[derive(Debug)]
pub struct Profile {
    pub name: String,
    /// Whether the agent gets its own dev container.
    pub dev_container: bool,
    /// The default level; a profile can't default to Full access.
    pub level: Level,
    pub command: Vec<String>,
    pub mcp: Mcp,
    pub hosts: Vec<String>,
    pub env: Vec<(String, String)>,
    pub limits: Limits,
    /// `task_limits`: actions, seconds, repeats, tokens and spend_usd, checked by capd.
    pub task_limits: serde_json::Map<String, Value>,
    /// Where the agent keeps its light or dark theme (M6).
    pub theme: Option<theme::ThemeSetting>,
    /// Where the agent reads the Wixzel guide (Part 2 item 4).
    pub guide: Option<guide::Guide>,
    /// How the agent keeps accounts apart (M4).
    pub accounts: Option<accounts::Accounts>,
}

impl Profile {
    /// Parses a profile. Limits can't go above the strictest sane maximum,
    /// whatever the file says.
    pub fn parse(text: &str) -> Result<Profile> {
        let v: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let strings = |key: &str| -> Result<Vec<String>> {
            match &v[key] {
                Value::Null => Ok(Vec::new()),
                Value::Array(a) => a
                    .iter()
                    .map(|s| {
                        s.as_str()
                            .map(str::to_owned)
                            .ok_or(format!("{key}: not a string"))
                    })
                    .collect(),
                _ => Err(format!("{key}: not a list")),
            }
        };
        let limit = |key: &str, max: u64| -> Result<u64> {
            let n = v["limits"][key]
                .as_u64()
                .ok_or(format!("limits.{key} is missing"))?;
            if n == 0 || n > max {
                return Err(format!("limits.{key} must be 1 to {max}"));
            }
            Ok(n)
        };
        let env = match &v["env"] {
            Value::Null => Vec::new(),
            Value::Object(m) => m
                .iter()
                .map(|(k, v)| {
                    v.as_str()
                        .map(|v| (k.clone(), v.to_owned()))
                        .ok_or(format!("env.{k}: not a string"))
                })
                .collect::<Result<_>>()?,
            _ => return Err("env: not an object".into()),
        };
        let mcp = match v["mcp"]["kind"].as_str() {
            None => Mcp::None,
            Some("flag") => Mcp::Flag(
                v["mcp"]["args"]
                    .as_array()
                    .ok_or("mcp.args is missing")?
                    .iter()
                    .map(|a| {
                        a.as_str()
                            .map(str::to_owned)
                            .ok_or("mcp.args: not a string")
                    })
                    .collect::<std::result::Result<_, _>>()?,
            ),
            Some("toml") => {
                let file = v["mcp"]["file"].as_str().ok_or("mcp.file is missing")?;
                Mcp::Toml(home_path("mcp.file", file)?)
            }
            Some("json") => {
                let file = v["mcp"]["file"].as_str().ok_or("mcp.file is missing")?;
                let at = v["mcp"]["at"]
                    .as_array()
                    .ok_or("mcp.at is missing")?
                    .iter()
                    .map(|k| {
                        k.as_str()
                            .filter(|k| !k.is_empty())
                            .map(str::to_owned)
                            .ok_or("mcp.at: not a key")
                    })
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                if at.is_empty() {
                    return Err("mcp.at is empty".into());
                }
                let server = &v["mcp"]["server"];
                if !server.is_object() {
                    return Err("mcp.server: not an object".into());
                }
                Mcp::Json {
                    file: home_path("mcp.file", file)?,
                    at,
                    server: server.clone(),
                }
            }
            Some(k) => return Err(format!("mcp.kind {k:?} isn't flag, toml or json")),
        };
        let level = match v["level"].as_str() {
            None => Level::Balanced,
            Some("strict") => Level::Strict,
            Some("balanced") => Level::Balanced,
            Some(l) => return Err(format!("level {l:?}: a profile may say strict or balanced")),
        };
        let task_limits = match &v["task_limits"] {
            Value::Null => serde_json::Map::new(),
            Value::Object(m) => m.clone(),
            _ => return Err("task_limits: not an object".into()),
        };
        Ok(Profile {
            task_limits,
            theme: theme::ThemeSetting::parse(&v["theme"])?,
            guide: guide::Guide::parse(&v["guide"])?,
            accounts: accounts::Accounts::parse(&v["accounts"])?,
            name: v["name"].as_str().ok_or("name is missing")?.to_owned(),
            dev_container: v["dev_container"].as_bool().unwrap_or(false),
            level,
            command: strings("command")?,
            mcp,
            hosts: strings("hosts")?,
            env,
            limits: Limits {
                memory_mb: limit("memory_mb", 65536)?,
                cpu_percent: limit("cpu_percent", 6400)?,
                tasks: limit("tasks", 8192)?,
            },
        })
    }

    fn strict(name: &str) -> Profile {
        Profile {
            name: name.to_owned(),
            dev_container: false,
            level: Level::Strict,
            command: Vec::new(),
            mcp: Mcp::None,
            hosts: Vec::new(),
            env: Vec::new(),
            limits: STRICT_LIMITS,
            task_limits: serde_json::Map::new(),
            theme: None,
            guide: None,
            accounts: None,
        }
    }
}

fn load_profile(dirs: &[PathBuf], agent: &str) -> Result<Option<Profile>> {
    // capd checks agent names too; this keeps them out of paths here.
    if !capd::identity::valid_agent_name(agent) {
        return Err(format!(
            "{agent:?} isn't an agent name (1 to 32 of a-z, 0-9 and -, starting with a letter)"
        ));
    }
    for dir in dirs {
        let path = dir.join(format!("{agent}.json"));
        if let Ok(text) = std::fs::read_to_string(&path) {
            let p = Profile::parse(&text).map_err(|e| format!("{}: {e}", path.display()))?;
            if p.name != agent {
                return Err(format!("{}: its name is {:?}", path.display(), p.name));
            }
            return Ok(Some(p));
        }
    }
    Ok(None)
}

/// The scope that caps the agent, as `systemd-run` arguments.
pub fn scope_args(agent: &str, task: &str, project: &Path, l: Limits) -> Vec<String> {
    vec![
        "systemd-run".into(),
        "--user".into(),
        "--scope".into(),
        "--quiet".into(),
        "--collect".into(),
        format!("--unit={}", unit_name(agent, task)),
        format!("--description=wx: {agent} in {}", project.display()),
        "-p".into(),
        format!("MemoryMax={}M", l.memory_mb),
        "-p".into(),
        "MemorySwapMax=0".into(),
        "-p".into(),
        format!("CPUQuota={}%", l.cpu_percent),
        "-p".into(),
        format!("TasksMax={}", l.tasks),
        "--".into(),
    ]
}

pub fn unit_name(agent: &str, task: &str) -> String {
    format!("wx-agent-{agent}-{}", &task[..task.len().min(16)])
}

fn home() -> Result<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| "HOME isn't set".into())
}

fn run(args: &[String]) -> Result<i32> {
    let mut capd_socket = default_socket();
    let mut profile_dirs = vec![PathBuf::from(PROFILES)];
    let mut read_only = Vec::new();
    let mut allow = Vec::new();
    let mut log = None;
    let mut caps = true;
    let mut trust = false;
    let mut net_wait: u64 = 10_000;
    let mut os_mcp = None;
    let mut dev_container = false;
    let mut max_actions: Option<u64> = None;
    let mut max_seconds: Option<u64> = None;
    let mut max_tokens: Option<u64> = None;
    let mut max_spend: Option<f64> = None;
    let mut models_socket = default_models_socket();
    let mut plan_only = false;
    let mut events = false;
    let mut request_text: Option<String> = None;
    let mut orchestrator_bin: Option<PathBuf> = None;
    let mut account: Option<String> = None;
    let mut signing_in = false;
    let mut positional = Vec::new();
    let mut command = Vec::new();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut value = || {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{arg} needs a value"))
        };
        match arg.as_str() {
            "--capd" => capd_socket = value()?.into(),
            "--profiles" => profile_dirs.insert(0, value()?.into()),
            "--ro" => read_only.push(PathBuf::from(value()?)),
            "--allow" => allow.push(value()?),
            "--log" => log = Some(PathBuf::from(value()?)),
            "--no-caps" => caps = false,
            "--trust" => trust = true,
            "--dev-container" => dev_container = true,
            "--os-mcp" => os_mcp = Some(PathBuf::from(value()?)),
            "--max-actions" => {
                max_actions = Some(
                    value()?
                        .parse()
                        .map_err(|_| "--max-actions takes a number")?,
                )
            }
            "--max-seconds" => {
                max_seconds = Some(
                    value()?
                        .parse()
                        .map_err(|_| "--max-seconds takes seconds")?,
                )
            }
            "--max-tokens" => {
                max_tokens = Some(
                    value()?
                        .parse()
                        .map_err(|_| "--max-tokens takes a number")?,
                )
            }
            "--max-spend" => {
                max_spend = Some(
                    value()?
                        .parse()
                        .map_err(|_| "--max-spend takes dollars, like 2.50")?,
                )
            }
            "--models" => models_socket = value()?.into(),
            // `wx do`'s own: a task that acts only through plans.
            "--plan-only" => plan_only = true,
            // The ask bar's interface: plans as JSON events, answers on stdin.
            "--events" => events = true,
            "--request" => request_text = Some(value()?.to_string()),
            "--orchestrator" => orchestrator_bin = Some(value()?.into()),
            // `wx agent account ID sign-in NAME`'s: that account, and a
            // private browser window for its sign-in page.
            "--account" => account = Some(value()?),
            "--sign-in" => signing_in = true,
            "--net-wait" => {
                net_wait = value()?
                    .parse()
                    .map_err(|_| "--net-wait takes milliseconds")?
            }
            "--" => {
                command = it.by_ref().cloned().collect();
                break;
            }
            a if a.starts_with('-') => return Err(USAGE.into()),
            a => positional.push(a.to_owned()),
        }
    }
    let (agent, project) = match positional.as_slice() {
        [agent] => (
            agent.clone(),
            std::env::current_dir().map_err(|e| e.to_string())?,
        ),
        [agent, project] => (agent.clone(), PathBuf::from(project)),
        _ => return Err(USAGE.into()),
    };
    let mut profile = match load_profile(&profile_dirs, &agent)? {
        Some(p) => p,
        None if !command.is_empty() => Profile::strict(&agent),
        None => return Err(format!("no profile for {agent}; give the command after --")),
    };
    if command.is_empty() {
        command = profile.command.clone();
    }
    if command.is_empty() {
        return Err(format!("{agent}'s profile has no command"));
    }

    let home = home()?;
    let layers = home.join(wx_sandbox::LAYERS);
    std::fs::create_dir_all(&layers).map_err(|e| format!("{}: {e}", layers.display()))?;
    let log = log.unwrap_or_else(|| layers.join("activity.jsonl"));

    let project = project
        .canonicalize()
        .map_err(|e| format!("project {}: {e}", project.display()))?;
    let settings = settings_dir(&home);
    trust_project(&settings, &agent, &project, trust)?;
    let level = level_for(&settings, &agent, &project).unwrap_or(profile.level);
    let mut hosts: Vec<String> = profile.hosts.iter().cloned().chain(allow).collect();
    match level {
        Level::Strict => {}
        Level::Balanced => hosts.extend(balanced_hosts(&settings, &profile_dirs)),
        Level::Full => {
            eprintln!(
                "wx: {agent} has FULL ACCESS to the network here; every connection is logged"
            );
            hosts.push("*".into());
        }
    }

    // The task lives as long as this connection.
    let mut launcher = Client::connect(&capd_socket)
        .map_err(|e| format!("can't reach capd at {}: {e}", capd_socket.display()))?;
    let project_text = project.display().to_string();
    let mut limits = profile.task_limits.clone();
    if let Some(n) = max_actions {
        limits.insert("actions".into(), n.into());
    }
    if let Some(n) = max_seconds {
        limits.insert("seconds".into(), n.into());
    }
    if let Some(n) = max_tokens {
        limits.insert("tokens".into(), n.into());
    }
    if let Some(usd) = max_spend {
        limits.insert("spend_usd".into(), usd.into());
    }
    let started = launcher
        .request(
            "agent.start",
            json!({ "agent": agent, "project": project_text, "limits": limits,
                    "plan_only": plan_only, "request": request_text }),
            &[],
        )
        .map_err(|e| format!("capd refused to start {agent}: {e}"))?;
    let task = started["task"]
        .as_str()
        .ok_or("capd sent no task")?
        .to_owned();
    let socket = started["socket"].as_str().ok_or("capd sent no socket")?;

    let mut config = Config {
        agent: agent.clone(),
        home: home.clone(),
        home_layer: Some(layers.join("agents").join(&agent)),
        project,
        read_only,
        allow: hosts,
        log: Some(log),
        capd: Some(socket.into()),
        extra_env: profile.env.clone(),
        ..Config::default()
    }
    .check()?;
    config.extra_env.push(("WX_TASK".into(), task.clone()));
    // The account in use, if the user keeps more than one (M4): its folder
    // in place of the agent's own, for this session.
    if let Some(var) = accounts::apply(&home, &agent, account.as_deref(), &mut profile)? {
        config.extra_env.push(var);
    }
    // Signing in to an account (M4): its page opens in a private browser
    // window, and comes back to the agent's sign-in command (sign_in.rs).
    let signer = match signing_in {
        true => Some(sign_in::Server::start(profile.hosts.clone())?),
        false => None,
    };
    config.sign_in = signer.as_ref().map(|s| s.socket.clone());
    if let Some(bin) = orchestrator_bin {
        config.binds.push((bin, INSIDE_ORCHESTRATOR.into()));
    }
    // The model service's socket for this task, open as long as `models` is.
    // The same token and spend limits for the model service, which refuses
    // past them; capd stops the task when it reports passing them.
    let model_limits: serde_json::Map<String, Value> = limits
        .iter()
        .filter(|(k, _)| matches!(k.as_str(), "tokens" | "spend_usd"))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let models = open_models(&models_socket, &agent, &task, model_limits);
    if let Some((_, socket)) = &models {
        config.models = Some(socket.clone());
    }
    config.exec_label = wx_sandbox::agent_label();
    let label = config.exec_label.as_ref().map(|_| "user_home_t");
    if dev_container || profile.dev_container {
        // Where bases live can be moved (tests share one); they're copies
        // of the host's system folders, nothing private.
        let bases = std::env::var_os("WX_CONTAINER_BASES")
            .map(PathBuf::from)
            .unwrap_or_else(|| layers.join("base"));
        let base = wx_sandbox::container::prepare_base(&bases, label)?;
        let c = wx_sandbox::container::DevContainer {
            base,
            dir: wx_sandbox::container::container_dir(&layers, &agent, &config.project),
        };
        c.prepare(&config.project, label)?;
        config.dev_container = Some(c);
    }
    if config.exec_label.is_some()
        && let Some(layer) = &config.home_layer
    {
        // Layers sit in Wixzel's own folder, which agents can't read; the
        // agent's own layer is ordinary home content to it.
        for dir in [layer.clone(), layer.join("home"), layer.join("work")] {
            wx_sandbox::set_label(&dir, "user_home_t")
                .map_err(|e| format!("can't label {}: {e}", dir.display()))?;
        }
    }
    if config.exec_label.is_none() && Path::new("/sys/fs/selinux/enforce").exists() {
        eprintln!(
            "wx: the wixzel_agent SELinux module isn't loaded; {agent} runs without that wall"
        );
    }

    // os-mcp, and the agent told where it is.
    let run_dir = layers.join("run").join(&task);
    let _cleanup = RemoveOnDrop(run_dir.clone());
    // A sign-in runs only the agent's sign-in command: no Wixzel tools.
    let os_mcp = if signer.is_some() {
        None
    } else {
        find_os_mcp(os_mcp)
    };
    let command = match os_mcp {
        Some(bin) => {
            config.binds.push((bin, INSIDE_OS_MCP.into()));
            match &profile.mcp {
                Mcp::None => command,
                Mcp::Flag(args) => {
                    std::fs::create_dir_all(&run_dir)
                        .map_err(|e| format!("{}: {e}", run_dir.display()))?;
                    let file = run_dir.join("mcp.json");
                    let mcp = json!({ "mcpServers": { "wixzel": {
                        "type": "stdio", "command": INSIDE_OS_MCP, "args": [] } } });
                    std::fs::write(&file, mcp.to_string())
                        .map_err(|e| format!("{}: {e}", file.display()))?;
                    // It's in Wixzel's own folder, which agents can't read;
                    // this one file is for the agent.
                    if config.exec_label.is_some() {
                        wx_sandbox::set_label(&file, "user_home_t")
                            .map_err(|e| format!("can't label {}: {e}", file.display()))?;
                    }
                    config.binds.push((file, INSIDE_MCP_CONFIG.into()));
                    with_mcp_args(&command, &profile.command, args)
                }
                Mcp::Toml(file) => {
                    let layer = config.home_layer.clone().ok_or("no home layer")?;
                    write_toml_entry(&config.home, &layer.join("home"), file)?;
                    command
                }
                Mcp::Json { file, at, server } => {
                    let layer = config.home_layer.clone().ok_or("no home layer")?;
                    if let Err(why) =
                        write_json_entry(&config.home, &layer.join("home"), file, at, server)
                    {
                        eprintln!("wx: {why}; {agent} runs without Wixzel's tools");
                    }
                    command
                }
            }
        }
        None => {
            if signer.is_none() {
                eprintln!("wx: os-mcp isn't installed; {agent} won't get Wixzel's tools");
            }
            command
        }
    };
    // The Wixzel guide, where the agent reads its instructions (item 4).
    if let (Some(g), Some(layer)) = (&profile.guide, &config.home_layer)
        && let Err(e) = guide::apply(&config.home, &layer.join("home"), g)
    {
        eprintln!("wx: {agent}'s Wixzel guide: {e}");
    }
    // The agent in Wixzel's light or dark (M6).
    if let (Some(t), Some(layer)) = (&profile.theme, &config.home_layer) {
        let dark = theme::dark_now(&config.home);
        if let Err(e) = theme::apply(&config.home, &layer.join("home"), t, dark) {
            eprintln!("wx: {agent}'s theme: {e}");
        }
    }
    if caps {
        if !user_manager() {
            return Err(
                "no systemd user manager to cap the agent; use --no-caps to run \
                        without memory, CPU and process limits"
                    .into(),
            );
        }
        config.wrapper = scope_args(&agent, &task, &config.project, profile.limits);
    } else {
        eprintln!("wx: warning: {agent} runs without memory, CPU and process limits");
    }
    let ask = asker(capd_socket.clone(), task.clone(), net_wait);
    let unit = caps.then(|| unit_name(&agent, &task));
    let stopped = watch(capd_socket.clone(), task.clone(), unit);
    if plan_only {
        approve_plans(capd_socket.clone(), task.clone(), events);
    }
    let reached = reporter(capd_socket.clone(), task.clone());
    let code = wx_sandbox::run_with(&config, &command, Some(ask), Some(reached));
    drop(models);
    drop(launcher);
    match stopped.lock().unwrap_or_else(|p| p.into_inner()).take() {
        // capd stopped the task: say why, with timeout(1)'s exit code.
        Some(reason) => {
            eprintln!("wx: {agent} was stopped: {reason}");
            Ok(124)
        }
        None => code,
    }
}

/// The guardrails' side of the launcher: asks capd how the task is doing
/// twice a second, and kills the agent when capd has stopped the task (its
/// action or time limit, or the user's answer to a pause). capd decides;
/// this carries it out, like `wx stop`. Returns where the reason lands.
fn watch(
    capd: PathBuf,
    task: String,
    unit: Option<String>,
) -> Arc<std::sync::Mutex<Option<String>>> {
    let stopped = Arc::new(std::sync::Mutex::new(None));
    let out = Arc::clone(&stopped);
    std::thread::spawn(move || {
        let mut client = None;
        loop {
            std::thread::sleep(std::time::Duration::from_millis(500));
            if client.is_none() {
                client = Client::connect(&capd).ok();
            }
            let Some(c) = client.as_mut() else { continue };
            let status = match c.request("task.status", json!({ "task": task }), &[]) {
                Ok(s) => s,
                // The task is over (or capd is gone): nothing to watch.
                Err(e) if e.code == capd::rpc::INVALID_PARAMS => return,
                Err(_) => {
                    client = None;
                    continue;
                }
            };
            if status["state"] != "stopped" {
                continue;
            }
            let reason = status["reason"].as_str().unwrap_or("its limit").to_owned();
            *out.lock().unwrap_or_else(|p| p.into_inner()) = Some(shown(&reason));
            kill_sandbox(unit.as_deref());
            return;
        }
    });
    stopped
}

/// Kills the running sandbox: its cgroup when it has a scope, and wx's own
/// children (bubblewrap, whose death takes the agent's PID namespace with it).
fn kill_sandbox(unit: Option<&str>) {
    if let Some(unit) = unit {
        let scope = format!("{unit}.scope");
        if let Some(cg) = unit_props(&scope)
            .ok()
            .and_then(|mut p| p.remove("ControlGroup"))
            .filter(|c| !c.is_empty())
        {
            let dir = Path::new("/sys/fs/cgroup").join(cg.trim_start_matches('/'));
            let _ = std::fs::write(dir.join("cgroup.freeze"), "1");
            let _ = std::fs::write(dir.join("cgroup.kill"), "1");
        }
    }
    let me = std::process::id();
    let tasks = std::fs::read_dir(format!("/proc/{me}/task"))
        .into_iter()
        .flatten()
        .flatten();
    for t in tasks {
        let children = std::fs::read_to_string(t.path().join("children")).unwrap_or_default();
        for pid in children
            .split_whitespace()
            .filter_map(|p| p.parse::<i32>().ok())
        {
            if let Some(pid) = rustix::process::Pid::from_raw(pid) {
                let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
            }
        }
    }
}

/// Where the AI model service listens (crates/wx-model).
fn default_models_socket() -> PathBuf {
    if let Some(p) = std::env::var_os("WX_MODEL_SOCKET") {
        return PathBuf::from(p);
    }
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/run/user").join(home_uid()));
    runtime.join("wixzel").join("models.sock")
}

fn home_uid() -> String {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata("/proc/self").map_or_else(|_| "0".into(), |m| m.uid().to_string())
}

/// Asks the model service for the task's socket. The task's socket lasts as
/// long as the returned connection. Without the service the agent runs
/// anyway, and `127.0.0.1:11434` doesn't answer.
fn open_models(
    socket: &Path,
    agent: &str,
    task: &str,
    limits: serde_json::Map<String, Value>,
) -> Option<(Client, PathBuf)> {
    let mut c = match Client::connect(socket) {
        Ok(c) => c,
        Err(_) => {
            eprintln!("wx: the AI model service isn't running; {agent} gets no local models");
            return None;
        }
    };
    let params = json!({ "agent": agent, "task": task, "limits": limits });
    match c.request("model.open", params, &[]) {
        Ok(v) => v["socket"].as_str().map(|s| (c, PathBuf::from(s))),
        Err(e) => {
            eprintln!(
                "wx: the AI model service refused {agent}'s task: {}",
                e.message
            );
            None
        }
    }
}

/// The egress filter's question to `capd` about a host not on the profile.
fn asker(capd: PathBuf, task: String, wait_ms: u64) -> wx_sandbox::egress::Ask {
    Arc::new(move |host: &str| {
        let mut c = Client::connect(&capd).map_err(|e| format!("capd is unreachable: {e}"))?;
        let r = c
            .request(
                "net.decide",
                json!({ "task": task, "host": host, "wait_ms": wait_ms }),
                &[],
            )
            .map_err(|e| format!("capd refused: {e}"))?;
        match r["decision"].as_str() {
            Some("allow") => Ok(()),
            Some("deny") => Err(format!("the user denied {host}.")),
            _ => Err(format!(
                "{host} needs the user's OK. Ask the user to run `wx allow {}`, or request \
                 access through os-mcp.",
                r["id"]
            )),
        }
    })
}

/// Tells `capd` each host the task first reached, for the timeline
/// (m3-timeline.md §10). Best effort: an answer or a failure changes nothing.
fn reporter(capd: PathBuf, task: String) -> wx_sandbox::egress::Reached {
    Arc::new(move |host: &str| {
        if let Ok(mut c) = Client::connect(&capd) {
            let _ = c.request("net.reached", json!({ "task": task, "host": host }), &[]);
        }
    })
}

/// Agents work only in projects the user has trusted them with. The list is
/// inside Wixzel's own folder, which no sandbox can see.
fn trust_project(settings: &Path, agent: &str, project: &Path, yes: bool) -> Result<()> {
    let file = settings.join("trusted");
    let line = format!("{agent}\t{}", project.display());
    let known = std::fs::read_to_string(&file).unwrap_or_default();
    let everyone = format!("*\t{}", project.display());
    if known.lines().any(|l| l == line || l == everyone) {
        return Ok(());
    }
    if !yes {
        let stdin = std::io::stdin();
        if !stdin.is_terminal() {
            return Err(format!(
                "{agent} isn't trusted in {} yet; run wx in a terminal to answer, or pass --trust",
                project.display()
            ));
        }
        eprint!(
            "Let {agent} work in {}? It can change any file there. [y/N] ",
            project.display()
        );
        let _ = std::io::stderr().flush();
        let mut answer = String::new();
        let _ = stdin.lock().read_line(&mut answer);
        if !matches!(answer.trim(), "y" | "Y" | "yes") {
            return Err("not trusted; nothing was started".into());
        }
    }
    edit_lines(&file, |lines| lines.push(line.clone()))
}

/// Wixzel's settings: protected, so no sandbox can see or change them.
fn settings_dir(home: &Path) -> PathBuf {
    home.join(".config/wixzel")
}

/// Rewrites a settings file line by line.
fn edit_lines(file: &Path, edit: impl FnOnce(&mut Vec<String>)) -> Result<()> {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    edit(&mut lines);
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let mut out = lines.join("\n");
    out.push('\n');
    let tmp = file.with_extension("tmp");
    std::fs::write(&tmp, out)
        .and_then(|()| std::fs::rename(&tmp, file))
        .map_err(|e| format!("{}: {e}", file.display()))
}

/// The level set for this agent in this project, else for the agent.
fn level_for(settings: &Path, agent: &str, project: &Path) -> Option<Level> {
    let text = std::fs::read_to_string(settings.join("levels")).ok()?;
    let project = project.display().to_string();
    let mut general = None;
    for l in text.lines() {
        let mut f = l.split('\t');
        let (Some(a), Some(p), Some(level)) = (f.next(), f.next(), f.next()) else {
            continue;
        };
        if a != agent {
            continue;
        }
        if p == project {
            return Level::parse(level);
        }
        if p == "*" {
            general = Level::parse(level);
        }
    }
    general
}

/// The developer host list: the user's own copy, else the shipped one.
fn balanced_hosts(settings: &Path, profile_dirs: &[PathBuf]) -> Vec<String> {
    let mut files = vec![settings.join("balanced.hosts")];
    files.extend(profile_dirs.iter().map(|d| d.join("levels/balanced.hosts")));
    let Some(text) = files.iter().find_map(|f| std::fs::read_to_string(f).ok()) else {
        return Vec::new();
    };
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_owned)
        .collect()
}

fn reset(args: &[String]) -> Result<i32> {
    use wx_sandbox::container::{container_dir, remove_tree};
    let layers = home()?.join(wx_sandbox::LAYERS);
    let (agent, target) = match args {
        [a] => (a, None),
        [a, p] => (a, Some(PathBuf::from(canonical(p)?))),
        _ => return Err("usage: wx reset AGENT [PROJECT]".into()),
    };
    if !capd::identity::valid_agent_name(agent) {
        return Err(format!("{agent:?} isn't an agent name"));
    }
    let (path, what) = match &target {
        None => (
            layers.join("agents").join(agent),
            format!("{agent}'s home layer"),
        ),
        Some(p) => (
            container_dir(&layers, agent, p),
            format!("{agent}'s dev container for {}", p.display()),
        ),
    };
    if !path.exists() {
        println!("{what} doesn't exist");
        return Ok(0);
    }
    if !agent_units(&format!("wx-agent-{agent}-*"))
        .unwrap_or_default()
        .is_empty()
    {
        return Err(format!("{agent} is running; wx stop {agent} first"));
    }
    remove_tree(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    println!("removed {what}");
    Ok(0)
}

fn set_level(args: &[String]) -> Result<i32> {
    let (agent, project, level) = match args {
        [a, l] => (a, "*".to_owned(), l),
        [a, p, l] => (a, canonical(p)?, l),
        _ => return Err("usage: wx level AGENT [PROJECT] strict|balanced|full".into()),
    };
    let level = Level::parse(level).ok_or("the level is strict, balanced or full")?;
    if !capd::identity::valid_agent_name(agent) {
        return Err(format!("{agent:?} isn't an agent name"));
    }
    let file = settings_dir(&home()?).join("levels");
    let key = format!("{agent}\t{project}\t");
    edit_lines(&file, |lines| {
        lines.retain(|l| !l.starts_with(&key));
        lines.push(format!("{key}{}", level.name()));
    })?;
    let place = if project == "*" {
        "everywhere".to_owned()
    } else {
        format!("in {project}")
    };
    println!("{agent} is {} {place}", level.name());
    Ok(0)
}

fn canonical(p: &str) -> Result<String> {
    Path::new(p)
        .canonicalize()
        .map(|p| p.display().to_string())
        .map_err(|e| format!("{p}: {e}"))
}

fn trust_cmd(args: &[String], trust: bool) -> Result<i32> {
    let usage = || {
        format!(
            "usage: wx {}trust PROJECT [--agent NAME]",
            if trust { "" } else { "un" }
        )
    };
    let (project, agent) = match args {
        [p] => (p, "*".to_owned()),
        [p, flag, a] if flag == "--agent" && capd::identity::valid_agent_name(a) => (p, a.clone()),
        _ => return Err(usage()),
    };
    let project = canonical(project)?;
    let line = format!("{agent}\t{project}");
    edit_lines(&settings_dir(&home()?).join("trusted"), |lines| {
        lines.retain(|l| *l != line);
        if trust {
            lines.push(line.clone());
        }
    })?;
    let who = if agent == "*" {
        "every agent".to_owned()
    } else {
        agent
    };
    println!(
        "{} {who} in {project}",
        if trust { "trusted" } else { "untrusted" }
    );
    Ok(0)
}

fn capd_client() -> Result<Client> {
    let socket = std::env::var_os("WX_CAPD")
        .map(PathBuf::from)
        .unwrap_or_else(default_socket);
    Client::connect(&socket).map_err(|e| format!("can't reach capd at {}: {e}", socket.display()))
}

fn requests(args: &[String]) -> Result<i32> {
    if !args.is_empty() {
        return Err("usage: wx requests".into());
    }
    let r = capd_client()?
        .request("net.requests", json!({}), &[])
        .map_err(|e| e.to_string())?;
    let list = r["requests"].as_array().cloned().unwrap_or_default();
    if list.is_empty() {
        println!("no requests waiting");
    }
    for q in list {
        if q["kind"] == "pause" {
            println!(
                "{:>4}  {} is paused: {}",
                q["id"],
                q["agent"].as_str().unwrap_or("?"),
                shown(q["detail"]["reason"].as_str().unwrap_or(""))
            );
            println!(
                "      `wx allow {0}` resumes it; `wx deny {0}` stops it",
                q["id"]
            );
            continue;
        }
        if q["kind"] == "plan" {
            for (n, line) in plan_lines(&q).iter().enumerate() {
                let id = if n == 0 {
                    q["id"].to_string()
                } else {
                    String::new()
                };
                println!("{id:>4}  {line}");
            }
            println!(
                "      `wx allow {0}` runs it once; `wx deny {0}` refuses it",
                q["id"]
            );
            continue;
        }
        let target = shown(q["host"].as_str().unwrap_or("?"));
        let what = match q["kind"].as_str().unwrap_or("net") {
            "call" => format!(
                "wants to call {target} with {}",
                shown(&q["detail"]["input"].to_string())
            ),
            "sink" => format!(
                "wants to call {} with {}\n      ! {}",
                shown(q["detail"]["capability"].as_str().unwrap_or("?")),
                shown(&q["detail"]["sinks"].to_string()),
                shown(q["detail"]["why"].as_str().unwrap_or(""))
            ),
            "suggest" => format!("suggests you run: {target}"),
            "tool" => {
                let (id, folder) = match target.split_once('@') {
                    Some((id, folder)) => (id, Some(folder)),
                    None => (target.as_str(), None),
                };
                let tool = match q["name"].as_str() {
                    Some(name) => format!("\"{}\"", shown(name)),
                    None => id.to_owned(),
                };
                match folder {
                    Some(folder) => format!("wants to use {tool} in your {folder} folder"),
                    None => format!("wants to use {tool}"),
                }
            }
            _ => format!("wants {target}"),
        };
        println!(
            "{:>4}  {:<16} {what}",
            q["id"],
            q["agent"].as_str().unwrap_or("?")
        );
        if let Some(reason) = q["detail"]["reason"].as_str().filter(|r| !r.is_empty()) {
            println!("      because: {}", shown(reason));
        }
    }
    Ok(0)
}

/// A plan waiting for the user, one line per step.
fn plan_lines(q: &Value) -> Vec<String> {
    let mut lines = vec![format!(
        "{} wants to run a plan ({}):",
        q["agent"].as_str().unwrap_or("?"),
        q["detail"]["effect_class"].as_str().unwrap_or("?")
    )];
    // Values that may come from untrusted content, first and marked.
    for f in q["detail"]["flags"].as_array().into_iter().flatten() {
        lines.push(format!(
            "  ! step {} {}: {} ({})",
            f["step"].as_u64().map_or(0, |n| n + 1),
            shown(f["sink"].as_str().unwrap_or("?")),
            shown(&f["value"].to_string()),
            shown(f["why"].as_str().unwrap_or("")),
        ));
    }
    let steps = q["detail"]["steps"].as_array().cloned().unwrap_or_default();
    for (n, s) in steps.iter().enumerate() {
        lines.push(format!(
            "  {}. {} {}",
            n + 1,
            shown(s["capability"].as_str().unwrap_or("?")),
            shown(&s["input"].to_string())
        ));
        // capd's own words for a repeated step (m2-orchestrator.md).
        if let Some(r) = s["repeats"].as_str() {
            lines.push(format!("     {}", shown(r)));
        }
    }
    lines
}

/// `wx do`'s side of approval: shows this task's plan when capd asks for
/// the user's yes, and asks in the terminal. The answer goes to capd on the
/// main socket, which the orchestrator can't reach.
///
/// With `events` (the ask bar, m2-orchestrator.md): the plan goes to stdout
/// as a JSON event and the answer comes on stdin, `allow N` or `deny N`.
fn approve_plans(capd: PathBuf, task: String, events: bool) {
    std::thread::spawn(move || {
        let mut seen = std::collections::BTreeSet::new();
        let mut client = None;
        loop {
            std::thread::sleep(std::time::Duration::from_millis(300));
            if client.is_none() {
                client = Client::connect(&capd).ok();
            }
            let Some(c) = client.as_mut() else { continue };
            let Ok(r) = c.request("net.requests", json!({}), &[]) else {
                client = None;
                continue;
            };
            let list = r["requests"].as_array().cloned().unwrap_or_default();
            for q in list {
                let Some(id) = q["id"].as_u64() else { continue };
                if q["kind"] != "plan" || q["task"] != task.as_str() || !seen.insert(id) {
                    continue;
                }
                if events {
                    emit(&plan_event(id, &q));
                    let mut line = String::new();
                    let allowed =
                        std::io::stdin().read_line(&mut line).is_ok() && answer_allows(&line, id);
                    let method = if allowed { "net.allow" } else { "net.deny" };
                    let sent = c
                        .request(method, json!({ "id": id, "scope": "once" }), &[])
                        .is_ok();
                    emit(&json!({ "event": "answered", "id": id, "allowed": allowed && sent }));
                    continue;
                }
                for line in plan_lines(&q) {
                    eprintln!("wx: {line}");
                }
                let tty = std::fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .open("/dev/tty");
                let Ok(mut tty) = tty else {
                    eprintln!("wx: answer with `wx allow {id}` or `wx deny {id}`");
                    continue;
                };
                let _ = write!(tty, "Run this plan? [y/N] ");
                let mut answer = String::new();
                let _ = std::io::BufReader::new(&tty).read_line(&mut answer);
                let allowed = matches!(answer.trim(), "y" | "Y" | "yes");
                let method = if allowed { "net.allow" } else { "net.deny" };
                let _ = c.request(method, json!({ "id": id, "scope": "once" }), &[]);
            }
        }
    });
}

/// The ask bar's view of a plan waiting for approval: its steps, effect
/// class and flagged values, as capd sent them.
fn plan_event(id: u64, q: &Value) -> Value {
    json!({
        "event": "plan",
        "id": id,
        "agent": q["agent"],
        "effect_class": q["detail"]["effect_class"],
        "steps": q["detail"]["steps"].as_array().cloned().unwrap_or_default(),
        "flags": q["detail"]["flags"].as_array().cloned().unwrap_or_default(),
    })
}

/// Only `allow N` for this plan's id allows; anything else denies.
fn answer_allows(line: &str, id: u64) -> bool {
    let mut words = line.split_whitespace();
    words.next() == Some("allow")
        && words.next().and_then(|n| n.parse().ok()) == Some(id)
        && words.next().is_none()
}

/// One event line on stdout, written whole so it can't interleave with the
/// orchestrator's own output mid-line.
fn emit(event: &Value) {
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(format!("{event}\n").as_bytes());
    let _ = out.flush();
}

/// `wx do`'s arguments: those passed on to `wx run`, the request, and the
/// orchestrator binary if one was named.
fn do_args(args: &[String]) -> Result<(Vec<String>, String, Option<PathBuf>)> {
    let mut run_args = Vec::new();
    let mut words = Vec::new();
    let mut given = None;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--capd" | "--models" => {
                run_args.push(arg.clone());
                run_args.push(it.next().ok_or(format!("{arg} needs a value"))?.clone());
            }
            "--orchestrator" => {
                given = Some(PathBuf::from(
                    it.next().ok_or("--orchestrator needs a value")?,
                ));
            }
            "--no-caps" | "--events" => run_args.push(arg.clone()),
            // The rest is the request as given, as `wx voice` passes it.
            "--" => {
                words.extend(it.by_ref().cloned());
                break;
            }
            a if a.starts_with('-') => return Err(USAGE.into()),
            a => words.push(a.to_owned()),
        }
    }
    let request = words.join(" ");
    if request.trim().is_empty() {
        return Err("usage: wx do \"what you want done\"".into());
    }
    Ok((run_args, request, given))
}

/// Whether the model service answers at `socket`. Its socket is a
/// SEQPACKET one (wx-ipc), so the check connects the way clients do: a
/// stream socket is refused even while the service runs (the Pi,
/// 2026-11-29). The error names the path and the reason.
fn models_reachable(socket: &Path) -> Result<()> {
    Client::connect(socket).map(drop).map_err(|e| {
        format!(
            "the model service can't be reached at {} ({e}), so requests \
             can't be planned (systemctl --user start wixzel-model.service)",
            socket.display()
        )
    })
}

/// `wx do "…"`: the orchestrator, in its sandbox, with a plan-only task.
fn do_cmd(args: &[String]) -> Result<i32> {
    let (mut run_args, request, given) = do_args(args)?;
    let bin = match given {
        Some(p) => Some(p).filter(|p| p.is_file()),
        None => {
            let beside = std::env::current_exe()
                .ok()
                .map(|e| e.with_file_name("wx-orchestrator"));
            beside
                .into_iter()
                .chain([PathBuf::from("/usr/libexec/wixzel/wx-orchestrator")])
                .find(|p| p.is_file())
        }
    }
    .ok_or("wx-orchestrator isn't installed")?;
    // Planning needs the model service; say so plainly rather than let the
    // planner fail on a socket path inside its sandbox.
    if !run_args.iter().any(|a| a == "--models") {
        models_reachable(&default_models_socket())?;
    }
    // Its own empty folder to work in: plans act through capd, not files.
    // Not under the home layers (~/.local/share/wixzel), which the sandbox
    // refuses as a project because no agent may see them.
    let work = orchestrator_work(&home()?);
    std::fs::create_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;
    // The ask bar also gets an offered command as an event (ADR-0025).
    let events = run_args.iter().any(|a| a == "--events");
    run_args.extend([
        "--plan-only".into(),
        "--request".into(),
        request.clone(),
        "--orchestrator".into(),
        bin.display().to_string(),
        "--trust".into(),
        "orchestrator".into(),
        work.display().to_string(),
        "--".into(),
        INSIDE_ORCHESTRATOR.into(),
    ]);
    if events {
        run_args.push("--events".into());
    }
    run_args.push(request);
    run(&run_args)
}

/// The orchestrator's (empty) working folder. Not under
/// `~/.local/share/wixzel`, which the sandbox never shows an agent: it was
/// there, and `wx do` refused itself (found on the Raspberry Pi 5).
fn orchestrator_work(home: &Path) -> PathBuf {
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".cache"));
    cache.join("wixzel").join("orchestrator")
}

/// `wx voice …`: the voice engine (crates/voice), which `wx` doesn't link.
/// Intent mode comes back to this `wx` for `wx do`.
fn voice(args: &[String]) -> Result<i32> {
    use std::os::unix::process::CommandExt;
    let me = std::env::current_exe().map_err(|e| format!("can't find wx: {e}"))?;
    let bin = [
        me.with_file_name("wx-voice"),
        PathBuf::from("/usr/libexec/wixzel/wx-voice"),
    ]
    .into_iter()
    .find(|p| p.is_file())
    .ok_or("wx-voice isn't installed")?;
    let mut cmd = Command::new(&bin);
    if !args.iter().any(|a| a == "--wx") {
        cmd.arg("--wx").arg(&me);
    }
    let e = cmd.args(args).exec();
    Err(format!("couldn't run {}: {e}", bin.display()))
}

/// Agent-written text, made safe for a terminal: no control characters
/// (escape sequences could rewrite what the user sees), at most 300 chars.
fn shown(text: &str) -> String {
    let mut out: String = text
        .chars()
        .map(|c| if c.is_control() { '?' } else { c })
        .take(300)
        .collect();
    if text.chars().count() > 300 {
        out.push('…');
    }
    out
}

/// `call:CAPABILITY` names a capability; anything else is a host.
fn kind_target(target: &str) -> (&'static str, &str) {
    match target.strip_prefix("call:") {
        Some(capability) => ("call", capability),
        None => ("net", target),
    }
}

fn answer(args: &[String], allowed: bool) -> Result<i32> {
    let verb = if allowed { "allow" } else { "deny" };
    let usage = || {
        format!(
            "usage: wx {verb} N [--once|--task|--project|--always] | AGENT HOST|call:CAPABILITY [--project DIR]"
        )
    };
    let (method, params) = match args {
        [n, rest @ ..] if n.parse::<u64>().is_ok() && system_change(n).is_some() => {
            let request = system_change(n).expect("checked");
            let yes = match rest {
                [] => false,
                [flag] if flag == "--yes" => true,
                _ => {
                    return Err(format!(
                        "usage: wx {verb} {n} [--yes] (a system change is once only)"
                    ));
                }
            };
            return apply_system_change(&request, allowed, yes);
        }
        [n, rest @ ..] if n.parse::<u64>().is_ok() => {
            let scope = match rest {
                [] => "project",
                [s] => s
                    .strip_prefix("--")
                    .filter(|s| ["once", "task", "project", "always"].contains(s))
                    .ok_or_else(usage)?,
                _ => return Err(usage()),
            };
            let id: u64 = n.parse().map_err(|_| usage())?;
            (format!("net.{verb}"), json!({ "id": id, "scope": scope }))
        }
        [agent, target] => {
            let (kind, host) = kind_target(target);
            (
                "net.set".to_owned(),
                json!({ "kind": kind, "agent": agent, "host": host, "allowed": allowed }),
            )
        }
        [agent, target, flag, dir] if flag == "--project" => {
            let (kind, host) = kind_target(target);
            (
                "net.set".to_owned(),
                json!({ "kind": kind, "agent": agent, "host": host, "allowed": allowed,
                        "project": canonical(dir)? }),
            )
        }
        _ => return Err(usage()),
    };
    let r = capd_client()?
        .request(&method, params, &[])
        .map_err(|e| e.to_string())?;
    println!(
        "{} {} {}",
        if allowed { "allowed" } else { "denied" },
        r["agent"].as_str().unwrap_or("?"),
        shown(r["host"].as_str().unwrap_or("?"))
    );
    Ok(0)
}

/// Request `n`, if it's a system change the user applies (option A in
/// docs/milestones/m2-os-mcp.md).
fn system_change(n: &str) -> Option<Value> {
    let id: u64 = n.parse().ok()?;
    let r = capd_client()
        .ok()?
        .request("net.requests", json!({}), &[])
        .ok()?;
    r["requests"]
        .as_array()?
        .iter()
        .find(|q| q["id"] == id && q["detail"]["applied_by"] == "user")
        .cloned()
}

/// Shows the change, asks, runs `sudo wx-sys apply`, and tells capd what
/// happened; the agent's call gets the result.
fn apply_system_change(q: &Value, allowed: bool, yes: bool) -> Result<i32> {
    let id = q["id"].clone();
    let capability = q["host"].as_str().unwrap_or("");
    let input = &q["detail"]["input"];
    let deny = || {
        capd_client()?
            .request("net.deny", json!({ "id": id }), &[])
            .map_err(|e| e.to_string())
            .map(|_| ())
    };
    if !allowed {
        deny()?;
        println!("denied");
        return Ok(0);
    }
    let change = match wx_sys::parse(capability, input) {
        Ok(c) => c,
        Err(e) => {
            deny()?;
            println!("refused, never applied: {}", shown(&e));
            return Ok(1);
        }
    };
    println!(
        "{} asks to {}",
        q["agent"].as_str().unwrap_or("?"),
        wx_sys::describe(&change)
    );
    if !yes {
        if !std::io::stdin().is_terminal() {
            return Err("a system change needs your terminal to confirm (or --yes)".into());
        }
        print!("Apply this as root, with sudo? [y/N] ");
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        std::io::stdin()
            .read_line(&mut line)
            .map_err(|e| e.to_string())?;
        if !matches!(line.trim(), "y" | "Y" | "yes") {
            deny()?;
            println!("denied");
            return Ok(0);
        }
    }
    let request = json!({ "capability": capability, "input": input }).to_string();
    let out = sys_command(&["apply"], Some(&request))?;
    match out {
        Ok(result) => {
            capd_client()?
                .request("net.allow", json!({ "id": id, "result": result }), &[])
                .map_err(|e| e.to_string())?;
            match result["undo"].as_str() {
                Some(undo) => println!("applied; undo with `wx undo {undo}`"),
                None => println!("applied"),
            }
            Ok(0)
        }
        Err(e) => {
            deny()?;
            println!("failed, the agent is told no: {e}");
            Ok(1)
        }
    }
}

/// What `wx undo` can put back: files agents deleted or overwrote through
/// capd. (System file changes are listed when they're applied.)
fn undo_list() -> Result<i32> {
    let r = capd_client()?
        .request("undo.list", json!({}), &[])
        .map_err(|e| e.to_string())?;
    let list: Vec<&Value> = r["snapshots"]
        .as_array()
        .map(|l| l.iter().filter(|s| s["restored"].is_null()).collect())
        .unwrap_or_default();
    if list.is_empty() {
        println!("nothing to put back");
    }
    for s in list {
        let what = match s["capability"].as_str() {
            Some("fs.delete") => "deleted",
            Some("undo.restore") => "replaced by an undo:",
            _ => "overwrote",
        };
        let who = s["by"]
            .as_str()
            .and_then(|b| b.strip_prefix("agent/"))
            .unwrap_or("you");
        println!(
            "{}  {}  {who} {what} {}",
            s["id"].as_str().unwrap_or("?"),
            when(s["ts"].as_u64().unwrap_or(0)),
            shown(s["path"].as_str().unwrap_or("?"))
        );
    }
    Ok(0)
}

fn file_undo(id: &str, as_json: bool) -> Result<i32> {
    let r = capd_client()?
        .request("undo.restore", json!({ "id": id }), &[])
        .map_err(|e| e.message)?;
    if as_json {
        println!("{}", json!({ "path": r["path"], "kept": r["kept"] }));
        return Ok(0);
    }
    println!("put back {}", shown(r["path"].as_str().unwrap_or("?")));
    if let Some(kept) = r["kept"].as_str() {
        println!("what was there is kept: `wx undo {kept}` brings it back");
    }
    Ok(0)
}

/// `YYYY-MM-DD HH:MM UTC` for a Unix time.
fn when(ts: u64) -> String {
    let days = (ts / 86_400) as i64;
    let secs = ts % 86_400;
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02} UTC",
        secs / 3600,
        (secs / 60) % 60
    )
}

/// One audit entry in plain words, or None for what isn't an agent's doing.
pub fn describe(e: &Value) -> Option<(String, String)> {
    let subject = e["subject"].as_str().unwrap_or("");
    let method = e["capability"].as_str().unwrap_or("");
    let input = &e["input"];
    let outcome = e["outcome"].as_str().unwrap_or("");
    let reason = shown(e["reason"].as_str().unwrap_or(""));
    let named = input["agent"].as_str();
    let agent = subject
        .strip_prefix("agent/")
        .or(named)
        .unwrap_or("you")
        .to_owned();
    let text = match method {
        "agent.start" => format!(
            "{agent} started in {}",
            shown(input["project"].as_str().unwrap_or("?"))
        ),
        "agent.end" => format!("{agent}'s task ended"),
        "task.paused" => format!("{agent} was paused: {reason}"),
        "task.resumed" => format!("you resumed {agent}"),
        "task.stopped" => format!("{agent} was stopped: {reason}"),
        "undo.restore" => format!(
            "you put back {}",
            shown(input["path"].as_str().unwrap_or("?"))
        ),
        "net.allow" | "net.deny" => {
            let verb = if method == "net.allow" {
                "allowed"
            } else {
                "refused"
            };
            format!(
                "you {verb} {agent} {}",
                shown(input["host"].as_str().unwrap_or("?"))
            )
        }
        "os.permission.request" => format!(
            "{agent} asked for {} ({outcome})",
            shown(input["target"].as_str().unwrap_or("?"))
        ),
        "os.command.suggest" => format!(
            "{agent} suggested you run {} ({outcome})",
            shown(input["target"].as_str().unwrap_or("?"))
        ),
        m if m.starts_with("net.") || m.starts_with("audit.") => return None,
        cap => {
            let kept = e["undo"]
                .as_str()
                .map(|u| format!(" (a copy is kept: wx undo {u})"))
                .unwrap_or_default();
            match outcome {
                "ok" => format!("{agent} used {cap}{kept}"),
                "denied" => format!("{agent} was refused {cap}: {reason}"),
                "invalid" => format!("{agent} sent a bad request to {cap}: {reason}"),
                _ => format!("{cap} failed for {agent}: {reason}"),
            }
        }
    };
    Some((agent, text))
}

/// `wx log [AGENT] [--last N]`: the audit log and the network log, in plain
/// words, oldest first.
fn log(args: &[String]) -> Result<i32> {
    let mut agent = None;
    let mut last = 50usize;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--last" => {
                last = it
                    .next()
                    .and_then(|n| n.parse().ok())
                    .ok_or("--last takes a number")?
            }
            a if capd::identity::valid_agent_name(a) && agent.is_none() => {
                agent = Some(a.to_owned())
            }
            _ => return Err("usage: wx log [AGENT] [--last N]".into()),
        }
    }
    let r = capd_client()?
        .request("audit.tail", json!({ "limit": 1000 }), &[])
        .map_err(|e| e.to_string())?;
    let mut lines: Vec<(u64, String)> = Vec::new();
    for e in r["entries"].as_array().into_iter().flatten() {
        if let Some((who, text)) = describe(e)
            && agent.as_deref().is_none_or(|a| a == who)
        {
            lines.push((e["ts"].as_u64().unwrap_or(0), text));
        }
    }
    // The network filter's log: hosts reached and refused.
    let activity = home()?.join(wx_sandbox::LAYERS).join("activity.jsonl");
    let text = std::fs::read_to_string(activity).unwrap_or_default();
    for line in text.lines() {
        let Ok(e) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let who = e["agent"].as_str().unwrap_or("?");
        if agent.as_deref().is_some_and(|a| a != who) {
            continue;
        }
        let host = shown(e["host"].as_str().unwrap_or("?"));
        let what = match e["decision"].as_str() {
            Some("allowed") => format!("{who} connected to {host}"),
            Some("failed") => format!("{who} couldn't reach {host}"),
            _ => format!(
                "{who} was refused {host}: {}",
                shown(e["reason"].as_str().unwrap_or(""))
            ),
        };
        lines.push((e["time"].as_u64().unwrap_or(0), what));
    }
    lines.sort_by_key(|(ts, _)| *ts);
    let start = lines.len().saturating_sub(last);
    if lines.is_empty() {
        println!("nothing logged yet");
    }
    for (ts, text) in &lines[start..] {
        println!("{}  {text}", when(*ts));
    }
    Ok(0)
}

/// `wx timeline`: `capd`'s story of the audit log (docs/milestones/m3-timeline.md).
fn timeline(args: &[String]) -> Result<i32> {
    let usage =
        "usage: wx timeline [--day YYYY-MM-DD] [--offset SECONDS] [--agent A] [--task T] [--json]";
    let mut params = serde_json::Map::new();
    let mut as_json = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let key = match a.as_str() {
            "--json" => {
                as_json = true;
                continue;
            }
            // Seconds east of UTC: --day is then that local day.
            "--offset" => {
                let o: i64 = it.next().and_then(|v| v.parse().ok()).ok_or(usage)?;
                params.insert("offset".into(), o.into());
                continue;
            }
            "--day" => "day",
            "--agent" => "agent",
            "--task" => "task",
            _ => return Err(usage.into()),
        };
        let value = it.next().ok_or(usage)?;
        params.insert(key.into(), value.clone().into());
    }
    if !params.contains_key("day") && !params.contains_key("task") {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        params.insert("day".into(), when(now)[..10].to_owned().into());
    }
    let v = capd_client()?
        .request("audit.timeline", Value::Object(params.clone()), &[])
        .map_err(|e| e.to_string())?;
    if v["tampered"] == true {
        return Err(format!(
            "the audit log has been tampered with, from entry {}: {}. Nothing from there on can be trusted, so there's no timeline",
            v["at"],
            shown(v["error"].as_str().unwrap_or("?"))
        ));
    }
    if as_json {
        println!("{v}");
        return Ok(0);
    }
    match params.get("day").and_then(Value::as_str) {
        Some(day) if params.contains_key("offset") => println!("{day}\n"),
        Some(day) => println!("{day} (UTC)\n"),
        None => println!("times in UTC\n"),
    }
    let text = timeline_text(&v, true);
    if text.is_empty() {
        println!("nothing happened that matches");
    } else {
        print!("{text}");
    }
    Ok(0)
}

/// "09:05" (UTC).
fn clock(ts: u64) -> String {
    when(ts)[11..16].to_owned()
}

/// `audit.timeline`'s answer as text: a heading per task, a line per item,
/// then the user's own actions. Without `times`, for golden tests.
pub fn timeline_text(v: &Value, times: bool) -> String {
    let mut groups = Vec::new();
    let line = |item: &Value| {
        let text = item["text"].as_str().unwrap_or("");
        if !times {
            return format!("  {text}\n");
        }
        let (from, to) = (
            item["ts"].as_u64().unwrap_or(0),
            item["until"].as_u64().unwrap_or(0),
        );
        let at = if clock(from) == clock(to) {
            clock(from)
        } else {
            format!("{}–{}", clock(from), clock(to))
        };
        format!("  {at}  {text}\n")
    };
    for t in v["tasks"].as_array().into_iter().flatten() {
        let task = t["task"].as_str().unwrap_or("");
        let state = match t["state"].as_str().unwrap_or("") {
            "running" => "still running",
            s => s,
        };
        let about = t["about"].as_str().unwrap_or("");
        let mut out = String::new();
        if times {
            let start = clock(t["started"].as_u64().unwrap_or(0));
            match t["ended"].as_u64() {
                Some(end) => out.push_str(&format!("{start}–{}  ", clock(end))),
                None => out.push_str(&format!("{start}  ")),
            }
        }
        out.push_str(&format!(
            "{about}  (task {}, {state})\n",
            task.get(..8).unwrap_or(task)
        ));
        for item in t["items"].as_array().into_iter().flatten() {
            out.push_str(&line(item));
        }
        groups.push(out);
    }
    let you: Vec<&Value> = v["you"].as_array().into_iter().flatten().collect();
    if !you.is_empty() {
        let mut out = "You\n".to_owned();
        for item in you {
            out.push_str(&line(item));
        }
        groups.push(out);
    }
    groups.join("\n")
}

fn sys_undo(id: &str) -> Result<i32> {
    match sys_command(&["undo", id], None)? {
        Ok(r) => {
            println!("put back {}", r["path"].as_str().unwrap_or("?"));
            Ok(0)
        }
        Err(e) => Err(e),
    }
}

/// Runs `sudo wx-sys ARGS`: the outer error is wx's own, the inner one
/// wx-sys's. `WX_SUDO` (tests) replaces `sudo`; `WX_SYS` names wx-sys.
pub(crate) fn sys_command(
    args: &[&str],
    stdin: Option<&str>,
) -> Result<std::result::Result<Value, String>> {
    let sudo: Vec<String> = std::env::var("WX_SUDO")
        .map(|s| s.split_whitespace().map(str::to_owned).collect())
        .unwrap_or_else(|_| vec!["sudo".to_owned()]);
    let wx_sys = std::env::var_os("WX_SYS")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let next = std::env::current_exe()
                .ok()
                .and_then(|e| e.parent().map(|d| d.join("wx-sys")));
            next.filter(|p| p.exists())
                .unwrap_or_else(|| PathBuf::from("/usr/libexec/wixzel/wx-sys"))
        });
    let mut cmd = match sudo.split_first() {
        Some((program, rest)) => {
            let mut c = Command::new(program);
            c.args(rest);
            c
        }
        None => return Err("WX_SUDO is empty".into()),
    };
    let mut child = cmd
        .arg(&wx_sys)
        .args(args)
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("can't run {}: {e}", sudo[0]))?;
    if let (Some(text), Some(mut pipe)) = (stdin, child.stdin.take()) {
        pipe.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Ok(Err(shown(err.trim())));
    }
    serde_json::from_slice(&out.stdout)
        .map(Ok)
        .map_err(|_| "wx-sys gave no result".into())
}

const CONTEXT_USAGE: &str = "usage: wx context [CATEGORY]
       wx context add CATEGORY JSON [--readers A,B|*] [--sensitivity normal|personal|sensitive]
                                    [--expires-days N]
       wx context show ID | rm ID | restore ID | edit ID JSON | readers ID A,B|*|none
       wx context export FILE
       wx context walls | wall READER SOURCE | unwall READER SOURCE
           (READER doesn't get SOURCE's shared project facts; ADR-0015)";

/// What the OS knows about you (docs/milestones/m3-context.md).
fn context(args: &[String]) -> Result<i32> {
    let call = |method: &str, params: Value| -> Result<Value> {
        capd_client()?
            .request(method, params, &[])
            .map_err(|e| e.message)
    };
    let json_arg = |s: &str| -> Result<Value> {
        serde_json::from_str(s).map_err(|e| format!("not JSON: {e}"))
    };
    let readers = |s: &str| -> Value {
        if s == "none" {
            json!([])
        } else {
            json!(s.split(',').filter(|r| !r.is_empty()).collect::<Vec<_>>())
        }
    };
    match args {
        [] => context_print(&call("context.all", json!({}))?),
        // For Settings > Context: the store's answers as they are.
        [j] if j == "--json" => println!("{}", call("context.all", json!({}))?),
        [cmd, j] if cmd == "walls" && j == "--json" => {
            println!("{}", call("context.walls", json!({}))?)
        }
        [c] if !c.starts_with('-')
            && ![
                "add", "show", "rm", "restore", "edit", "readers", "export", "walls",
            ]
            .contains(&c.as_str()) =>
        {
            context_print(&call("context.all", json!({ "category": c }))?)
        }
        [cmd, category, value, rest @ ..] if cmd == "add" => {
            let mut params = json!({ "category": category, "value": json_arg(value)? });
            let mut it = rest.iter();
            while let Some(flag) = it.next() {
                let v = it.next().ok_or(CONTEXT_USAGE)?;
                match flag.as_str() {
                    "--readers" => params["readers"] = readers(v),
                    "--sensitivity" => params["sensitivity"] = json!(v),
                    "--expires-days" => {
                        let days: u64 = v.parse().map_err(|_| "--expires-days takes a number")?;
                        let now = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map_or(0, |d| d.as_secs());
                        params["expires_unix"] = json!(now + days * 86_400);
                    }
                    _ => return Err(CONTEXT_USAGE.into()),
                }
            }
            println!(
                "{}",
                call("context.add", params)?["id"].as_str().unwrap_or("")
            );
        }
        [cmd, id] if cmd == "show" => {
            let all = call("context.all", json!({}))?;
            let item = all["items"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|i| i["id"] == id.as_str())
                .ok_or("no such context item")?;
            println!("{}", serde_json::to_string_pretty(item).unwrap_or_default());
        }
        [cmd, id] if cmd == "rm" => {
            call("context.delete", json!({ "id": id }))?;
            println!("deleted {id}; `wx context restore {id}` puts it back for 10 minutes");
        }
        [cmd, id] if cmd == "restore" => {
            call("context.restore", json!({ "id": id }))?;
            println!("put back {id}");
        }
        [cmd, id, value] if cmd == "edit" => {
            call(
                "context.update",
                json!({ "id": id, "value": json_arg(value)? }),
            )?;
            println!("updated {id}; it now counts as entered by you");
        }
        [cmd, id, list] if cmd == "readers" => {
            call(
                "context.update",
                json!({ "id": id, "readers": readers(list) }),
            )?;
            println!("updated {id}");
        }
        [cmd] if cmd == "walls" => {
            let w = call("context.walls", json!({}))?;
            let walls = w["walls"].as_array().cloned().unwrap_or_default();
            if walls.is_empty() {
                println!("no walls: agents in the same project share project facts");
            }
            for x in walls {
                println!(
                    "{} doesn't get {}'s project facts",
                    x["reader"].as_str().unwrap_or("?"),
                    x["source"].as_str().unwrap_or("?")
                );
            }
        }
        [cmd, reader, source] if cmd == "wall" || cmd == "unwall" => {
            call(
                "context.wall",
                json!({ "reader": reader, "source": source, "walled": cmd == "wall" }),
            )?;
            println!(
                "{reader} {} {source}'s project facts",
                if cmd == "wall" {
                    "no longer gets"
                } else {
                    "gets"
                }
            );
        }
        [cmd, file] if cmd == "export" => {
            use std::io::Write;
            use std::os::unix::fs::OpenOptionsExt;
            let all = call("context.all", json!({}))?;
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(file)
                .map_err(|e| format!("{file}: {e}"))?;
            f.write_all(
                serde_json::to_string_pretty(&all)
                    .unwrap_or_default()
                    .as_bytes(),
            )
            .map_err(|e| format!("{file}: {e}"))?;
            println!("wrote {file} (plain JSON: keep it somewhere safe)");
        }
        _ => return Err(CONTEXT_USAGE.into()),
    }
    Ok(0)
}

fn context_print(all: &Value) {
    let items = all["items"].as_array().cloned().unwrap_or_default();
    if items.is_empty() {
        println!("nothing stored");
    }
    for i in items {
        let readers: Vec<&str> = i["readers"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let read_by: Vec<&String> = i["read_by"]
            .as_object()
            .map(|m| m.keys().collect())
            .unwrap_or_default();
        println!(
            "{}  {:<8} {}  [{}, {}]  readers: {}{}",
            i["id"].as_str().unwrap_or("?"),
            i["category"].as_str().unwrap_or("?"),
            i["value"],
            i["trust"].as_str().unwrap_or("?"),
            i["sensitivity"].as_str().unwrap_or("?"),
            if readers.is_empty() {
                "none".to_owned()
            } else {
                readers.join(",")
            },
            if read_by.is_empty() {
                String::new()
            } else {
                format!(
                    "  read by: {}",
                    read_by
                        .iter()
                        .map(|s| s.as_str())
                        .collect::<Vec<_>>()
                        .join(",")
                )
            },
        );
    }
}

const PERMISSIONS_USAGE: &str = "usage: wx permissions [AGENT | --agent A | --resource R] [--json]
       wx permissions expired [--json]
       wx permissions revoke KIND AGENT TARGET [--project DIR]
       wx permissions restore KIND AGENT TARGET [--project DIR]
KIND is grant, net, call or context";

/// Every permission, by agent or by resource (docs/milestones/m3-permissions.md).
fn permissions(args: &[String]) -> Result<i32> {
    // --json, last, prints capd's answer as it is (for Settings).
    let (args, json_out) = match args.split_last() {
        Some((last, rest)) if last == "--json" => (rest, true),
        _ => (args, false),
    };
    let mut c = capd_client()?;
    let mut call = |method: &str, params: Value| -> Result<Value> {
        c.request(method, params, &[]).map_err(|e| e.message)
    };
    let when = |v: &Value| match v.as_u64() {
        Some(t) => {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            let days = now.saturating_sub(t) / 86_400;
            if days == 0 {
                "today".to_owned()
            } else {
                format!("{days}d ago")
            }
        }
        None => "never".to_owned(),
    };
    let change =
        |method: &str, rest: &[String], call: &mut dyn FnMut(&str, Value) -> Result<Value>| {
            let (kind, agent, target, place) = match rest {
                [k, a, t] => (k, a, t, None),
                [k, a, t, flag, dir] if flag == "--project" => (k, a, t, Some(canonical(dir)?)),
                _ => return Err(PERMISSIONS_USAGE.to_owned()),
            };
            let r = call(
                method,
                json!({ "kind": kind, "agent": agent, "target": target, "where": place }),
            )?;
            Ok(r["changed"].as_u64().unwrap_or(0))
        };
    let params = match args {
        [] => json!({ "by": "agent" }),
        [flag, a] if flag == "--agent" => json!({ "by": "agent", "agent": a }),
        [flag, r] if flag == "--resource" => json!({ "by": "resource", "resource": r }),
        [cmd] if cmd == "expired" => {
            let r = call("permissions.expired", json!({}))?;
            if json_out {
                println!("{r}");
                return Ok(0);
            }
            let list = r["permissions"].as_array().cloned().unwrap_or_default();
            if list.is_empty() {
                println!("nothing lapsed in the last 14 days");
            }
            for p in list {
                println!(
                    "{:<16} {:<8} {}  lapsed {}  (wx permissions restore {} {} {})",
                    p["agent"].as_str().unwrap_or("?"),
                    p["kind"].as_str().unwrap_or("?"),
                    shown(p["target"].as_str().unwrap_or("?")),
                    when(&p["expired"]),
                    p["kind"].as_str().unwrap_or("?"),
                    p["agent"].as_str().unwrap_or("?"),
                    shown(p["target"].as_str().unwrap_or("?")),
                );
            }
            return Ok(0);
        }
        [cmd, rest @ ..] if (cmd == "revoke" || cmd == "restore") && !json_out => {
            let method = format!("permissions.{cmd}");
            let n = change(&method, rest, &mut call)?;
            println!("{cmd}d {n}");
            return Ok(0);
        }
        [a] if !a.starts_with('-') => json!({ "by": "agent", "agent": a }),
        _ => return Err(PERMISSIONS_USAGE.into()),
    };
    let by_resource = params["by"] == "resource";
    let r = call("permissions.list", params)?;
    if json_out {
        println!("{r}");
        return Ok(0);
    }
    let list = r["permissions"].as_array().cloned().unwrap_or_default();
    if list.is_empty() {
        println!("no permissions");
    }
    for p in list {
        let place = match p["where"].as_str() {
            Some(w) => format!(" in {}", shown(w)),
            None => String::new(),
        };
        let verb = match (p["kind"].as_str().unwrap_or(""), p["allowed"] == true) {
            ("grant", _) => "may use",
            ("project", _) => "works in",
            ("context", true) => "may read",
            ("net", true) => "may reach",
            ("call" | "tool", true) => "may call",
            (_, true) => "may",
            (_, false) => "may not use",
        };
        let (first, second) = if by_resource {
            (
                shown(p["target"].as_str().unwrap_or("?")),
                p["agent"].as_str().unwrap_or("?").to_owned(),
            )
        } else {
            (
                p["agent"].as_str().unwrap_or("?").to_owned(),
                shown(p["target"].as_str().unwrap_or("?")),
            )
        };
        println!(
            "{first:<24} {verb:<11} {second}{place}  (from {}, last used {})",
            p["source"].as_str().unwrap_or("?"),
            when(&p["last_used"]),
        );
    }
    Ok(0)
}

fn revoke(args: &[String]) -> Result<i32> {
    let params = match args {
        [agent, target] => {
            let (kind, host) = kind_target(target);
            json!({ "kind": kind, "agent": agent, "host": host })
        }
        [agent, target, flag, dir] if flag == "--project" => {
            let (kind, host) = kind_target(target);
            json!({ "kind": kind, "agent": agent, "host": host, "project": canonical(dir)? })
        }
        _ => return Err("usage: wx revoke AGENT HOST|call:CAPABILITY [--project DIR]".into()),
    };
    let r = capd_client()?
        .request("net.revoke", params, &[])
        .map_err(|e| e.to_string())?;
    println!("forgot {} answer(s)", r["revoked"]);
    Ok(0)
}

struct RemoveOnDrop(PathBuf);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn find_os_mcp(given: Option<PathBuf>) -> Option<PathBuf> {
    if given.is_some() {
        return given.filter(|p| p.is_file());
    }
    let beside = std::env::current_exe().ok()?.with_file_name("os-mcp");
    [beside, PathBuf::from("/usr/libexec/wixzel/os-mcp")]
        .into_iter()
        .find(|p| p.is_file())
}

/// Adds the profile's MCP arguments when the command runs the profile's
/// program (by name), right after the program.
pub fn with_mcp_args(
    command: &[String],
    profile_command: &[String],
    args: &[String],
) -> Vec<String> {
    let name = |p: &str| Path::new(p).file_name().map(|n| n.to_owned());
    let (Some(first), Some(program)) = (command.first(), profile_command.first()) else {
        return command.to_vec();
    };
    if name(first) != name(program) {
        return command.to_vec();
    }
    let mut out = vec![first.clone()];
    out.extend(
        args.iter()
            .map(|a| a.replace("{config}", INSIDE_MCP_CONFIG)),
    );
    out.extend(command[1..].iter().cloned());
    out
}

/// Adds `[mcp_servers.wixzel]` to `file` in the agent's home layer, starting
/// from the real home's copy so the agent's own settings stay.
fn write_toml_entry(home: &Path, upper: &Path, file: &str) -> Result<()> {
    no_links_below(upper, file)?;
    let target = upper.join(file);
    let mut text = match std::fs::read_to_string(&target) {
        Ok(t) => t,
        Err(_) => std::fs::read_to_string(home.join(file)).unwrap_or_default(),
    };
    if text.contains("[mcp_servers.wixzel]") {
        return Ok(());
    }
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&format!(
        "\n[mcp_servers.wixzel]\ncommand = \"{INSIDE_OS_MCP}\"\n"
    ));
    if let Some(dir) = target.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::write(&target, text).map_err(|e| format!("{}: {e}", target.display()))
}

/// Refuses when `file`, or a folder on the way to it, is a symbolic link in
/// the agent's layer: the agent made it, and following it would let `wx`
/// write outside the layer for it.
pub(crate) fn no_links_below(upper: &Path, file: &str) -> Result<()> {
    let mut at = upper.to_path_buf();
    for part in Path::new(file).components() {
        at.push(part);
        if std::fs::symlink_metadata(&at).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(format!("{} is a link in the agent's home", at.display()));
        }
    }
    Ok(())
}

/// The layer's copy of `file`, else the real home's.
pub(crate) fn layer_text(home: &Path, upper: &Path, file: &str) -> Option<String> {
    std::fs::read_to_string(upper.join(file))
        .or_else(|_| std::fs::read_to_string(home.join(file)))
        .ok()
}

/// Writes `text` as `file` in the layer: a new file renamed over the old,
/// so a link the agent leaves there between the check and the write is
/// replaced, not followed.
pub(crate) fn write_in_layer(upper: &Path, file: &str, text: &str) -> Result<()> {
    let target = upper.join(file);
    if let Some(dir) = target.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let tmp = target.with_file_name(format!(".wixzel-{}.tmp", std::process::id()));
    std::fs::write(&tmp, text).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, &target).map_err(|e| format!("{}: {e}", target.display()))
}

/// Edits the JSON file `file` in the agent's home layer `upper`, starting
/// from the layer's copy, else the real home's, else `{}`, so the agent's
/// own settings stay. A file that isn't plain JSON (JSONC with comments,
/// say) is left as it is: the error says so, and nothing is written. The
/// real home is only read, and links in the layer aren't followed.
pub(crate) fn edit_json_in_layer(
    home: &Path,
    upper: &Path,
    file: &str,
    edit: impl FnOnce(&mut Value) -> Result<()>,
) -> Result<()> {
    no_links_below(upper, file)?;
    let mut doc = match layer_text(home, upper, file) {
        Some(t) if !t.trim().is_empty() => serde_json::from_str::<Value>(&t)
            .map_err(|_| format!("~/{file} isn't plain JSON, so it was left alone"))?,
        _ => json!({}),
    };
    if !doc.is_object() {
        return Err(format!(
            "~/{file} isn't a JSON object, so it was left alone"
        ));
    }
    edit(&mut doc)?;
    let out = serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())? + "\n";
    write_in_layer(upper, file, &out)
}

/// Puts the `wixzel` entry, `server` with `{os_mcp}` filled in, at the key
/// path `at` in the JSON file `file` in the agent's home layer
/// ([`edit_json_in_layer`]).
fn write_json_entry(
    home: &Path,
    upper: &Path,
    file: &str,
    at: &[String],
    server: &Value,
) -> Result<()> {
    edit_json_in_layer(home, upper, file, |doc| {
        let mut servers = doc;
        for key in at {
            let Value::Object(map) = servers else {
                return Err(format!("~/{file} has something else where its servers go"));
            };
            servers = map.entry(key.clone()).or_insert_with(|| json!({}));
        }
        let Value::Object(servers) = servers else {
            return Err(format!("~/{file}: {} isn't an object", at.join(".")));
        };
        servers.insert("wixzel".into(), with_os_mcp(server));
        Ok(())
    })
}

/// `server` with every `{os_mcp}` in its strings replaced by where os-mcp is
/// inside the sandbox.
fn with_os_mcp(v: &Value) -> Value {
    match v {
        Value::String(s) => Value::String(s.replace("{os_mcp}", INSIDE_OS_MCP)),
        Value::Array(a) => Value::Array(a.iter().map(with_os_mcp).collect()),
        Value::Object(m) => {
            Value::Object(m.iter().map(|(k, v)| (k.clone(), with_os_mcp(v))).collect())
        }
        other => other.clone(),
    }
}

/// What marks a wrapper, so `wx agent launch` never runs one as the agent.
pub(crate) const WRAPPER_MARK: &str = "Made by `wx install-wrappers`.";

/// A POSIX sh wrapper for an agent. One in the agents' catalogue goes
/// through `wx agent launch` (R2.44): it finds the real program past the
/// wrappers, installs it if missing, keeps it out of the home folder, and
/// runs it through `wx run` as a session the dock lists. Any other profile
/// runs the next `program` on PATH through `wx run`, or, when it isn't
/// installed, `wx agent launch`.
pub fn wrapper_script(
    wx: &Path,
    agent: &str,
    program: &str,
    dir: &Path,
    catalogued: bool,
) -> String {
    if catalogued {
        return format!(
            "#!/bin/sh\n\
             # Wixzel OS: runs {program} in {agent}'s sandbox. {WRAPPER_MARK}\n\
             exec '{wx}' agent launch {agent} -- \"$@\"\n",
            wx = wx.display(),
        );
    }
    format!(
        "#!/bin/sh\n\
         # Wixzel OS: runs {program} in {agent}'s sandbox. {WRAPPER_MARK}\n\
         self='{dir}'\n\
         real=\n\
         IFS=:\n\
         for d in $PATH; do\n\
         \x20 [ \"$d\" = \"$self\" ] && continue\n\
         \x20 if [ -x \"$d/{program}\" ]; then real=\"$d/{program}\"; break; fi\n\
         done\n\
         unset IFS\n\
         [ -n \"$real\" ] || exec '{wx}' agent launch {agent} -- \"$@\"\n\
         exec '{wx}' run {agent} -- \"$real\" \"$@\"\n",
        dir = dir.display(),
        wx = wx.display(),
    )
}

fn install_wrappers(args: &[String]) -> Result<i32> {
    let home = home()?;
    let dir = match args {
        [] => home.join(wx_sandbox::LAYERS).join("bin"),
        [d] => PathBuf::from(d),
        _ => return Err("usage: wx install-wrappers [DIR]".into()),
    };
    let wx = std::env::current_exe().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut dirs = vec![PathBuf::from(PROFILES)];
    if let Some(extra) = std::env::var_os("WX_PROFILES") {
        dirs.insert(0, extra.into());
    }
    let cat = crate::agent::catalogue(&dirs);
    let mut made = 0;
    for d in dirs {
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in entries.flatten() {
            let Ok(text) = std::fs::read_to_string(e.path()) else {
                continue;
            };
            let Ok(p) = Profile::parse(&text) else {
                continue;
            };
            let Some(program) = p.command.first() else {
                continue;
            };
            let program = Path::new(program)
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or("bad command")?;
            if !program
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
            {
                continue;
            }
            let path = dir.join(program);
            let catalogued = cat.iter().any(|e| e.id == p.name);
            std::fs::write(
                &path,
                wrapper_script(&wx, &p.name, program, &dir, catalogued),
            )
            .map_err(|e| format!("{}: {e}", path.display()))?;
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
                .map_err(|e| format!("{}: {e}", path.display()))?;
            if catalogued {
                println!("{program} -> wx agent launch {}", p.name);
            } else {
                println!("{program} -> wx run {}", p.name);
            }
            made += 1;
        }
    }
    // The usual folder: keep it first on PATH in every Terminal, past
    // ~/.bashrc's own `~/.local/bin` (where agents install themselves).
    if args.is_empty() {
        let rc = home.join(".bashrc.d");
        std::fs::create_dir_all(&rc).map_err(|e| format!("{}: {e}", rc.display()))?;
        let file = rc.join("wixzel-agents.sh");
        std::fs::write(&file, path_first(&dir)).map_err(|e| format!("{}: {e}", file.display()))?;
        let bashrc = std::fs::read_to_string(home.join(".bashrc")).unwrap_or_default();
        if !bashrc.contains(".bashrc.d") {
            eprintln!(
                "~/.bashrc doesn't read ~/.bashrc.d: agents typed in a Terminal may run outside their sandbox. Add: . {}",
                file.display()
            );
        }
        println!(
            "{made} wrappers in {}, first on PATH in new Terminals",
            dir.display()
        );
    } else {
        println!(
            "{made} wrappers in {}; put it first on PATH:",
            dir.display()
        );
        println!("  export PATH=\"{}:$PATH\"", dir.display());
    }
    Ok(0)
}

/// What an agent run as the user (outside the sandbox, ADR-0022) gets in
/// its environment: its profile's settings, and the account in use pointed
/// at that account's folder.
pub(crate) fn unboxed_env(
    dirs: &[PathBuf],
    home: &Path,
    agent: &str,
) -> Result<Vec<(String, String)>> {
    let Some(profile) = load_profile(dirs, agent)? else {
        return Ok(Vec::new());
    };
    let mut env = profile.env.clone();
    if let (Some(a), Some(name)) = (&profile.accounts, accounts::active(home, agent)) {
        env.push((
            a.env.clone(),
            accounts::folder(home, agent, &name).display().to_string(),
        ));
    }
    Ok(env)
}

/// sh that moves `dir` to the front of PATH (taking it out wherever else
/// it is), for ~/.bashrc.d and /etc/profile.d.
pub fn path_first(dir: &Path) -> String {
    format!(
        "# Wixzel OS: agents typed in a Terminal run in their sandbox. {WRAPPER_MARK}\n\
         wx_dir='{dir}'\n\
         wx_rest=\n\
         wx_ifs=$IFS\n\
         IFS=:\n\
         for wx_p in $PATH; do\n\
         \x20 [ \"$wx_p\" = \"$wx_dir\" ] || wx_rest=\"${{wx_rest:+$wx_rest:}}$wx_p\"\n\
         done\n\
         IFS=$wx_ifs\n\
         PATH=\"$wx_dir${{wx_rest:+:$wx_rest}}\"\n\
         export PATH\n\
         unset wx_dir wx_rest wx_ifs wx_p\n",
        dir = dir.display(),
    )
}

fn user_manager() -> bool {
    std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some()
        || std::env::var_os("XDG_RUNTIME_DIR").is_some_and(|d| Path::new(&d).join("bus").exists())
}

fn systemctl(args: &[&str]) -> Result<String> {
    let out = Command::new("systemctl")
        .arg("--user")
        .args(args)
        .output()
        .map_err(|e| format!("can't run systemctl: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_owned());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The user's running agent scopes, matching `pattern`.
fn agent_units(pattern: &str) -> Result<Vec<String>> {
    let out = systemctl(&[
        "list-units",
        "--type=scope",
        "--state=running",
        "--plain",
        "--no-legend",
        pattern,
    ])?;
    Ok(out
        .lines()
        .filter_map(|l| l.split_whitespace().next())
        .map(str::to_owned)
        .collect())
}

fn unit_props(unit: &str) -> Result<std::collections::BTreeMap<String, String>> {
    let out = systemctl(&[
        "show",
        "-p",
        "Description",
        "-p",
        "MemoryCurrent",
        "-p",
        "CPUUsageNSec",
        "-p",
        "ControlGroup",
        unit,
    ])?;
    Ok(out
        .lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect())
}

fn ps() -> Result<i32> {
    let units = agent_units("wx-agent-*")?;
    if units.is_empty() {
        println!("no agents running");
        return Ok(0);
    }
    println!(
        "{:<16} {:<18} {:>9} {:>8}  PROJECT",
        "AGENT", "TASK", "MEMORY", "CPU"
    );
    for unit in units {
        let p = unit_props(&unit)?;
        let rest = unit
            .trim_start_matches("wx-agent-")
            .trim_end_matches(".scope");
        let (agent, task) = rest.rsplit_once('-').unwrap_or((rest, "?"));
        let mem = p
            .get("MemoryCurrent")
            .and_then(|m| m.parse::<u64>().ok())
            .map(|b| format!("{} MB", b / (1024 * 1024)))
            .unwrap_or_else(|| "-".into());
        let cpu = p
            .get("CPUUsageNSec")
            .and_then(|n| n.parse::<u64>().ok())
            .map(|n| format!("{}s", n / 1_000_000_000))
            .unwrap_or_else(|| "-".into());
        let project = p
            .get("Description")
            .and_then(|d| d.split_once(" in "))
            .map(|(_, p)| p.to_owned())
            .unwrap_or_default();
        println!("{agent:<16} {task:<18} {mem:>9} {cpu:>8}  {project}");
    }
    Ok(0)
}

fn stop(args: &[String]) -> Result<i32> {
    let pattern = match args {
        [all] if all == "--all" => "wx-agent-*".to_owned(),
        [agent] if capd::identity::valid_agent_name(agent) => format!("wx-agent-{agent}-*"),
        _ => return Err("usage: wx stop AGENT | --all".into()),
    };
    let units = agent_units(&pattern)?;
    if units.is_empty() {
        println!("nothing to stop");
        return Ok(0);
    }
    // Freeze everything first, so no agent keeps working while others stop.
    let mut groups = Vec::new();
    for unit in &units {
        let cg = unit_props(unit)?
            .remove("ControlGroup")
            .filter(|c| !c.is_empty())
            .ok_or(format!("{unit} has no cgroup"))?;
        let dir = Path::new("/sys/fs/cgroup").join(cg.trim_start_matches('/'));
        let _ = std::fs::write(dir.join("cgroup.freeze"), "1");
        groups.push((unit, dir));
    }
    let mut failed = false;
    for (unit, dir) in groups {
        if let Err(e) = std::fs::write(dir.join("cgroup.kill"), "1") {
            eprintln!("wx: can't kill {unit} directly ({e}); asking systemd");
            failed |= systemctl(&["kill", "--signal=SIGKILL", unit]).is_err();
        }
        println!("stopped {}", unit.trim_end_matches(".scope"));
    }
    Ok(if failed { 1 } else { 0 })
}

#[cfg(test)]
mod wrapper_tests {
    use super::*;

    #[test]
    fn a_catalogued_agent_goes_through_launch() {
        let s = wrapper_script(
            Path::new("/usr/bin/wx"),
            "claude",
            "claude",
            Path::new("/w"),
            true,
        );
        assert!(
            s.contains("exec '/usr/bin/wx' agent launch claude -- \"$@\""),
            "{s}"
        );
        assert!(s.contains(WRAPPER_MARK));
        let other = wrapper_script(
            Path::new("/usr/bin/wx"),
            "tool",
            "tool",
            Path::new("/w"),
            false,
        );
        assert!(other.contains("run tool --"), "{other}");
    }

    #[test]
    fn the_wrappers_come_first_even_after_local_bin_was_put_first() {
        let snippet = path_first(Path::new("/h/.local/share/wixzel/bin"));
        let out = std::process::Command::new("/bin/sh")
            .args(["-c", &format!("{snippet}\nprintf %s \"$PATH\"")])
            .env(
                "PATH",
                "/h/.local/bin:/usr/bin:/h/.local/share/wixzel/bin:/bin",
            )
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            "/h/.local/share/wixzel/bin:/h/.local/bin:/usr/bin:/bin"
        );
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn the_model_service_is_reached_as_clients_reach_it() {
        let dir = std::env::temp_dir().join(format!("wx-models-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("models.sock");
        let _ = std::fs::remove_file(&socket);
        let err = models_reachable(&socket).unwrap_err();
        assert!(err.contains(&socket.display().to_string()), "{err}");
        let _listener = wx_ipc::listen(&socket).unwrap();
        models_reachable(&socket).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_orchestrator_work_folder_passes_the_sandbox_check() {
        let home = std::env::temp_dir().join(format!("wx-orch-home-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(home.join(wx_sandbox::LAYERS)).unwrap();
        let work = orchestrator_work(&home);
        std::fs::create_dir_all(&work).unwrap();
        let checked = wx_sandbox::Config {
            agent: "orchestrator".into(),
            home: home.clone(),
            project: work,
            ..wx_sandbox::Config::default()
        }
        .check();
        let _ = std::fs::remove_dir_all(&home);
        assert!(checked.is_ok(), "{:?}", checked.err());
    }
    use super::*;

    #[test]
    fn only_allow_with_this_plans_id_allows() {
        assert!(answer_allows("allow 7\n", 7));
        assert!(answer_allows("  allow   7 ", 7));
        for no in [
            "deny 7",
            "allow 8",
            "allow",
            "allow 7 now",
            "ALLOW 7",
            "",
            "yes",
            "allow -7",
        ] {
            assert!(!answer_allows(no, 7), "{no:?} allowed");
        }
    }

    #[test]
    fn plan_event_carries_steps_effect_and_flags() {
        let q = json!({
            "id": 3, "kind": "plan", "agent": "orchestrator", "task": "t",
            "detail": {
                "effect_class": "external",
                "steps": [{ "capability": "mail.send", "input": { "to": "sam@x.co" } }],
                "flags": [{ "step": 0, "sink": "to", "value": "sam@x.co", "why": "from an email" }],
            },
        });
        let e = plan_event(3, &q);
        assert_eq!(e["event"], "plan");
        assert_eq!(e["id"], 3);
        assert_eq!(e["effect_class"], "external");
        assert_eq!(e["steps"][0]["capability"], "mail.send");
        assert_eq!(e["flags"][0]["why"], "from an email");
        // A plan with no flags still has the field, so the shell can rely on it.
        let bare = plan_event(4, &json!({ "detail": { "steps": [] } }));
        assert_eq!(bare["flags"], json!([]));
        // One line, so it can't be split across the orchestrator's output.
        assert!(!e.to_string().contains('\n'));
    }

    #[test]
    fn a_repeated_step_shows_what_it_repeats_over() {
        let q = json!({
            "agent": "orchestrator",
            "detail": { "effect_class": "local_write", "steps": [
                { "capability": "fs.list_directory", "input": { "location": "desktop" } },
                { "capability": "fs.rename", "input": { "from": { "$item": "/name" } },
                  "repeats": "Repeats for each item in step 1's /entries (at most 50 times)" },
            ] },
        });
        let lines = plan_lines(&q);
        assert!(lines[2].starts_with("  2. fs.rename"), "{lines:?}");
        assert_eq!(
            lines[3],
            "     Repeats for each item in step 1's /entries (at most 50 times)"
        );
        let e = plan_event(1, &q);
        assert!(e["steps"][1]["repeats"].is_string(), "the bar gets it too");
    }

    const CLAUDE: &str = include_str!("../../../profiles/claude.json");

    #[test]
    fn shipped_profiles_parse() {
        let p = Profile::parse(CLAUDE).unwrap();
        assert_eq!(p.name, "claude");
        assert_eq!(p.command, ["claude"]);
        assert!(p.hosts.contains(&"api.anthropic.com".to_owned()));
        let codex = Profile::parse(include_str!("../../../profiles/codex.json")).unwrap();
        assert_eq!(codex.name, "codex");
        let opencode = Profile::parse(include_str!("../../../profiles/opencode.json")).unwrap();
        assert!(
            matches!(&opencode.mcp, Mcp::Json { at, server, .. }
                if *at == ["mcp", "servers"] && server["command"] == json!(["{os_mcp}"])),
            "{:?}",
            opencode.mcp
        );
        let amp = Profile::parse(include_str!("../../../profiles/amp.json")).unwrap();
        assert!(matches!(&amp.mcp, Mcp::Json { at, .. } if *at == ["amp.mcpServers"]));
    }

    fn shipped(id: &str) -> Profile {
        let dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../profiles"));
        let text = std::fs::read_to_string(dir.join(format!("{id}.json"))).unwrap();
        Profile::parse(&text).unwrap_or_else(|e| panic!("{id}: {e}"))
    }

    const ALL_AGENTS: [&str; 16] = [
        "amp",
        "antigravity",
        "claude",
        "codex",
        "copilot",
        "crush",
        "cursor",
        "devin",
        "gemini",
        "grok",
        "kimi",
        "kiro",
        "opencode",
        "ori",
        "pi",
        "qwen",
    ];

    #[test]
    fn os_mcp_reaches_every_agent_but_ori() {
        for id in ALL_AGENTS {
            let p = shipped(id);
            assert_eq!(p.mcp == Mcp::None, id == "ori", "{id}: {:?}", p.mcp);
        }
        // The four added from the vendors' own docs and source.
        let json = |file: &str, at: &str, server: Value| Mcp::Json {
            file: file.into(),
            at: vec![at.into()],
            server,
        };
        assert_eq!(
            shipped("crush").mcp,
            json(
                ".config/crush/crush.json",
                "mcp",
                json!({"type": "stdio", "command": "{os_mcp}", "args": []})
            )
        );
        for (id, file) in [
            ("devin", ".config/devin/mcp_config.json"),
            ("pi", ".pi/agent/mcp.json"),
        ] {
            assert_eq!(
                shipped(id).mcp,
                json(
                    file,
                    "mcpServers",
                    json!({"command": "{os_mcp}", "args": []})
                ),
                "{id}"
            );
        }
        // Crush's entry, written: os-mcp's path filled in, its own servers kept.
        let d = capd::dev::temp_dir("crush-mcp");
        let (home, upper) = (d.join("home"), d.join("layer"));
        std::fs::create_dir_all(home.join(".config/crush")).unwrap();
        let real = r#"{"mcp":{"mine":{"type":"http","url":"https://e.com/mcp"}}}"#;
        std::fs::write(home.join(".config/crush/crush.json"), real).unwrap();
        let Mcp::Json { file, at, server } = shipped("crush").mcp else {
            unreachable!()
        };
        write_json_entry(&home, &upper, &file, &at, &server).unwrap();
        let got: Value =
            serde_json::from_str(&std::fs::read_to_string(upper.join(&file)).unwrap()).unwrap();
        assert_eq!(
            got["mcp"]["wixzel"],
            json!({"type": "stdio", "command": INSIDE_OS_MCP, "args": []})
        );
        assert_eq!(got["mcp"]["mine"]["type"], "http");
    }

    #[test]
    fn shipped_themes_are_the_documented_light_and_dark_values() {
        let want: &[(&str, &str, &[&str], &str, &str)] = &[
            (
                "claude",
                ".claude/settings.json",
                &["theme"],
                "light",
                "dark",
            ),
            (
                "gemini",
                ".gemini/settings.json",
                &["ui", "theme"],
                "Default Light",
                "Default",
            ),
            (
                "opencode",
                ".config/opencode/cli.json",
                &["theme", "mode"],
                "light",
                "dark",
            ),
            ("kimi", ".kimi-code/tui.toml", &["theme"], "light", "dark"),
            (
                "grok",
                ".grok/config.toml",
                &["ui", "theme"],
                "grokday",
                "groknight",
            ),
            (
                "qwen",
                ".qwen/settings.json",
                &["ui", "theme"],
                "Qwen Light",
                "Qwen Dark",
            ),
            (
                "devin",
                ".config/devin/config.json",
                &["theme_mode"],
                "light",
                "dark",
            ),
            ("pi", ".pi/agent/settings.json", &["theme"], "light", "dark"),
            (
                "antigravity",
                ".gemini/antigravity-cli/settings.json",
                &["colorScheme"],
                "light",
                "dark",
            ),
            (
                "crush",
                ".local/share/crush/crush.json",
                &["options", "tui", "active_theme"],
                "rose-pine-dawn",
                "charmtone-panther",
            ),
        ];
        for id in ALL_AGENTS {
            let t = shipped(id).theme;
            match want.iter().find(|w| w.0 == id) {
                Some((_, file, key, light, dark)) => {
                    let t = t.unwrap_or_else(|| panic!("{id} has no theme"));
                    assert_eq!(
                        (t.file.as_str(), t.light.as_str(), t.dark.as_str()),
                        (*file, *light, *dark),
                        "{id}"
                    );
                    assert_eq!(t.key, *key, "{id}");
                    let toml = file.ends_with(".toml");
                    assert_eq!(t.format == theme::Format::Toml, toml, "{id}");
                }
                // Copilot (palettes only), Codex (follows the terminal),
                // Cursor, Amp, Kiro and Ori: no light/dark setting.
                None => assert!(t.is_none(), "{id} has a theme nobody checked"),
            }
        }
    }

    #[test]
    fn profiles_cant_lift_limits() {
        for bad in [
            r#"{"name":"x","limits":{"memory_mb":0,"cpu_percent":1,"tasks":1}}"#,
            r#"{"name":"x","limits":{"memory_mb":1,"cpu_percent":1,"tasks":100000}}"#,
            r#"{"name":"x","limits":{"memory_mb":1,"cpu_percent":1}}"#,
        ] {
            assert!(Profile::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_scope_caps_memory_cpu_and_processes() {
        let a = scope_args(
            "claude",
            "0123456789abcdef0123",
            Path::new("/home/u/app"),
            Limits {
                memory_mb: 64,
                cpu_percent: 50,
                tasks: 10,
            },
        )
        .join(" ");
        for want in [
            "--user --scope",
            "--unit=wx-agent-claude-0123456789abcdef",
            "MemoryMax=64M",
            "MemorySwapMax=0",
            "CPUQuota=50%",
            "TasksMax=10",
        ] {
            assert!(a.contains(want), "{want}: {a}");
        }
        assert!(a.ends_with("--"));
    }

    #[test]
    fn mcp_args_go_after_the_program_only_for_its_own_program() {
        let args = vec!["--mcp-config".to_owned(), "{config}".to_owned()];
        let prof = vec!["claude".to_owned()];
        let c = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            with_mcp_args(&c(&["/usr/bin/claude", "-p", "hi"]), &prof, &args),
            c(&[
                "/usr/bin/claude",
                "--mcp-config",
                "/run/wx/mcp.json",
                "-p",
                "hi"
            ])
        );
        assert_eq!(
            with_mcp_args(&c(&["/bin/sh"]), &prof, &args),
            c(&["/bin/sh"])
        );
        let p = Profile::parse(CLAUDE).unwrap();
        assert_eq!(p.mcp, Mcp::Flag(args));
        let bad = r#"{"name":"x","mcp":{"kind":"toml","file":"../../etc/x"},"limits":{"memory_mb":1,"cpu_percent":1,"tasks":1}}"#;
        assert!(Profile::parse(bad).is_err());
    }

    fn json_profile(mcp: &str) -> String {
        format!(
            r#"{{"name":"x","mcp":{mcp},"limits":{{"memory_mb":1,"cpu_percent":1,"tasks":1}}}}"#
        )
    }

    #[test]
    fn json_mcp_entries_parse() {
        let p = Profile::parse(&json_profile(
            r#"{"kind":"json","file":".config/opencode/opencode.json","at":["mcp","servers"],
                "server":{"type":"local","command":["{os_mcp}"]}}"#,
        ))
        .unwrap();
        assert_eq!(
            p.mcp,
            Mcp::Json {
                file: ".config/opencode/opencode.json".into(),
                at: vec!["mcp".into(), "servers".into()],
                server: json!({ "type": "local", "command": ["{os_mcp}"] }),
            }
        );
        // Amp's key has a dot in it, and stays one key.
        let amp = Profile::parse(&json_profile(
            r#"{"kind":"json","file":".config/amp/settings.json","at":["amp.mcpServers"],"server":{}}"#,
        ))
        .unwrap();
        assert!(matches!(amp.mcp, Mcp::Json { ref at, .. } if *at == ["amp.mcpServers"]));
    }

    #[test]
    fn json_mcp_files_stay_inside_the_home() {
        for bad in [
            r#"{"kind":"json","file":"../.ssh/x.json","at":["mcpServers"],"server":{}}"#,
            r#"{"kind":"json","file":".gemini/../../x.json","at":["mcpServers"],"server":{}}"#,
            r#"{"kind":"json","file":"/etc/x.json","at":["mcpServers"],"server":{}}"#,
            r#"{"kind":"json","file":"","at":["mcpServers"],"server":{}}"#,
            r#"{"kind":"json","file":"x.json","at":[],"server":{}}"#,
            r#"{"kind":"json","file":"x.json","at":[""],"server":{}}"#,
            r#"{"kind":"json","file":"x.json","server":{}}"#,
            r#"{"kind":"json","file":"x.json","at":["mcpServers"],"server":"os-mcp"}"#,
        ] {
            assert!(Profile::parse(&json_profile(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_json_entry_keeps_the_agents_own_servers_and_fills_in_os_mcp() {
        let d = capd::dev::temp_dir("json-mcp");
        let (home, upper) = (d.join("home"), d.join("layer"));
        std::fs::create_dir_all(home.join(".config/opencode")).unwrap();
        let real =
            r#"{"theme":"dark","mcp":{"servers":{"mine":{"type":"local","command":["mine"]}}}}"#;
        std::fs::write(home.join(".config/opencode/opencode.json"), real).unwrap();
        let file = ".config/opencode/opencode.json";
        let at = vec!["mcp".to_owned(), "servers".to_owned()];
        let server = json!({ "type": "local", "command": ["{os_mcp}"], "note": "at {os_mcp}" });
        write_json_entry(&home, &upper, file, &at, &server).unwrap();
        let got: Value =
            serde_json::from_str(&std::fs::read_to_string(upper.join(file)).unwrap()).unwrap();
        assert_eq!(got["theme"], "dark");
        assert_eq!(got["mcp"]["servers"]["mine"]["command"], json!(["mine"]));
        assert_eq!(
            got["mcp"]["servers"]["wixzel"],
            json!({ "type": "local", "command": [INSIDE_OS_MCP], "note": format!("at {INSIDE_OS_MCP}") })
        );
        // The real home's file is only read.
        assert_eq!(std::fs::read_to_string(home.join(file)).unwrap(), real);
        // Next time it starts from the layer's copy, and adds nothing twice.
        write_json_entry(&home, &upper, file, &at, &server).unwrap();
        let again: Value =
            serde_json::from_str(&std::fs::read_to_string(upper.join(file)).unwrap()).unwrap();
        assert_eq!(again, got);
        // No file anywhere: a new one with just the entry.
        let at = vec!["amp.mcpServers".to_owned()];
        write_json_entry(
            &home,
            &upper,
            "a/settings.json",
            &at,
            &json!({"command": "{os_mcp}"}),
        )
        .unwrap();
        let new: Value =
            serde_json::from_str(&std::fs::read_to_string(upper.join("a/settings.json")).unwrap())
                .unwrap();
        assert_eq!(
            new,
            json!({ "amp.mcpServers": { "wixzel": { "command": INSIDE_OS_MCP } } })
        );
    }

    #[test]
    fn a_file_that_isnt_plain_json_is_left_alone() {
        let d = capd::dev::temp_dir("json-mcp-bad");
        let (home, upper) = (d.join("home"), d.join("layer"));
        std::fs::create_dir_all(home.join(".gemini")).unwrap();
        let jsonc = "{\n  // mine\n  \"mcpServers\": {}\n}\n";
        std::fs::write(home.join(".gemini/settings.json"), jsonc).unwrap();
        let at = vec!["mcpServers".to_owned()];
        let e =
            write_json_entry(&home, &upper, ".gemini/settings.json", &at, &json!({})).unwrap_err();
        assert!(e.contains("isn't plain JSON"), "{e}");
        assert!(!upper.join(".gemini/settings.json").exists());
        assert_eq!(
            std::fs::read_to_string(home.join(".gemini/settings.json")).unwrap(),
            jsonc
        );
        // Servers where something else is: left alone too.
        std::fs::write(home.join(".gemini/settings.json"), r#"{"mcpServers":[1]}"#).unwrap();
        assert!(write_json_entry(&home, &upper, ".gemini/settings.json", &at, &json!({})).is_err());
        assert!(!upper.join(".gemini/settings.json").exists());
    }

    #[test]
    fn links_the_agent_left_in_its_layer_arent_followed() {
        let d = capd::dev::temp_dir("json-mcp-link");
        let (home, upper) = (d.join("home"), d.join("layer"));
        std::fs::create_dir_all(home.join(".config")).unwrap();
        std::fs::create_dir_all(upper.join(".gemini")).unwrap();
        let victim = home.join(".config/other.json");
        std::fs::write(&victim, "{}").unwrap();
        std::os::unix::fs::symlink(&victim, upper.join(".gemini/settings.json")).unwrap();
        let at = vec!["mcpServers".to_owned()];
        assert!(write_json_entry(&home, &upper, ".gemini/settings.json", &at, &json!({})).is_err());
        std::os::unix::fs::symlink(home.join(".config"), upper.join(".kiro")).unwrap();
        assert!(write_json_entry(&home, &upper, ".kiro/other.json", &at, &json!({})).is_err());
        assert!(write_toml_entry(&home, &upper, ".kiro/other.json").is_err());
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "{}");
    }

    #[test]
    fn do_takes_the_request_after_a_double_dash_as_it_is() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let (run, request, _) =
            do_args(&args(&["--no-caps", "--", "--capd", "x", "make a folder"])).unwrap();
        assert_eq!(run, ["--no-caps"]);
        assert_eq!(request, "--capd x make a folder");
        let (_, request, _) = do_args(&args(&["make", "a", "folder"])).unwrap();
        assert_eq!(request, "make a folder");
        assert!(do_args(&args(&["--bogus", "make"])).is_err());
        assert!(do_args(&args(&["--"])).is_err());
        let (run, request, _) = do_args(&args(&["--events", "tidy", "Downloads"])).unwrap();
        assert_eq!(run, ["--events"]);
        assert_eq!(request, "tidy Downloads");
    }

    #[test]
    fn bad_agent_names_never_reach_a_path() {
        let e = load_profile(&[PathBuf::from("/nonexistent")], "../etc/passwd").unwrap_err();
        assert!(e.contains("isn't an agent name"), "{e}");
    }
}
