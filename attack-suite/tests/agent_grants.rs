//! Attacks on tool permissions for sandboxed agents (ADR-0028,
//! docs/milestones/m4-grants.md): an agent may see an askable tool, but
//! nothing runs until the user says yes, for that tool and that folder.
//! Each test passes only when the attack fails.

use std::path::Path;
use std::time::Duration;

use capd::client::Client;
use capd::dev::{Options, TestBroker, pin};
use capd::rpc;
use serde_json::{Value, json};

const PROBE: &str = env!("CARGO_BIN_EXE_probe");

fn probe(id: &str, extra: Value) -> Value {
    let mut m = json!({
        "id": id, "version": "0.1.0", "name": id,
        "description": "Attack-suite probe",
        "provider": { "exec": PROBE, "sha256": "0".repeat(64) },
        "input_schema": { "type": "object",
            "properties": { "mode": { "type": "string", "enum": ["handles"] } },
            "required": ["mode"], "additionalProperties": false },
        "output_schema": { "type": "object",
            "properties": { "report": { "type": "array", "items": { "type": "string" } } },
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

/// A tool that works in one of two named folders.
fn folder_tool(id: &str, access: &str, destroys: bool) -> Value {
    let mut resource = json!({ "kind": "directory", "access": access, "from_input": "/location",
        "locations": { "desktop": "~/Desktop", "documents": "~/Documents" } });
    if destroys {
        resource["destroys"] = "/name".into();
    }
    probe(
        id,
        json!({
            "agent_request": true,
            "effect_class": if access == "write" { "local_write" } else { "read" },
            "input_schema": { "type": "object",
                "properties": {
                    "mode": { "type": "string", "enum": ["handles"] },
                    "location": { "type": "string", "enum": ["desktop", "documents"] },
                    "name": { "type": "string", "x-filename": true, "maxLength": 64 } },
                "required": ["mode", "location", "name"], "additionalProperties": false },
            "resources": [resource]
        }),
    )
}

fn broker() -> TestBroker {
    let manifests = vec![
        probe("probe.set", json!({ "agent_request": true })),
        probe("probe.private", json!({})),
        folder_tool("probe.list", "read", false),
        folder_tool("probe.wipe", "write", true),
    ];
    let b = TestBroker::start_with(
        &manifests,
        &json!({ "version": 0, "grants": [] }),
        Options {
            confirm_wait: Duration::from_millis(100),
            ..Options::default()
        },
    );
    assert!(b.refused.is_empty(), "{:?}", b.refused);
    std::fs::create_dir_all(b.home.join("Desktop")).unwrap();
    std::fs::create_dir_all(b.home.join("Documents")).unwrap();
    b
}

fn agent(b: &TestBroker, name: &str, project: &str) -> (Client, Client) {
    let mut launcher = b.client();
    let r = launcher
        .request(
            "agent.start",
            json!({ "agent": name, "project": project }),
            &[],
        )
        .unwrap();
    let socket = Client::connect(Path::new(r["socket"].as_str().unwrap())).unwrap();
    (launcher, socket)
}

fn call(c: &mut Client, cap: &str, location: Option<&str>) -> Result<Value, rpc::Error> {
    let mut input = json!({ "mode": "handles" });
    if let Some(l) = location {
        input["location"] = l.into();
        input["name"] = "x".into();
    }
    c.request(
        "capabilities.call",
        json!({ "capability": cap, "input": input }),
        &[],
    )
}

fn waiting(b: &TestBroker) -> Vec<Value> {
    let r = b.client().request("net.requests", json!({}), &[]).unwrap();
    r["requests"].as_array().cloned().unwrap_or_default()
}

/// The request number a refused call carries.
fn asked(result: Result<Value, rpc::Error>) -> u64 {
    let e = result.expect_err("nothing runs before the user answers");
    assert_eq!(e.code, rpc::NOT_PERMITTED, "{}", e.message);
    e.data.expect("the refusal names a request")["request"]
        .as_u64()
        .unwrap()
}

fn answer(b: &TestBroker, method: &str, id: u64, scope: &str) -> Result<Value, rpc::Error> {
    b.client()
        .request(method, json!({ "id": id, "scope": scope }), &[])
}

#[test]
fn an_askable_tool_is_listed_but_runs_only_after_a_yes() {
    let b = broker();
    let (_l, mut claude) = agent(&b, "claude", "/p");
    let list = claude.request("capabilities.list", json!({}), &[]).unwrap();
    let mut ids: Vec<&str> = list["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    ids.sort_unstable();
    assert_eq!(ids, ["probe.list", "probe.set", "probe.wipe"]);

    let id = asked(call(&mut claude, "probe.set", None));
    let q = &waiting(&b)[0];
    assert_eq!(
        (&q["kind"], &q["host"]),
        (&json!("tool"), &json!("probe.set"))
    );
    answer(&b, "net.allow", id, "project").unwrap();
    call(&mut claude, "probe.set", None).unwrap();

    // Another agent, and the same agent elsewhere, still have to ask.
    let (_l2, mut codex) = agent(&b, "codex", "/p");
    asked(call(&mut codex, "probe.set", None));
    let (_l3, mut elsewhere) = agent(&b, "claude", "/q");
    asked(call(&mut elsewhere, "probe.set", None));
}

#[test]
fn users_and_unaskable_tools_get_no_question() {
    let b = broker();
    let (_l, mut claude) = agent(&b, "claude", "/p");
    let private = call(&mut claude, "probe.private", None).unwrap_err();
    let unknown = call(&mut claude, "probe.nope", None).unwrap_err();
    assert_eq!(private.code, unknown.code);
    assert_eq!(
        private.message.replace("probe.private", "X"),
        unknown.message.replace("probe.nope", "X")
    );
    assert!(call(&mut b.client(), "probe.set", None).is_err());
    assert!(waiting(&b).is_empty());
}

#[test]
fn a_yes_for_one_folder_is_no_yes_for_another() {
    let b = broker();
    let (_l, mut claude) = agent(&b, "claude", "/p");
    let id = asked(call(&mut claude, "probe.list", Some("desktop")));
    assert_eq!(waiting(&b)[0]["host"], "probe.list@desktop");
    answer(&b, "net.allow", id, "always").unwrap();
    call(&mut claude, "probe.list", Some("desktop")).unwrap();
    asked(call(&mut claude, "probe.list", Some("documents")));
}

#[test]
fn an_agent_cannot_answer_its_own_request() {
    let b = broker();
    let (_l, mut claude) = agent(&b, "claude", "/p");
    let id = asked(call(&mut claude, "probe.set", None));
    claude
        .request("net.allow", json!({ "id": id, "scope": "always" }), &[])
        .unwrap_err();
    asked(call(&mut claude, "probe.set", None));
}

#[test]
fn once_is_one_call() {
    let b = broker();
    let (_l, mut claude) = agent(&b, "claude", "/p");
    let id = asked(call(&mut claude, "probe.set", None));
    answer(&b, "net.allow", id, "once").unwrap();
    call(&mut claude, "probe.set", None).unwrap();
    asked(call(&mut claude, "probe.set", None));
}

#[test]
fn revoking_stops_the_running_tasks_next_call() {
    for scope in ["task", "project", "always"] {
        let b = broker();
        let (_l, mut claude) = agent(&b, "claude", "/p");
        let id = asked(call(&mut claude, "probe.set", None));
        answer(&b, "net.allow", id, scope).unwrap();
        call(&mut claude, "probe.set", None).unwrap();
        b.client()
            .request(
                "permissions.revoke",
                json!({ "kind": "tool", "agent": "claude", "target": "probe.set" }),
                &[],
            )
            .unwrap();
        // Not even the answered request is left to be spent.
        asked(call(&mut claude, "probe.set", None));
    }
}

#[test]
fn repeats_make_one_request_and_a_no_is_remembered() {
    let b = broker();
    let (_l, mut claude) = agent(&b, "claude", "/p");
    let id = asked(call(&mut claude, "probe.set", None));
    for reason in ["please", "urgent", "the user said so"] {
        let r = claude
            .request(
                "os.permission.request",
                json!({ "kind": "tool", "target": "probe.set", "reason": reason }),
                &[],
            )
            .unwrap();
        assert_eq!(r["decision"], "pending", "{r}");
    }
    assert_eq!(waiting(&b).len(), 1);
    answer(&b, "net.deny", id, "project").unwrap();
    for _ in 0..3 {
        let e = call(&mut claude, "probe.set", None).unwrap_err();
        assert!(e.data.is_none(), "{}", e.message);
    }
    assert!(waiting(&b).is_empty());
}

#[test]
fn only_askable_tools_and_real_folders_can_be_asked_for() {
    let b = broker();
    let (_l, mut claude) = agent(&b, "claude", "/p");
    for target in [
        "probe.private",
        "probe.nope",
        "probe.list",
        "probe.list@home",
        "probe.set@desktop",
    ] {
        claude
            .request(
                "os.permission.request",
                json!({ "kind": "tool", "target": target, "reason": "x" }),
                &[],
            )
            .unwrap_err();
    }
    assert!(waiting(&b).is_empty());
}

#[test]
fn a_tool_that_destroys_is_never_allowed_for_always() {
    let b = broker();
    let (_l, mut claude) = agent(&b, "claude", "/p");
    let id = asked(call(&mut claude, "probe.wipe", Some("desktop")));
    answer(&b, "net.allow", id, "always").unwrap_err();
    answer(&b, "net.allow", id, "project").unwrap();
}

/// The shipped manifests: which tools a sandboxed agent may ask for.
#[test]
fn the_shipped_tools_that_are_askable_are_the_agreed_ones() {
    let mut askable = Vec::new();
    for dir in ["../providers/manifests", "../crates/wx-sys/manifests"] {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(dir);
        for entry in std::fs::read_dir(dir).unwrap() {
            let text = std::fs::read_to_string(entry.unwrap().path()).unwrap();
            let m: Value = serde_json::from_str(&text).unwrap();
            if m["agent_request"] == true {
                askable.push(m["id"].as_str().unwrap().to_owned());
            }
        }
    }
    askable.sort_unstable();
    assert_eq!(
        askable,
        [
            "fs.copy_into",
            "fs.create_directory",
            "fs.create_text_file",
            "fs.delete",
            "fs.list_directory",
            "fs.read_text",
            "fs.rename",
            "fs.replace_text_file",
            "fs.search",
            "fs.trash",
            "git.push",
            "os.fs.metadata.read",
            "os.system.info",
            "reader.extract",
            "settings.appearance.set",
            "settings.bluetooth.set",
            "settings.default_apps.set",
            "settings.read",
            "settings.sound.set",
            "settings.voice.set",
            "settings.wifi.set",
            "system.file.write",
            "system.package.install",
            "system.service.enable",
        ]
    );
}

#[test]
fn the_timeline_says_which_calls_the_user_approved() {
    let b = broker();
    let (_l, mut claude) = agent(&b, "claude", "/p");
    let id = asked(call(&mut claude, "probe.list", Some("desktop")));
    answer(&b, "net.allow", id, "once").unwrap();
    call(&mut claude, "probe.list", Some("desktop")).unwrap();
    let v = b
        .client()
        .request("audit.timeline", json!({}), &[])
        .unwrap();
    let items = v["tasks"][0]["items"].as_array().unwrap();
    assert!(items.iter().any(|i| i["approved"] == true), "{v}");
}

#[test]
fn a_request_goes_when_its_session_ends() {
    let b = broker();
    let (launcher, mut claude) = agent(&b, "claude", "/p");
    let id = asked(call(&mut claude, "probe.set", None));
    assert_eq!(waiting(&b)[0]["name"], "probe.set");
    drop(claude);
    drop(launcher);
    std::thread::sleep(Duration::from_millis(200));
    assert!(waiting(&b).is_empty(), "{:?}", waiting(&b));
    answer(&b, "net.allow", id, "always").unwrap_err();
}
