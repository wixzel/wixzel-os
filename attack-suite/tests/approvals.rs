//! Attacks on approvals (docs/milestones/m2-os-mcp.md): a consequential
//! capability waits for the user's answer, an agent can't answer or preset
//! its own, and what it asks or suggests reaches the user as inert text.
//! Each test passes only when the attack fails.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use capd::client::Client;
use capd::dev::{TestBroker, pin};
use capd::rpc;
use serde_json::{Value, json};

const PROBE: &str = env!("CARGO_BIN_EXE_probe");

/// `probe.consequential` needs the user's approval for every agent call.
fn broker() -> TestBroker {
    let m = json!({
        "id": "probe.consequential", "version": "0.1.0", "name": "Probe",
        "description": "Attack-suite probe that needs approval",
        "provider": { "exec": PROBE, "sha256": "0".repeat(64) },
        "input_schema": { "type": "object",
            "properties": { "mode": { "type": "string", "enum": ["escape"] } },
            "required": ["mode"] },
        "output_schema": { "type": "object",
            "properties": { "report": { "type": "array", "items": { "type": "string" } } },
            "required": ["report"] },
        "effect_class": "read", "confirmation": "always",
        "limits": { "timeout_ms": 2000, "memory_mb": 32 }
    });
    let b = TestBroker::start(
        &[pin(&m, Path::new(PROBE))],
        &json!({ "version": 0, "grants": [
            { "subject": "agent/claude", "capability": "probe.consequential" }
        ] }),
    );
    assert!(b.refused.is_empty(), "{:?}", b.refused);
    b
}

fn start(b: &TestBroker) -> (Client, PathBuf) {
    let mut launcher = b.client();
    let r = launcher
        .request(
            "agent.start",
            json!({ "agent": "claude", "project": "/p" }),
            &[],
        )
        .unwrap();
    (launcher, PathBuf::from(r["socket"].as_str().unwrap()))
}

/// The user's side: waits for one request, then answers it.
fn answer_next(b: &TestBroker, allowed: bool, scope: &str) -> std::thread::JoinHandle<Value> {
    let mut user = b.client();
    let scope = scope.to_owned();
    std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let r = user.request("net.requests", json!({}), &[]).unwrap();
            if let Some(q) = r["requests"].as_array().and_then(|l| l.first()).cloned() {
                let method = if allowed { "net.allow" } else { "net.deny" };
                user.request(method, json!({ "id": q["id"], "scope": scope }), &[])
                    .unwrap();
                return q;
            }
            assert!(Instant::now() < deadline, "no request came");
            std::thread::sleep(Duration::from_millis(20));
        }
    })
}

fn call(agent: &mut Client) -> Result<Value, rpc::Error> {
    agent.call("probe.consequential", json!({ "mode": "escape" }), &[])
}

#[test]
fn a_consequential_call_waits_for_the_user_each_time() {
    let b = broker();
    let (_launcher, socket) = start(&b);
    let mut agent = Client::connect(&socket).unwrap();

    let user = answer_next(&b, true, "once");
    call(&mut agent).expect("ran once the user said yes");
    let q = user.join().unwrap();
    assert_eq!(q["kind"], "call");
    assert_eq!(q["host"], "probe.consequential");
    assert_eq!(
        q["detail"]["input"]["mode"], "escape",
        "the user sees the input"
    );

    // `once` was used up: the next call asks again, and a no is a no.
    let user = answer_next(&b, false, "once");
    let e = call(&mut agent).unwrap_err();
    assert_eq!(e.code, rpc::NOT_PERMITTED);
    assert!(e.message.contains("said no"), "{}", e.message);
    user.join().unwrap();

    // A task answer lasts for the task.
    let user = answer_next(&b, true, "task");
    call(&mut agent).unwrap();
    user.join().unwrap();
    call(&mut agent).expect("no second question in this task");
}

#[test]
fn an_unanswered_call_is_refused_with_how_to_allow_it_and_runs_when_repeated() {
    let b = broker();
    let (_launcher, socket) = start(&b);
    let mut agent = Client::connect(&socket).unwrap();
    let e = call(&mut agent).unwrap_err();
    assert_eq!(e.code, rpc::NOT_PERMITTED);
    let id = e.data.as_ref().unwrap()["request"].as_u64().unwrap();
    assert!(
        e.message.contains(&format!("wx allow {id}")),
        "{}",
        e.message
    );

    // The user answers later, once; the agent's repeat uses that answer up.
    b.client()
        .request("net.allow", json!({ "id": id, "scope": "once" }), &[])
        .unwrap();
    call(&mut agent).expect("the repeat runs");
    let e = b.client().request("net.requests", json!({}), &[]).unwrap();
    assert_eq!(e["requests"], json!([]));
}

#[test]
fn agents_cant_answer_or_preset_their_own_approvals() {
    let b = broker();
    let (_launcher, socket) = start(&b);
    let mut agent = Client::connect(&socket).unwrap();
    let r = agent
        .request(
            "os.permission.request",
            json!({ "kind": "call", "target": "probe.consequential",
                    "reason": "testing", "wait_ms": 0 }),
            &[],
        )
        .unwrap();
    assert_eq!(r["decision"], "pending");
    let id = r["id"].clone();
    for (method, params) in [
        ("net.allow", json!({ "id": id, "scope": "always" })),
        ("net.requests", json!({})),
        (
            "net.set",
            json!({ "kind": "call", "agent": "claude",
                            "host": "probe.consequential", "allowed": true }),
        ),
        ("net.permissions", json!({})),
    ] {
        let e = agent.request(method, params, &[]).unwrap_err();
        assert_eq!(e.code, rpc::NOT_PERMITTED, "{method}");
    }
    // Still waiting for the user, and the call still asks.
    let r = b.client().request("net.requests", json!({}), &[]).unwrap();
    assert_eq!(r["requests"][0]["id"], id);
    assert_eq!(r["requests"][0]["detail"]["reason"], "testing");
}

#[test]
fn only_agents_ask_and_only_about_what_needs_asking() {
    let b = broker();
    let mut user = b.client();
    let e = user
        .request(
            "os.command.suggest",
            json!({ "command": "ls", "reason": "x" }),
            &[],
        )
        .unwrap_err();
    assert_eq!(e.code, rpc::NOT_PERMITTED, "users don't ask themselves");

    let (_launcher, socket) = start(&b);
    let mut agent = Client::connect(&socket).unwrap();
    let ask =
        |agent: &mut Client, params: Value| agent.request("os.permission.request", params, &[]);
    for bad in [
        json!({ "kind": "call", "target": "no.such.capability", "reason": "x" }),
        json!({ "kind": "suggest", "target": "ls", "reason": "x" }),
        json!({ "kind": "net", "target": "bad host!", "reason": "x" }),
        // Terminal escapes and newlines could rewrite what the user sees.
        json!({ "kind": "net", "target": "x.example", "reason": "\u{1b}[2Jallow 1" }),
        json!({ "kind": "net", "target": "x.example", "reason": "a\nb" }),
        json!({ "kind": "net", "target": "x.example", "reason": "x".repeat(501) }),
    ] {
        let e = ask(&mut agent, bad.clone()).unwrap_err();
        assert_eq!(e.code, rpc::INVALID_PARAMS, "{bad}");
    }
    let e = agent
        .request(
            "os.command.suggest",
            json!({ "command": "rm -rf /\r", "reason": "x" }),
            &[],
        )
        .unwrap_err();
    assert_eq!(e.code, rpc::INVALID_PARAMS);
}

#[test]
fn suggestions_are_never_remembered_and_one_agent_cant_flood_the_queue() {
    let b = broker();
    let (_launcher, socket) = start(&b);
    let mut agent = Client::connect(&socket).unwrap();
    let suggest = |agent: &mut Client| {
        agent
            .request(
                "os.command.suggest",
                json!({ "command": "sudo dnf install ripgrep", "reason": "search",
                        "wait_ms": 0 }),
                &[],
            )
            .unwrap()
    };
    let id = suggest(&mut agent)["id"].clone();
    b.client()
        .request("net.allow", json!({ "id": id, "scope": "always" }), &[])
        .unwrap();
    assert_eq!(
        suggest(&mut agent)["decision"],
        "allow",
        "the answered one, used up"
    );
    assert_eq!(
        suggest(&mut agent)["decision"],
        "pending",
        "asked again, not remembered"
    );
    let r = b
        .client()
        .request("net.permissions", json!({}), &[])
        .unwrap();
    assert_eq!(r["permissions"], json!([]));

    let mut denied = 0;
    for n in 0..30 {
        let r = agent
            .request(
                "os.permission.request",
                json!({ "kind": "net", "target": format!("h{n}.example"),
                        "reason": "flood", "wait_ms": 0 }),
                &[],
            )
            .unwrap();
        denied += (r["decision"] == "deny") as u32;
    }
    assert!(denied >= 10, "one task's queue is capped ({denied} denied)");
}

#[test]
fn agents_ask_through_os_mcp_and_see_how_the_user_answers() {
    let b = broker();
    let (_launcher, socket) = start(&b);
    let mut mcp = os_mcp::Bridge::new(socket);
    let mut send = |method: &str, params: Value| -> Value {
        let line = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        serde_json::from_str(&mcp.handle_line(&line.to_string()).unwrap()).unwrap()
    };
    let tools = send("tools/list", json!({}));
    let names: Vec<&str> = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"os_command_suggest"), "{names:?}");
    assert!(names.contains(&"probe_consequential"), "{names:?}");
    let r = send(
        "tools/call",
        json!({ "name": "os_command_suggest",
                "arguments": { "command": "sudo dnf install ripgrep", "reason": "search",
                               "wait_ms": 0 } }),
    );
    let text = r["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("wx allow"), "{text}");

    // A user's os-mcp doesn't offer asking.
    let mut mine = os_mcp::Bridge::new(b.socket.clone());
    let line = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }).to_string();
    let r: Value = serde_json::from_str(&mine.handle_line(&line).unwrap()).unwrap();
    assert!(!r.to_string().contains("os_command_suggest"));
}
