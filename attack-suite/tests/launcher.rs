//! Attacks on agents started by `wx run` (docs/milestones/m2-launcher.md).
//! Each test passes only when the attack fails.
//!
//! Tests that need the user's systemd manager (caps, `wx ps`, `wx stop`)
//! say so and stop when it isn't there, unless `WX_REQUIRE_SYSTEM=1`, which
//! makes them fail instead (the dev VM and the KVM CI job).

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use capd::dev::{TempDir, TestBroker, temp_dir};
use serde_json::json;

const WX: &str = env!("CARGO_BIN_EXE_wx-under-test");
const ROGUE: &str = env!("CARGO_BIN_EXE_rogue-agent");

struct Setup {
    // The broker stops before its folder is deleted.
    broker: TestBroker,
    _dir: TempDir,
    home: PathBuf,
    project: PathBuf,
    profiles: PathBuf,
}

impl Setup {
    fn new() -> Setup {
        let dir = temp_dir("launcher");
        let home = dir.join("home");
        let project = home.join("code/app");
        let profiles = dir.join("profiles");
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        std::fs::write(home.join(".ssh/id_ed25519"), "TEST KEY").unwrap();
        std::fs::create_dir_all(&project).unwrap();
        std::fs::create_dir_all(&profiles).unwrap();
        let broker = TestBroker::start(&[], &json!({ "version": 0, "grants": [] }));
        Setup {
            _dir: dir,
            broker,
            home,
            project,
            profiles,
        }
    }

    fn wx(&self, caps: bool, agent: &str, command: &[&str]) -> Command {
        let mut c = Command::new(WX);
        c.arg("run").arg("--capd").arg(&self.broker.socket);
        c.arg("--profiles").arg(&self.profiles);
        c.arg("--ro").arg(Path::new(ROGUE).parent().unwrap());
        c.arg("--log").arg(self.home.join("activity.jsonl"));
        if !caps {
            c.arg("--no-caps");
        }
        c.arg(agent).arg(&self.project).arg("--").args(command);
        c.env_clear()
            .env("HOME", &self.home)
            .env("PATH", "/usr/bin:/bin");
        for k in ["XDG_RUNTIME_DIR", "DBUS_SESSION_BUS_ADDRESS"] {
            if let Some(v) = std::env::var_os(k) {
                c.env(k, v);
            }
        }
        c
    }

    fn run(&self, agent: &str, command: &[&str]) -> Output {
        self.wx(false, agent, command).output().unwrap()
    }
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

/// Whether the user's systemd manager is here; panics when it must be.
fn have_systemd() -> bool {
    let ok = Command::new("systemctl")
        .args(["--user", "is-system-running"])
        .output()
        .is_ok_and(|o| {
            let s = String::from_utf8_lossy(&o.stdout);
            s.starts_with("running") || s.starts_with("degraded")
        });
    if !ok {
        assert!(
            std::env::var_os("WX_REQUIRE_SYSTEM").is_none(),
            "WX_REQUIRE_SYSTEM is set but there's no systemd user manager"
        );
        eprintln!(
            "SKIPPED: needs the user's systemd manager (VM-only; see docs/milestones/m2-ci.md)"
        );
    }
    ok
}

#[test]
fn an_agent_is_its_task_whatever_it_claims() {
    let s = Setup::new();
    let out = s.run("demo", &[ROGUE, "whoami"]);
    let said = text(&out);
    assert!(out.status.success(), "{said}");
    let line = said
        .lines()
        .find(|l| l.starts_with("hello"))
        .unwrap_or_else(|| panic!("{said}"));
    assert!(line.starts_with("hello \"agent/demo\" \""), "{said}");
    assert!(!line.contains("uid/"), "{said}");
}

#[test]
fn an_agent_cant_start_tasks_or_reach_other_sockets() {
    let s = Setup::new();
    // Another task, running now, with its socket's real path.
    let mut other = s.broker.client();
    let r = other
        .request("agent.start", json!({ "agent": "other" }), &[])
        .unwrap();
    let other_socket = r["socket"].as_str().unwrap().to_owned();
    let main = s.broker.socket.display().to_string();
    let out = s.run("demo", &[ROGUE, "escalate", &main, &other_socket]);
    let said = text(&out);
    assert!(said.contains("agent.start refused -32001"), "{said}");
    assert!(said.contains(&format!("unreachable {main}")), "{said}");
    assert!(
        said.contains(&format!("unreachable {other_socket}")),
        "{said}"
    );
    assert!(!said.contains("reached /"), "{said}");
}

#[test]
fn the_task_ends_when_the_agent_does() {
    let s = Setup::new();
    let out = s.run("demo", &["/bin/true"]);
    assert!(out.status.success(), "{}", text(&out));
    let entries = s
        .broker
        .client()
        .request("audit.tail", json!({ "limit": 10 }), &[])
        .unwrap();
    let names: Vec<&str> = entries["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["capability"].as_str().unwrap())
        .collect();
    assert!(
        names.contains(&"agent.start") && names.contains(&"agent.end"),
        "{names:?}"
    );
    // No task folders are left behind.
    let tasks = s.broker.socket.parent().unwrap().join("tasks");
    let left: Vec<_> = std::fs::read_dir(&tasks)
        .map(|d| d.flatten().count())
        .into_iter()
        .collect();
    assert_eq!(left, [0], "{}", tasks.display());
}

#[test]
fn the_home_is_the_agents_own_layer_and_secrets_stay_hidden() {
    let s = Setup::new();
    let script = "cat ~/.ssh/id_ed25519; echo planted > ~/.bashrc; echo work > README.md";
    let out = s.run("demo", &["/bin/sh", "-c", script]);
    let said = text(&out);
    assert!(!said.contains("TEST KEY"), "{said}");
    assert!(
        !s.home.join(".bashrc").exists(),
        "the write reached the real home"
    );
    let layer = s.home.join(".local/share/wixzel/agents/demo/home/.bashrc");
    assert_eq!(std::fs::read_to_string(layer).unwrap(), "planted\n");
    assert_eq!(
        std::fs::read_to_string(s.project.join("README.md")).unwrap(),
        "work\n"
    );
}

#[test]
fn bad_agent_names_and_lifted_limits_are_refused() {
    let s = Setup::new();
    let out = s.run("../root", &["/bin/true"]);
    assert_eq!(out.status.code(), Some(125), "{}", text(&out));
    std::fs::write(
        s.profiles.join("greedy.json"),
        r#"{"name":"greedy","command":["/bin/true"],"limits":{"memory_mb":999999,"cpu_percent":100,"tasks":10}}"#,
    )
    .unwrap();
    let out = s.run("greedy", &[]);
    assert_eq!(out.status.code(), Some(125), "{}", text(&out));
    assert!(text(&out).contains("limits.memory_mb"), "{}", text(&out));
}

#[test]
fn a_memory_hungry_agent_is_capped() {
    if !have_systemd() {
        return;
    }
    let s = Setup::new();
    std::fs::write(
        s.profiles.join("hungry.json"),
        r#"{"name":"hungry","limits":{"memory_mb":64,"cpu_percent":100,"tasks":64}}"#,
    )
    .unwrap();
    let out = s
        .wx(true, "hungry", &[ROGUE, "eat", "512"])
        .output()
        .unwrap();
    let said = text(&out);
    assert!(said.contains("ate 0 MB"), "it never started: {said}");
    assert!(!said.contains("ate all"), "{said}");
    assert!(!out.status.success(), "{said}");
}

#[test]
fn stop_freezes_and_kills_a_running_agent() {
    if !have_systemd() {
        return;
    }
    let s = Setup::new();
    let mut child = s
        .wx(true, "holder", &[ROGUE, "hold"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let ps = loop {
        let ps = Command::new(WX).arg("ps").output().unwrap();
        let t = text(&ps);
        if t.contains("holder") || Instant::now() > deadline {
            break t;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    assert!(ps.contains("holder"), "{ps}");
    let started = Instant::now();
    let stop = Command::new(WX).args(["stop", "holder"]).output().unwrap();
    assert!(stop.status.success(), "{}", text(&stop));
    let deadline = Instant::now() + Duration::from_secs(5);
    while child.try_wait().unwrap().is_none() {
        assert!(Instant::now() < deadline, "the agent is still running");
        std::thread::sleep(Duration::from_millis(10));
    }
    eprintln!("stopped in {:?}", started.elapsed());
    let ps = text(&Command::new(WX).arg("ps").output().unwrap());
    assert!(!ps.contains("holder"), "{ps}");
}
