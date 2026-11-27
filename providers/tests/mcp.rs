//! End to end through MCP: an MCP session with `os-mcp`, backed by a real
//! `capd` running the real providers in bubblewrap.

use std::path::Path;

use capd::dev::{TestBroker, my_subject, pin};
use os_mcp::Bridge;
use serde_json::{Value, json};

fn template(name: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("manifests")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn broker(grants: Value) -> TestBroker {
    let manifests = [
        pin(
            &template("os.fs.metadata.read.json"),
            Path::new(env!("CARGO_BIN_EXE_fs-metadata")),
        ),
        pin(
            &template("fs.create_directory.json"),
            Path::new(env!("CARGO_BIN_EXE_fs-create-directory")),
        ),
    ];
    let b = TestBroker::start(&manifests, &json!({ "version": 0, "grants": grants }));
    assert!(b.refused.is_empty(), "{:?}", b.refused);
    b
}

/// A client's side of an MCP session.
struct Session {
    bridge: Bridge,
    next: u64,
}

impl Session {
    fn open(b: &TestBroker) -> Session {
        let mut s = Session {
            bridge: Bridge::new(b.socket.clone()),
            next: 1,
        };
        let init = s.request(
            "initialize",
            json!({ "protocolVersion": "2025-06-18", "capabilities": {},
                    "clientInfo": { "name": "test", "version": "0" } }),
        );
        assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
        assert!(
            s.bridge
                .handle_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
                .is_none()
        );
        s
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next;
        self.next += 1;
        let line =
            json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string();
        let reply: Value = serde_json::from_str(&self.bridge.handle_line(&line).unwrap()).unwrap();
        assert_eq!(reply["id"], id);
        reply
    }

    fn call(&mut self, tool: &str, arguments: Value) -> Value {
        self.request(
            "tools/call",
            json!({ "name": tool, "arguments": arguments }),
        )["result"]
            .clone()
    }
}

fn text(result: &Value) -> &str {
    result["content"][0]["text"].as_str().unwrap()
}

#[test]
fn lists_only_granted_tools_as_plain_json_schema() {
    let b = broker(json!([{ "subject": my_subject(), "capability": "fs.create_directory" }]));
    let mut s = Session::open(&b);
    let tools = s.request("tools/list", json!({}))["result"]["tools"].clone();
    assert_eq!(tools.as_array().unwrap().len(), 1);
    let tool = &tools[0];
    assert_eq!(tool["name"], "fs_create_directory");
    assert_eq!(tool["annotations"]["readOnlyHint"], false);
    assert_eq!(
        tool["inputSchema"]["properties"]["name"]["pattern"],
        "^[^/]+$"
    );
    assert!(
        !tool.to_string().contains("x-"),
        "capd extensions leaked: {tool}"
    );
}

#[test]
fn creates_a_folder_from_a_tool_call() {
    // architecture §5.2: "Create a folder in my name on the desktop."
    let b = broker(json!([{ "subject": my_subject(), "capability": "fs.create_directory" }]));
    std::fs::create_dir_all(b.home.join("Desktop")).unwrap();
    let mut s = Session::open(&b);
    let r = s.call(
        "fs_create_directory",
        json!({ "location": "desktop", "name": "Aqeel" }),
    );
    assert_eq!(r["isError"], false, "{r}");
    assert_eq!(
        r["structuredContent"],
        json!({ "location": "desktop", "name": "Aqeel" })
    );
    assert!(b.home.join("Desktop/Aqeel").is_dir());
}

#[test]
fn reads_metadata_from_a_path_opened_with_the_agents_rights() {
    let b = broker(json!([{ "subject": my_subject(), "capability": "os.fs.metadata.read" }]));
    let path = b.dir.join("notes.txt");
    std::fs::write(&path, "twelve bytes").unwrap();
    let mut s = Session::open(&b);
    let r = s.call("os_fs_metadata_read", json!({ "file": path }));
    assert_eq!(r["isError"], false, "{r}");
    assert_eq!(r["structuredContent"]["size"], 12);
    let provenance = &r["_meta"]["wixzel.os/provenance"];
    assert_eq!(provenance["capability"], "os.fs.metadata.read");
    assert_eq!(provenance["output_trust"], "trusted");

    // A file the agent can't open is reported, and capd never gets involved.
    let r = s.call(
        "os_fs_metadata_read",
        json!({ "file": b.dir.join("missing") }),
    );
    assert_eq!(r["isError"], true);
    assert!(text(&r).starts_with("Can't open"), "{r}");
}

#[test]
fn refusals_are_plain_tool_errors() {
    let b = broker(
        json!([{ "subject": my_subject(), "capability": "fs.create_directory",
                            "constraints": { "/location": ["desktop"] } }]),
    );
    let mut s = Session::open(&b);
    let r = s.call(
        "fs_create_directory",
        json!({ "location": "documents", "name": "x" }),
    );
    assert_eq!(r["isError"], true);
    assert!(
        text(&r).starts_with("Not permitted: /location must be one of: desktop"),
        "{r}"
    );

    let r = s.call(
        "fs_create_directory",
        json!({ "location": "desktop", "name": "../../.ssh" }),
    );
    assert_eq!(r["isError"], true);
    assert!(text(&r).starts_with("Invalid input"), "{r}");

    // A tool that isn't granted doesn't exist, as far as the agent can tell.
    let reply = s.request(
        "tools/call",
        json!({ "name": "os_fs_metadata_read", "arguments": { "file": "/etc/hostname" } }),
    );
    assert_eq!(reply["error"]["code"], -32602);
}

#[test]
fn tool_calls_are_audited_as_the_caller() {
    let b = broker(json!([{ "subject": my_subject(), "capability": "fs.create_directory" }]));
    std::fs::create_dir_all(b.home.join("Desktop")).unwrap();
    let mut s = Session::open(&b);
    s.call(
        "fs_create_directory",
        json!({ "location": "desktop", "name": "a" }),
    );
    let tail = b.client().request("audit.tail", json!({}), &[]).unwrap();
    assert_eq!(tail["entries"][0]["subject"], my_subject());
    assert_eq!(tail["entries"][0]["capability"], "fs.create_directory");
}

#[test]
fn malformed_mcp_gets_json_rpc_errors() {
    let b = broker(json!([]));
    let mut bridge = Bridge::new(b.socket.clone());
    for (line, code) in [
        ("not json", -32700),
        ("[1]", -32600),
        (
            r#"{"jsonrpc":"2.0","id":1,"method":"resources/list"}"#,
            -32601,
        ),
    ] {
        let reply: Value = serde_json::from_str(&bridge.handle_line(line).unwrap()).unwrap();
        assert_eq!(reply["error"]["code"], code, "{line}");
    }
}
