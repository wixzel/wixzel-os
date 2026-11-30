//! Orchestrator v0 (docs/milestones/m2-orchestrator.md): our own agent,
//! untrusted and without grants. It gets to a plan the quickest way that
//! gives a confident one (ADR-0023): a direct command, a decision model's
//! choice, or an LLM's plan constrained to a JSON schema. It checks the
//! answer and hands the plan to `capd`, which decides, asks the user when it
//! must, and runs it. When no tool fits, it may offer one shell command
//! instead (ADR-0025), which it never runs: the shell shows it with its own
//! risk label and the user runs it in the Terminal.

pub mod decide;
pub mod direct;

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
    /// How the plan was made: "direct", "decide" or "plan".
    pub how: &'static str,
    /// The capabilities `capd` offered, for their names.
    pub tools: Vec<Value>,
}

/// A plan as steps, and how it was made.
#[derive(Debug, Clone, PartialEq)]
pub struct Proposal {
    pub how: &'static str,
    pub steps: Vec<Value>,
}

/// A shell command offered when no plan fits (ADR-0025). The orchestrator
/// only proposes it: the shell labels its risk itself and runs it only when
/// the user says so, in the Terminal.
#[derive(Debug, Clone, PartialEq)]
pub struct Command {
    pub command: String,
    /// One plain sentence: what it does.
    pub explanation: String,
}

/// Longest command offered.
pub const MAX_COMMAND: usize = 1000;
/// Longest explanation offered.
pub const MAX_EXPLANATION: usize = 200;

/// What a request came to: a plan that `capd` ran, or a command to show.
#[derive(Debug)]
pub enum Answer {
    Ran(Outcome),
    Command(Command),
}

/// A plan, or why there's none that can run.
enum Planned {
    Plan(Proposal),
    None(String),
}

const NO_TOOL: &str = "None of the tools can do that. Nothing was run.";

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

/// A `$step` value: a later step's input taken from an earlier step's
/// output (docs/milestones/m2-orchestrator.md). `capd` checks that it points
/// back, at a string.
fn reference_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "$step": { "type": "integer", "minimum": 0, "maximum": MAX_STEPS - 1 },
            "path": { "type": "string", "pattern": "^/", "maxLength": 256 },
        },
        "required": ["$step", "path"],
        "additionalProperties": false,
    })
}

/// An `$item` value: a text field of the element a repeated step acts on.
fn item_schema() -> Value {
    json!({
        "type": "object",
        "properties": { "$item": { "type": "string", "pattern": "^(/.*)?$", "maxLength": 256 } },
        "required": ["$item"],
        "additionalProperties": false,
    })
}

/// A `$concat` value: literal text and references joined into one string.
fn concat_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "$concat": { "type": "array", "minItems": 1, "maxItems": capd::plan::MAX_PARTS,
                         "items": { "anyOf": [{ "type": "string" }, reference_schema(), item_schema()] } },
        },
        "required": ["$concat"],
        "additionalProperties": false,
    })
}

/// A step's optional `for_each`: repeat it for each element of an earlier
/// step's list, keeping the elements that pass every condition.
fn for_each_schema() -> Value {
    let condition = |test: &str| {
        json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "pattern": "^(/.*)?$", "maxLength": 256 },
                test: { "type": "string", "maxLength": 100 },
            },
            "required": ["path", test],
            "additionalProperties": false,
        })
    };
    json!({
        "type": "object",
        "properties": {
            "$step": { "type": "integer", "minimum": 0, "maximum": MAX_STEPS - 1 },
            "path": { "type": "string", "pattern": "^/", "maxLength": 256 },
            "where": { "type": "array", "maxItems": capd::plan::MAX_WHERE,
                       "items": { "anyOf": [condition("equals"), condition("ends_with"),
                                            condition("contains")] } },
        },
        "required": ["$step", "path"],
        "additionalProperties": false,
    })
}

/// `schema` with every free string (one that isn't an `enum`) also taking a
/// `$step`, `$concat` or `$item` value.
fn with_references(schema: &Value) -> Value {
    let Some(s) = schema.as_object() else {
        return schema.clone();
    };
    match s.get("type").and_then(Value::as_str) {
        Some("string") if !s.contains_key("enum") => {
            json!({ "anyOf": [schema, reference_schema(), concat_schema(), item_schema()] })
        }
        Some("object") => {
            let mut out = s.clone();
            if let Some(props) = s.get("properties").and_then(Value::as_object) {
                let props = props
                    .iter()
                    .map(|(k, v)| (k.clone(), with_references(v)))
                    .collect();
                out.insert("properties".into(), Value::Object(props));
            }
            Value::Object(out)
        }
        Some("array") => {
            let mut out = s.clone();
            if let Some(items) = s.get("items") {
                out.insert("items".into(), with_references(items));
            }
            Value::Object(out)
        }
        _ => schema.clone(),
    }
}

/// The JSON schema the model's answer is held to: a list of steps, each one
/// of `tools` with that tool's own input schema, whose free strings may also
/// be `$step`, `$concat` or `$item` values, and may repeat with `for_each`.
pub fn plan_schema(tools: &[Value]) -> Value {
    let choices: Vec<Value> = tools
        .iter()
        .map(|t| {
            json!({
                "type": "object",
                "properties": {
                    "capability": { "type": "string", "enum": [t["id"]] },
                    "input": with_references(&os_mcp::mcp_schema(&t["input_schema"])),
                    "for_each": for_each_schema(),
                },
                "required": ["capability", "input"],
                "additionalProperties": false,
            })
        })
        .collect();
    json!({
        "type": "object",
        "properties": {
            "steps": { "type": "array", "maxItems": MAX_STEPS,
                       "items": { "anyOf": choices } }
        },
        "required": ["steps"],
        "additionalProperties": false,
    })
}

/// Whether the model's answer is `{"steps": []}`: none of its tools fit.
pub fn no_tool_fits(content: &str) -> bool {
    serde_json::from_str::<Value>(unfenced(content)).is_ok_and(|v| v == json!({ "steps": [] }))
}

/// The model's answer as plan steps, refused unless it's JSON in the plan's
/// shape that uses only the tools it was offered. `capd` checks again.
pub fn parse_plan(content: &str, tools: &[Value]) -> Result<Vec<Value>, String> {
    let offered: BTreeSet<&str> = tools.iter().filter_map(|t| t["id"].as_str()).collect();
    let v: Value = serde_json::from_str(unfenced(content)).map_err(|_| "it isn't JSON")?;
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
        let ok_shape = s.as_object().is_some_and(|o| {
            o.contains_key("capability")
                && o.contains_key("input")
                && o.keys()
                    .all(|k| k == "capability" || k == "input" || k == "for_each")
                && o.get("for_each").is_none_or(Value::is_object)
        });
        let id = s["capability"].as_str().unwrap_or("");
        if !ok_shape || !s["input"].is_object() {
            return Err(format!("step {n} isn't {{capability, input, for_each?}}"));
        }
        if !offered.contains(id) {
            return Err(format!("step {n} uses a tool it wasn't offered"));
        }
    }
    Ok(steps.clone())
}

/// The text inside a ```json fence, which models asked for plain JSON
/// sometimes add.
fn unfenced(content: &str) -> &str {
    let t = content.trim();
    t.strip_prefix("```")
        .and_then(|r| r.strip_suffix("```"))
        .map(|r| r.strip_prefix("json").unwrap_or(r).trim())
        .unwrap_or(t)
}

/// The fields of an output schema, as JSON pointers: its text fields (what
/// a `$step` value may name) and its lists, each with its elements' text
/// fields (what `for_each` and `$item` may name). Lists inside lists aren't
/// offered.
fn output_paths(
    schema: &Value,
    at: &str,
    strings: &mut Vec<String>,
    lists: &mut Vec<(String, Vec<String>)>,
) {
    match schema.get("type").and_then(Value::as_str) {
        Some("string") => strings.push(at.to_owned()),
        Some("object") => {
            for (k, v) in schema["properties"].as_object().into_iter().flatten() {
                output_paths(v, &format!("{at}/{k}"), strings, lists);
            }
        }
        Some("array") => {
            let mut fields = Vec::new();
            output_paths(&schema["items"], "", &mut fields, &mut Vec::new());
            lists.push((at.to_owned(), fields));
        }
        _ => {}
    }
}

/// What the model is told: the plan's shape, how one step feeds the next,
/// a few plain rules, and each tool with its input and output.
pub fn system_prompt(tools: &[Value]) -> String {
    let mut text = String::from(
        "You turn the user's request into a plan: a JSON object {\"steps\": [...]}, where each \
         step is {\"capability\": ID, \"input\": {...}} using only these tools. Steps run in \
         order. Use as few steps as the request needs. Answer with the JSON only.\n\n\
         To use what an earlier step returns, put {\"$step\": N, \"path\": \"/field\"} where a \
         text value goes: N is the earlier step's number, counting from 0, and the path names \
         one of its text fields listed below. For example, to save the system information in \
         a file: step 0 is os.system.info with {}, and step 1's text is \
         {\"$step\": 0, \"path\": \"/summary\"}.\n\n\
         To put your own words around a step's output, join them with \
         {\"$concat\": [\"text\", {\"$step\": N, \"path\": \"/field\"}, \"more text\"]}. For \
         example, a file with the system information under a title line has the text \
         {\"$concat\": [\"System information\\n\\n\", {\"$step\": 0, \"path\": \"/summary\"}]}.\n\n\
         To do something to every item in a list an earlier step returns, give the step \
         \"for_each\": {\"$step\": N, \"path\": \"/list\", \"where\": [...]}, and use \
         {\"$item\": \"/field\"} for the item's text fields (or {\"$item\": \"\"} when the item \
         is itself text). Each \"where\" condition is {\"path\": \"/field\", \"equals\" or \
         \"ends_with\" or \"contains\": \"text\"}, ignoring case, and keeps only the items it \
         holds for. A step repeats at most 50 times. For example, to move every PDF on the \
         desktop into a folder called PDFs: step 0 is fs.list_directory with \
         {\"location\": \"desktop\"}; step 1 is fs.create_directory with \
         {\"location\": \"desktop\", \"name\": \"PDFs\"}; step 2 is fs.rename with \
         \"for_each\": {\"$step\": 0, \"path\": \"/entries\", \"where\": [{\"path\": \"/kind\", \
         \"equals\": \"file\"}, {\"path\": \"/name\", \"ends_with\": \".pdf\"}]} and input \
         {\"location\": \"desktop\", \"from\": {\"$item\": \"/name\"}, \"to\": \
         {\"$item\": \"/name\"}, \"to_folder\": \"PDFs\"}.\n\n\
         Rules:\n\
         - Never make up content, placeholders or examples. When a tool can supply it, run that \
         tool first and refer to its output.\n\
         - A folder inside a location (\"the sample folder on the desktop\") goes in the \
         folder field, written exactly as the user or an earlier step named it; the file's own \
         name goes in the name field.\n\
         - A new text file's name ends in .txt unless the user named another ending.\n\
         - To delete a folder, or anything the user may want back, use fs.trash when it's \
         offered; it moves it to the Trash.\n\
         - For \"every\" or \"all\" of something, list or search first, then repeat one step \
         with for_each; never write out the items yourself.\n\
         - If none of these tools can do what's asked, answer {\"steps\": []}. Never use a tool \
         for something it doesn't do.\n\n\
         Tools:\n",
    );
    for t in tools {
        text.push_str(&format!(
            "- {}: {}\n  input: {}\n",
            t["id"].as_str().unwrap_or(""),
            t["description"].as_str().unwrap_or(""),
            os_mcp::mcp_schema(&t["input_schema"])
        ));
        let (mut strings, mut lists) = (Vec::new(), Vec::new());
        output_paths(&t["output_schema"], "", &mut strings, &mut lists);
        if !strings.is_empty() {
            text.push_str(&format!(
                "  text fields it returns: {}\n",
                strings.join(", ")
            ));
        }
        for (list, fields) in &lists {
            let each = match fields.as_slice() {
                [] => "items that aren't text".to_owned(),
                [only] if only.is_empty() => "each item is text".to_owned(),
                _ => format!("each item's text fields: {}", fields.join(", ")),
            };
            text.push_str(&format!("  list it returns: {list} ({each})\n"));
        }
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

/// Why the model service refused, in plain words: a backend's own error
/// message when it sent one in JSON, never the JSON itself (R2.56).
pub fn plain_refusal(status: u16, why: &str) -> String {
    let inner = why
        .find('{')
        .and_then(|i| serde_json::from_str::<Value>(&why[i..]).ok())
        .and_then(|v| {
            let e = &v["error"];
            e["message"]
                .as_str()
                .or(e.as_str())
                .or(v["message"].as_str())
                .map(str::to_owned)
        })
        .or_else(|| {
            // A long answer is cut short and no longer parses: its message.
            let at = why.find("\"message\":\"")? + "\"message\":\"".len();
            let rest = &why[at..];
            Some(rest[..rest.find('"').unwrap_or(rest.len())].to_owned())
        })
        .filter(|m| !m.is_empty());
    let lead = why
        .find('{')
        .map_or(why, |i| why[..i].trim_end_matches([' ', ':']));
    match inner {
        Some(m) if !lead.is_empty() => format!("The AI model refused the request ({lead}): {m}"),
        Some(m) => format!("The AI model refused the request: {m}"),
        None if why.is_empty() => format!("The AI model refused the request ({status})."),
        None => format!("The AI model refused the request: {why}"),
    }
}

/// Whether a refusal looks like the provider turning down the plan's JSON
/// schema (Anthropic through OpenRouter: "Simplify your tool schemas"), so
/// asking again for plain JSON may work.
fn schema_refused(status: u16, why: &str) -> bool {
    let w = why.to_lowercase();
    status != 429
        && w.contains("400")
        && ["schema", "json_schema", "response_format", "strict"]
            .iter()
            .any(|k| w.contains(k))
}

/// Asks the model for a plan; its answer's text. A cloud provider that
/// refuses the plan's schema is asked once more for plain JSON; the answer
/// is checked the same either way.
pub fn ask_model(
    socket: &Path,
    model: &str,
    request: &str,
    tools: &[Value],
) -> Result<String, String> {
    chat(
        socket,
        model,
        &system_prompt(tools),
        request,
        "plan",
        plan_schema(tools),
    )
}

/// What the model is told when it may offer a command (ADR-0025).
pub const COMMAND_PROMPT: &str = "None of the system's tools can do what the user asked. You may \
suggest one shell command instead, which the user will read and then run themselves in a \
terminal: Fedora Linux on a Raspberry Pi 5, POSIX sh, run from their home folder with their own \
rights. Answer with JSON only: {\"command\": \"...\", \"explanation\": \"...\"}.\n\n\
Rules:\n\
- The command is one line. Prefer commands that only look at things.\n\
- Never use sudo, never delete anything (no rm), and never send data to another computer.\n\
- Write paths with ~, not $HOME.\n\
- The explanation is one short, plain sentence saying what the command does.\n\
- If no command would do it safely, answer {\"command\": \"\", \"explanation\": \"\"}.";

/// The JSON schema a command answer is held to.
pub fn command_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "command": { "type": "string", "maxLength": MAX_COMMAND },
            "explanation": { "type": "string", "maxLength": MAX_EXPLANATION },
        },
        "required": ["command", "explanation"],
        "additionalProperties": false,
    })
}

/// Asks the model for a command to offer; its answer's text.
pub fn ask_command(socket: &Path, model: &str, request: &str) -> Result<String, String> {
    chat(
        socket,
        model,
        COMMAND_PROMPT,
        request,
        "command",
        command_schema(),
    )
}

/// The model's command, refused unless it's one line of plain text in the
/// answer's shape. `None` when the model offered none. Its risk isn't the
/// orchestrator's to judge: the shell checks it.
pub fn parse_command(content: &str) -> Result<Option<Command>, String> {
    let v: Value = serde_json::from_str(unfenced(content)).map_err(|_| "it isn't JSON")?;
    let o = v
        .as_object()
        .filter(|o| o.keys().all(|k| k == "command" || k == "explanation"))
        .ok_or("it isn't {\"command\", \"explanation\"}")?;
    let command = o
        .get("command")
        .and_then(Value::as_str)
        .ok_or("it has no command")?
        .trim();
    let explanation = o
        .get("explanation")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if command.is_empty() {
        return Ok(None);
    }
    if command.chars().count() > MAX_COMMAND {
        return Err(format!(
            "the command is longer than {MAX_COMMAND} characters"
        ));
    }
    if command.chars().any(char::is_control) {
        return Err("the command isn't one line of plain text".into());
    }
    if explanation.chars().any(char::is_control) || explanation.chars().count() > MAX_EXPLANATION {
        return Err("the explanation isn't one short line".into());
    }
    Ok(Some(Command {
        command: command.to_owned(),
        explanation: explanation.to_owned(),
    }))
}

/// One chat request held to `schema`; the answer's text. A cloud provider
/// that refuses the schema is asked once more for plain JSON.
fn chat(
    socket: &Path,
    model: &str,
    system: &str,
    request: &str,
    name: &str,
    schema: Value,
) -> Result<String, String> {
    let mut body = json!({
        "model": model,
        "messages": [
            { "role": "system", "content": system },
            { "role": "user", "content": request },
        ],
        "temperature": 0,
        "response_format": { "type": "json_schema",
            "json_schema": { "name": name, "strict": true, "schema": schema } },
    });
    let (mut status, mut answer) = http(socket, "POST", "/v1/chat/completions", &body)?;
    let why = |answer: &Value| answer["error"]["message"].as_str().unwrap_or("").to_owned();
    if status != 200 && schema_refused(status, &why(&answer)) {
        body["response_format"] = json!({ "type": "json_object" });
        (status, answer) = http(socket, "POST", "/v1/chat/completions", &body)?;
    }
    if status != 200 {
        return Err(plain_refusal(status, &why(&answer)));
    }
    answer["choices"][0]["message"]["content"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| "The AI model sent no answer.".into())
}

/// Asks the model service's decision model; the answers, or `None` when
/// there's none set up or it failed (the plan is tried next either way).
pub fn ask_decision(socket: &Path, model: &str, request: &str, questions: &Value) -> Option<Value> {
    let body = json!({ "model": model, "state": request, "questions": questions });
    let (status, answer) = http(socket, "POST", "/v1/decisions", &body).ok()?;
    (status == 200 && answer["answers"].is_object()).then(|| answer["answers"].clone())
}

/// The plan for a request: a direct command if it is one, else a decision
/// model's one step if it's sure, else the LLM's plan. `all` is what `capd`
/// offers; nothing else is proposed.
pub fn propose(o: &Options, request: &str, all: &[Value]) -> Result<Proposal, String> {
    match plan(o, request, all)? {
        Planned::Plan(p) => Ok(p),
        Planned::None(why) => Err(why),
    }
}

/// As [`propose`], with no usable plan told apart from not reaching the
/// model: only the first may offer a command.
fn plan(o: &Options, request: &str, all: &[Value]) -> Result<Planned, String> {
    let is_offered = |id: &str| all.iter().any(|c| c["id"] == id);
    if let Some((cap, input)) = direct::find(request)
        && is_offered(cap)
    {
        return Ok(Planned::Plan(Proposal {
            how: "direct",
            steps: vec![json!({ "capability": cap, "input": input })],
        }));
    }
    if let Some((cap, input)) =
        decide::decide(all, |q| ask_decision(&o.models, &o.model, request, q))
    {
        return Ok(Planned::Plan(Proposal {
            how: "decide",
            steps: vec![json!({ "capability": cap, "input": input })],
        }));
    }
    let tools = choose_tools(request, all, MAX_TOOLS);
    let content = ask_model(&o.models, &o.model, request, &tools)?;
    if no_tool_fits(&content) {
        return Ok(Planned::None(NO_TOOL.into()));
    }
    Ok(match parse_plan(&content, &tools) {
        Ok(steps) => Planned::Plan(Proposal { how: "plan", steps }),
        Err(e) => Planned::None(format!(
            "The AI model's answer wasn't a plan that can run ({e}). Nothing was run."
        )),
    })
}

/// Whether a proposal is what an eval case expects: the same one step for
/// direct and decide cases, the same capabilities for plan cases.
pub fn as_expected(case: &Value, p: &Proposal) -> bool {
    let used: BTreeSet<&str> = p
        .steps
        .iter()
        .filter_map(|s| s["capability"].as_str())
        .collect();
    match case["capabilities"].as_array() {
        Some(want) => used == want.iter().filter_map(Value::as_str).collect(),
        None => {
            p.steps.len() == 1
                && p.steps[0]["capability"] == case["capability"]
                && p.steps[0]["input"] == case["input"]
        }
    }
}

/// Runs an ask-bar eval (`eval/ask.json`) against the live model service:
/// each request proposed, never submitted or run. One line per request, then
/// per expected tier how many came out right and how long they took.
pub fn evaluate(o: &Options, eval: &Value) -> Result<String, String> {
    let all = offered(o)?;
    let cases = eval["cases"].as_array().ok_or("the eval has no cases")?;
    let mut out = String::new();
    let mut tiers: Vec<(&str, usize, usize, u128)> = Vec::new();
    for c in cases {
        let request = c["request"].as_str().unwrap_or("");
        let want = c["tier"].as_str().unwrap_or("?");
        let started = Instant::now();
        let got = propose(o, request, &all);
        let ms = started.elapsed().as_millis();
        let (right, how) = match &got {
            Ok(p) => (as_expected(c, p), p.how),
            Err(_) => (false, "failed"),
        };
        out.push_str(&format!(
            "{} {want:<6} {how:<6} {ms:>7} ms  {request}\n",
            if right { "ok  " } else { "MISS" }
        ));
        if let Err(e) = &got {
            out.push_str(&format!("       {e}\n"));
        }
        match tiers.iter_mut().find(|t| t.0 == want) {
            Some(t) => {
                t.1 += usize::from(right);
                t.2 += 1;
                t.3 += ms;
            }
            None => tiers.push((want, usize::from(right), 1, ms)),
        }
    }
    out.push('\n');
    for (tier, right, n, ms) in tiers {
        out.push_str(&format!(
            "{tier}: {right} of {n} right, {} ms on average\n",
            ms / n as u128
        ));
    }
    Ok(out)
}

/// What `capd` offers plans.
fn offered(o: &Options) -> Result<Vec<Value>, String> {
    let mut capd = Client::connect(&o.capd)
        .map_err(|e| format!("can't reach capd at {}: {e}", o.capd.display()))?;
    let list = capd
        .request("capabilities.list", json!({}), &[])
        .map_err(|e| format!("capd: {}", e.message))?;
    let all = list["capabilities"].as_array().cloned().unwrap_or_default();
    if all.is_empty() {
        return Err("no tools are available to plans".into());
    }
    Ok(all)
}

/// The request, planned, run by `capd`, waiting for the user's approval when
/// the plan needs it. `waiting` is told the request number once.
pub fn orchestrate(
    o: &Options,
    request: &str,
    waiting: impl FnMut(u64),
) -> Result<Outcome, String> {
    let all = offered(o)?;
    let p = propose(o, request, &all)?;
    run_plan(o, p, all, waiting)
}

/// As [`orchestrate`], but when no plan can run the model may offer one
/// shell command, which comes back to be shown (ADR-0025). Nothing about
/// it reaches `capd`, and nothing runs it here.
pub fn ask(o: &Options, request: &str, waiting: impl FnMut(u64)) -> Result<Answer, String> {
    let all = offered(o)?;
    match plan(o, request, &all)? {
        Planned::Plan(p) => run_plan(o, p, all, waiting).map(Answer::Ran),
        Planned::None(why) => {
            match ask_command(&o.models, &o.model, request).map(|c| parse_command(&c)) {
                Ok(Ok(Some(c))) => Ok(Answer::Command(c)),
                _ => Err(why),
            }
        }
    }
}

/// Submits a plan to `capd` and runs it, waiting for the user's approval.
fn run_plan(
    o: &Options,
    p: Proposal,
    all: Vec<Value>,
    mut waiting: impl FnMut(u64),
) -> Result<Outcome, String> {
    let Proposal { how, steps } = p;
    let mut capd = Client::connect(&o.capd)
        .map_err(|e| format!("can't reach capd at {}: {e}", o.capd.display()))?;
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
            Ok(results) => {
                return Ok(Outcome {
                    plan,
                    results,
                    how,
                    tools: all,
                });
            }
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

/// Most lines of a step's own summary that are shown.
const SUMMARY_LINES: usize = 40;

/// What happened, in plain words: each step by its name, and what a step
/// that answers with a summary said (a listing, the system information).
pub fn describe(results: &Value, tools: &[Value]) -> String {
    let name = |id: &str| {
        tools
            .iter()
            .find(|t| t["id"] == id)
            .and_then(|t| t["name"].as_str())
            .unwrap_or(id)
            .to_owned()
    };
    let mut lines = Vec::new();
    let list = results["results"].as_array().cloned().unwrap_or_default();
    for r in &list {
        let what = name(r["capability"].as_str().unwrap_or("?"));
        let times = match r["repeats"].as_u64() {
            Some(1) => " (once)".to_owned(),
            Some(n) => format!(" ({n} times)"),
            None => String::new(),
        };
        if r["ok"] == true && r["repeats"].as_u64() == Some(0) {
            // A repeated step whose list had nothing that matched: it
            // didn't run at all, so it isn't "done" (R2.61).
            lines.push(format!("Not done: {what}: nothing in the list matched"));
        } else if r["ok"] == true {
            lines.push(format!("Done: {what}{times}"));
            if let Some(summary) = r["output"]["summary"].as_str() {
                let all: Vec<&str> = summary.trim_end().lines().collect();
                lines.extend(all.iter().take(SUMMARY_LINES).map(|l| l.to_string()));
                if all.len() > SUMMARY_LINES {
                    lines.push(format!("…and {} more lines", all.len() - SUMMARY_LINES));
                }
            }
        } else {
            let why = r["error"].as_str().unwrap_or("it failed");
            lines.push(format!("Failed: {what}: {why}"));
        }
    }
    let of = results["of"].as_u64().unwrap_or(0);
    let skipped = of.saturating_sub(list.len() as u64);
    if skipped > 0 {
        lines.push(format!("{skipped} of {of} steps didn't run."));
    }
    lines.join("\n")
}

/// Words that ask for something to change. A plain word check, not
/// understanding: it only decides whether to say a plan just looked (R2.49).
const CHANGE_WORDS: &[&str] = &[
    "delete",
    "remove",
    "trash",
    "erase",
    "empty",
    "clear",
    "create",
    "make",
    "move",
    "rename",
    "copy",
    "duplicate",
    "set",
    "turn",
    "change",
    "switch",
    "install",
    "uninstall",
    "write",
    "save",
    "add",
    "mute",
    "unmute",
    "enable",
    "disable",
    "close",
    "kill",
    "stop",
];

/// Whether the request's words ask for a change.
pub fn asks_for_change(request: &str) -> bool {
    request
        .split(|c: char| !c.is_alphanumeric())
        .any(|w| CHANGE_WORDS.contains(&w.to_lowercase().as_str()))
}

/// Whether every step that ran only reads, going by each tool's effect
/// class as `capd` lists it. A step whose tool isn't listed counts as a
/// change, so this never claims "only looked" by mistake. A repeated step
/// that ran 0 times (nothing matched) changed nothing, whatever its tool
/// (R2.61).
pub fn only_read(results: &Value, tools: &[Value]) -> bool {
    let list = results["results"].as_array().cloned().unwrap_or_default();
    !list.is_empty()
        && list.iter().all(|r| {
            r["repeats"].as_u64() == Some(0)
                || tools
                    .iter()
                    .any(|t| t["id"] == r["capability"] && t["effect_class"] == "read")
        })
}

/// What's said first when a request asked for a change and the plan only
/// looked, so the result isn't read as the change being made (R2.49).
pub const ONLY_LOOKED: &str = "Nothing was changed.";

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
            items[0]["properties"]["input"]["properties"]["name"]["anyOf"][0]["pattern"],
            "^[^/]+$"
        );
    }

    fn info() -> Value {
        json!({ "id": "os.system.info", "name": "System information", "description": "",
                "input_schema": { "type": "object", "properties": {} },
                "output_schema": { "type": "object", "properties": {
                    "os": { "type": "string" }, "cpu_count": { "type": "integer" },
                    "summary": { "type": "string" } } } })
    }

    fn create_file() -> Value {
        json!({ "id": "fs.create_text_file", "name": "Create a text file", "description": "",
                "input_schema": { "type": "object", "properties": {
                    "location": { "type": "string", "enum": ["desktop", "documents"] },
                    "folder": { "type": "string", "x-filename": true },
                    "name": { "type": "string", "x-filename": true },
                    "text": { "type": "string" } },
                    "required": ["location", "name", "text"] },
                "output_schema": { "type": "object", "properties": {
                    "path": { "type": "string" }, "bytes": { "type": "integer" } } } })
    }

    #[test]
    fn free_text_inputs_may_take_an_earlier_steps_output() {
        let s = plan_schema(&[info(), create_file()]);
        let input = &s["properties"]["steps"]["items"]["anyOf"][1]["properties"]["input"];
        let text = &input["properties"]["text"]["anyOf"];
        assert_eq!(text[0]["type"], "string");
        assert_eq!(text[1]["required"], json!(["$step", "path"]));
        assert_eq!(text[1]["additionalProperties"], false);
        let name = &input["properties"]["name"]["anyOf"];
        assert_eq!(name[0]["pattern"], "^[^/]+$", "the file name rule stays");
        assert_eq!(
            input["properties"]["location"]["enum"],
            json!(["desktop", "documents"]),
            "a fixed choice takes no reference"
        );
        assert!(input["properties"]["location"].get("anyOf").is_none());
    }

    #[test]
    fn the_prompt_teaches_references_and_lists_what_tools_return() {
        let p = system_prompt(&[info(), create_file()]);
        assert!(p.contains("{\"$step\": 0, \"path\": \"/summary\"}"));
        assert!(p.contains("text fields it returns: /os, /summary"), "{p}");
        assert!(!p.contains("/cpu_count"), "only strings can be referred to");
        assert!(p.contains("text fields it returns: /path"));
        assert!(p.contains("folder field") && p.contains(".txt"));
        assert!(p.contains("Never make up content"));
    }

    #[test]
    fn a_plan_that_chains_steps_is_accepted() {
        let tools = [info(), create_file()];
        let plan = r#"{"steps":[{"capability":"os.system.info","input":{}},
            {"capability":"fs.create_text_file","input":{"location":"desktop",
             "folder":"sample_folder","name":"system-info.txt",
             "text":{"$step":0,"path":"/summary"}}}]}"#;
        let steps = parse_plan(plan, &tools).unwrap();
        assert_eq!(steps[1]["input"]["text"]["$step"], 0);
    }

    fn list_dir() -> Value {
        json!({ "id": "fs.list_directory", "name": "List a folder", "description": "",
                "input_schema": { "type": "object", "properties": {
                    "location": { "type": "string", "enum": ["desktop"] } },
                    "required": ["location"] },
                "output_schema": { "type": "object", "properties": {
                    "entries": { "type": "array", "items": { "type": "object", "properties": {
                        "name": { "type": "string" }, "size": { "type": "integer" } } } },
                    "tags": { "type": "array", "items": { "type": "string" } },
                    "summary": { "type": "string" } } } })
    }

    #[test]
    fn free_text_may_mix_words_with_outputs_and_steps_may_repeat() {
        let s = plan_schema(&[list_dir(), create_file()]);
        let step = &s["properties"]["steps"]["items"]["anyOf"][1];
        let text = &step["properties"]["input"]["properties"]["text"]["anyOf"];
        assert_eq!(text[2]["required"], json!(["$concat"]));
        assert_eq!(
            text[2]["properties"]["$concat"]["maxItems"],
            capd::plan::MAX_PARTS
        );
        let parts = &text[2]["properties"]["$concat"]["items"]["anyOf"];
        assert!(
            parts
                .as_array()
                .unwrap()
                .iter()
                .all(|p| p.get("anyOf").is_none() && p["properties"].get("$concat").is_none()),
            "a $concat never holds another"
        );
        assert_eq!(text[3]["required"], json!(["$item"]));
        let each = &step["properties"]["for_each"];
        assert_eq!(each["required"], json!(["$step", "path"]));
        assert_eq!(
            each["properties"]["where"]["maxItems"],
            capd::plan::MAX_WHERE
        );
        assert!(
            !step["required"]
                .as_array()
                .unwrap()
                .contains(&json!("for_each")),
            "for_each is optional"
        );
    }

    #[test]
    fn the_prompt_teaches_concat_and_for_each_and_lists_what_tools_return() {
        let p = system_prompt(&[list_dir(), create_file()]);
        assert!(p.contains("\"$concat\""), "{p}");
        assert!(p.contains("\"for_each\"") && p.contains("{\"$item\": \"/name\"}"));
        assert!(p.contains("at most 50"));
        assert!(p.contains("text fields it returns: /summary"), "{p}");
        assert!(
            p.contains("list it returns: /entries (each item's text fields: /name)"),
            "{p}"
        );
        assert!(
            p.contains("list it returns: /tags (each item is text)"),
            "{p}"
        );
        assert!(p.contains("never write out the items yourself"));
    }

    #[test]
    fn a_plan_that_repeats_a_step_is_accepted() {
        let tools = [list_dir(), create_file()];
        let plan = r#"{"steps":[{"capability":"fs.list_directory","input":{"location":"desktop"}},
            {"capability":"fs.create_text_file",
             "for_each":{"$step":0,"path":"/entries","where":[{"path":"/name","ends_with":".pdf"}]},
             "input":{"location":"desktop","name":{"$item":"/name"},
                      "text":{"$concat":["Copy of ",{"$item":"/name"}]}}}]}"#;
        let steps = parse_plan(plan, &tools).unwrap();
        assert_eq!(steps[1]["for_each"]["$step"], 0);
        for bad in [
            r#"{"steps":[{"capability":"fs.list_directory","input":{},"for_each":3}]}"#,
            r#"{"steps":[{"capability":"fs.list_directory","for_each":{}}]}"#,
        ] {
            assert!(parse_plan(bad, &tools).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_repeated_step_is_reported_with_how_many_times() {
        let r = json!({ "of": 2, "results": [
            { "capability": "fs.list_directory", "ok": true },
            { "capability": "fs.rename", "ok": true, "repeats": 3 } ] });
        assert_eq!(
            describe(&r, &[]),
            "Done: fs.list_directory\nDone: fs.rename (3 times)"
        );
    }

    /// R2.49: steps by their names, and what a listing found, not "Done:
    /// fs.list_directory" and nothing else.
    #[test]
    fn results_use_names_and_show_the_summary() {
        let tools = [json!({ "id": "fs.list_directory", "name": "List a folder" })];
        let r = json!({ "of": 2, "results": [
            { "capability": "fs.list_directory", "ok": true,
              "output": { "summary": "best (folder)\nnotes.txt (file, 12 bytes)\n" } },
            { "capability": "fs.delete", "ok": false, "error": "it's a folder" } ] });
        assert_eq!(
            describe(&r, &tools),
            "Done: List a folder\nbest (folder)\nnotes.txt (file, 12 bytes)\n\
             Failed: fs.delete: it's a folder"
        );
    }

    /// R2.49: "delete best folder from desktop" ran only a listing and said
    /// Done. A change asked for and only reads run is told apart.
    #[test]
    fn a_change_asked_for_and_only_reads_run_is_noticed() {
        assert!(asks_for_change("Delete best folder from desktop"));
        assert!(asks_for_change("please MOVE notes.txt"));
        assert!(!asks_for_change("what's in my Downloads?"));
        assert!(!asks_for_change("show the settings"));
        let tools = [
            json!({ "id": "fs.list_directory", "effect_class": "read" }),
            json!({ "id": "fs.trash", "effect_class": "local_write" }),
        ];
        let read = json!({ "results": [{ "capability": "fs.list_directory", "ok": true }] });
        let wrote = json!({ "results": [
            { "capability": "fs.list_directory", "ok": true },
            { "capability": "fs.trash", "ok": true } ] });
        let unknown = json!({ "results": [{ "capability": "x.unlisted", "ok": true }] });
        assert!(only_read(&read, &tools));
        assert!(!only_read(&wrote, &tools));
        assert!(!only_read(&unknown, &tools));
        assert!(!only_read(&json!({ "results": [] }), &tools));
        // R2.61: a trash step that matched nothing ran 0 times.
        let none = json!({ "results": [
            { "capability": "fs.list_directory", "ok": true },
            { "capability": "fs.trash", "ok": true, "repeats": 0 } ] });
        assert!(only_read(&none, &tools));
        let some = json!({ "results": [
            { "capability": "fs.list_directory", "ok": true },
            { "capability": "fs.trash", "ok": true, "repeats": 1 } ] });
        assert!(!only_read(&some, &tools));
        let names = [
            json!({ "id": "fs.list_directory", "name": "List a folder" }),
            json!({ "id": "fs.trash", "name": "Move to the Trash" }),
        ];
        let text = describe(&none, &names);
        assert!(
            text.contains("Not done: Move to the Trash: nothing in the list matched"),
            "{text}"
        );
        assert!(!text.contains("0 times"), "{text}");
    }

    #[test]
    fn a_fenced_plan_is_read() {
        let tools = [cap("fs.create_directory", "")];
        let fenced = "```json\n{\"steps\":[{\"capability\":\"fs.create_directory\",\
                      \"input\":{\"name\":\"A\"}}]}\n```";
        assert_eq!(parse_plan(fenced, &tools).unwrap().len(), 1);
    }

    /// R2.56: a refused schema is told apart, and what the user sees is the
    /// provider's sentence, not its JSON.
    #[test]
    fn refusals_are_plain_words() {
        let why = r#"openrouter answered 400: {"error":{"message":"Simplify your tool schemas","code":400}}"#;
        assert!(schema_refused(502, why));
        assert!(!schema_refused(
            502,
            "openrouter answered 401: {\"error\":\"no key\"}"
        ));
        assert!(!schema_refused(429, why));
        let plain = plain_refusal(502, why);
        assert_eq!(
            plain,
            "The AI model refused the request (openrouter answered 400): Simplify your tool schemas"
        );
        assert!(!plain.contains('{'));
        let cut = r#"openrouter answered 400: {"error":{"message":"Simplify your tool schemas","metadata":{"raw":"{\"type\":\"err"#;
        assert!(!plain_refusal(502, cut).contains('{'));
        assert_eq!(
            plain_refusal(404, "model x not found"),
            "The AI model refused the request: model x not found"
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

    /// `{"steps": []}` is the model saying no tool fits; nothing else is.
    #[test]
    fn an_empty_plan_means_no_tool_fits() {
        assert!(no_tool_fits(r#"{"steps":[]}"#));
        assert!(no_tool_fits("```json\n{\"steps\": []}\n```"));
        assert!(!no_tool_fits(r#"{"steps":[],"x":1}"#));
        assert!(!no_tool_fits(
            r#"{"steps":[{"capability":"a","input":{}}]}"#
        ));
        assert!(!no_tool_fits("I can't do that"));
        assert!(system_prompt(&[]).contains(r#"answer {"steps": []}"#));
    }

    /// A command comes back only as one line of plain text in its shape.
    #[test]
    fn a_command_is_one_plain_line_or_none() {
        let c = parse_command(
            r#"{"command":"  du -ah ~/Downloads | sort -rh | head -n 5 ","explanation":"Shows the five biggest files in Downloads."}"#,
        )
        .unwrap()
        .unwrap();
        assert_eq!(c.command, "du -ah ~/Downloads | sort -rh | head -n 5");
        assert_eq!(c.explanation, "Shows the five biggest files in Downloads.");
        assert_eq!(
            parse_command(r#"{"command":"","explanation":""}"#).unwrap(),
            None
        );
        let long = format!(
            r#"{{"command":"ls {}","explanation":""}}"#,
            "a".repeat(MAX_COMMAND)
        );
        for bad in [
            "ls -la",
            r#"{"command":"ls\nrm -rf ~","explanation":"lists"}"#,
            r#"{"command":"ls\rrm -rf ~","explanation":"lists"}"#,
            r#"{"command":"ls","explanation":"lists\nand more"}"#,
            r#"{"command":"ls","explanation":"lists","run":true}"#,
            r#"{"command":["ls"],"explanation":""}"#,
            long.as_str(),
        ] {
            assert!(parse_command(bad).is_err(), "{bad}");
        }
        assert_eq!(
            command_schema()["required"],
            json!(["command", "explanation"])
        );
    }
}
