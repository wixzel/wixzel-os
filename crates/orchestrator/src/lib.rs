//! Orchestrator v0 (docs/milestones/m2-orchestrator.md): our own agent,
//! untrusted and without grants. It picks a few tools, asks the model for a
//! plan constrained to a JSON schema, checks the answer, and hands the plan
//! to `capd`, which decides, asks the user when it must, and runs it.

use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use capd::client::Client;
use capd::rpc;
use serde_json::{Value, json};

/// Most tools offered to the model for one request.
pub const MAX_TOOLS: usize = 6;
/// Most steps the model may propose (capd's own limit).
pub const MAX_STEPS: usize = capd::plan::MAX_STEPS;
/// Largest answer read from the model service.
const MAX_ANSWER: u64 = 1024 * 1024;
/// How long a plan waits for the user's approval.
const APPROVAL_WAIT: Duration = Duration::from_secs(300);

pub struct Options {
    pub capd: PathBuf,
    pub models: PathBuf,
    pub model: String,
}

/// What the user asked, through to what happened.
#[derive(Debug)]
pub struct Outcome {
    pub plan: Value,
    pub results: Value,
}

/// Words of three letters or more, lowercased.
fn words(text: &str) -> BTreeSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() >= 3)
        .map(str::to_lowercase)
        .collect()
}

/// Up to `max` capabilities, ranked by how many of the request's words
/// appear in their id, name and description; ties keep `capd`'s order.
/// Ones sharing no word are left out, unless none share any.
pub fn choose_tools(request: &str, capabilities: &[Value], max: usize) -> Vec<Value> {
    let asked = words(request);
    let mut scored: Vec<(usize, usize, &Value)> = capabilities
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let text = format!(
                "{} {} {}",
                c["id"].as_str().unwrap_or("").replace(['.', '_'], " "),
                c["name"].as_str().unwrap_or(""),
                c["description"].as_str().unwrap_or("")
            );
            (asked.intersection(&words(&text)).count(), i, c)
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let any = scored.first().is_some_and(|s| s.0 > 0);
    scored
        .into_iter()
        .filter(|s| !any || s.0 > 0)
        .take(max)
        .map(|s| s.2.clone())
        .collect()
}

/// The JSON schema the model's answer is held to: a list of steps, each one
/// of `tools` with that tool's own input schema.
pub fn plan_schema(tools: &[Value]) -> Value {
    let choices: Vec<Value> = tools
        .iter()
        .map(|t| {
            json!({
                "type": "object",
                "properties": {
                    "capability": { "type": "string", "enum": [t["id"]] },
                    "input": os_mcp::mcp_schema(&t["input_schema"]),
                },
                "required": ["capability", "input"],
                "additionalProperties": false,
            })
        })
        .collect();
    json!({
        "type": "object",
        "properties": {
            "steps": { "type": "array", "minItems": 1, "maxItems": MAX_STEPS,
                       "items": { "anyOf": choices } }
        },
        "required": ["steps"],
        "additionalProperties": false,
    })
}

/// The model's answer as plan steps, refused unless it's JSON in the plan's
/// shape that uses only the tools it was offered. `capd` checks again.
pub fn parse_plan(content: &str, tools: &[Value]) -> Result<Vec<Value>, String> {
    let offered: BTreeSet<&str> = tools.iter().filter_map(|t| t["id"].as_str()).collect();
    let v: Value = serde_json::from_str(content.trim()).map_err(|_| "it isn't JSON")?;
    let o = v
        .as_object()
        .filter(|o| o.len() == 1)
        .ok_or("it isn't {\"steps\": [...]}")?;
    let steps = o
        .get("steps")
        .and_then(Value::as_array)
        .ok_or("it has no list of steps")?;
    if steps.is_empty() || steps.len() > MAX_STEPS {
        return Err(format!("a plan has 1 to {MAX_STEPS} steps"));
    }
    for (n, s) in steps.iter().enumerate() {
        let ok_shape = s
            .as_object()
            .is_some_and(|o| o.len() == 2 && o.contains_key("input"));
        let id = s["capability"].as_str().unwrap_or("");
        if !ok_shape || !s["input"].is_object() {
            return Err(format!("step {n} isn't {{capability, input}}"));
        }
        if !offered.contains(id) {
            return Err(format!("step {n} uses a tool it wasn't offered"));
        }
    }
    Ok(steps.clone())
}

fn system_prompt(tools: &[Value]) -> String {
    let mut text = String::from(
        "You turn the user's request into a plan: a JSON object {\"steps\": [...]}, where each \
         step is {\"capability\": ID, \"input\": {...}} using only these tools. Use as few steps \
         as the request needs. Answer with the JSON only.\n\nTools:\n",
    );
    for t in tools {
        text.push_str(&format!(
            "- {}: {}\n  input: {}\n",
            t["id"].as_str().unwrap_or(""),
            t["description"].as_str().unwrap_or(""),
            os_mcp::mcp_schema(&t["input_schema"])
        ));
    }
    text
}

/// One HTTP request over a Unix socket; the answer's status and body.
fn http(socket: &Path, method: &str, path: &str, body: &Value) -> Result<(u16, Value), String> {
    let mut s = UnixStream::connect(socket)
        .map_err(|e| format!("can't reach the model service at {}: {e}", socket.display()))?;
    s.set_read_timeout(Some(Duration::from_secs(600)))
        .map_err(|e| e.to_string())?;
    let body = body.to_string();
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    s.write_all(head.as_bytes())
        .and_then(|()| s.write_all(body.as_bytes()))
        .map_err(|e| format!("the model service: {e}"))?;
    let mut answer = Vec::new();
    s.take(MAX_ANSWER)
        .read_to_end(&mut answer)
        .map_err(|e| format!("the model service: {e}"))?;
    let text = String::from_utf8_lossy(&answer);
    let (head, body) = text
        .split_once("\r\n\r\n")
        .ok_or("the model service sent no HTTP answer")?;
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or("the model service sent no HTTP status")?;
    let value = serde_json::from_str(body).unwrap_or(Value::Null);
    Ok((status, value))
}

/// Asks the model for a plan; its answer's text.
pub fn ask_model(
    socket: &Path,
    model: &str,
    request: &str,
    tools: &[Value],
) -> Result<String, String> {
    let body = json!({
        "model": model,
        "messages": [
            { "role": "system", "content": system_prompt(tools) },
            { "role": "user", "content": request },
        ],
        "temperature": 0,
        "response_format": { "type": "json_schema",
            "json_schema": { "name": "plan", "strict": true, "schema": plan_schema(tools) } },
    });
    let (status, answer) = http(socket, "POST", "/v1/chat/completions", &body)?;
    if status != 200 {
        let why = answer["error"]["message"]
            .as_str()
            .unwrap_or("no reason given");
        return Err(format!("the model service refused ({status}): {why}"));
    }
    answer["choices"][0]["message"]["content"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| "the model service's answer had no text".into())
}

/// The request, planned, run by `capd`, waiting for the user's approval when
/// the plan needs it. `waiting` is told the request number once.
pub fn orchestrate(
    o: &Options,
    request: &str,
    mut waiting: impl FnMut(u64),
) -> Result<Outcome, String> {
    let mut capd = Client::connect(&o.capd)
        .map_err(|e| format!("can't reach capd at {}: {e}", o.capd.display()))?;
    let list = capd
        .request("capabilities.list", json!({}), &[])
        .map_err(|e| format!("capd: {}", e.message))?;
    let all = list["capabilities"].as_array().cloned().unwrap_or_default();
    if all.is_empty() {
        return Err("no tools are available to plans".into());
    }
    let tools = choose_tools(request, &all, MAX_TOOLS);
    let content = ask_model(&o.models, &o.model, request, &tools)?;
    let steps = parse_plan(&content, &tools)
        .map_err(|e| format!("the model's answer wasn't a usable plan ({e}); nothing was run"))?;
    let plan = capd
        .request("plan.submit", json!({ "steps": steps }), &[])
        .map_err(|e| format!("capd refused the plan: {}; nothing was run", e.message))?;
    let deadline = Instant::now() + APPROVAL_WAIT;
    let mut told = false;
    loop {
        match capd.request(
            "plan.run",
            json!({ "plan": plan["plan"], "wait_ms": 1000 }),
            &[],
        ) {
            Ok(results) => return Ok(Outcome { plan, results }),
            Err(e) => {
                let request = e.data.as_ref().and_then(|d| d["request"].as_u64());
                match request {
                    Some(n) if e.code == rpc::NOT_PERMITTED && Instant::now() < deadline => {
                        if !told {
                            waiting(n);
                            told = true;
                        }
                        std::thread::sleep(Duration::from_millis(200));
                    }
                    _ => return Err(format!("the plan didn't run: {}", e.message)),
                }
            }
        }
    }
}

/// What happened, in plain words, one line per step.
pub fn describe(results: &Value) -> String {
    let mut lines = Vec::new();
    let list = results["results"].as_array().cloned().unwrap_or_default();
    for r in &list {
        let cap = r["capability"].as_str().unwrap_or("?");
        if r["ok"] == true {
            lines.push(format!("Done: {cap}"));
        } else {
            let why = r["error"].as_str().unwrap_or("it failed");
            lines.push(format!("Failed: {cap}: {why}"));
        }
    }
    let of = results["of"].as_u64().unwrap_or(0);
    let skipped = of.saturating_sub(list.len() as u64);
    if skipped > 0 {
        lines.push(format!("{skipped} of {of} steps didn't run."));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cap(id: &str, description: &str) -> Value {
        json!({ "id": id, "name": id, "description": description,
                "input_schema": { "type": "object", "properties": {
                    "name": { "type": "string", "x-filename": true } }, "required": ["name"] } })
    }

    #[test]
    fn picks_tools_that_share_the_requests_words() {
        let caps = [
            cap("os.system.info", "Battery and memory"),
            cap("fs.create_directory", "Creates one folder on the desktop"),
            cap("fs.read_text", "Reads a text file"),
        ];
        let chosen = choose_tools("create a folder on the desktop", &caps, 2);
        assert_eq!(chosen[0]["id"], "fs.create_directory");
        assert_eq!(chosen.len(), 1, "tools sharing no word are left out");
        assert_eq!(choose_tools("zzz", &caps, 2).len(), 2);
    }

    #[test]
    fn the_schema_offers_only_the_chosen_tools() {
        let s = plan_schema(&[cap("fs.create_directory", "")]);
        let items = &s["properties"]["steps"]["items"]["anyOf"];
        assert_eq!(items.as_array().unwrap().len(), 1);
        assert_eq!(
            items[0]["properties"]["capability"]["enum"],
            json!(["fs.create_directory"])
        );
        assert_eq!(
            items[0]["properties"]["input"]["properties"]["name"]["pattern"],
            "^[^/]+$"
        );
    }

    #[test]
    fn only_plans_with_offered_tools_are_accepted() {
        let tools = [cap("fs.create_directory", "")];
        let ok = r#"{"steps":[{"capability":"fs.create_directory","input":{"name":"A"}}]}"#;
        assert_eq!(parse_plan(ok, &tools).unwrap().len(), 1);
        for bad in [
            "sure! here's a plan",
            "[]",
            r#"{"steps":[]}"#,
            r#"{"steps":[{"capability":"fs.delete","input":{"name":"A"}}]}"#,
            r#"{"steps":[{"capability":"fs.create_directory","input":"rm"}]}"#,
            r#"{"steps":[{"capability":"fs.create_directory","input":{},"x":1}]}"#,
            r#"{"steps":[{"capability":"fs.create_directory","input":{}}],"approved":true}"#,
        ] {
            assert!(parse_plan(bad, &tools).is_err(), "{bad}");
        }
    }
}
