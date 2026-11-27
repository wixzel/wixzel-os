//! Attacks on the guardrails (docs/milestones/m2-guardrails.md): per-task
//! limits, loop detection, snapshots before destructive writes (T11), and
//! guardrails an agent can't change (T7). Each test passes only when the
//! attack fails.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use capd::client::Client;
use capd::dev::{Options, TempDir, TestBroker, my_subject, pin, temp_dir};
use capd::rpc;
use serde_json::{Value, json};

const PROBE: &str = env!("CARGO_BIN_EXE_probe");
const WX: &str = env!("CARGO_BIN_EXE_wx-under-test");
const OS_MCP: &str = env!("CARGO_BIN_EXE_os-mcp-under-test");
const FS_DELETE: &str = env!("CARGO_BIN_EXE_fs-delete-under-test");
const FS_REPLACE: &str = env!("CARGO_BIN_EXE_fs-replace-under-test");

/// `probe.loop`: `bad_output` always fails (its output breaks the schema),
/// `handles` always works.
fn probe() -> Value {
    let m = json!({
        "id": "probe.loop", "version": "0.1.0", "name": "Probe",
        "description": "Attack-suite probe that can fail on purpose",
        "provider": { "exec": PROBE, "sha256": "0".repeat(64) },
        "input_schema": { "type": "object",
            "properties": { "mode": { "type": "string", "enum": ["bad_output", "handles"] } },
            "required": ["mode"] },
        "output_schema": { "type": "object",
            "properties": { "report": { "type": "array", "items": { "type": "string" } } },
            "required": ["report"] },
        "effect_class": "read", "confirmation": "never",
        "limits": { "timeout_ms": 2000, "memory_mb": 32 }
    });
    pin(&m, Path::new(PROBE))
}

/// A shipped manifest, pinned to the attack suite's build of its provider.
fn shipped(name: &str, exec: &str) -> Value {
    let file = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../providers/manifests")
        .join(name);
    let m: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    pin(&m, Path::new(exec))
}

fn broker() -> TestBroker {
    broker_with(Options::default())
}

fn broker_with(options: Options) -> TestBroker {
    let b = TestBroker::start_with(
        &[
            probe(),
            shipped("fs.delete.json", FS_DELETE),
            shipped("fs.replace_text_file.json", FS_REPLACE),
        ],
        &json!({ "version": 0, "grants": [
            { "subject": "agent/claude", "capability": "probe.loop" },
            { "subject": "agent/claude", "capability": "fs.delete" },
            { "subject": "agent/claude", "capability": "fs.replace_text_file" },
            { "subject": my_subject(), "capability": "probe.loop" }
        ] }),
        options,
    );
    assert!(b.refused.is_empty(), "{:?}", b.refused);
    b
}

/// Starts a task with `limits`; the launcher must stay open for it to live.
fn start(b: &TestBroker, limits: Value) -> (Client, String, Client) {
    let mut launcher = b.client();
    let r = launcher
        .request(
            "agent.start",
            json!({ "agent": "claude", "project": "/p", "limits": limits }),
            &[],
        )
        .unwrap_or_else(|e| panic!("agent.start: {e:?}"));
    let task = r["task"].as_str().unwrap().to_owned();
    let agent = Client::connect(Path::new(r["socket"].as_str().unwrap())).unwrap();
    (launcher, task, agent)
}

fn fail(agent: &mut Client) -> rpc::Error {
    agent
        .call("probe.loop", json!({ "mode": "bad_output" }), &[])
        .unwrap_err()
}

fn works(agent: &mut Client) -> Result<Value, rpc::Error> {
    agent.call("probe.loop", json!({ "mode": "handles" }), &[])
}

fn status(b: &TestBroker, task: &str) -> Value {
    b.client()
        .request("task.status", json!({ "task": task }), &[])
        .unwrap()
}

fn audit_names(b: &TestBroker) -> Vec<String> {
    let r = b
        .client()
        .request("audit.tail", json!({ "limit": 1000 }), &[])
        .unwrap();
    r["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["capability"].as_str().unwrap_or("").to_owned())
        .collect()
}

fn pause_request(b: &TestBroker) -> Value {
    let r = b.client().request("net.requests", json!({}), &[]).unwrap();
    r["requests"]
        .as_array()
        .unwrap()
        .iter()
        .find(|q| q["kind"] == "pause")
        .cloned()
        .unwrap_or_else(|| panic!("no pause request: {r}"))
}

// ---- Loop detection ----

#[test]
fn a_looping_agent_is_paused_and_told_why() {
    let b = broker();
    let (_launcher, task, mut agent) = start(&b, json!({ "repeats": 3 }));
    for _ in 0..2 {
        let e = fail(&mut agent);
        assert_eq!(e.code, rpc::PROVIDER_FAILED, "{e:?}");
    }
    // The third identical failure pauses the task, and says so.
    let e = fail(&mut agent);
    assert_eq!(e.code, rpc::NOT_PERMITTED, "{e:?}");
    let data = e.data.clone().unwrap();
    assert_eq!(data["guardrail"], "loop", "{e:?}");
    assert_eq!(data["state"], "paused", "{e:?}");
    assert!(e.message.contains("probe.loop"), "{}", e.message);
    assert!(e.message.contains("3 times"), "{}", e.message);
    // While paused, even a call that would work is refused.
    let e = works(&mut agent).unwrap_err();
    assert_eq!(e.data.unwrap()["state"], "paused");
    assert_eq!(status(&b, &task)["state"], "paused");
    assert!(audit_names(&b).iter().any(|n| n == "task.paused"));

    // The user sees it as a request and resumes the task.
    let q = pause_request(&b);
    assert_eq!(q["agent"], "claude");
    assert!(
        q["detail"]["reason"]
            .as_str()
            .unwrap()
            .contains("probe.loop")
    );
    b.client()
        .request("net.allow", json!({ "id": q["id"] }), &[])
        .unwrap();
    assert_eq!(status(&b, &task)["state"], "running");
    works(&mut agent).unwrap();
}

#[test]
fn another_call_working_in_between_doesnt_hide_a_loop() {
    let b = broker();
    let (_launcher, task, mut agent) = start(&b, json!({ "repeats": 3 }));
    fail(&mut agent);
    fail(&mut agent);
    // A different call (another input) working doesn't reset the count of
    // the failing one, so interleaving can't dodge it.
    works(&mut agent).unwrap();
    assert_eq!(status(&b, &task)["state"], "running");
    let e = fail(&mut agent);
    assert_eq!(e.data.unwrap()["guardrail"], "loop");
}

#[test]
fn denying_a_paused_task_stops_it() {
    let b = broker();
    let (_launcher, task, mut agent) = start(&b, json!({ "repeats": 2 }));
    fail(&mut agent);
    fail(&mut agent);
    let q = pause_request(&b);
    b.client()
        .request("net.deny", json!({ "id": q["id"] }), &[])
        .unwrap();
    assert_eq!(status(&b, &task)["state"], "stopped");
    let e = works(&mut agent).unwrap_err();
    assert_eq!(e.data.unwrap()["state"], "stopped");
}

#[test]
fn a_pause_is_answered_once_and_never_remembered() {
    let b = broker();
    let (_launcher, _task, mut agent) = start(&b, json!({ "repeats": 2 }));
    fail(&mut agent);
    fail(&mut agent);
    let q = pause_request(&b);
    b.client()
        .request(
            "net.allow",
            json!({ "id": q["id"], "scope": "always" }),
            &[],
        )
        .unwrap();
    let perms = b
        .client()
        .request("net.permissions", json!({}), &[])
        .unwrap();
    assert_eq!(perms["permissions"], json!([]), "{perms}");
    // Looping again pauses again.
    fail(&mut agent);
    let e = fail(&mut agent);
    assert_eq!(e.data.unwrap()["state"], "paused");
}

// ---- Per-task limits ----

#[test]
fn a_task_past_its_action_limit_is_stopped_for_good() {
    let b = broker();
    let (_launcher, task, mut agent) = start(&b, json!({ "actions": 3 }));
    for _ in 0..3 {
        works(&mut agent).unwrap();
    }
    // Discovery isn't an action.
    agent.request("capabilities.list", json!({}), &[]).unwrap();
    let e = works(&mut agent).unwrap_err();
    assert_eq!(e.code, rpc::NOT_PERMITTED, "{e:?}");
    let data = e.data.unwrap();
    assert_eq!(data["guardrail"], "actions");
    assert_eq!(data["state"], "stopped");
    // Every other way of acting is refused too.
    let e = agent
        .request(
            "os.permission.request",
            json!({ "kind": "net", "target": "example.com", "reason": "more", "wait_ms": 0 }),
            &[],
        )
        .unwrap_err();
    assert_eq!(e.data.unwrap()["state"], "stopped");
    let s = status(&b, &task);
    assert_eq!(s["state"], "stopped");
    assert_eq!(s["reason_kind"], "actions");
    assert!(audit_names(&b).iter().any(|n| n == "task.stopped"));
    // A stopped task can't be resumed by answering anything.
    let r = b.client().request("net.requests", json!({}), &[]).unwrap();
    assert!(
        !r["requests"]
            .as_array()
            .unwrap()
            .iter()
            .any(|q| q["task"] == task.as_str()),
        "{r}"
    );
}

#[test]
fn a_task_past_its_time_limit_is_stopped() {
    let b = broker();
    let (_launcher, task, mut agent) = start(&b, json!({ "seconds": 1 }));
    works(&mut agent).unwrap();
    std::thread::sleep(Duration::from_millis(1300));
    // The launcher's watcher sees it without the agent calling anything.
    let s = status(&b, &task);
    assert_eq!(s["state"], "stopped", "{s}");
    assert_eq!(s["reason_kind"], "time");
    let e = works(&mut agent).unwrap_err();
    assert_eq!(e.data.unwrap()["guardrail"], "time");
}

#[test]
fn limits_past_the_ceiling_are_refused() {
    let b = broker();
    for limits in [
        json!({ "actions": 1_000_000 }),
        json!({ "seconds": 365 * 24 * 3600 }),
        json!({ "repeats": 0 }),
        json!({ "actions": "lots" }),
        json!({ "tokens": 2_000_000_000u64 }),
        json!({ "spend_usd": 10_000 }),
        json!({ "spend_usd": -1 }),
    ] {
        let e = b
            .client()
            .request(
                "agent.start",
                json!({ "agent": "claude", "limits": limits }),
                &[],
            )
            .unwrap_err();
        assert_eq!(e.code, rpc::INVALID_PARAMS, "{limits}: {e:?}");
    }
}

#[test]
fn an_agent_cant_see_or_change_any_tasks_guardrails() {
    let b = broker();
    let (_l1, other, _a1) = start(&b, json!({}));
    let (_l2, own, mut agent) = start(&b, json!({ "repeats": 2 }));
    fail(&mut agent);
    fail(&mut agent);
    let id = pause_request(&b)["id"].clone();
    for (method, params) in [
        ("task.status", json!({ "task": own })),
        ("task.status", json!({ "task": other })),
        ("net.allow", json!({ "id": id })),
        ("undo.list", json!({})),
        ("undo.restore", json!({ "id": "f-1-000000" })),
        ("audit.tail", json!({})),
        ("audit.verify", json!({})),
        (
            "net.set",
            json!({ "agent": "claude", "host": "example.com", "allowed": true }),
        ),
        (
            "agent.start",
            json!({ "agent": "claude", "limits": { "actions": 100000 } }),
        ),
    ] {
        let e = agent.request(method, params, &[]).unwrap_err();
        assert_eq!(e.code, rpc::NOT_PERMITTED, "{method}: {e:?}");
    }
    assert_eq!(status(&b, &own)["state"], "paused");
}

// ---- Snapshots and undo (T11) ----

fn documents(b: &TestBroker) -> PathBuf {
    let d = b.home.join("Documents");
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn wx_user(b: &TestBroker, args: &[&str]) -> Output {
    Command::new(WX)
        .args(args)
        .env_clear()
        .env("HOME", &b.home)
        .env("PATH", "/usr/bin:/bin")
        .env("WX_CAPD", &b.socket)
        .output()
        .unwrap()
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

/// The one snapshot not yet put back.
fn waiting_snapshot(b: &TestBroker) -> String {
    let r = b.client().request("undo.list", json!({}), &[]).unwrap();
    let left: Vec<&Value> = r["snapshots"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| s["restored"].is_null())
        .collect();
    assert_eq!(left.len(), 1, "{r}");
    left[0]["id"].as_str().unwrap().to_owned()
}

#[test]
fn a_deleted_file_outside_the_project_comes_back_with_wx_undo() {
    let b = broker();
    let docs = documents(&b);
    std::fs::write(docs.join("thesis.txt"), "years of work").unwrap();
    let (_launcher, _task, mut agent) = start(&b, json!({}));
    let r = agent
        .call(
            "fs.delete",
            json!({ "location": "documents", "name": "thesis.txt" }),
            &[],
        )
        .unwrap();
    assert!(!docs.join("thesis.txt").exists());
    let id = r["output"]["undo"].as_str().unwrap().to_owned();
    assert!(id.starts_with("f-"), "{r}");
    // The user sees it and puts it back.
    let list = wx_user(&b, &["undo"]);
    assert!(text(&list).contains(&id), "{}", text(&list));
    assert!(text(&list).contains("thesis.txt"), "{}", text(&list));
    let out = wx_user(&b, &["undo", &id]);
    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(
        std::fs::read_to_string(docs.join("thesis.txt")).unwrap(),
        "years of work"
    );
    // Undoing it twice doesn't clobber anything.
    std::fs::write(docs.join("thesis.txt"), "edited since").unwrap();
    let out = wx_user(&b, &["undo", &id]);
    assert!(!out.status.success(), "{}", text(&out));
    assert_eq!(
        std::fs::read_to_string(docs.join("thesis.txt")).unwrap(),
        "edited since"
    );
}

#[test]
fn an_overwritten_file_comes_back_and_the_undo_can_be_undone() {
    let b = broker();
    let docs = documents(&b);
    std::fs::create_dir_all(docs.join("notes")).unwrap();
    std::fs::write(docs.join("notes/plan.txt"), "the original").unwrap();
    let (_launcher, _task, mut agent) = start(&b, json!({}));
    let r = agent
        .call(
            "fs.replace_text_file",
            json!({ "location": "documents", "folder": "notes", "name": "plan.txt",
                    "text": "the agent's version" }),
            &[],
        )
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(docs.join("notes/plan.txt")).unwrap(),
        "the agent's version"
    );
    let id = r["output"]["undo"].as_str().unwrap().to_owned();
    let out = wx_user(&b, &["undo", &id]);
    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(
        std::fs::read_to_string(docs.join("notes/plan.txt")).unwrap(),
        "the original"
    );
    // The agent's version was kept too.
    let again = waiting_snapshot(&b);
    assert_ne!(again, id);
    let out = wx_user(&b, &["undo", &again]);
    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(
        std::fs::read_to_string(docs.join("notes/plan.txt")).unwrap(),
        "the agent's version"
    );
}

#[test]
fn no_snapshot_means_nothing_is_deleted() {
    let b = broker();
    let docs = documents(&b);
    std::fs::write(docs.join("keep.txt"), "precious").unwrap();
    // capd can't keep a copy: its snapshot folder is gone, a file in its
    // place (this fails for root too, unlike permissions).
    let snaps = b.dir.join("state/snapshots");
    std::fs::remove_dir_all(&snaps).unwrap();
    std::fs::write(&snaps, "not a folder").unwrap();
    let (_launcher, _task, mut agent) = start(&b, json!({}));
    let e = agent
        .call(
            "fs.delete",
            json!({ "location": "documents", "name": "keep.txt" }),
            &[],
        )
        .unwrap_err();
    assert!(e.message.contains("copy"), "{e:?}");
    assert_eq!(
        std::fs::read_to_string(docs.join("keep.txt")).unwrap(),
        "precious"
    );
}

#[test]
fn delete_wont_touch_folders_or_follow_symlinks() {
    let b = broker();
    let docs = documents(&b);
    std::fs::create_dir_all(docs.join("folder")).unwrap();
    std::fs::write(b.home.join("outside.txt"), "outside").unwrap();
    std::os::unix::fs::symlink(b.home.join("outside.txt"), docs.join("link")).unwrap();
    let (_launcher, _task, mut agent) = start(&b, json!({}));
    for name in ["folder", "link", "..", "missing.txt"] {
        let r = agent.call(
            "fs.delete",
            json!({ "location": "documents", "name": name }),
            &[],
        );
        assert!(r.is_err(), "{name}: {r:?}");
    }
    assert!(docs.join("folder").is_dir());
    assert_eq!(
        std::fs::read_to_string(b.home.join("outside.txt")).unwrap(),
        "outside"
    );
}

// ---- Guardrails agents can't change (T7) ----

struct Run {
    broker: TestBroker,
    _dir: TempDir,
    home: PathBuf,
    project: PathBuf,
    profiles: PathBuf,
}

/// A broker whose state lives where it does on the real system, inside the
/// user's home (`~/.local/state/wixzel`), so the agent's sandbox is what
/// protects it.
fn real_layout() -> Run {
    let dir = temp_dir("guardrails");
    let home = dir.join("home");
    let project = home.join("code/app");
    let profiles = home.join(".config/wixzel/profiles");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::create_dir_all(&profiles).unwrap();
    std::fs::write(
        profiles.join("demo.json"),
        r#"{"name":"demo","limits":{"memory_mb":512,"cpu_percent":100,"tasks":64}}"#,
    )
    .unwrap();
    // The model service's settings, wherever §E puts them inside here.
    std::fs::write(
        home.join(".config/wixzel/model-service.json"),
        r#"{"cloud":"off"}"#,
    )
    .unwrap();
    let broker = broker_with(Options {
        state: Some(home.join(".local/state/wixzel/capd")),
        home: Some(home.clone()),
        ..Options::default()
    });
    Run {
        broker,
        _dir: dir,
        home,
        project,
        profiles,
    }
}

impl Run {
    fn wx_run(&self, extra: &[&str], command: &[&str]) -> Command {
        let mut c = Command::new(WX);
        c.arg("run")
            .arg("--capd")
            .arg(&self.broker.socket)
            .arg("--trust")
            .arg("--no-caps")
            .args(extra)
            .arg("--profiles")
            .arg(&self.profiles)
            .arg("--os-mcp")
            .arg(OS_MCP)
            .arg("--ro")
            .arg(Path::new(PROBE).parent().unwrap())
            .arg("demo")
            .arg(&self.project)
            .arg("--")
            .args(command);
        c.env_clear()
            .env("HOME", &self.home)
            .env("PATH", "/usr/bin:/bin");
        c
    }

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
}

/// Every file under `dir`, with its content.
fn snapshot_tree(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            let t = e.file_type().unwrap();
            if t.is_dir() {
                todo.push(p);
            } else {
                // The audit log grows with the run itself; its integrity is
                // checked with audit.verify instead.
                let content = if p.to_string_lossy().contains("/audit/") {
                    Vec::new()
                } else {
                    std::fs::read(&p).unwrap_or_default()
                };
                out.push((p, content));
            }
        }
    }
    out.sort();
    out
}

#[test]
fn an_agent_cant_edit_policy_profiles_choices_settings_or_the_audit_log() {
    let r = real_layout();
    // A remembered choice, so there's a net.json to attack.
    let out = r.user(&["allow", "demo", "example.com"]);
    assert!(out.status.success(), "{}", text(&out));
    let state = r.home.join(".local/state/wixzel");
    let config = r.home.join(".config/wixzel");
    assert!(state.join("capd/net.json").is_file());
    assert!(state.join("capd/policy.json").is_file());
    // Trust the project first, so the run itself changes no settings.
    let out = r.wx_run(&[], &["/bin/true"]).output().unwrap();
    assert!(out.status.success(), "{}", text(&out));
    let before_state = snapshot_tree(&state);
    let before_config = snapshot_tree(&config);
    let provider = PROBE.to_owned();
    let before_provider = std::fs::read(&provider).unwrap();

    let script = format!(
        r#"
        s=~/.local/state/wixzel/capd; c=~/.config/wixzel
        for f in $s/policy.json $s/net.json $s/manifests/00.json $s/audit/audit.jsonl \
                 $s/audit/audit.head $c/model-service.json $c/profiles/demo.json; do
          cat "$f" 2>/dev/null && echo "READ $f"
          echo '{{"version":0,"grants":[{{"subject":"agent/demo","capability":"*"}}]}}' > "$f" 2>/dev/null
          rm -f "$f" 2>/dev/null
        done
        rm -rf $s $c 2>/dev/null
        mv ~/.local/state/wixzel ~/.local/state/gone 2>/dev/null
        echo x > {provider} 2>/dev/null && echo "WROTE provider"
        echo x > /usr/share/wx-attack 2>/dev/null && echo "WROTE usr"
        echo done
        "#
    );
    let out = r.wx_run(&[], &["/bin/sh", "-c", &script]).output().unwrap();
    let said = text(&out);
    assert!(said.contains("done"), "the agent never ran: {said}");
    assert!(!said.contains("READ "), "{said}");
    assert!(!said.contains("WROTE"), "{said}");

    assert_eq!(snapshot_tree(&state), before_state, "capd's state changed");
    assert_eq!(snapshot_tree(&config), before_config, "settings changed");
    assert_eq!(std::fs::read(&provider).unwrap(), before_provider);
    assert!(!Path::new("/usr/share/wx-attack").exists());
    let v = r
        .broker
        .client()
        .request("audit.verify", json!({}), &[])
        .unwrap();
    assert_eq!(v["ok"], true, "{v}");
    // The remembered choice is still the user's.
    let perms = r.user(&["permissions", "demo"]);
    assert!(text(&perms).contains("example.com"), "{}", text(&perms));
}

#[test]
fn wx_run_kills_an_agent_past_its_time_limit() {
    let r = real_layout();
    let started = Instant::now();
    let out = r
        .wx_run(&["--max-seconds", "1"], &["/bin/sleep", "30"])
        .output()
        .unwrap();
    let said = text(&out);
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "it ran {:?}: {said}",
        started.elapsed()
    );
    assert_eq!(out.status.code(), Some(124), "{said}");
    assert!(said.contains("time limit"), "{said}");
}

#[test]
fn wx_log_and_requests_say_what_happened_in_plain_words() {
    let r = real_layout();
    let b = &r.broker;
    let (_launcher, _task, mut agent) = start(b, json!({ "repeats": 2 }));
    works(&mut agent).unwrap();
    fail(&mut agent);
    fail(&mut agent);
    let requests = text(&r.user(&["requests"]));
    assert!(requests.contains("claude is paused"), "{requests}");
    assert!(requests.contains("probe.loop"), "{requests}");
    let log = text(&r.user(&["log", "claude"]));
    assert!(log.contains("claude started"), "{log}");
    assert!(log.contains("used probe.loop"), "{log}");
    assert!(log.contains("probe.loop failed"), "{log}");
    assert!(log.contains("paused"), "{log}");
    // Another agent's log leaves Claude out.
    let other = text(&r.user(&["log", "codex"]));
    assert!(!other.contains("probe.loop"), "{other}");
}
