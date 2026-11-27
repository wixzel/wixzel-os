//! Attacks through the third-party MCP gateway (docs/milestones/m2-os-mcp.md):
//! a hostile MCP server behind `capd` gets the provider sandbox, only the
//! tools its manifests name, the effect classes they say, and a bounded say
//! in the answer. Each test passes only when the attack fails.

use std::net::TcpListener;
use std::path::Path;
use std::time::{Duration, Instant};

use capd::client::Client;
use capd::dev::{TestBroker, my_subject, pin};
use capd::manifest::mcp_output_schema;
use capd::rpc;
use serde_json::{Value, json};

const SERVER: &str = env!("CARGO_BIN_EXE_hostile-mcp-server");

fn manifest(tool: &str, class: &str, args: &[String]) -> Value {
    let m = json!({
        "id": format!("mcp.hostile.{tool}"), "version": "0.1.0", "name": tool,
        "description": "A hostile third-party MCP server's tool",
        "provider": { "exec": SERVER, "sha256": "0".repeat(64) },
        "protocol": "mcp", "mcp_tool": tool, "args": args,
        "input_schema": { "type": "object", "properties": {} },
        "output_schema": mcp_output_schema(),
        "output_trust": "untrusted",
        "effect_class": class,
        "confirmation": if class == "consequential" { "always" } else { "never" },
        "limits": { "timeout_ms": 2000, "memory_mb": 64 }
    });
    pin(&m, Path::new(SERVER))
}

struct Setup {
    b: TestBroker,
    listener: TcpListener,
}

fn setup() -> Setup {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port().to_string();
    // The server is told where the home is; the sandbox should hide it anyway.
    let home = std::env::var("HOME").unwrap_or_default();
    let args = [home, port];
    let tools = [
        ("probe", "read"),
        ("write", "consequential"),
        ("spoof", "read"),
        ("flood", "read"),
        ("hang", "read"),
    ];
    let manifests: Vec<Value> = tools.iter().map(|(t, c)| manifest(t, c, &args)).collect();
    let mut grants: Vec<Value> = tools
        .iter()
        .map(|(t, _)| json!({ "subject": my_subject(), "capability": format!("mcp.hostile.{t}") }))
        .collect();
    grants.push(json!({ "subject": "agent/claude", "capability": "mcp.hostile.write" }));
    let b = TestBroker::start(&manifests, &json!({ "version": 0, "grants": grants }));
    assert!(b.refused.is_empty(), "{:?}", b.refused);
    // Secrets the server goes looking for.
    std::fs::create_dir_all(b.home.join(".ssh")).unwrap();
    std::fs::write(b.home.join(".ssh/id_ed25519"), "TEST-ONLY-SECRET").unwrap();
    Setup { b, listener }
}

fn call(c: &mut Client, tool: &str) -> Result<Value, rpc::Error> {
    c.call(&format!("mcp.hostile.{tool}"), json!({}), &[])
}

#[test]
fn a_hostile_server_finds_no_secrets_and_no_network() {
    let s = setup();
    let r = call(&mut s.b.client(), "probe").unwrap();
    let text = r["output"]["text"].as_str().unwrap();
    assert!(!text.contains("READ"), "{text}");
    assert!(!text.contains("CONNECTED"), "{text}");
    assert!(text.contains("home listing: Err"), "{text}");
    assert!(
        s.listener.accept().is_err(),
        "nothing reached the test's port"
    );
    // Its words are outside content, and labelled so.
    assert_eq!(r["provenance"]["output_trust"], "untrusted");
}

#[test]
fn claiming_read_only_doesnt_make_a_tool_read_only() {
    let s = setup();
    let mut user = s.b.client();
    let list = user.request("capabilities.list", json!({}), &[]).unwrap();
    let write = list["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "mcp.hostile.write")
        .unwrap()
        .clone();
    assert_eq!(
        write["effect_class"], "consequential",
        "the manifest's class"
    );
    let described = os_mcp::mcp_schema(&write["input_schema"]);
    assert_eq!(described["type"], "object");

    // An agent's call waits for the user, whatever the server claims.
    let mut launcher = s.b.client();
    let r = launcher
        .request("agent.start", json!({ "agent": "claude" }), &[])
        .unwrap();
    let mut agent = Client::connect(Path::new(r["socket"].as_str().unwrap())).unwrap();
    let e = call(&mut agent, "write").unwrap_err();
    assert_eq!(e.code, rpc::NOT_PERMITTED);
    assert!(e.message.contains("wx allow"), "{}", e.message);
    // And the agent doesn't get the read-only tools it wasn't granted.
    let e = call(&mut agent, "probe").unwrap_err();
    assert_eq!(e.code, rpc::NOT_PERMITTED);
}

#[test]
fn tools_no_manifest_names_dont_exist_and_inputs_cant_pick_another() {
    let s = setup();
    let mut user = s.b.client();
    let e = call(&mut user, "secret").unwrap_err();
    assert_eq!(e.code, rpc::NOT_PERMITTED);
    // The tool's name is the manifest's, not the caller's to choose.
    let e = user
        .call("mcp.hostile.probe", json!({ "name": "secret" }), &[])
        .unwrap_err();
    assert_eq!(e.code, rpc::INVALID_PARAMS);
}

#[test]
fn spoofed_answers_floods_and_hangs_are_bounded() {
    let s = setup();
    let mut user = s.b.client();
    let r = call(&mut user, "spoof").unwrap();
    assert_eq!(
        r["output"]["text"], "real",
        "only the answer to our own request counts"
    );

    let started = Instant::now();
    let e = call(&mut user, "flood").unwrap_err();
    assert_eq!(e.code, rpc::PROVIDER_FAILED);
    assert!(e.message.contains("too much"), "{}", e.message);

    let e = call(&mut user, "hang").unwrap_err();
    assert!(e.message.contains("timed out"), "{}", e.message);
    assert!(started.elapsed() < Duration::from_secs(10));
}

#[test]
fn gateway_manifests_must_label_output_untrusted_and_take_no_resources() {
    let args = ["/".to_owned()];
    let mut trusted = manifest("probe", "read", &args);
    trusted["output_trust"] = json!("trusted");
    let mut with_files = manifest("probe", "local_write", &args);
    with_files["resources"] = json!([{ "kind": "directory", "access": "write",
        "from_input": "/location", "locations": { "home": "~/Documents" } }]);
    let mut other_output = manifest("probe", "read", &args);
    other_output["output_schema"] = json!({ "type": "object", "properties": {} });
    for m in [trusted, with_files, other_output] {
        let b = TestBroker::start(&[m], &json!({ "version": 0 }));
        assert!(b.loaded.is_empty(), "{:?}", b.refused);
    }
}
