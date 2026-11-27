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
    let reply = match req.send_string(&payload.to_string()) {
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
    let v: Value = serde_json::from_str(&text)
        .map_err(|_| Failure::Refused(502, "the backend's reply isn't JSON".into()))?;
    Ok(match backend.kind {
        Kind::Openai => v,
        Kind::Anthropic => from_anthropic(chat, &v),
    })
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
    let max = body["max_tokens"]
        .as_u64()
        .or(body["max_completion_tokens"].as_u64())
        .unwrap_or(1024);
    let mut out = json!({ "model": body["model"], "max_tokens": max, "messages": messages });
    if !system.is_empty() {
        out["system"] = system.join("\n\n").into();
    }
    for k in ["temperature", "top_p"] {
        if let Some(v) = body.get(k) {
            out[k] = v.clone();
        }
    }
    match &body["stop"] {
        Value::String(s) => out["stop_sequences"] = json!([s]),
        Value::Array(a) => out["stop_sequences"] = Value::Array(a.clone()),
        _ => {}
    }
    out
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

        let reply = json!({ "id": "m", "model": "claude-x", "stop_reason": "end_turn",
            "content": [{ "type": "text", "text": "hello" }],
            "usage": { "input_tokens": 9, "output_tokens": 1 } });
        let o = from_anthropic(true, &reply);
        assert_eq!(o["choices"][0]["message"]["content"], "hello");
        assert_eq!(crate::api::usage(&o), (9, 1));
    }
}
