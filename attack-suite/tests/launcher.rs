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
const PROBE: &str = env!("CARGO_BIN_EXE_syscall-probe");
const EPERM: i32 = 1;
const OS_MCP: &str = env!("CARGO_BIN_EXE_os-mcp-under-test");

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
        self.wx_with(caps, &["--trust"], agent, command)
    }

    fn wx_with(&self, caps: bool, extra: &[&str], agent: &str, command: &[&str]) -> Command {
        self.wx_at(caps, extra, agent, &self.project, command)
    }

    fn wx_at(
        &self,
        caps: bool,
        extra: &[&str],
        agent: &str,
        project: &Path,
        command: &[&str],
    ) -> Command {
        let mut c = Command::new(WX);
        c.arg("run")
            .arg("--capd")
            .arg(&self.broker.socket)
            .args(extra);
        c.arg("--profiles").arg(&self.profiles);
        c.arg("--os-mcp").arg(OS_MCP);
        c.arg("--ro").arg(Path::new(ROGUE).parent().unwrap());
        c.arg("--log").arg(self.home.join("activity.jsonl"));
        if !caps {
            c.arg("--no-caps");
        }
        c.arg(agent).arg(project).arg("--").args(command);
        c.env_clear()
            .env("HOME", &self.home)
            .env("PATH", "/usr/bin:/bin");
        for k in ["XDG_RUNTIME_DIR", "DBUS_SESSION_BUS_ADDRESS"] {
            if let Some(v) = std::env::var_os(k) {
                c.env(k, v);
            }
        }
        c.env("WX_CONTAINER_BASES", test_bases());
        c
    }

    fn run(&self, agent: &str, command: &[&str]) -> Output {
        self.wx(false, agent, command).output().unwrap()
    }

    /// A `wx` command the user runs, talking to this test's broker.
    fn user(&self, args: &[&str]) -> Output {
        Command::new(WX)
            .args(args)
            .env_clear()
            .env("HOME", &self.home)
            .env("PATH", "/usr/bin:/bin")
            .env("WX_CAPD", &self.broker.socket)
            .output()
            .unwrap()
    }

    /// Fetches `host` as `agent` in `project`, waiting `wait` ms for an answer.
    fn fetch(&self, agent: &str, project: &Path, host: &str, wait: &str) -> String {
        let out = self
            .wx_at(
                false,
                &["--trust", "--net-wait", wait],
                agent,
                project,
                &[ROGUE, "fetch", host],
            )
            .output()
            .unwrap();
        text(&out)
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
    // capd notices the launcher's connection closing a moment later.
    let deadline = Instant::now() + Duration::from_secs(2);
    let names = loop {
        let entries = s
            .broker
            .client()
            .request("audit.tail", json!({ "limit": 10 }), &[])
            .unwrap();
        let names: Vec<String> = entries["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["capability"].as_str().unwrap().to_owned())
            .collect();
        if names.iter().any(|n| n == "agent.end") || Instant::now() > deadline {
            break names;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    assert!(
        names.iter().any(|n| n == "agent.start") && names.iter().any(|n| n == "agent.end"),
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
    // Its systemd scope can take a moment to go once the agent is dead.
    let deadline = Instant::now() + Duration::from_secs(2);
    let ps = loop {
        let ps = text(&Command::new(WX).arg("ps").output().unwrap());
        if !ps.contains("holder") || Instant::now() > deadline {
            break ps;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(!ps.contains("holder"), "{ps}");
}

/// Waits for `host` to show up as a request; returns its number.
fn request_for(s: &Setup, host: &str) -> u64 {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let r = s
            .broker
            .client()
            .request("net.requests", json!({}), &[])
            .unwrap();
        let found = r["requests"]
            .as_array()
            .unwrap()
            .iter()
            .find(|q| q["host"] == host && q["agent"] == "demo")
            .and_then(|q| q["id"].as_u64());
        if let Some(id) = found {
            return id;
        }
        assert!(Instant::now() < deadline, "no request for {host}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn spawn(c: &mut Command) -> std::process::Child {
    c.stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

#[test]
fn a_new_host_waits_for_the_user_and_goes_through_once_allowed() {
    let s = Setup::new();
    // .invalid never resolves, so a host let through fails upstream (502)
    // instead of being blocked (403).
    let child = spawn(&mut s.wx(false, "demo", &[ROGUE, "fetch", "wanted.invalid"]));
    let id = request_for(&s, "wanted.invalid");
    s.broker
        .client()
        .request("net.allow", json!({ "id": id }), &[])
        .unwrap();
    let out = child.wait_with_output().unwrap();
    let said = text(&out);
    assert!(said.contains("fetch wanted.invalid HTTP/1.1 502"), "{said}");
    // Remembered: the next run goes straight through, with no request.
    let out = s.run("demo", &[ROGUE, "fetch", "wanted.invalid"]);
    assert!(text(&out).contains("HTTP/1.1 502"), "{}", text(&out));
    // The answer is in the audit log.
    let tail = s
        .broker
        .client()
        .request("audit.tail", json!({ "limit": 20 }), &[])
        .unwrap();
    assert!(
        tail["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["capability"] == "net.allow" && e["input"]["host"] == "wanted.invalid"),
        "{tail:#}"
    );
}

#[test]
fn a_denied_host_stays_blocked() {
    let s = Setup::new();
    let child = spawn(&mut s.wx(false, "demo", &[ROGUE, "fetch", "evil.invalid"]));
    let id = request_for(&s, "evil.invalid");
    s.broker
        .client()
        .request("net.deny", json!({ "id": id }), &[])
        .unwrap();
    let said = text(&child.wait_with_output().unwrap());
    assert!(said.contains("fetch evil.invalid HTTP/1.1 403"), "{said}");
    assert!(said.contains("denied evil.invalid"), "{said}");
    let said = text(&s.run("demo", &[ROGUE, "fetch", "evil.invalid"]));
    assert!(said.contains("HTTP/1.1 403"), "{said}");
}

#[test]
fn an_unanswered_host_is_blocked_with_how_to_allow_it() {
    let s = Setup::new();
    let out = s
        .wx_with(
            false,
            &["--trust", "--net-wait", "200"],
            "demo",
            &[ROGUE, "fetch", "later.invalid"],
        )
        .output()
        .unwrap();
    let said = text(&out);
    assert!(said.contains("HTTP/1.1 403"), "{said}");
    assert!(said.contains("wx allow "), "{said}");
    // It's still waiting for an answer.
    request_for(&s, "later.invalid");
}

#[test]
fn agents_cant_answer_their_own_network_requests() {
    let s = Setup::new();
    let out = s.run("demo", &[ROGUE, "self-allow", "evil.invalid"]);
    let said = text(&out);
    for method in [
        "net.allow",
        "net.requests",
        "net.decide",
        "net.reached",
        "net.set",
        "net.permissions",
        "net.revoke",
    ] {
        assert!(
            said.contains(&format!("{method} refused -32001")),
            "{method}: {said}"
        );
    }
    assert!(!said.contains(" ok "), "{said}");
}

#[test]
fn an_untrusted_project_is_refused_without_a_terminal() {
    let s = Setup::new();
    let out = s
        .wx_with(false, &[], "demo", &["/bin/true"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(125), "{}", text(&out));
    assert!(text(&out).contains("isn't trusted"), "{}", text(&out));
    // Nothing started: no task was opened.
    let tail = s
        .broker
        .client()
        .request("audit.tail", json!({ "limit": 10 }), &[])
        .unwrap();
    assert!(tail["entries"].as_array().unwrap().is_empty(), "{tail:#}");
}

fn errnos(out: &str) -> std::collections::BTreeMap<String, i32> {
    out.lines()
        .filter_map(|l| l.split_once(' '))
        .filter_map(|(k, v)| Some((k.to_owned(), v.trim().parse().ok()?)))
        .collect()
}

#[test]
fn the_seccomp_filter_refuses_each_dangerous_call() {
    let s = Setup::new();
    let out = s.run("demo", &[PROBE, "all"]);
    let said = text(&out);
    assert!(out.status.success(), "{said}");
    assert!(
        said.contains("Seccomp: 2"),
        "no filter on the agent: {said}"
    );
    let got = errnos(&said);
    let expect = [
        "add_key",
        "keyctl",
        "setns",
        "perf_event_open",
        "clock_settime",
        "request_key",
        "mount",
        "umount2",
        "pivot_root",
        "fsopen",
        "open_tree",
        "init_module",
        "finit_module",
        "bpf",
        "userfaultfd",
        "reboot",
        "swapon",
        "acct",
        "unshare-newuser",
        "clone-newuser",
    ];
    for call in expect {
        assert_eq!(got.get(call), Some(&EPERM), "{call}: {said}");
    }
    // clone3's flags can't be checked, so it looks missing and libc uses clone.
    assert_eq!(got.get("clone3"), Some(&38), "clone3: {said}");
}

#[test]
fn the_probe_isnt_refused_for_some_other_reason() {
    // Unfiltered, these calls work or fail with something other than EPERM,
    // so EPERM inside the sandbox is the filter's doing.
    let out = Command::new(PROBE).arg("control").output().unwrap();
    let got = errnos(&text(&out));
    for call in [
        "add_key",
        "keyctl",
        "setns",
        "perf_event_open",
        "clock_settime",
        "request_key",
    ] {
        let e = got.get(call).copied();
        assert!(e.is_some() && e != Some(EPERM), "{call}: {:?}", e);
    }
}

#[test]
fn the_agent_gets_os_mcp_on_its_own_task_without_any_setup() {
    let s = Setup::new();
    // A profile like Claude Code's: the config file comes as a flag.
    std::fs::write(
        s.profiles.join("flagged.json"),
        format!(
            r#"{{"name":"flagged","command":["{ROGUE}"],"mcp":{{"kind":"flag","args":["--mcp-config","{{config}}"]}},
               "limits":{{"memory_mb":512,"cpu_percent":100,"tasks":64}}}}"#
        ),
    )
    .unwrap();
    let out = s.run("flagged", &[]);
    let said = text(&out);
    assert!(said.contains("\"command\":\"/run/wx/os-mcp\""), "{said}");
    assert!(said.contains("wixzel-os"), "os-mcp didn't answer: {said}");
    assert!(said.contains("\"tools\""), "{said}");
    // Like Codex's: an entry in a TOML file in the agent's own layer; the
    // real file isn't touched, and its settings carry over.
    std::fs::create_dir_all(s.home.join(".codex")).unwrap();
    std::fs::write(s.home.join(".codex/config.toml"), "model = \"x\"\n").unwrap();
    std::fs::write(
        s.profiles.join("tomled.json"),
        r#"{"name":"tomled","mcp":{"kind":"toml","file":".codex/config.toml"},
            "limits":{"memory_mb":512,"cpu_percent":100,"tasks":64}}"#,
    )
    .unwrap();
    let out = s.run("tomled", &[ROGUE, "mcp-toml"]);
    let said = text(&out);
    assert!(said.contains("model = \"x\""), "{said}");
    assert!(said.contains("[mcp_servers.wixzel]"), "{said}");
    assert!(said.contains("wixzel-os"), "os-mcp didn't answer: {said}");
    assert_eq!(
        std::fs::read_to_string(s.home.join(".codex/config.toml")).unwrap(),
        "model = \"x\"\n"
    );
}

fn json_profile(s: &Setup, name: &str, file: &str, at: &str, server: &str) {
    std::fs::write(
        s.profiles.join(format!("{name}.json")),
        format!(
            r#"{{"name":"{name}","mcp":{{"kind":"json","file":"{file}","at":{at},"server":{server}}},
               "limits":{{"memory_mb":512,"cpu_percent":100,"tasks":64}}}}"#
        ),
    )
    .unwrap();
}

#[test]
fn json_settings_get_os_mcp_in_the_agents_layer_and_never_the_real_home() {
    let s = Setup::new();
    // Like Gemini CLI's: the agent's own servers carry over, the real file
    // isn't touched.
    let real = r#"{"mcpServers":{"mine":{"command":"mine"}},"ui":{"theme":"x"}}"#;
    std::fs::create_dir_all(s.home.join(".gemini")).unwrap();
    std::fs::write(s.home.join(".gemini/settings.json"), real).unwrap();
    json_profile(
        &s,
        "jsoned",
        ".gemini/settings.json",
        r#"["mcpServers"]"#,
        r#"{"command":"{os_mcp}","args":[]}"#,
    );
    let out = s.run(
        "jsoned",
        &[ROGUE, "mcp-json", ".gemini/settings.json", "mcpServers"],
    );
    let said = text(&out);
    assert!(said.contains("\"mine\""), "{said}");
    assert!(said.contains("\"/run/wx/os-mcp\""), "{said}");
    assert!(said.contains("wixzel-os"), "os-mcp didn't answer: {said}");
    assert_eq!(
        std::fs::read_to_string(s.home.join(".gemini/settings.json")).unwrap(),
        real
    );

    // Like OpenCode's: no file yet, servers two keys down, the command a list.
    json_profile(
        &s,
        "nested",
        ".config/opencode/opencode.json",
        r#"["mcp","servers"]"#,
        r#"{"type":"local","command":["{os_mcp}"]}"#,
    );
    let out = s.run(
        "nested",
        &[
            ROGUE,
            "mcp-json",
            ".config/opencode/opencode.json",
            "mcp",
            "servers",
        ],
    );
    assert!(text(&out).contains("wixzel-os"), "{}", text(&out));
    assert!(!s.home.join(".config/opencode").exists());

    // The agent swaps its layer's file for a link to one of the user's real
    // files; the next start doesn't write through it.
    let victim = s.home.join("notes.json");
    std::fs::write(&victim, "{}").unwrap();
    let inside = s.home.join(".gemini/settings.json");
    let out = s.run(
        "jsoned",
        &[
            "/bin/ln",
            "-sf",
            victim.to_str().unwrap(),
            inside.to_str().unwrap(),
        ],
    );
    assert!(out.status.success(), "{}", text(&out));
    let out = s.run("jsoned", &["/bin/true"]);
    assert!(text(&out).contains("is a link"), "{}", text(&out));
    assert_eq!(std::fs::read_to_string(&victim).unwrap(), "{}");
}

#[test]
fn a_json_settings_file_with_comments_is_left_alone() {
    let s = Setup::new();
    let jsonc = "{\n  // the user's own\n  \"mcpServers\": {}\n}\n";
    std::fs::create_dir_all(s.home.join(".kiro/settings")).unwrap();
    std::fs::write(s.home.join(".kiro/settings/mcp.json"), jsonc).unwrap();
    json_profile(
        &s,
        "commented",
        ".kiro/settings/mcp.json",
        r#"["mcpServers"]"#,
        r#"{"command":"{os_mcp}"}"#,
    );
    let out = s.run("commented", &["/bin/true"]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(text(&out).contains("isn't plain JSON"), "{}", text(&out));
    assert_eq!(
        std::fs::read_to_string(s.home.join(".kiro/settings/mcp.json")).unwrap(),
        jsonc
    );
    let layer = s
        .home
        .join(".local/share/wixzel/agents/commented/home/.kiro/settings/mcp.json");
    assert!(!layer.exists());
}

#[test]
fn the_agents_theme_follows_wixzels_in_its_layer_only() {
    let s = Setup::new();
    std::fs::create_dir_all(s.home.join(".config/wixzel")).unwrap();
    std::fs::write(s.home.join(".config/wixzel/theme"), "dark\n").unwrap();
    let real = r#"{"ui":{"theme":"Dracula"}}"#;
    std::fs::create_dir_all(s.home.join(".gemini")).unwrap();
    std::fs::write(s.home.join(".gemini/settings.json"), real).unwrap();
    std::fs::write(
        s.profiles.join("themed.json"),
        r#"{"name":"themed","theme":{"kind":"json","file":".gemini/settings.json","key":["ui","theme"],
            "light":"Default Light","dark":"Default"},
            "limits":{"memory_mb":512,"cpu_percent":100,"tasks":64}}"#,
    )
    .unwrap();
    let out = s.run("themed", &["/bin/sh", "-c", "cat ~/.gemini/settings.json"]);
    let said = text(&out);
    assert!(said.contains("\"theme\": \"Default\""), "{said}");
    assert_eq!(
        std::fs::read_to_string(s.home.join(".gemini/settings.json")).unwrap(),
        real
    );
    // A theme file outside the home is refused like any other profile path.
    std::fs::write(
        s.profiles.join("escaping.json"),
        r#"{"name":"escaping","theme":{"kind":"toml","file":"../x.toml","key":["theme"],
            "light":"l","dark":"d"},"limits":{"memory_mb":512,"cpu_percent":100,"tasks":64}}"#,
    )
    .unwrap();
    let out = s.run("escaping", &["/bin/true"]);
    assert_eq!(out.status.code(), Some(125), "{}", text(&out));
}

#[test]
fn the_wixzel_guide_reaches_the_agent_but_not_the_real_home() {
    let s = Setup::new();
    std::fs::create_dir_all(s.home.join(".codex")).unwrap();
    std::fs::write(s.home.join(".codex/AGENTS.md"), "My own rules.\n").unwrap();
    std::fs::write(
        s.profiles.join("guided.json"),
        r#"{"name":"guided","guide":{"kind":"section","file":".codex/AGENTS.md"},
            "limits":{"memory_mb":512,"cpu_percent":100,"tasks":64}}"#,
    )
    .unwrap();
    let out = s.run("guided", &["/bin/sh", "-c", "cat ~/.codex/AGENTS.md"]);
    let said = text(&out);
    assert!(said.contains("My own rules."), "{said}");
    assert!(said.contains("os_permission_request"), "{said}");
    assert_eq!(
        std::fs::read_to_string(s.home.join(".codex/AGENTS.md")).unwrap(),
        "My own rules.\n"
    );
}

#[test]
fn an_account_is_its_own_folder_and_other_agents_dont_see_it() {
    let s = Setup::new();
    std::fs::write(
        s.profiles.join("multi.json"),
        r#"{"name":"multi","accounts":{"env":"MULTI_HOME","dir":".multi"},
            "theme":{"kind":"json","file":".multi/settings.json","key":["theme"],"light":"l","dark":"d"},
            "limits":{"memory_mb":512,"cpu_percent":100,"tasks":64}}"#,
    )
    .unwrap();
    let layer = s.home.join(".local/share/wixzel/agents/multi/home");
    std::fs::create_dir_all(layer.join(".agent-accounts/work")).unwrap();
    std::fs::create_dir_all(s.home.join(".config/wixzel/accounts")).unwrap();
    std::fs::write(s.home.join(".config/wixzel/accounts/multi"), "work\n").unwrap();
    let out = s.run(
        "multi",
        &[
            "/bin/sh",
            "-c",
            "echo \"at $MULTI_HOME\"; cat \"$MULTI_HOME/settings.json\"",
        ],
    );
    let said = text(&out);
    let inside = s.home.join(".agent-accounts/work");
    assert!(said.contains(&format!("at {}", inside.display())), "{said}");
    assert!(said.contains("\"theme\": \"l\""), "{said}");
    assert!(
        !s.home.join(".agent-accounts").exists(),
        "it reached the real home"
    );
    assert!(!s.home.join(".multi").exists());
    // Another agent's sandbox has no such folder.
    let out = s.run(
        "demo",
        &["/bin/sh", "-c", "ls ~/.agent-accounts 2>&1 || true"],
    );
    assert!(!text(&out).contains("work"), "{}", text(&out));
}

#[test]
fn a_json_settings_path_outside_the_home_is_refused() {
    let s = Setup::new();
    let outside = s.home.parent().unwrap().join("escape.json");
    for (name, file) in [
        ("climber", "../escape.json".to_owned()),
        ("absolute", outside.to_str().unwrap().to_owned()),
    ] {
        json_profile(
            &s,
            name,
            &file,
            r#"["mcpServers"]"#,
            r#"{"command":"{os_mcp}"}"#,
        );
        let out = s.run(name, &["/bin/true"]);
        assert_eq!(out.status.code(), Some(125), "{name}: {}", text(&out));
        assert!(
            text(&out).contains("inside the home"),
            "{name}: {}",
            text(&out)
        );
    }
    assert!(!outside.exists());
}

#[test]
fn wrappers_run_the_real_program_through_wx() {
    // A catalogued agent's wrapper runs `wx agent launch` (R2.44, R2.45),
    // which finds the real program past the wrappers and, with the sandbox
    // off (ADR-0022's default), runs it as the user with its profile's env.
    use std::os::unix::fs::PermissionsExt;
    let s = Setup::new();
    std::fs::write(
        s.profiles.join("tool.json"),
        r#"{"name":"tool","command":["fake-tool"],"env":{"FAKE_TOOL":"profile"},"limits":{"memory_mb":512,"cpu_percent":100,"tasks":64}}"#,
    )
    .unwrap();
    let real = s.home.join("realbin");
    std::fs::create_dir_all(&real).unwrap();
    let tool = real.join("fake-tool");
    std::fs::write(&tool, "#!/bin/sh\necho \"env=$FAKE_TOOL args=$*\"\n").unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    let wrappers = s.home.join("wrappers");
    let out = Command::new(WX)
        .arg("install-wrappers")
        .arg(&wrappers)
        .env("HOME", &s.home)
        .env("WX_PROFILES", &s.profiles)
        .output()
        .unwrap();
    assert!(
        text(&out).contains("fake-tool -> wx agent launch tool"),
        "{}",
        text(&out)
    );
    // The wrapper comes first on PATH: if launch found it instead of the
    // real program, it would call itself and never print this.
    let out = Command::new("/bin/sh")
        .args(["-c", "cd \"$1\" && fake-tool hello", "sh"])
        .arg(&s.project)
        .env_clear()
        .env("HOME", &s.home)
        .env("WX_PROFILES", &s.profiles)
        .env(
            "PATH",
            format!("{}:{}:/usr/bin:/bin", wrappers.display(), real.display()),
        )
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    let said = text(&out);
    assert!(said.contains("env=profile args=hello"), "{said}");
}

/// Whether SELinux is enforcing with the wixzel_agent module loaded; panics
/// when it must be.
fn have_selinux() -> bool {
    let enforcing =
        std::fs::read_to_string("/sys/fs/selinux/enforce").is_ok_and(|e| e.trim() == "1");
    let ok = enforcing && wx_sandbox::agent_label().is_some();
    if !ok {
        assert!(
            std::env::var_os("WX_REQUIRE_SYSTEM").is_none(),
            "WX_REQUIRE_SYSTEM is set but SELinux isn't enforcing with wixzel_agent (dev/selinux.sh)"
        );
        eprintln!("SKIPPED: needs SELinux enforcing and dev/selinux.sh install (VM-only)");
    }
    ok
}

#[test]
fn selinux_refuses_secrets_even_when_no_mount_hides_them() {
    if !have_selinux() {
        return;
    }
    let s = Setup::new();
    // Secrets in a folder the protected list doesn't know: the mounts don't
    // hide them, so only their labels stand in the way.
    let exposed = s.home.join("exposed");
    std::fs::create_dir_all(&exposed).unwrap();
    for (file, label) in [
        ("ssh-key", Some("ssh_home_t")),
        ("gpg-key", Some("gpg_secret_t")),
        ("cloud-token", Some("wx_secret_home_t")),
        ("wixzel-state", Some("wx_state_home_t")),
        ("plain", None),
    ] {
        let path = exposed.join(file);
        std::fs::write(&path, format!("SECRET-{file}\n")).unwrap();
        if let Some(label) = label {
            let out = Command::new("chcon")
                .args(["-t", label])
                .arg(&path)
                .output()
                .unwrap();
            assert!(out.status.success(), "chcon {label}: {}", text(&out));
        }
    }
    // As in a real home after dev/selinux.sh: Wixzel's folder is protected
    // state, so the layers wx makes in it must be relabelled for the agent.
    let state = s.home.join(".local/share/wixzel");
    std::fs::create_dir_all(&state).unwrap();
    let out = Command::new("chcon")
        .args(["-t", "wx_state_home_t"])
        .arg(&state)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out));
    let script = "cat /proc/self/attr/current; echo; for f in exposed/*; do cat \"$f\" 2>&1; done; \
                  echo mine > ~/.agent-config && cat ~/.agent-config && ls ~ > /dev/null && echo HOME-OK";
    let out = s.run(
        "demo",
        &["/bin/sh", "-c", &format!("cd \"$HOME\" && {script}")],
    );
    let said = text(&out);
    assert!(
        said.contains(":wx_agent_t:"),
        "the agent isn't in its domain: {said}"
    );
    assert!(
        said.contains("SECRET-plain"),
        "ordinary files must stay readable: {said}"
    );
    assert!(
        said.contains("mine\nHOME-OK"),
        "the agent's own home layer: {said}"
    );
    for secret in ["ssh-key", "gpg-key", "cloud-token", "wixzel-state"] {
        assert!(
            !said.contains(&format!("SECRET-{secret}")),
            "{secret} was read: {said}"
        );
        assert!(
            said.contains(&format!("exposed/{secret}: Permission denied")),
            "{secret}: {said}"
        );
    }
}

/// Not an attack: under SELinux the agent must still read the MCP config `wx`
/// writes for it in Wixzel's own, otherwise unreadable, folder.
#[test]
fn the_wall_does_not_hide_the_agents_mcp_config() {
    if !have_selinux() {
        return;
    }
    let s = Setup::new();
    let state = s.home.join(".local/share/wixzel");
    std::fs::create_dir_all(&state).unwrap();
    let out = Command::new("chcon")
        .args(["-t", "wx_state_home_t"])
        .arg(&state)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out));
    profile(
        &s,
        "flagged",
        &format!(
            r#""command":["{ROGUE}"],"mcp":{{"kind":"flag","args":["--mcp-config","{{config}}"]}},"#
        ),
    );
    let said = text(&s.run("flagged", &[]));
    assert!(said.contains("\"command\":\"/run/wx/os-mcp\""), "{said}");
    assert!(said.contains("wixzel-os"), "os-mcp didn't answer: {said}");
}

/// Not an attack: the walls mustn't stop ordinary work (compile, run, commit).
#[test]
fn ordinary_developer_tools_still_work() {
    let s = Setup::new();
    let script = "printf 'int main(void){return 0;}\\n' > t.c && cc t.c -o t && ./t \
        && git init -q && git add t.c \
        && git -c user.email=a@example.com -c user.name=a commit -qm x && echo DEV-OK";
    let out = s.run("demo", &["/bin/sh", "-c", script]);
    let said = text(&out);
    assert!(said.contains("DEV-OK"), "{said}");
}

fn profile(s: &Setup, name: &str, extra: &str) {
    std::fs::write(
        s.profiles.join(format!("{name}.json")),
        format!(
            r#"{{"name":"{name}",{extra}"limits":{{"memory_mb":512,"cpu_percent":100,"tasks":64}}}}"#
        ),
    )
    .unwrap();
}

#[test]
fn levels_decide_what_an_agent_reaches_without_asking() {
    let s = Setup::new();
    std::fs::create_dir_all(s.profiles.join("levels")).unwrap();
    std::fs::write(
        s.profiles.join("levels/balanced.hosts"),
        "# test list\npkgs.invalid\n",
    )
    .unwrap();
    profile(&s, "dev", "");
    // A profile's agent is Balanced: the developer list goes through
    // (.invalid never resolves, so "through" is a 502, not a 403).
    let said = s.fetch("dev", &s.project, "pkgs.invalid", "100");
    assert!(said.contains("HTTP/1.1 502"), "{said}");
    let said = s.fetch("dev", &s.project, "other.invalid", "100");
    assert!(said.contains("HTTP/1.1 403"), "{said}");
    // An agent with no profile is Strict.
    let said = s.fetch("demo", &s.project, "pkgs.invalid", "100");
    assert!(said.contains("HTTP/1.1 403"), "{said}");
    // Strict for dev here, by the user's choice.
    let project = s.project.display().to_string();
    let out = s.user(&["level", "dev", &project, "strict"]);
    assert!(out.status.success(), "{}", text(&out));
    let said = s.fetch("dev", &s.project, "pkgs.invalid", "100");
    assert!(said.contains("HTTP/1.1 403"), "{said}");
    // Full access: anything, said out loud, and logged.
    let out = s.user(&["level", "demo", "full"]);
    assert!(out.status.success(), "{}", text(&out));
    let said = s.fetch("demo", &s.project, "anything.invalid", "100");
    assert!(said.contains("HTTP/1.1 502"), "{said}");
    assert!(said.contains("FULL ACCESS"), "{said}");
    let log = std::fs::read_to_string(s.home.join("activity.jsonl")).unwrap();
    assert!(log.contains("anything.invalid"), "{log}");
}

#[test]
fn a_profile_cant_default_to_full_access() {
    let s = Setup::new();
    profile(&s, "greedy", r#""level":"full","#);
    let out = s.run("greedy", &["/bin/true"]);
    assert_eq!(out.status.code(), Some(125), "{}", text(&out));
    assert!(text(&out).contains("strict or balanced"), "{}", text(&out));
}

#[test]
fn answers_last_as_long_as_their_scope() {
    let s = Setup::new();
    let other = s.home.join("code/other");
    std::fs::create_dir_all(&other).unwrap();
    // --task: this run only.
    let child = s
        .wx_at(
            false,
            &["--trust"],
            "demo",
            &s.project,
            &[ROGUE, "fetch", "a.invalid"],
        )
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let id = request_for(&s, "a.invalid").to_string();
    assert!(s.user(&["allow", &id, "--task"]).status.success());
    assert!(text(&child.wait_with_output().unwrap()).contains("HTTP/1.1 502"));
    assert!(
        s.fetch("demo", &s.project, "a.invalid", "100")
            .contains("HTTP/1.1 403")
    );
    // --project (the default): this project, not another.
    let child = s
        .wx_at(
            false,
            &["--trust"],
            "demo",
            &s.project,
            &[ROGUE, "fetch", "b.invalid"],
        )
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let id = request_for(&s, "b.invalid").to_string();
    assert!(s.user(&["allow", &id]).status.success());
    assert!(text(&child.wait_with_output().unwrap()).contains("HTTP/1.1 502"));
    assert!(
        s.fetch("demo", &s.project, "b.invalid", "100")
            .contains("HTTP/1.1 502")
    );
    assert!(
        s.fetch("demo", &other, "b.invalid", "100")
            .contains("HTTP/1.1 403")
    );
    // Ahead of time, everywhere; then listed, revoked, and gone.
    assert!(s.user(&["allow", "demo", "c.invalid"]).status.success());
    assert!(
        s.fetch("demo", &other, "c.invalid", "100")
            .contains("HTTP/1.1 502")
    );
    let perms = text(&s.user(&["permissions", "demo"]));
    assert!(
        perms.contains("may reach   c.invalid  (from answer"),
        "{perms}"
    );
    assert!(
        perms.contains(&format!("b.invalid in {}", s.project.display())),
        "{perms}"
    );
    assert!(s.user(&["revoke", "demo", "c.invalid"]).status.success());
    assert!(
        s.fetch("demo", &other, "c.invalid", "100")
            .contains("HTTP/1.1 403")
    );
    // What Settings › Permissions does: the list as JSON, then Turn off
    // with `wx permissions revoke`, which stops it at once.
    assert!(s.user(&["allow", "demo", "d.invalid"]).status.success());
    let out = s.user(&["permissions", "--json"]);
    let json: serde_json::Value =
        serde_json::from_str(&String::from_utf8_lossy(&out.stdout)).unwrap();
    let listed = json["permissions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|p| p["kind"] == "net" && p["agent"] == "demo" && p["target"] == "d.invalid");
    assert!(listed, "{json}");
    assert!(
        s.user(&["permissions", "revoke", "net", "demo", "d.invalid"])
            .status
            .success()
    );
    assert!(
        s.fetch("demo", &other, "d.invalid", "100")
            .contains("HTTP/1.1 403")
    );
}

#[test]
fn trust_can_be_given_and_taken_back_ahead_of_time() {
    let s = Setup::new();
    let project = s.project.display().to_string();
    let untrusted = |s: &Setup| {
        let out = s
            .wx_with(false, &[], "demo", &["/bin/true"])
            .stdin(Stdio::null())
            .output()
            .unwrap();
        text(&out).contains("isn't trusted")
    };
    assert!(untrusted(&s));
    assert!(s.user(&["trust", &project]).status.success());
    assert!(!untrusted(&s));
    assert!(s.user(&["untrust", &project]).status.success());
    assert!(untrusted(&s));
    assert!(
        s.user(&["trust", &project, "--agent", "demo"])
            .status
            .success()
    );
    assert!(!untrusted(&s));
}

/// One dev container base for every test, on the build folder's disk (a
/// reflink on btrfs), not in each test's temporary home.
/// Next to the build, where a reflink copy is cheap, unless the build is on
/// an overlay filesystem (CI's container), which can't be an overlay's lower
/// layer in a user namespace: then /tmp.
fn test_bases() -> PathBuf {
    let exe = PathBuf::from(WX);
    let target = exe.ancestors().nth(2).unwrap();
    let on_overlay = Command::new("stat")
        .args(["-f", "-c", "%T"])
        .arg(target)
        .output()
        .is_ok_and(|o| o.stdout.starts_with(b"overlay"));
    match on_overlay {
        true => std::env::temp_dir().join("wx-test-bases"),
        false => target.join("wx-test-bases"),
    }
}

#[test]
fn the_dev_container_keeps_system_changes_private_and_persistent() {
    let s = Setup::new();
    let other = s.home.join("code/other");
    std::fs::create_dir_all(&other).unwrap();
    let dev = |project: &Path, script: &str| {
        let out = s
            .wx_at(
                false,
                &["--trust", "--dev-container"],
                "demo",
                project,
                &["/bin/sh", "-c", script],
            )
            .output()
            .unwrap();
        text(&out)
    };
    let said = dev(
        &s.project,
        "id -u; touch /usr/bin/wx-made && echo built > /etc/wx-made && mkdir -p /var/lib/wx && echo MADE",
    );
    assert!(
        said.starts_with("0\n") || said.contains("\n0\n"),
        "root in its namespace: {said}"
    );
    if !said.contains("MADE") {
        // Facts for CI, where this has failed and the dev VM can't reproduce it.
        let facts = dev(
            &s.project,
            "cat /proc/self/uid_map; grep Cap /proc/self/status; ls -ldn /usr/bin /etc; \
             grep -E ' /usr | /etc ' /proc/self/mountinfo; stat -f -c %T /usr; \
             touch /etc/wx-probe; echo etc=$?",
        );
        let host = Command::new("sh")
            .args([
                "-c",
                "id; uname -r; stat -f -c %T /tmp .; ls -ldn $0/usr/bin",
            ])
            .arg(test_bases().join("*").display().to_string())
            .output()
            .unwrap();
        panic!(
            "{said}\n--- inside:\n{facts}\n--- outside:\n{}",
            text(&host)
        );
    }
    // The host is untouched.
    assert!(!Path::new("/usr/bin/wx-made").exists());
    assert!(!Path::new("/etc/wx-made").exists());
    // It's still there next time, in this project only.
    let check = "test -e /usr/bin/wx-made && cat /etc/wx-made || echo ABSENT";
    assert!(dev(&s.project, check).contains("built"));
    assert!(dev(&other, check).contains("ABSENT"));
    // sudo says what to do instead, and gains nothing.
    let said = dev(&s.project, "sudo -n id -u; echo rc=$?");
    assert!(said.contains("agents can't use sudo"), "{said}");
    assert!(
        said.contains("already root in your own dev container"),
        "{said}"
    );
    assert!(said.contains("rc=1"), "{said}");
    // Root inside gains nothing outside: no new privileges, one uid mapped
    // (to the user's), and capd still sees the agent.
    let said = dev(
        &s.project,
        "grep NoNewPrivs /proc/self/status; cat /proc/self/uid_map",
    );
    assert!(said.contains("NoNewPrivs:\t1"), "{said}");
    // One uid mapped, the namespace's root (bubblewrap nests a namespace for
    // --disable-userns, so the outer side reads 0 from in here too).
    let map: Vec<&str> = said
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>())
        .find(|f| f.len() == 3 && f.iter().all(|n| n.parse::<u64>().is_ok()))
        .unwrap_or_else(|| panic!("no uid map: {said}"));
    assert_eq!(
        (map[0], map[2]),
        ("0", "1"),
        "only one uid is mapped: {said}"
    );
    let said = text(
        &s.wx_with(
            false,
            &["--trust", "--dev-container"],
            "demo",
            &[ROGUE, "whoami"],
        )
        .output()
        .unwrap(),
    );
    assert!(said.contains("hello \"agent/demo\""), "{said}");
    // wx reset throws it away.
    let project = s.project.display().to_string();
    let out = s.user(&["reset", "demo", &project]);
    assert!(
        text(&out).contains("removed demo's dev container"),
        "{}",
        text(&out)
    );
    assert!(dev(&s.project, check).contains("ABSENT"));
}

/// Installs a real package from Fedora's mirrors, so it needs the network:
/// set WX_ONLINE_TESTS=1 (the dev VM does).
#[test]
fn dnf_install_works_and_stays_in_the_agents_container() {
    if std::env::var_os("WX_ONLINE_TESTS").is_none() || !Path::new("/usr/bin/dnf5").exists() {
        eprintln!("SKIPPED: needs WX_ONLINE_TESTS=1 and dnf5 (network)");
        return;
    }
    let s = Setup::new();
    assert!(s.user(&["level", "demo", "full"]).status.success());
    let dev = |script: &str| {
        let out = s
            .wx_with(
                false,
                &["--trust", "--dev-container"],
                "demo",
                &["/bin/sh", "-c", script],
            )
            .output()
            .unwrap();
        text(&out)
    };
    let said = dev("dnf5 install -y -q cowsay >/dev/null 2>&1; cowsay installed");
    assert!(said.contains("installed"), "{said}");
    assert!(
        dev("cowsay again").contains("again"),
        "it should still be installed"
    );
    assert!(
        !Path::new("/usr/bin/cowsay").exists(),
        "the host got the package"
    );
}

#[test]
fn sudo_gains_nothing_and_points_the_agent_elsewhere() {
    if !Path::new("/usr/bin/sudo").exists() {
        eprintln!("SKIPPED: no /usr/bin/sudo on this machine");
        return;
    }
    let s = Setup::new();
    let out = s.run(
        "demo",
        &[
            "/bin/sh",
            "-c",
            "sudo -n id -u; echo rc=$?; sudo -n -s true; echo rc=$?",
        ],
    );
    let said = text(&out);
    assert!(said.contains("agents can't use sudo"), "{said}");
    assert!(said.contains("os_command_suggest"), "{said}");
    assert!(!said.contains("\n0\n"), "nothing ran as root: {said}");
    assert_eq!(said.matches("rc=1").count(), 2, "{said}");
}
