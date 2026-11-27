//! `wx`: starts AI agents in their sandbox and manages them. Design notes:
//! docs/milestones/m2-launcher.md; identity: ADR-0011.
//!
//! `wx run` asks `capd` for a task (`agent.start`) and keeps that connection
//! open while the agent runs, so the task ends when `wx` does. The agent runs
//! in bubblewrap with its own home layer and only its task's socket to
//! `capd`, inside a systemd user scope that caps its memory, CPU and
//! processes.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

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
                 --log FILE  --no-caps (no systemd scope; tests and containers)
  ps    the agents running now
  stop AGENT | --all
        freeze the agent's processes at once, then kill them";

/// Where shipped profiles live; the repository's `profiles/` in the dev VM.
const PROFILES: &str = "/usr/share/wixzel/profiles";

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
        Some("ps") => ps(),
        Some("stop") => stop(&args[1..]),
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

#[derive(Debug)]
pub struct Profile {
    pub name: String,
    pub command: Vec<String>,
    pub hosts: Vec<String>,
    pub env: Vec<(String, String)>,
    pub limits: Limits,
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
        Ok(Profile {
            name: v["name"].as_str().ok_or("name is missing")?.to_owned(),
            command: strings("command")?,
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
            command: Vec::new(),
            hosts: Vec::new(),
            env: Vec::new(),
            limits: STRICT_LIMITS,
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
    let profile = match load_profile(&profile_dirs, &agent)? {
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
    let log = match log {
        Some(l) => l,
        None => {
            std::fs::create_dir_all(&layers).map_err(|e| format!("{}: {e}", layers.display()))?;
            layers.join("activity.jsonl")
        }
    };

    // The task lives as long as this connection.
    let mut launcher = Client::connect(&capd_socket)
        .map_err(|e| format!("can't reach capd at {}: {e}", capd_socket.display()))?;
    let project_text = project.display().to_string();
    let started = launcher
        .request(
            "agent.start",
            json!({ "agent": agent, "project": project_text }),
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
        allow: profile.hosts.iter().cloned().chain(allow).collect(),
        log: Some(log),
        capd: Some(socket.into()),
        extra_env: profile.env.clone(),
        ..Config::default()
    }
    .check()?;
    config.extra_env.push(("WX_TASK".into(), task.clone()));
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
    let code = wx_sandbox::run(&config, &command);
    drop(launcher);
    code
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
mod tests {
    use super::*;

    const CLAUDE: &str = include_str!("../../../profiles/claude.json");

    #[test]
    fn shipped_profiles_parse() {
        let p = Profile::parse(CLAUDE).unwrap();
        assert_eq!(p.name, "claude");
        assert_eq!(p.command, ["claude"]);
        assert!(p.hosts.contains(&"api.anthropic.com".to_owned()));
        let codex = Profile::parse(include_str!("../../../profiles/codex.json")).unwrap();
        assert_eq!(codex.name, "codex");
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
    fn bad_agent_names_never_reach_a_path() {
        let e = load_profile(&[PathBuf::from("/nonexistent")], "../etc/passwd").unwrap_err();
        assert!(e.contains("isn't an agent name"), "{e}");
    }
}
