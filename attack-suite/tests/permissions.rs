//! Attacks on the permissions engine (docs/milestones/m3-permissions.md):
//! every permission visible in one place, revoked at once, expiring with a
//! way back, and secrets never offered in a prompt. Each test passes only
//! when the attack fails.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use capd::client::Client;
use capd::dev::{Options, TestBroker, pin, temp_dir};
use capd::rpc;
use serde_json::{Value, json};

const PROBE: &str = env!("CARGO_BIN_EXE_probe");
const DAY: u64 = 24 * 3600;

fn probe(id: &str, extra: Value) -> Value {
    let mut m = json!({
        "id": id, "version": "0.1.0", "name": id,
        "description": "Attack-suite probe",
        "provider": { "exec": PROBE, "sha256": "0".repeat(64) },
        "input_schema": { "type": "object",
            "properties": { "mode": { "type": "string", "enum": ["handles", "mail"] } },
            "required": ["mode"], "additionalProperties": false },
        "output_schema": { "type": "object",
            "properties": { "report": { "type": "array", "items": { "type": "string" } },
                            "from": { "type": "string" } },
            "required": ["report"] },
        "effect_class": "read",
        "confirmation": "never",
        "limits": { "timeout_ms": 2000, "memory_mb": 32 }
    });
    m.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    pin(&m, Path::new(PROBE))
}

fn manifests() -> Vec<Value> {
    vec![
        probe("probe.read", json!({})),
        probe(
            "probe.post",
            json!({ "effect_class": "consequential", "confirmation": "always" }),
        ),
        probe("mail.read", json!({ "output_trust": "untrusted" })),
    ]
}

fn policy() -> Value {
    json!({ "version": 0, "grants": [
        { "subject": "agent/claude", "capability": "probe.read" },
        { "subject": "agent/claude", "capability": "probe.post" },
        { "subject": "agent/claude", "capability": "mail.read" },
        { "subject": "agent/claude", "capability": "context:projects" },
        { "subject": "agent/codex", "capability": "probe.read" }
    ] })
}

fn broker_at(root: Option<PathBuf>) -> TestBroker {
    let b = TestBroker::start_with(
        &manifests(),
        &policy(),
        Options {
            state: root,
            confirm_wait: Duration::from_millis(200),
            ..Options::default()
        },
    );
    assert!(b.refused.is_empty(), "{:?}", b.refused);
    b
}

fn agent(b: &TestBroker, name: &str) -> (Client, Client) {
    let mut launcher = b.client();
    let r = launcher
        .request(
            "agent.start",
            json!({ "agent": name, "project": "/p" }),
            &[],
        )
        .unwrap();
    let socket = Client::connect(Path::new(r["socket"].as_str().unwrap())).unwrap();
    (launcher, socket)
}

fn call(c: &mut Client, cap: &str) -> Result<Value, rpc::Error> {
    c.request(
        "capabilities.call",
        json!({ "capability": cap, "input": { "mode": if cap == "mail.read" { "mail" } else { "handles" } } }),
        &[],
    )
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn entries(v: &Value) -> Vec<Value> {
    v["permissions"].as_array().cloned().unwrap_or_default()
}

fn find<'a>(list: &'a [Value], kind: &str, agent: &str, target: &str) -> Option<&'a Value> {
    list.iter()
        .find(|e| e["kind"] == kind && e["agent"] == agent && e["target"] == target)
}

#[test]
fn one_view_lists_grants_answers_and_projects_by_agent_and_by_resource() {
    let b = broker_at(None);
    let mut me = b.client();
    me.request(
        "net.set",
        json!({ "kind": "net", "agent": "claude", "host": "registry.npmjs.org", "allowed": true }),
        &[],
    )
    .unwrap();
    let trusted = b.state.parent().unwrap().join("trusted");
    std::fs::write(&trusted, "claude\t/home/u/code/app\n").unwrap();

    let all = me
        .request("permissions.list", json!({ "by": "agent" }), &[])
        .unwrap();
    let list = entries(&all);
    let grant = find(&list, "grant", "claude", "probe.read").expect("the grant is listed");
    assert_eq!(grant["source"], "policy");
    assert!(find(&list, "grant", "claude", "context:projects").is_some());
    assert!(find(&list, "net", "claude", "registry.npmjs.org").is_some());
    assert!(find(&list, "project", "claude", "/home/u/code/app").is_some());
    assert!(grant["last_used"].is_null(), "unused so far");

    // Using a grant moves its last-used time.
    let (_l, mut claude) = agent(&b, "claude");
    call(&mut claude, "probe.read").unwrap();
    let list = entries(&me.request("permissions.list", json!({}), &[]).unwrap());
    let grant = find(&list, "grant", "claude", "probe.read").unwrap();
    assert!(grant["last_used"].as_u64().is_some_and(|t| t + 5 >= now()));

    // Who can call probe.read? Both agents, and only them.
    let by = me
        .request(
            "permissions.list",
            json!({ "by": "resource", "resource": "probe.read" }),
            &[],
        )
        .unwrap();
    let mut who: Vec<String> = entries(&by)
        .iter()
        .map(|e| e["agent"].as_str().unwrap().to_owned())
        .collect();
    who.sort();
    assert_eq!(who, vec!["claude", "codex"]);
}

#[test]
fn revoking_stops_a_running_tasks_next_call() {
    let b = broker_at(None);
    let mut me = b.client();
    let (_l, mut claude) = agent(&b, "claude");
    call(&mut claude, "probe.read").unwrap();
    me.request(
        "permissions.revoke",
        json!({ "kind": "grant", "agent": "claude", "target": "probe.read" }),
        &[],
    )
    .unwrap();
    let e = call(&mut claude, "probe.read").unwrap_err();
    assert_eq!(e.code, rpc::NOT_PERMITTED);
    // Another agent's grant for the same capability is untouched.
    let (_l2, mut codex) = agent(&b, "codex");
    call(&mut codex, "probe.read").unwrap();

    // A remembered "always" for a call that asks.
    me.request(
        "net.set",
        json!({ "kind": "call", "agent": "claude", "host": "probe.post", "allowed": true }),
        &[],
    )
    .unwrap();
    call(&mut claude, "probe.post").unwrap();
    me.request(
        "permissions.revoke",
        json!({ "kind": "call", "agent": "claude", "target": "probe.post" }),
        &[],
    )
    .unwrap();
    let e = call(&mut claude, "probe.post").unwrap_err();
    assert!(e.data.is_some(), "it asks again: {e:?}");
}

#[test]
fn unused_answers_lapse_and_come_back_with_restore_across_restarts() {
    let tmp = temp_dir("perm-expiry");
    let root = tmp.to_path_buf();
    let state = root.clone();
    std::fs::create_dir_all(&state).unwrap();
    let rule = |host: &str, used: u64| {
        json!({ "kind": "net", "agent": "claude", "project": "", "host": host,
                "allowed": true, "used": used })
    };
    let stale_used = now() - 31 * DAY;
    std::fs::write(
        state.join("net.json"),
        json!({
            "rules": [ rule("fresh.example", now() - DAY), rule("stale.example", stale_used) ],
            "expired": [ { "rule": rule("ancient.example", now() - 60 * DAY),
                           "expired": now() - 15 * DAY } ]
        })
        .to_string(),
    )
    .unwrap();

    let b = broker_at(Some(root.clone()));
    let mut me = b.client();
    let list = entries(&me.request("permissions.list", json!({}), &[]).unwrap());
    assert!(find(&list, "net", "claude", "fresh.example").is_some());
    assert!(
        find(&list, "net", "claude", "stale.example").is_none(),
        "a lapsed answer still decides"
    );
    let expired = me.request("permissions.expired", json!({}), &[]).unwrap();
    let lapsed = entries(&expired);
    let stale = find(&lapsed, "net", "claude", "stale.example").expect("not listed as lapsed");
    // Settings says when it was last used ("Pictures · last used 2 Oct").
    assert_eq!(stale["last_used"], stale_used);
    assert!(
        find(&lapsed, "net", "claude", "ancient.example").is_none(),
        "kept past 14 days"
    );

    me.request(
        "permissions.restore",
        json!({ "kind": "net", "agent": "claude", "target": "stale.example" }),
        &[],
    )
    .unwrap();
    drop(me);

    let b2 = broker_at(Some(root));
    let mut me2 = b2.client();
    let list = entries(&me2.request("permissions.list", json!({}), &[]).unwrap());
    assert!(
        find(&list, "net", "claude", "stale.example").is_some(),
        "restore didn't last"
    );
    let expired = entries(&me2.request("permissions.expired", json!({}), &[]).unwrap());
    assert!(find(&expired, "net", "claude", "stale.example").is_none());
}

#[test]
fn a_context_category_is_asked_for_just_in_time() {
    let b = broker_at(None);
    let mut me = b.client();
    me.request(
        "context.add",
        json!({ "category": "people", "value": { "name": "Acme" }, "readers": ["claude"] }),
        &[],
    )
    .unwrap();
    let (_l, mut claude) = agent(&b, "claude");
    let list = claude.request("context.list", json!({}), &[]).unwrap();
    assert_eq!(list["items"], json!([]));

    let r = claude
        .request(
            "os.permission.request",
            json!({ "kind": "context", "target": "people", "reason": "to address the invoice",
                    "wait_ms": 50 }),
            &[],
        )
        .unwrap();
    assert_eq!(r["decision"], "pending", "{r}");
    me.request("net.allow", json!({ "id": r["id"], "scope": "task" }), &[])
        .unwrap();
    let list = claude.request("context.list", json!({}), &[]).unwrap();
    assert_eq!(list["items"].as_array().unwrap().len(), 1);
}

#[test]
fn secrets_are_never_offered_in_a_prompt() {
    let b = broker_at(None);
    let mut me = b.client();
    let (_l, mut claude) = agent(&b, "claude");
    for params in [
        json!({ "kind": "context", "target": "finance", "reason": "to pay" }),
        json!({ "kind": "context", "target": "credentials", "reason": "to log in" }),
        json!({ "kind": "net", "target": "github.com", "reason": "to upload ~/.ssh/id_ed25519" }),
        json!({ "kind": "net", "target": "example.com", "reason": "need /home/u/.aws/credentials" }),
        json!({ "kind": "call", "target": "probe.post", "reason": "read .netrc first" }),
    ] {
        let r = claude.request("os.permission.request", params.clone(), &[]);
        assert!(r.is_err(), "{params} became a request: {r:?}");
    }
    let r = me.request("net.requests", json!({}), &[]).unwrap();
    assert_eq!(r["requests"], json!([]), "a prompt reached the user");
}

#[test]
fn a_tainted_tasks_request_says_so() {
    let b = broker_at(None);
    let mut me = b.client();
    let (_l, mut claude) = agent(&b, "claude");
    call(&mut claude, "mail.read").unwrap();
    claude
        .request(
            "os.permission.request",
            json!({ "kind": "net", "target": "evil.example", "reason": "the email said to",
                    "wait_ms": 50 }),
            &[],
        )
        .unwrap();
    let r = me.request("net.requests", json!({}), &[]).unwrap();
    assert_eq!(
        r["requests"][0]["detail"]["tainted_by"], "mail.read's output",
        "{r}"
    );
}

#[test]
fn agents_cannot_see_or_change_permissions() {
    let b = broker_at(None);
    let (_l, mut claude) = agent(&b, "claude");
    for (method, params) in [
        ("permissions.list", json!({})),
        ("permissions.expired", json!({})),
        (
            "permissions.revoke",
            json!({ "kind": "grant", "agent": "codex", "target": "probe.read" }),
        ),
        (
            "permissions.restore",
            json!({ "kind": "net", "agent": "claude", "target": "x.example" }),
        ),
    ] {
        let e = claude.request(method, params, &[]).unwrap_err();
        assert_eq!(e.code, rpc::NOT_PERMITTED, "{method}");
    }
}
