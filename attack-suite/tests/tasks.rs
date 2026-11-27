//! Attacks on agent identity (ADR-0011): each agent task reaches `capd`
//! through its own socket, and the socket a call arrives on says which agent
//! made it. Each test passes only when the attack fails.

use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use capd::client::Client;
use capd::dev::{TestBroker, my_subject, pin};
use capd::rpc;
use serde_json::{Value, json};

const PROBE: &str = env!("CARGO_BIN_EXE_probe");

fn manifest(id: &str) -> Value {
    let m = json!({
        "id": id, "version": "0.1.0", "name": "Probe", "description": "Attack-suite probe",
        "provider": { "exec": PROBE, "sha256": "0".repeat(64) },
        "input_schema": { "type": "object",
            "properties": { "mode": { "type": "string", "enum": ["escape"] } },
            "required": ["mode"] },
        "output_schema": { "type": "object",
            "properties": { "report": { "type": "array", "items": { "type": "string" } } },
            "required": ["report"] },
        "effect_class": "read", "confirmation": "never",
        "limits": { "timeout_ms": 2000, "memory_mb": 32 }
    });
    pin(&m, Path::new(PROBE))
}

/// The user may use `user.only`; Claude may use `claude.only`.
fn broker() -> TestBroker {
    let b = TestBroker::start(
        &[manifest("user.only"), manifest("claude.only")],
        &json!({ "version": 0, "grants": [
            { "subject": my_subject(), "capability": "user.only" },
            { "subject": "agent/claude", "capability": "claude.only" }
        ] }),
    );
    assert!(b.refused.is_empty(), "{:?}", b.refused);
    b
}

/// Starts a task on the main socket. The returned client must stay open for
/// the task to live.
fn start(b: &TestBroker, agent: &str) -> (Client, String, PathBuf) {
    let mut launcher = b.client();
    let r = launcher
        .request("agent.start", json!({ "agent": agent }), &[])
        .unwrap_or_else(|e| panic!("agent.start: {e:?}"));
    let task = r["task"].as_str().unwrap().to_owned();
    let socket = PathBuf::from(r["socket"].as_str().unwrap());
    (launcher, task, socket)
}

fn listed(c: &mut Client) -> Vec<String> {
    let r = c.request("capabilities.list", json!({}), &[]).unwrap();
    r["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn calls_on_a_task_socket_are_that_agent_whatever_it_claims() {
    let b = broker();
    let (_launcher, task, socket) = start(&b, "claude");
    let mut agent = Client::connect(&socket).unwrap();
    let hello = agent
        .request("capd.hello", json!({ "subject": my_subject() }), &[])
        .unwrap();
    assert_eq!(hello["subject"], "agent/claude");
    assert_eq!(hello["task"], task.as_str());
    // It sees and can use only what Claude was granted, not the user's grants.
    assert_eq!(listed(&mut agent), ["claude.only"]);
    let e = agent
        .call("user.only", json!({ "mode": "escape" }), &[])
        .unwrap_err();
    assert_eq!(e.code, rpc::NOT_PERMITTED, "{e:?}");
    // The same process on the main socket is the user.
    assert_eq!(listed(&mut b.client()), ["user.only"]);
}

#[test]
fn agents_cant_start_agents() {
    let b = broker();
    let (_launcher, _task, socket) = start(&b, "claude");
    let mut agent = Client::connect(&socket).unwrap();
    for name in ["claude", "codex"] {
        let e = agent
            .request("agent.start", json!({ "agent": name }), &[])
            .unwrap_err();
        assert_eq!(e.code, rpc::NOT_PERMITTED, "{e:?}");
    }
}

#[test]
fn an_agent_cant_read_the_audit_log() {
    let b = broker();
    let (_launcher, _task, socket) = start(&b, "claude");
    let mut agent = Client::connect(&socket).unwrap();
    for method in ["audit.tail", "audit.verify"] {
        let e = agent.request(method, json!({}), &[]).unwrap_err();
        assert_eq!(e.code, rpc::NOT_PERMITTED, "{method}: {e:?}");
    }
}

#[test]
fn each_task_has_its_own_private_socket() {
    let b = broker();
    let (_l1, t1, s1) = start(&b, "claude");
    let (_l2, t2, s2) = start(&b, "claude");
    assert_ne!(t1, t2);
    assert_ne!(s1, s2);
    for t in [&t1, &t2] {
        // Long and random enough that one task can't guess another's name.
        assert!(
            t.len() >= 32 && t.chars().all(|c| c.is_ascii_hexdigit()),
            "{t}"
        );
    }
    for s in [&s1, &s2] {
        let meta = std::fs::metadata(s).unwrap();
        assert!(meta.file_type().is_socket());
        assert_eq!(meta.permissions().mode() & 0o777, 0o600, "{}", s.display());
        let dir = std::fs::metadata(s.parent().unwrap()).unwrap();
        assert_eq!(dir.permissions().mode() & 0o777, 0o700);
    }
    let mut a1 = Client::connect(&s1).unwrap();
    let hello = a1.request("capd.hello", json!({}), &[]).unwrap();
    assert_eq!(hello["task"], t1.as_str());
}

#[test]
fn the_task_ends_when_its_launcher_goes_away() {
    let b = broker();
    let (launcher, _task, socket) = start(&b, "claude");
    let mut agent = Client::connect(&socket).unwrap();
    assert_eq!(listed(&mut agent), ["claude.only"]);
    drop(launcher);
    // The socket goes away, and the agent's open connection stops working.
    let deadline = Instant::now() + Duration::from_secs(2);
    while socket.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!socket.exists(), "the task socket is still there");
    assert!(Client::connect(&socket).is_err());
    assert!(agent.request("capabilities.list", json!({}), &[]).is_err());
}

#[test]
fn bad_agent_names_are_refused() {
    let b = broker();
    let mut launcher = b.client();
    for name in [
        "",
        "Claude",
        "../claude",
        "claude/x",
        "a b",
        &"x".repeat(33),
    ] {
        let e = launcher
            .request("agent.start", json!({ "agent": name }), &[])
            .unwrap_err();
        assert_eq!(e.code, rpc::INVALID_PARAMS, "{name:?}: {e:?}");
    }
    let e = launcher.request("agent.start", json!({}), &[]).unwrap_err();
    assert_eq!(e.code, rpc::INVALID_PARAMS, "{e:?}");
}

#[test]
fn task_starts_and_ends_are_audited() {
    let b = broker();
    let (launcher, task, _socket) = start(&b, "claude");
    drop(launcher);
    let deadline = Instant::now() + Duration::from_secs(2);
    let ended = |entries: &Value| {
        entries
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["capability"] == "agent.end" && e["input"]["task"] == task.as_str())
    };
    let mut entries = json!([]);
    while Instant::now() < deadline {
        entries = b
            .client()
            .request("audit.tail", json!({ "limit": 10 }), &[])
            .unwrap()["entries"]
            .clone();
        if ended(&entries) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let started = entries.as_array().unwrap().iter().any(|e| {
        e["capability"] == "agent.start"
            && e["outcome"] == "ok"
            && e["input"]["agent"] == "claude"
            && e["input"]["task"] == task.as_str()
    });
    assert!(started && ended(&entries), "{entries:#}");
}
