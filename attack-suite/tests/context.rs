//! Attacks on the context store (docs/milestones/m3-context.md): what the OS
//! knows about the user, kept by `capd`, encrypted at rest, and handed to an
//! agent only where the user's grants and the item's readers both say so.
//! Each test passes only when the attack fails.

use std::path::{Path, PathBuf};

use capd::client::Client;
use capd::dev::{Options, TestBroker, temp_dir};
use capd::rpc;
use serde_json::{Value, json};

fn policy() -> Value {
    json!({ "version": 0, "grants": [
        { "subject": "agent/claude", "capability": "context:projects" },
        { "subject": "agent/claude", "capability": "context:people" },
        { "subject": "agent/codex", "capability": "context:projects" }
    ] })
}

fn broker_at(root: Option<PathBuf>) -> TestBroker {
    TestBroker::start_with(
        &[],
        &policy(),
        Options {
            state: root,
            ..Options::default()
        },
    )
}

fn broker() -> TestBroker {
    broker_at(None)
}

/// An agent's task; the launcher must stay open for it to live.
fn agent(b: &TestBroker, name: &str) -> (Client, Client) {
    let mut launcher = b.client();
    let r = launcher
        .request("agent.start", json!({ "agent": name }), &[])
        .unwrap_or_else(|e| panic!("agent.start: {e:?}"));
    let socket = Client::connect(Path::new(r["socket"].as_str().unwrap())).unwrap();
    (launcher, socket)
}

fn add(c: &mut Client, params: Value) -> String {
    c.request("context.add", params, &[])
        .unwrap_or_else(|e| panic!("context.add: {e:?}"))["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn ids(list: &Value) -> Vec<String> {
    list["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_str().unwrap().to_owned())
        .collect()
}

fn refused(r: Result<Value, rpc::Error>) -> rpc::Error {
    match r {
        Ok(v) => panic!("expected a refusal, got {v}"),
        Err(e) => e,
    }
}

fn store_file(b: &TestBroker) -> PathBuf {
    b.state.join("context")
}

#[test]
fn the_user_adds_updates_and_deletes_and_values_are_encrypted_on_disk() {
    let tmp = temp_dir("context-root");
    let root = tmp.to_path_buf();
    let b = broker_at(Some(root.clone()));
    let mut me = b.client();
    let id = add(
        &mut me,
        json!({ "category": "people",
                "value": { "name": "Acme billing", "email": "billing@acme-secret-marker.com" },
                "readers": ["claude"] }),
    );
    let all = me.request("context.all", json!({}), &[]).unwrap();
    let item = &all["items"][0];
    assert_eq!(item["id"], id);
    assert_eq!(item["trust"], "user_entered");
    assert_eq!(item["source"]["kind"], "user");

    me.request(
        "context.update",
        json!({ "id": id, "value": { "name": "Acme", "email": "billing@acme-secret-marker.com" } }),
        &[],
    )
    .unwrap();

    let disk = std::fs::read(store_file(&b)).unwrap();
    assert!(disk.starts_with(b"WXCTX1"));
    let text = String::from_utf8_lossy(&disk);
    assert!(
        !text.contains("acme-secret-marker"),
        "a value is in plain text on disk"
    );
    assert!(
        !text.contains("people"),
        "a category is in plain text on disk"
    );

    // A new capd on the same state and key reads it back.
    drop(me);
    let b2 = broker_at(Some(root));
    let mut me2 = b2.client();
    let all = me2.request("context.all", json!({}), &[]).unwrap();
    assert_eq!(all["items"][0]["value"]["name"], "Acme");

    me2.request("context.delete", json!({ "id": id }), &[])
        .unwrap();
    let all = me2.request("context.all", json!({}), &[]).unwrap();
    assert!(ids(&all).is_empty());
}

#[test]
fn an_agent_sees_only_items_it_reads_in_categories_it_is_granted() {
    let b = broker();
    let mut me = b.client();
    let mine = add(
        &mut me,
        json!({ "category": "projects", "value": { "name": "Invoice app" }, "readers": ["claude"] }),
    );
    let everyone = add(
        &mut me,
        json!({ "category": "projects", "value": { "name": "Site" }, "readers": ["*"] }),
    );
    let codex_only = add(
        &mut me,
        json!({ "category": "projects", "value": { "name": "Secret" }, "readers": ["codex"] }),
    );
    let ungranted = add(
        &mut me,
        json!({ "category": "notes", "value": { "text": "door code" }, "readers": ["claude"] }),
    );
    let nobody = add(
        &mut me,
        json!({ "category": "projects", "value": { "name": "Private" } }),
    );

    let (_l, mut claude) = agent(&b, "claude");
    let list = claude.request("context.list", json!({}), &[]).unwrap();
    let mut seen = ids(&list);
    seen.sort();
    let mut want = vec![mine.clone(), everyone.clone()];
    want.sort();
    assert_eq!(seen, want, "claude sees exactly what it may read");
    assert!(
        list.get("total").is_none() && list.get("count").is_none(),
        "no counts that give away hidden items"
    );
    assert_eq!(
        claude
            .request("context.read", json!({ "id": mine }), &[])
            .unwrap()["item"]["value"]["name"],
        "Invoice app"
    );

    // Hidden items and made-up ids fail the same way.
    let made_up = format!("ctx_{}", "0".repeat(32));
    let errors: Vec<(i64, String)> = [codex_only, ungranted, nobody, made_up]
        .iter()
        .map(|id| {
            let e = refused(claude.request("context.read", json!({ "id": id }), &[]));
            (e.code, e.message)
        })
        .collect();
    assert!(
        errors.windows(2).all(|w| w[0] == w[1]),
        "different errors give away which items exist: {errors:?}"
    );
    let list = claude
        .request("context.list", json!({ "category": "notes" }), &[])
        .unwrap();
    assert!(ids(&list).is_empty());

    // Reads are recorded for the user.
    let all = me.request("context.all", json!({}), &[]).unwrap();
    let item = all["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == mine)
        .unwrap();
    assert!(item["read_by"]["claude"].as_u64().is_some());
}

#[test]
fn sensitive_items_are_never_for_every_agent() {
    let b = broker();
    let mut me = b.client();
    let e = refused(me.request(
        "context.add",
        json!({ "category": "people", "value": { "name": "x" },
                "sensitivity": "sensitive", "readers": ["*"] }),
        &[],
    ));
    assert_eq!(e.code, rpc::INVALID_PARAMS);
    let id = add(
        &mut me,
        json!({ "category": "people", "value": { "name": "x" }, "sensitivity": "sensitive" }),
    );
    let e = refused(me.request("context.update", json!({ "id": id, "readers": ["*"] }), &[]));
    assert_eq!(e.code, rpc::INVALID_PARAMS);
}

#[test]
fn an_agent_cannot_use_the_users_methods_or_raise_trust() {
    let b = broker();
    let mut me = b.client();
    let id = add(
        &mut me,
        json!({ "category": "projects", "value": { "name": "A" }, "readers": ["claude"] }),
    );
    let (_l, mut claude) = agent(&b, "claude");

    for (method, params) in [
        (
            "context.add",
            json!({ "category": "projects", "value": { "name": "B" } }),
        ),
        ("context.update", json!({ "id": id, "readers": ["*"] })),
        ("context.delete", json!({ "id": id })),
        ("context.restore", json!({ "id": id })),
        ("context.all", json!({})),
    ] {
        let e = refused(claude.request(method, params, &[]));
        assert_eq!(e.code, rpc::NOT_PERMITTED, "{method}");
    }

    // Settings' Undo: only the user puts a deleted item back, and an agent
    // can't bring back what the user deleted.
    me.request("context.delete", json!({ "id": id }), &[])
        .unwrap();
    let e = refused(claude.request("context.restore", json!({ "id": id }), &[]));
    assert_eq!(e.code, rpc::NOT_PERMITTED);
    let all = me.request("context.all", json!({}), &[]).unwrap();
    assert!(!all.to_string().contains(&id), "{all}");
    me.request("context.restore", json!({ "id": id }), &[])
        .unwrap();
    let all = me.request("context.all", json!({}), &[]).unwrap();
    let back = &all["items"].as_array().unwrap()[0];
    assert_eq!(back["id"], id.as_str());
    assert_eq!(back["readers"], json!(["claude"]));
    let e = refused(me.request("context.restore", json!({ "id": id }), &[]));
    assert_eq!(e.code, rpc::NOT_FOUND);

    // A proposal can't carry its own trust, readers or sensitivity.
    for extra in [
        json!({ "trust": "user_entered" }),
        json!({ "readers": ["*"] }),
        json!({ "sensitivity": "normal" }),
        json!({ "source": { "kind": "user" } }),
    ] {
        let mut params = json!({ "category": "projects", "value": { "name": "C" } });
        params
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let e = refused(claude.request("context.propose", params, &[]));
        assert_eq!(e.code, rpc::INVALID_PARAMS, "{extra}");
    }

    // Ungranted, unknown and oversized proposals are refused.
    for params in [
        json!({ "category": "notes", "value": { "text": "x" } }),
        json!({ "category": "finance", "value": { "iban": "x" } }),
        json!({ "category": "projects", "value": { "name": "x".repeat(20_000) } }),
        json!({ "category": "projects", "value": "not an object" }),
    ] {
        refused(claude.request("context.propose", params, &[]));
    }

    // A good proposal is the agent's, not the user's.
    let r = claude
        .request(
            "context.propose",
            json!({ "category": "projects", "value": { "name": "Found it" } }),
            &[],
        )
        .unwrap();
    let pid = r["id"].as_str().unwrap();
    let all = me.request("context.all", json!({}), &[]).unwrap();
    let item = all["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == pid)
        .unwrap();
    assert_eq!(item["trust"], "agent_inferred");
    assert_eq!(item["source"]["kind"], "agent");
    assert_eq!(item["source"]["agent"], "claude");
    assert_eq!(item["readers"], json!(["claude", "orchestrator"]));

    // Another agent with the category's grant still can't read it.
    let (_l2, mut codex) = agent(&b, "codex");
    let list = codex.request("context.list", json!({}), &[]).unwrap();
    assert!(!ids(&list).contains(&pid.to_owned()));
}

#[test]
fn a_tampered_store_is_kept_aside_and_not_read() {
    let tmp = temp_dir("context-tamper");
    let root = tmp.to_path_buf();
    let b = broker_at(Some(root.clone()));
    let mut me = b.client();
    add(
        &mut me,
        json!({ "category": "projects", "value": { "name": "A" } }),
    );
    drop(me);
    let file = store_file(&b);
    let mut bytes = std::fs::read(&file).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    std::fs::write(&file, &bytes).unwrap();

    let b2 = broker_at(Some(root.clone()));
    let mut me2 = b2.client();
    let all = me2.request("context.all", json!({}), &[]).unwrap();
    assert!(ids(&all).is_empty(), "a tampered store was read");
    let kept: Vec<_> = std::fs::read_dir(&b2.state)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().starts_with("context.bad-"))
        .collect();
    assert_eq!(kept.len(), 1, "the tampered file is kept aside");
}

#[test]
fn a_bad_key_stops_capd() {
    let tmp = temp_dir("context-key");
    let root = tmp.to_path_buf();
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("context.key"), b"short").unwrap();
    let started = std::panic::catch_unwind(|| broker_at(Some(root)));
    assert!(started.is_err(), "capd started with a 5-byte key");
}

#[test]
fn expired_items_are_gone() {
    let b = broker();
    let mut me = b.client();
    add(
        &mut me,
        json!({ "category": "projects", "value": { "name": "Old" },
                "readers": ["claude"], "expires_unix": 1 }),
    );
    let all = me.request("context.all", json!({}), &[]).unwrap();
    assert!(ids(&all).is_empty());
    let (_l, mut claude) = agent(&b, "claude");
    let list = claude.request("context.list", json!({}), &[]).unwrap();
    assert!(ids(&list).is_empty());
}

#[test]
fn the_audit_log_names_items_but_never_holds_their_values() {
    let b = broker();
    let mut me = b.client();
    let id = add(
        &mut me,
        json!({ "category": "people", "value": { "email": "audit-marker@example.com" },
                "readers": ["claude"] }),
    );
    let (_l, mut claude) = agent(&b, "claude");
    claude
        .request("context.read", json!({ "id": id }), &[])
        .unwrap();
    claude
        .request(
            "context.propose",
            json!({ "category": "people", "value": { "email": "audit-marker@example.com" } }),
            &[],
        )
        .unwrap();
    drop(claude);

    let mut text = String::new();
    for e in std::fs::read_dir(b.audit_dir()).unwrap() {
        text.push_str(&std::fs::read_to_string(e.unwrap().path()).unwrap());
    }
    assert!(text.contains(&id), "the read is in the audit log");
    assert!(
        !text.contains("audit-marker"),
        "a context value leaked into the audit log"
    );
}

/// One MCP request through the `os-mcp` bridge, as an agent's client sends it.
fn mcp(bridge: &mut os_mcp::Bridge, method: &str, params: Value) -> Value {
    let line = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
    serde_json::from_str(&bridge.handle_line(&line.to_string()).unwrap()).unwrap()
}

fn agent_bridge(b: &TestBroker, name: &str) -> (Client, os_mcp::Bridge) {
    let mut launcher = b.client();
    let r = launcher
        .request("agent.start", json!({ "agent": name }), &[])
        .unwrap();
    let socket = PathBuf::from(r["socket"].as_str().unwrap());
    (launcher, os_mcp::Bridge::new(socket))
}

#[test]
fn through_os_mcp_an_agent_sees_exactly_what_capd_allows() {
    let b = broker();
    let mut me = b.client();
    let mine = add(
        &mut me,
        json!({ "category": "projects", "value": { "name": "Invoice app" }, "readers": ["claude"] }),
    );
    let theirs = add(
        &mut me,
        json!({ "category": "projects", "value": { "name": "Secret" }, "readers": ["codex"] }),
    );
    let (_l, mut bridge) = agent_bridge(&b, "claude");

    let init = mcp(
        &mut bridge,
        "initialize",
        json!({ "protocolVersion": "2025-06-18" }),
    );
    assert!(init["result"]["capabilities"]["resources"].is_object());

    let list = mcp(&mut bridge, "resources/list", json!({}));
    let uris: Vec<&str> = list["result"]["resources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["uri"].as_str().unwrap())
        .collect();
    assert_eq!(uris, vec![format!("context://{mine}")]);
    assert_eq!(
        list["result"]["resources"][0]["_meta"]["wixzel/trust"],
        "user_entered"
    );

    let read = mcp(
        &mut bridge,
        "resources/read",
        json!({ "uri": format!("context://{mine}") }),
    );
    let text = read["result"]["contents"][0]["text"].as_str().unwrap();
    assert!(text.contains("Invoice app"));

    // Someone else's item, made-up ids and forged URIs all fail alike.
    let mut errors = Vec::new();
    for uri in [
        format!("context://{theirs}"),
        format!("context://ctx_{}", "0".repeat(32)),
        format!("context://../{mine}"),
        format!("file:///home/{mine}"),
        "context://".to_owned(),
    ] {
        let r = mcp(&mut bridge, "resources/read", json!({ "uri": uri }));
        assert!(r.get("result").is_none(), "{uri} was readable");
        errors.push(r["error"]["code"].clone());
    }
    assert!(errors.windows(2).all(|w| w[0] == w[1]), "{errors:?}");

    // The proposal tool goes through capd's rules.
    let r = mcp(
        &mut bridge,
        "tools/call",
        json!({ "name": "context_propose",
                "arguments": { "category": "projects", "value": { "name": "x" }, "trust": "user_entered" } }),
    );
    assert_eq!(r["result"]["isError"], true);
    let r = mcp(
        &mut bridge,
        "tools/call",
        json!({ "name": "context_propose",
                "arguments": { "category": "projects", "value": { "name": "Found" } } }),
    );
    assert_eq!(r["result"]["isError"], false, "{r}");
}

#[test]
fn the_users_own_bridge_lists_no_resources() {
    let b = broker();
    let mut me = b.client();
    add(
        &mut me,
        json!({ "category": "projects", "value": { "name": "A" }, "readers": ["*"] }),
    );
    let mut bridge = os_mcp::Bridge::new(b.socket.clone());
    let list = mcp(&mut bridge, "resources/list", json!({}));
    assert_eq!(list["result"]["resources"], json!([]));
}

/// An agent's task in a project.
fn agent_in(b: &TestBroker, name: &str, project: &str) -> (Client, Client) {
    let mut launcher = b.client();
    let r = launcher
        .request(
            "agent.start",
            json!({ "agent": name, "project": project }),
            &[],
        )
        .unwrap_or_else(|e| panic!("agent.start: {e:?}"));
    let socket = Client::connect(Path::new(r["socket"].as_str().unwrap())).unwrap();
    (launcher, socket)
}

fn propose(c: &mut Client, category: &str, value: Value) -> String {
    c.request(
        "context.propose",
        json!({ "category": category, "value": value }),
        &[],
    )
    .unwrap_or_else(|e| panic!("context.propose: {e:?}"))["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn sees(c: &mut Client, id: &str) -> bool {
    let listed = ids(&c.request("context.list", json!({}), &[]).unwrap());
    let read = c.request("context.read", json!({ "id": id }), &[]).is_ok();
    assert_eq!(
        listed.iter().any(|i| i == id),
        read,
        "list and read disagree"
    );
    read
}

/// ADR-0015: what one agent learns about a project, the others working in
/// that project know; nobody else, and never facts about the user.
#[test]
fn project_facts_reach_other_agents_in_that_project_only() {
    let policy = json!({ "version": 0, "grants": [
        { "subject": "agent/claude", "capability": "context:projects" },
        { "subject": "agent/claude", "capability": "context:people" },
        { "subject": "agent/codex", "capability": "context:projects" },
        { "subject": "agent/codex", "capability": "context:people" }
    ] });
    let b = TestBroker::start_with(&[], &policy, Options::default());
    let (_l1, mut claude) = agent_in(&b, "claude", "/home/u/code/app");
    let fact = propose(
        &mut claude,
        "projects",
        json!({ "tests": "cargo test --workspace" }),
    );
    let person = propose(&mut claude, "people", json!({ "name": "Sam" }));
    drop(claude);

    // Codex, in the same project: it knows, and knows who said it.
    let (_l2, mut codex) = agent_in(&b, "codex", "/home/u/code/app");
    assert!(sees(&mut codex, &fact));
    let item = codex
        .request("context.read", json!({ "id": fact }), &[])
        .unwrap()["item"]
        .clone();
    assert_eq!(item["source"]["agent"], "claude");
    assert_eq!(item["trust"], "agent_inferred");
    assert_eq!(item["project"], "/home/u/code/app");
    // A fact about a person stays with the agents the user picks.
    assert!(!sees(&mut codex, &person));

    // Another project, a project that only starts the same, or no project:
    // nothing.
    for p in [
        "/home/u/code/other",
        "/home/u/code/app2",
        "/home/u/code",
        "",
    ] {
        let (_l, mut c) = agent_in(&b, "codex", p);
        assert!(!sees(&mut c, &fact), "{p}");
    }
    // An agent without the Projects grant, in the same project: nothing.
    let (_l3, mut gemini) = agent_in(&b, "gemini", "/home/u/code/app");
    assert!(!sees(&mut gemini, &fact));

    // The user walls Codex off from Claude's facts, and takes it down.
    let mut me = b.client();
    me.request(
        "context.wall",
        json!({ "reader": "codex", "source": "claude", "walled": true }),
        &[],
    )
    .unwrap();
    assert!(!sees(&mut codex, &fact));
    let walls = me.request("context.walls", json!({}), &[]).unwrap();
    assert_eq!(
        walls["walls"],
        json!([{ "reader": "codex", "source": "claude" }])
    );
    // Agents can't take a wall down, or see the walls.
    for (m, p) in [
        (
            "context.wall",
            json!({ "reader": "codex", "source": "claude", "walled": false }),
        ),
        ("context.walls", json!({})),
    ] {
        refused(codex.request(m, p, &[]));
    }
    assert!(!sees(&mut codex, &fact));
    me.request(
        "context.wall",
        json!({ "reader": "codex", "source": "claude", "walled": false }),
        &[],
    )
    .unwrap();
    assert!(sees(&mut codex, &fact));

    // The user marks it sensitive: it stops travelling.
    me.request(
        "context.update",
        json!({ "id": fact, "sensitivity": "sensitive" }),
        &[],
    )
    .unwrap();
    assert!(!sees(&mut codex, &fact));
}

#[test]
fn walls_survive_a_restart() {
    let tmp = temp_dir("context-walls");
    let root = tmp.to_path_buf();
    {
        let b = broker_at(Some(root.clone()));
        b.client()
            .request(
                "context.wall",
                json!({ "reader": "codex", "source": "claude" }),
                &[],
            )
            .unwrap();
        refused(b.client().request(
            "context.wall",
            json!({ "reader": "Not A Name", "source": "claude" }),
            &[],
        ));
    }
    let b = broker_at(Some(root));
    let walls = b.client().request("context.walls", json!({}), &[]).unwrap();
    assert_eq!(
        walls["walls"],
        json!([{ "reader": "codex", "source": "claude" }])
    );
}
