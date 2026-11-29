//! Cloud backends, called with the user's key from outside every sandbox.
//! The secret scan runs before anything here is called.

use std::time::Duration;

use serde_json::{Value, json};

use crate::config::{Backend, Kind};

/// Why a cloud call failed.
pub enum Failure {
    /// Couldn't reach the backend at all: offline, so local may answer.
    Unreachable(String),
    /// It answered with an error.
    Refused(u16, String),
}

/// Sends an OpenAI-shaped request (`body` already holds `model`) and returns
/// an OpenAI-shaped reply.
// ureq's error is large; it's handled right where it's returned, once.
#[allow(clippy::result_large_err)]
pub fn complete(
    backend: &Backend,
    key: Option<&str>,
    chat: bool,
    body: &Value,
) -> Result<Value, Failure> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout(Duration::from_secs(300))
        .redirects(0)
        .build();
    let base = backend.url.trim_end_matches('/');
    let (url, payload) = match backend.kind {
        Kind::Openai => {
            let path = if chat {
                "chat/completions"
            } else {
                "completions"
            };
            let url = if base.ends_with("/v1") || base.contains("/openai") {
                format!("{base}/{path}")
            } else {
                format!("{base}/v1/{path}")
            };
            (url, body.clone())
        }
        Kind::Anthropic => (format!("{base}/v1/messages"), to_anthropic(chat, body)),
    };
    let mut req = agent.post(&url).set("Content-Type", "application/json");
    if let Some(k) = key {
        req = match backend.kind {
            Kind::Openai => req.set("Authorization", &format!("Bearer {k}")),
            Kind::Anthropic => req
                .set("x-api-key", k)
                .set("anthropic-version", "2023-06-01"),
        };
    }
    let reply = match req.clone().send_string(&payload.to_string()) {
        Ok(r) => r,
        Err(ureq::Error::Status(code, r)) => {
            let text = r.into_string().unwrap_or_default();
            // Some models take only their own sampling settings (OpenAI's
            // reasoning models refuse temperature 0): once more without.
            let Some(retry) = without_sampling(&payload, code, &text) else {
                return Err(Failure::Refused(code, text.chars().take(500).collect()));
            };
            match req.send_string(&retry.to_string()) {
                Ok(r) => r,
                Err(ureq::Error::Status(code, r)) => {
                    let text = r.into_string().unwrap_or_default();
                    return Err(Failure::Refused(code, text.chars().take(500).collect()));
                }
                Err(ureq::Error::Transport(t)) => {
                    return Err(Failure::Unreachable(t.to_string()));
                }
            }
        }
        Err(ureq::Error::Transport(t)) => return Err(Failure::Unreachable(t.to_string())),
    };
    let text = reply
        .into_string()
        .map_err(|e| Failure::Refused(502, e.to_string()))?;
    let v: Value = serde_json::from_str(&text)
        .map_err(|_| Failure::Refused(502, "the backend's reply isn't JSON".into()))?;
    Ok(match backend.kind {
        Kind::Openai => v,
        Kind::Anthropic => from_anthropic(chat, &v),
    })
}

/// Posts a decision request (Jev's API) to `url` with the backend's key and
/// returns the answer as it came.
// ureq's error is large; it's handled right where it's returned.
#[allow(clippy::result_large_err)]
pub fn decide(key: Option<&str>, url: &str, body: &Value) -> Result<Value, Failure> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .redirects(0)
        .build();
    let mut req = agent.post(url).set("Content-Type", "application/json");
    if let Some(k) = key {
        req = req.set("Authorization", &format!("Bearer {k}"));
    }
    let reply = match req.send_string(&body.to_string()) {
        Ok(r) => r,
        Err(ureq::Error::Status(code, r)) => {
            let text = r.into_string().unwrap_or_default();
            return Err(Failure::Refused(code, text.chars().take(500).collect()));
        }
        Err(ureq::Error::Transport(t)) => return Err(Failure::Unreachable(t.to_string())),
    };
    let text = reply
        .into_string()
        .map_err(|e| Failure::Refused(502, e.to_string()))?;
    serde_json::from_str(&text)
        .map_err(|_| Failure::Refused(502, "the decision model's reply isn't JSON".into()))
}

/// The request again without `temperature` and `top_p`, when a 400 names
/// one of them and the request had it.
pub fn without_sampling(payload: &Value, code: u16, text: &str) -> Option<Value> {
    let keys = ["temperature", "top_p"];
    if code != 400
        || !keys
            .iter()
            .any(|k| payload.get(k).is_some() && text.contains(k))
    {
        return None;
    }
    let mut p = payload.clone();
    if let Value::Object(m) = &mut p {
        for k in keys {
            m.remove(k);
        }
    }
    Some(p)
}

/// OpenAI chat or text completion → Anthropic Messages.
pub fn to_anthropic(chat: bool, body: &Value) -> Value {
    let mut system = Vec::new();
    let mut messages = Vec::new();
    if chat {
        for m in body["messages"].as_array().into_iter().flatten() {
            let content = m["content"].clone();
            match m["role"].as_str() {
                Some("system" | "developer") => system.push(text_of(&content)),
                Some("assistant") => {
                    messages.push(json!({ "role": "assistant", "content": text_of(&content) }))
                }
                _ => messages.push(json!({ "role": "user", "content": text_of(&content) })),
            }
        }
    } else {
        messages.push(json!({ "role": "user", "content": text_of(&body["prompt"]) }));
    }
    // Thinking counts against max_tokens on current models, so a request
    // that gives none gets room. temperature and top_p aren't sent: current
    // Claude models refuse values other than their defaults.
    let max = body["max_tokens"]
        .as_u64()
        .or(body["max_completion_tokens"].as_u64())
        .unwrap_or(16_000);
    let mut out = json!({ "model": body["model"], "max_tokens": max, "messages": messages });
    if !system.is_empty() {
        out["system"] = system.join("\n\n").into();
    }
    if body["response_format"]["type"] == "json_schema"
        && let Some(schema) = body["response_format"]["json_schema"].get("schema")
    {
        out["output_config"] =
            json!({ "format": { "type": "json_schema", "schema": anthropic_schema(schema) } });
    }
    match &body["stop"] {
        Value::String(s) => out["stop_sequences"] = json!([s]),
        Value::Array(a) => out["stop_sequences"] = Value::Array(a.clone()),
        _ => {}
    }
    out
}

/// Keywords the Messages API's structured outputs refuse. The answer is
/// checked against the full schema by whoever asked (capd, the voice engine).
const UNSUPPORTED: &[&str] = &[
    "minimum",
    "maximum",
    "exclusiveMinimum",
    "exclusiveMaximum",
    "multipleOf",
    "minLength",
    "maxLength",
    "pattern",
    "minItems",
    "maxItems",
    "uniqueItems",
    "minProperties",
    "maxProperties",
];

/// A JSON schema with [`UNSUPPORTED`] keywords taken out, everywhere in it,
/// and every object closed (`additionalProperties: false`), as the Messages
/// API requires. Property names are kept even when one is called `pattern`.
pub fn anthropic_schema(schema: &Value) -> Value {
    match schema {
        Value::Object(m) => {
            let mut out = serde_json::Map::new();
            for (k, v) in m {
                if UNSUPPORTED.contains(&k.as_str()) {
                    continue;
                }
                let v = if k == "properties" {
                    match v {
                        Value::Object(props) => Value::Object(
                            props
                                .iter()
                                .map(|(name, s)| (name.clone(), anthropic_schema(s)))
                                .collect(),
                        ),
                        _ => v.clone(),
                    }
                } else {
                    anthropic_schema(v)
                };
                out.insert(k.clone(), v);
            }
            if out.get("type") == Some(&json!("object")) {
                out.insert("additionalProperties".into(), false.into());
            }
            Value::Object(out)
        }
        Value::Array(a) => Value::Array(a.iter().map(anthropic_schema).collect()),
        _ => schema.clone(),
    }
}

/// A message's text: a string, or the text parts of a list.
fn text_of(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| p["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// Anthropic Messages reply → OpenAI chat or text completion.
pub fn from_anthropic(chat: bool, v: &Value) -> Value {
    let text: String = v["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|b| b["type"] == "text")
        .filter_map(|b| b["text"].as_str())
        .collect();
    let finish = match v["stop_reason"].as_str() {
        Some("max_tokens") => "length",
        _ => "stop",
    };
    let choice = if chat {
        json!({ "index": 0, "finish_reason": finish,
            "message": { "role": "assistant", "content": text } })
    } else {
        json!({ "index": 0, "finish_reason": finish, "text": text })
    };
    json!({
        "id": v["id"],
        "object": if chat { "chat.completion" } else { "text_completion" },
        "model": v["model"],
        "choices": [choice],
        "usage": {
            "prompt_tokens": v["usage"]["input_tokens"],
            "completion_tokens": v["usage"]["output_tokens"],
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translates_to_and_from_anthropic() {
        let body = json!({ "model": "claude-x", "max_tokens": 50, "stop": "END",
            "messages": [
                { "role": "system", "content": "be brief" },
                { "role": "user", "content": [{ "type": "text", "text": "hi" }] },
            ] });
        let a = to_anthropic(true, &body);
        assert_eq!(a["system"], "be brief");
        assert_eq!(a["messages"], json!([{ "role": "user", "content": "hi" }]));
        assert_eq!(a["max_tokens"], 50);
        assert_eq!(a["stop_sequences"], json!(["END"]));
        assert!(a.get("output_config").is_none());

        // A held answer becomes output_config, without what the API refuses.
        let held = json!({ "model": "claude-x", "temperature": 0,
            "messages": [{ "role": "user", "content": "plan" }],
            "response_format": { "type": "json_schema", "json_schema": { "name": "plan", "schema": {
                "type": "object", "required": ["steps"],
                "properties": {
                    "pattern": { "type": "string", "pattern": "^/", "maxLength": 9 },
                    "steps": { "type": "array", "minItems": 1, "maxItems": 16,
                        "items": { "anyOf": [{ "type": "integer", "minimum": 0 },
                                             { "type": "object", "properties": {} }] } } } } } } });
        let a = to_anthropic(true, &held);
        assert!(a.get("temperature").is_none());
        assert_eq!(a["max_tokens"], 16_000);
        assert_eq!(a["output_config"]["format"]["type"], "json_schema");
        assert_eq!(
            a["output_config"]["format"]["schema"],
            json!({ "type": "object", "required": ["steps"], "additionalProperties": false,
                "properties": {
                    "pattern": { "type": "string" },
                    "steps": { "type": "array",
                        "items": { "anyOf": [{ "type": "integer" },
                            { "type": "object", "properties": {}, "additionalProperties": false }] } } } })
        );

        let reply = json!({ "id": "m", "model": "claude-x", "stop_reason": "end_turn",
            "content": [{ "type": "text", "text": "hello" }],
            "usage": { "input_tokens": 9, "output_tokens": 1 } });
        let sampled = json!({ "model": "m", "temperature": 0, "top_p": 1 });
        let again = without_sampling(&sampled, 400, "Unsupported value: 'temperature'").unwrap();
        assert_eq!(again, json!({ "model": "m" }));
        assert!(without_sampling(&sampled, 401, "temperature").is_none());
        assert!(without_sampling(&sampled, 400, "bad model").is_none());
        assert!(without_sampling(&json!({ "model": "m" }), 400, "temperature").is_none());
        let o = from_anthropic(true, &reply);
        assert_eq!(o["choices"][0]["message"]["content"], "hello");
        assert_eq!(crate::api::usage(&o), (9, 1));
    }
}
