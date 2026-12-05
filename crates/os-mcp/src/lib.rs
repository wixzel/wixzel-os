//! `os-mcp`: how agents reach Wixzel OS capabilities (architecture §4.3).
//!
//! An MCP client starts `os-mcp` and speaks MCP to it over stdio. Each tool
//! is a `capd` capability. The bridge only translates; `capd` decides. It runs
//! with the agent's own rights, so `capd` sees the agent as the caller, and a
//! file it opens for a handle is a file the agent could open anyway.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, BufRead, Write};
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};

use capd::client::Client;
use capd::rpc;
use serde_json::{Map, Value, json};

/// MCP protocol versions this bridge speaks, newest first.
pub const PROTOCOL_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

const INSTRUCTIONS: &str = "Tools for acting on this Wixzel OS computer. Every call is checked by the \
OS against what the user has granted you, and recorded in an audit log the user can read. A refusal \
is the user's setting, not a bug: explain it or ask the user, rather than retrying another way.";

/// Tools that ask the user rather than call a capability: `capd` methods.
const ASK_TOOLS: &[(&str, &str)] = &[
    ("os_permission_request", "os.permission.request"),
    ("os_command_suggest", "os.command.suggest"),
];

fn ask_tools() -> Vec<Value> {
    vec![
        json!({
            "name": "os_permission_request",
            "title": "Ask the user for a permission",
            "description": "Ask the user to let you reach a host (kind \"net\") or use a capability that \
        needs their approval (kind \"call\"), or for a tool you haven't been given yet (kind \"tool\", \
        target the capability id, with @folder where it works in folders; calling it asks too), saying why. Waits briefly; if the answer is \"pending\", \
        tell the user they can run `wx allow <id>`. You can't answer it yourself.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "kind": { "type": "string", "enum": ["net", "call", "tool"] },
                    "target": { "type": "string", "description": "The host, or the capability id" },
                    "reason": { "type": "string", "maxLength": 500 },
                },
                "required": ["kind", "target", "reason"],
                "additionalProperties": false,
            },
        }),
        json!({
            "name": "os_command_suggest",
            "title": "Suggest a command for the user to run",
            "description": "For something you're not allowed to do yourself (installing system \
        software, changing system settings), suggest the exact command for the user to run. Nothing \
        runs; the answer says whether they accepted it.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "command": { "type": "string", "maxLength": 2000 },
                    "reason": { "type": "string", "maxLength": 500 },
                },
                "required": ["command", "reason"],
                "additionalProperties": false,
            },
        }),
    ]
}

/// The tool through which an agent offers a fact for the user's context.
const PROPOSE: &str = "context_propose";
/// MCP's "resource not found", for unknown and hidden items alike.
const RESOURCE_NOT_FOUND: i64 = -32002;
const CONTEXT_URI: &str = "context://";

fn propose_tool() -> Value {
    json!({
        "name": PROPOSE,
        "title": "Offer a fact for the user's context",
        "description": "Offer something you learned about the user's projects, people, profile \
    or notes, for the OS's context store. It's stored as your inference, readable by you and the \
    user's orchestrator, and the user can review or delete it. Needs a grant for the category.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "category": { "type": "string", "enum": ["profile", "projects", "people", "notes"] },
                "value": { "type": "object" },
            },
            "required": ["category", "value"],
            "additionalProperties": false,
        },
    })
}

/// A context item as an MCP resource.
fn resource(item: &Value) -> Value {
    let name = ["name", "title"]
        .iter()
        .find_map(|k| item["value"][k].as_str())
        .or_else(|| item["category"].as_str())
        .unwrap_or("item");
    json!({
        "uri": format!("{CONTEXT_URI}{}", item["id"].as_str().unwrap_or("")),
        "name": name,
        "title": format!("{} ({})", name, item["category"].as_str().unwrap_or("")),
        "mimeType": "application/json",
        "annotations": { "audience": ["assistant"] },
        "_meta": { "wixzel/trust": item["trust"], "wixzel/category": item["category"],
                   "wixzel/sensitivity": item["sensitivity"] },
    })
}

/// One tool: a capability as `capd` described it.
struct Tool {
    capability: String,
    input_schema: Value,
}

pub struct Bridge {
    socket: PathBuf,
    client: Option<Client>,
    tools: BTreeMap<String, Tool>,
}

/// The MCP tool name for a capability id. Some clients accept only `[A-Za-z0-9_-]`.
pub fn tool_name(capability: &str) -> String {
    capability.replace('.', "_")
}

impl Bridge {
    pub fn new(socket: PathBuf) -> Bridge {
        Bridge {
            socket,
            client: None,
            tools: BTreeMap::new(),
        }
    }

    /// A request to `capd`, reconnecting once if the connection dropped.
    fn capd(
        &mut self,
        method: &str,
        params: Value,
        handles: &[std::os::fd::BorrowedFd<'_>],
    ) -> Result<Value, rpc::Error> {
        for attempt in 0..2 {
            if self.client.is_none() {
                match Client::connect(&self.socket) {
                    Ok(c) => self.client = Some(c),
                    Err(e) => {
                        return Err(rpc::Error::new(
                            rpc::INTERNAL,
                            format!(
                                "the Wixzel OS broker isn't running ({}: {e})",
                                self.socket.display()
                            ),
                        ));
                    }
                }
            }
            let client = self.client.as_mut().expect("connected above");
            match client.request(method, params.clone(), handles) {
                // Transport failures come back as INTERNAL; anything else is capd's answer.
                Err(e) if e.code == rpc::INTERNAL && attempt == 0 => self.client = None,
                other => return other,
            }
        }
        unreachable!("the loop returns on its second attempt")
    }

    /// Handles one line of MCP input. Returns the reply, or `None` for notifications.
    pub fn handle_line(&mut self, line: &str) -> Option<String> {
        let Ok(message) = serde_json::from_str::<Value>(line) else {
            return Some(error_reply(&Value::Null, rpc::PARSE_ERROR, "not JSON"));
        };
        let Some(obj) = message.as_object() else {
            return Some(error_reply(
                &Value::Null,
                rpc::INVALID_REQUEST,
                "expected one JSON-RPC message",
            ));
        };
        let method = obj.get("method").and_then(Value::as_str).unwrap_or("");
        let params = obj.get("params").cloned().unwrap_or_else(|| json!({}));
        let id = obj.get("id")?.clone(); // no id: a notification, or a response to us; nothing to answer

        let result = match method {
            "initialize" => Ok(initialize(&params)),
            "ping" => Ok(json!({})),
            "tools/list" => self.list_tools(),
            "tools/call" => self.call_tool(&params),
            "resources/list" => Ok(self.list_resources()),
            "resources/templates/list" => Ok(json!({ "resourceTemplates": [] })),
            "resources/read" => self.read_resource(&params),
            "" => Err((rpc::INVALID_REQUEST, "method must be a string".to_owned())),
            other => Err((
                rpc::METHOD_NOT_FOUND,
                format!("os-mcp doesn't support {other}"),
            )),
        };
        Some(match result {
            Ok(v) => json!({ "jsonrpc": "2.0", "id": id, "result": v }).to_string(),
            Err((code, message)) => error_reply(&id, code, &message),
        })
    }

    fn refresh(&mut self) -> Result<Vec<Value>, (i64, String)> {
        let list = self
            .capd("capabilities.list", json!({}), &[])
            .map_err(|e| (rpc::INTERNAL, e.message))?;
        let mut tools = BTreeMap::new();
        let mut described = Vec::new();
        for c in list["capabilities"].as_array().cloned().unwrap_or_default() {
            let Some(id) = c["id"].as_str() else { continue };
            let name = tool_name(id);
            if tools.contains_key(&name)
                || ASK_TOOLS.iter().any(|(n, _)| *n == name)
                || name == PROPOSE
            {
                eprintln!("os-mcp: skipping {id}: its tool name {name} is already taken");
                continue;
            }
            described.push(describe(&name, &c));
            tools.insert(
                name,
                Tool {
                    capability: id.to_owned(),
                    input_schema: c["input_schema"].clone(),
                },
            );
        }
        self.tools = tools;
        // Asking is for agents, on their task's socket; capd refuses users.
        let hello = self.capd("capd.hello", json!({}), &[]);
        if hello.is_ok_and(|h| {
            h["subject"]
                .as_str()
                .is_some_and(|s| s.starts_with("agent/"))
        }) {
            described.extend(ask_tools());
            described.push(propose_tool());
        }
        Ok(described)
    }

    /// The context items this agent may read, as resources. Anything else
    /// (the user's own socket, capd unreachable) lists nothing.
    fn list_resources(&mut self) -> Value {
        let items = self
            .capd("context.list", json!({}), &[])
            .map(|r| r["items"].as_array().cloned().unwrap_or_default())
            .unwrap_or_default();
        json!({ "resources": items.iter().map(resource).collect::<Vec<_>>() })
    }

    fn read_resource(&mut self, params: &Value) -> Result<Value, (i64, String)> {
        let uri = params.get("uri").and_then(Value::as_str).unwrap_or("");
        let not_found = || (RESOURCE_NOT_FOUND, format!("no such resource: {uri}"));
        let id = uri
            .strip_prefix(CONTEXT_URI)
            .filter(|id| !id.is_empty() && id.len() <= 64)
            .ok_or_else(not_found)?;
        let item = match self.capd("context.read", json!({ "id": id }), &[]) {
            Ok(r) => r["item"].clone(),
            Err(e) if e.code == rpc::INTERNAL => return Err((rpc::INTERNAL, e.message)),
            Err(_) => return Err(not_found()),
        };
        Ok(json!({ "contents": [{
            "uri": uri, "mimeType": "application/json", "text": item.to_string(),
        }] }))
    }

    fn propose(&mut self, params: &Value) -> Value {
        let args = params
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));
        match self.capd("context.propose", args, &[]) {
            Ok(r) => json!({
                "content": [{ "type": "text", "text": format!(
                    "Stored as {}{}, marked as your inference.", CONTEXT_URI,
                    r["id"].as_str().unwrap_or("")) }],
                "structuredContent": r, "isError": false,
            }),
            Err(e) => tool_error(&refusal(&e)),
        }
    }

    fn list_tools(&mut self) -> Result<Value, (i64, String)> {
        Ok(json!({ "tools": self.refresh()? }))
    }

    fn call_tool(&mut self, params: &Value) -> Result<Value, (i64, String)> {
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        if name == PROPOSE {
            return Ok(self.propose(params));
        }
        if let Some((_, method)) = ASK_TOOLS.iter().find(|(n, _)| *n == name) {
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            return Ok(match self.capd(method, args, &[]) {
                Ok(answer) => {
                    let text = match (answer["decision"].as_str(), answer["id"].as_u64()) {
                        (Some("pending"), Some(id)) => format!(
                            "Request {id} is waiting for the user. They can run `wx allow {id}` or `wx deny {id}` in their own terminal."
                        ),
                        (Some("allow"), _) => "The user said yes.".to_owned(),
                        _ => "The user said no.".to_owned(),
                    };
                    json!({ "content": [{ "type": "text", "text": text }],
                            "structuredContent": answer, "isError": false })
                }
                Err(e) => tool_error(&refusal(&e)),
            });
        }
        if !self.tools.contains_key(&name) {
            self.refresh()?;
        }
        let tool = self
            .tools
            .get(&name)
            .ok_or_else(|| (rpc::INVALID_PARAMS, format!("unknown tool {name}")))?;
        let capability = tool.capability.clone();
        let mut input = match params.get("arguments") {
            None => Map::new(),
            Some(Value::Object(args)) => args.clone(),
            Some(_) => return Err((rpc::INVALID_PARAMS, "arguments must be an object".into())),
        };

        // Open file handles from paths, with this process's (the agent's) own rights.
        let mut files = Vec::new();
        let props = tool.input_schema["properties"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        for (key, schema) in &props {
            if schema.get("x-handle").is_none() {
                continue;
            }
            let Some(path) = input.get(key).and_then(Value::as_str).map(str::to_owned) else {
                continue;
            };
            match File::open(expand(&path)) {
                Ok(f) => files.push(f),
                Err(e) => return Ok(tool_error(&format!("Can't open {path}: {e}"))),
            }
            input.insert(key.clone(), json!({ "$handle": files.len() - 1 }));
        }

        let handles: Vec<_> = files.iter().map(AsFd::as_fd).collect();
        let call = json!({ "capability": capability, "input": input });
        Ok(match self.capd("capabilities.call", call, &handles) {
            Ok(result) => {
                let output = result["output"].clone();
                json!({
                    "content": [{ "type": "text", "text": output.to_string() }],
                    "structuredContent": output,
                    "isError": false,
                    // Where the result came from, and whether it carries outside content.
                    "_meta": { "wixzel.os/provenance": result["provenance"] },
                })
            }
            Err(e) => tool_error(&refusal(&e)),
        })
    }
}

/// A plain-words account of why a call didn't happen, for the agent to relay.
fn refusal(e: &rpc::Error) -> String {
    match e.code {
        rpc::NOT_PERMITTED => format!(
            "Not permitted: {}. This is the user's setting; ask them if you need it.",
            e.message
        ),
        rpc::INVALID_PARAMS => format!("Invalid input: {}", e.message),
        rpc::PROVIDER_FAILED => match e.data.as_ref().and_then(|d| d["code"].as_str()) {
            Some(code) => format!("Failed ({code}): {}", e.message),
            None => format!("Failed: {}", e.message),
        },
        _ => format!("Error: {}", e.message),
    }
}

fn tool_error(text: &str) -> Value {
    json!({ "content": [{ "type": "text", "text": text }], "isError": true })
}

fn error_reply(id: &Value, code: i64, message: &str) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }).to_string()
}

fn expand(path: &str) -> PathBuf {
    match (path.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => Path::new(&home).join(rest),
        _ => PathBuf::from(path),
    }
}

fn initialize(params: &Value) -> Value {
    let asked = params
        .get("protocolVersion")
        .and_then(Value::as_str)
        .unwrap_or("");
    let version = PROTOCOL_VERSIONS
        .iter()
        .find(|v| **v == asked)
        .unwrap_or(&PROTOCOL_VERSIONS[0]);
    json!({
        "protocolVersion": version,
        "capabilities": {
            "tools": { "listChanged": false },
            "resources": { "listChanged": false, "subscribe": false },
        },
        "serverInfo": { "name": "wixzel-os", "title": "Wixzel OS", "version": capd::VERSION },
        "instructions": INSTRUCTIONS,
    })
}

/// A capability described as an MCP tool.
fn describe(name: &str, c: &Value) -> Value {
    let class = c["effect_class"].as_str().unwrap_or("");
    let mut tool = json!({
        "name": name,
        "title": c["name"],
        "description": c["description"],
        "inputSchema": mcp_schema(&c["input_schema"]),
        "annotations": {
            "readOnlyHint": class == "read",
            "destructiveHint": false,
            "openWorldHint": false,
        },
    });
    if c["output_schema"]["type"] == "object" {
        tool["outputSchema"] = mcp_schema(&c["output_schema"]);
    }
    tool
}

/// `capd`'s schema subset, rewritten in plain JSON Schema for MCP clients.
pub fn mcp_schema(schema: &Value) -> Value {
    let Some(s) = schema.as_object() else {
        return schema.clone();
    };
    if s.contains_key("x-handle") {
        let mut description = s
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        if !description.is_empty() {
            description.push(' ');
        }
        description.push_str("A file path; it's opened with your own permissions.");
        return json!({ "type": "string", "description": description });
    }
    let mut out = Map::new();
    for (key, value) in s {
        match key.as_str() {
            "x-filename" => {
                out.insert("pattern".into(), json!("^[^/]+$"));
            }
            // Only a hint for the client: capd checks the id itself.
            "x-format" if value == "desktop-id" => {
                out.insert(
                    "pattern".into(),
                    json!("^[A-Za-z0-9_][A-Za-z0-9._-]*\\.desktop$"),
                );
            }
            k if k.starts_with("x-") => {}
            "properties" => {
                let props = value
                    .as_object()
                    .map(|p| p.iter().map(|(n, v)| (n.clone(), mcp_schema(v))).collect())
                    .unwrap_or_default();
                out.insert(key.clone(), Value::Object(props));
            }
            "items" => {
                out.insert(key.clone(), mcp_schema(value));
            }
            _ => {
                out.insert(key.clone(), value.clone());
            }
        }
    }
    if out.get("type") == Some(&json!("object")) {
        out.insert("additionalProperties".into(), json!(false));
    }
    Value::Object(out)
}

/// Serves MCP on `input`/`output` until the client closes `input`.
pub fn serve(socket: PathBuf, input: impl BufRead, mut output: impl Write) -> io::Result<()> {
    let mut bridge = Bridge::new(socket);
    for line in input.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        if let Some(reply) = bridge.handle_line(&line) {
            writeln!(output, "{reply}")?;
            output.flush()?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn negotiates_protocol_versions() {
        assert_eq!(
            initialize(&json!({ "protocolVersion": "2025-06-18" }))["protocolVersion"],
            "2025-06-18"
        );
        assert_eq!(
            initialize(&json!({ "protocolVersion": "1999-01-01" }))["protocolVersion"],
            PROTOCOL_VERSIONS[0]
        );
    }

    #[test]
    fn schemas_become_plain_json_schema() {
        let s = mcp_schema(&json!({
            "type": "object",
            "properties": {
                "file": { "x-handle": "file:read", "description": "The file." },
                "name": { "type": "string", "x-filename": true }
            },
            "required": ["file", "name"]
        }));
        assert_eq!(s["properties"]["file"]["type"], "string");
        assert!(
            s["properties"]["file"]["description"]
                .as_str()
                .unwrap()
                .starts_with("The file. A file path")
        );
        assert_eq!(s["properties"]["name"]["pattern"], "^[^/]+$");
        assert!(s["properties"]["name"].get("x-filename").is_none());
        assert_eq!(s["additionalProperties"], false);
    }

    #[test]
    fn desktop_ids_become_a_pattern() {
        let s = mcp_schema(&json!({
            "type": "string", "x-format": "desktop-id", "maxLength": 255
        }));
        assert_eq!(s["pattern"], "^[A-Za-z0-9_][A-Za-z0-9._-]*\\.desktop$");
        assert!(s.get("x-format").is_none());
        assert_eq!(s["maxLength"], 255);
    }

    #[test]
    fn tool_names_suit_strict_clients() {
        assert_eq!(tool_name("os.fs.metadata.read"), "os_fs_metadata_read");
    }

    #[test]
    fn notifications_get_no_reply() {
        let mut b = Bridge::new(PathBuf::from("/nonexistent"));
        assert!(
            b.handle_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
                .is_none()
        );
    }

    #[test]
    fn missing_broker_is_reported_not_fatal() {
        let mut b = Bridge::new(PathBuf::from("/nonexistent/capd.sock"));
        let reply = b
            .handle_line(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#)
            .unwrap();
        assert!(reply.contains("broker isn't running"), "{reply}");
    }
}
