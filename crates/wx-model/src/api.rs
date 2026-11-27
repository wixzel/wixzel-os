//! The OpenAI and Ollama APIs, translated to one internal call: an OpenAI
//! chat or text completion, and back.

use serde_json::{Map, Value, json};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Api {
    OpenAiChat,
    OpenAiCompletion,
    OllamaChat,
    OllamaGenerate,
}

/// One completion, whichever API asked for it.
#[derive(Debug, Clone)]
pub struct Call {
    pub api: Api,
    /// A chat completion; otherwise a text completion.
    pub chat: bool,
    /// The model the client named (`default` when it named none).
    pub model: String,
    /// The OpenAI-shaped request body, without `model` and `stream`.
    pub body: Value,
    pub stream: bool,
}

impl Call {
    pub fn parse(api: Api, body: &[u8]) -> Result<Call, String> {
        let v: Value = serde_json::from_slice(body).map_err(|_| "the body isn't JSON")?;
        let Value::Object(mut o) = v else {
            return Err("the body must be a JSON object".into());
        };
        let model = match o.remove("model") {
            Some(Value::String(m)) if !m.is_empty() => m,
            None | Some(Value::Null) => "default".into(),
            Some(Value::String(_)) => "default".into(),
            Some(_) => return Err("model must be a string".into()),
        };
        let stream = o.remove("stream");
        match api {
            Api::OpenAiChat | Api::OpenAiCompletion => {
                let chat = api == Api::OpenAiChat;
                let need = if chat { "messages" } else { "prompt" };
                if !o.contains_key(need) {
                    return Err(format!("{need} is required"));
                }
                o.remove("stream_options");
                Ok(Call {
                    api,
                    chat,
                    model,
                    body: Value::Object(o),
                    stream: stream.and_then(|s| s.as_bool()).unwrap_or(false),
                })
            }
            Api::OllamaChat | Api::OllamaGenerate => {
                // Ollama streams unless told not to.
                let stream = stream.and_then(|s| s.as_bool()).unwrap_or(true);
                let (chat, body) = ollama_to_openai(api, o)?;
                Ok(Call {
                    api,
                    chat,
                    model,
                    body,
                    stream,
                })
            }
        }
    }

    /// The request body to send, for `model`.
    pub fn body_for(&self, model: &str) -> Value {
        let mut b = self.body.clone();
        b["model"] = model.into();
        b["stream"] = false.into();
        b
    }

    /// Caps the completion length at `max` tokens.
    pub fn cap_tokens(&mut self, max: u64) {
        let key = if self.body.get("max_completion_tokens").is_some() {
            "max_completion_tokens"
        } else {
            "max_tokens"
        };
        let asked = self
            .body
            .get(key)
            .and_then(Value::as_u64)
            .unwrap_or(u64::MAX);
        self.body[key] = asked.min(max).into();
    }
}

fn ollama_to_openai(api: Api, mut o: Map<String, Value>) -> Result<(bool, Value), String> {
    let mut out = Map::new();
    let chat = match api {
        Api::OllamaChat => {
            let messages = o
                .remove("messages")
                .and_then(|m| m.as_array().cloned())
                .ok_or("messages is required")?;
            let messages: Vec<Value> = messages
                .into_iter()
                .map(|m| {
                    let mut n = json!({
                        "role": m.get("role").cloned().unwrap_or("user".into()),
                        "content": m.get("content").cloned().unwrap_or("".into()),
                    });
                    if let Some(calls) = m.get("tool_calls") {
                        n["tool_calls"] = calls.clone();
                    }
                    n
                })
                .collect();
            out.insert("messages".into(), messages.into());
            if let Some(t) = o.remove("tools") {
                out.insert("tools".into(), t);
            }
            true
        }
        _ => {
            let prompt = o
                .remove("prompt")
                .and_then(|p| p.as_str().map(str::to_owned))
                .ok_or("prompt is required")?;
            if o.get("raw").and_then(Value::as_bool) == Some(true) {
                out.insert("prompt".into(), prompt.into());
                false
            } else {
                let mut messages = Vec::new();
                if let Some(s) = o.get("system").and_then(Value::as_str) {
                    messages.push(json!({ "role": "system", "content": s }));
                }
                messages.push(json!({ "role": "user", "content": prompt }));
                out.insert("messages".into(), messages.into());
                true
            }
        }
    };
    if let Some(Value::Object(opts)) = o.remove("options") {
        for (from, to) in [
            ("num_predict", "max_tokens"),
            ("temperature", "temperature"),
            ("top_p", "top_p"),
            ("seed", "seed"),
            ("stop", "stop"),
        ] {
            if let Some(v) = opts.get(from) {
                out.insert(to.into(), v.clone());
            }
        }
    }
    match o.remove("format") {
        Some(Value::String(f)) if f == "json" => {
            out.insert("response_format".into(), json!({ "type": "json_object" }));
        }
        Some(schema @ Value::Object(_)) => {
            out.insert(
                "response_format".into(),
                json!({ "type": "json_schema", "json_schema": { "name": "format", "schema": schema } }),
            );
        }
        _ => {}
    }
    Ok((chat, Value::Object(out)))
}

/// Token counts from an OpenAI-shaped reply.
pub fn usage(reply: &Value) -> (u64, u64) {
    let u = &reply["usage"];
    (
        u["prompt_tokens"].as_u64().unwrap_or(0),
        u["completion_tokens"].as_u64().unwrap_or(0),
    )
}

/// The reply for the client: content type and body, in its API's shape.
/// `model` is the model that answered.
pub fn reply(call: &Call, model: &str, openai: &Value) -> (&'static str, Vec<u8>) {
    let choice = &openai["choices"][0];
    let finish = choice["finish_reason"]
        .as_str()
        .unwrap_or("stop")
        .to_owned();
    let (prompt, completion) = usage(openai);
    let now = unix_now();
    match call.api {
        Api::OpenAiChat | Api::OpenAiCompletion => {
            let mut full = openai.clone();
            full["model"] = model.into();
            if !call.stream {
                return ("application/json", full.to_string().into_bytes());
            }
            let id = openai["id"].as_str().unwrap_or("wx").to_owned();
            let (object, first, last) = if call.chat {
                let mut delta = json!({ "role": "assistant",
                    "content": choice["message"]["content"].clone() });
                if let Some(t) = choice["message"].get("tool_calls") {
                    delta["tool_calls"] = t.clone();
                }
                (
                    "chat.completion.chunk",
                    json!({ "index": 0, "delta": delta, "finish_reason": null }),
                    json!({ "index": 0, "delta": {}, "finish_reason": finish }),
                )
            } else {
                (
                    "text_completion",
                    json!({ "index": 0, "text": choice["text"].clone(), "finish_reason": null }),
                    json!({ "index": 0, "text": "", "finish_reason": finish }),
                )
            };
            let mut out = String::new();
            for (c, usage) in [(first, Value::Null), (last, full["usage"].clone())] {
                let mut chunk = json!({ "id": id, "object": object, "created": now,
                    "model": model, "choices": [c] });
                if !usage.is_null() {
                    chunk["usage"] = usage;
                }
                out.push_str(&format!("data: {chunk}\n\n"));
            }
            out.push_str("data: [DONE]\n\n");
            ("text/event-stream", out.into_bytes())
        }
        Api::OllamaChat | Api::OllamaGenerate => {
            let content = if call.chat {
                choice["message"]["content"]
                    .as_str()
                    .unwrap_or("")
                    .to_owned()
            } else {
                choice["text"].as_str().unwrap_or("").to_owned()
            };
            let done_reason = if finish == "length" { "length" } else { "stop" };
            let created = rfc3339(now);
            let generate = call.api == Api::OllamaGenerate;
            let body = |text: &str, done: bool| {
                let mut v = json!({ "model": model, "created_at": created, "done": done });
                if generate {
                    v["response"] = text.into();
                } else {
                    v["message"] = json!({ "role": "assistant", "content": text });
                    if !done && let Some(calls) = ollama_tool_calls(choice) {
                        v["message"]["tool_calls"] = calls;
                    }
                }
                if done {
                    v["done_reason"] = done_reason.into();
                    v["prompt_eval_count"] = prompt.into();
                    v["eval_count"] = completion.into();
                    v["total_duration"] = 0.into();
                }
                v
            };
            if call.stream {
                let out = format!("{}\n{}\n", body(&content, false), body("", true));
                ("application/x-ndjson", out.into_bytes())
            } else {
                let mut v = body(&content, true);
                if !generate && let Some(calls) = ollama_tool_calls(choice) {
                    v["message"]["tool_calls"] = calls;
                }
                ("application/json", v.to_string().into_bytes())
            }
        }
    }
}

/// OpenAI's tool calls carry arguments as a JSON string; Ollama's as JSON.
fn ollama_tool_calls(choice: &Value) -> Option<Value> {
    let calls = choice["message"]["tool_calls"].as_array()?;
    Some(
        calls
            .iter()
            .map(|c| {
                let args = c["function"]["arguments"]
                    .as_str()
                    .and_then(|s| serde_json::from_str(s).ok())
                    .unwrap_or_else(|| c["function"]["arguments"].clone());
                json!({ "function": { "name": c["function"]["name"], "arguments": args } })
            })
            .collect(),
    )
}

/// An error in the API's own shape.
pub fn error_body(api: Option<Api>, kind: &str, message: &str) -> Vec<u8> {
    let v = match api {
        Some(Api::OllamaChat | Api::OllamaGenerate) => json!({ "error": message, "type": kind }),
        _ => json!({ "error": { "message": message, "type": kind, "code": kind } }),
    };
    v.to_string().into_bytes()
}

pub fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// `2026-11-27T10:00:00Z`.
pub fn rfc3339(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // Howard Hinnant's civil-from-days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem / 60 % 60,
        rem % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn openai_reply() -> Value {
        json!({ "id": "x", "object": "chat.completion",
            "choices": [{ "index": 0, "finish_reason": "length",
                "message": { "role": "assistant", "content": "Once upon" } }],
            "usage": { "prompt_tokens": 5, "completion_tokens": 2 } })
    }

    #[test]
    fn ollama_chat_becomes_an_openai_chat() {
        let c = Call::parse(
            Api::OllamaChat,
            br#"{"model":"tiny","messages":[{"role":"user","content":"hi"}],
                "options":{"num_predict":8,"temperature":0,"mirostat":1},"format":"json"}"#,
        )
        .unwrap();
        assert!(c.chat && c.stream);
        assert_eq!(c.model, "tiny");
        let b = c.body_for("tiny");
        assert_eq!(b["max_tokens"], 8);
        assert_eq!(b["stream"], false);
        assert_eq!(b["response_format"]["type"], "json_object");
        assert!(b.get("mirostat").is_none() && b.get("options").is_none());
    }

    #[test]
    fn ollama_generate_is_a_chat_unless_raw() {
        let c = Call::parse(
            Api::OllamaGenerate,
            br#"{"prompt":"hi","system":"s","stream":false}"#,
        )
        .unwrap();
        assert!(c.chat && !c.stream);
        assert_eq!(c.model, "default");
        assert_eq!(c.body["messages"][0]["role"], "system");
        assert_eq!(c.body["messages"][1]["content"], "hi");
        let raw = Call::parse(Api::OllamaGenerate, br#"{"prompt":"hi","raw":true}"#).unwrap();
        assert!(!raw.chat);
        assert_eq!(raw.body["prompt"], "hi");
    }

    #[test]
    fn replies_in_each_shape() {
        let reply_of = |api, stream| {
            let call = Call {
                api,
                chat: true,
                model: "tiny".into(),
                body: json!({}),
                stream,
            };
            let (ct, b) = reply(&call, "tiny", &openai_reply());
            (ct, String::from_utf8(b).unwrap())
        };
        let (ct, b) = reply_of(Api::OllamaGenerate, false);
        let v: Value = serde_json::from_str(&b).unwrap();
        assert_eq!(ct, "application/json");
        assert_eq!(v["response"], "Once upon");
        assert_eq!(
            (v["done"].clone(), v["eval_count"].clone()),
            (json!(true), json!(2))
        );
        assert_eq!(v["done_reason"], "length");

        let (ct, b) = reply_of(Api::OllamaChat, true);
        assert_eq!(ct, "application/x-ndjson");
        let lines: Vec<Value> = b
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines[0]["message"]["content"], "Once upon");
        assert_eq!(lines[1]["done"], true);

        let (ct, b) = reply_of(Api::OpenAiChat, true);
        assert_eq!(ct, "text/event-stream");
        assert!(b.contains("\"content\":\"Once upon\"") && b.ends_with("data: [DONE]\n\n"));
    }

    #[test]
    fn caps_tokens_to_what_is_left() {
        let mut c = Call::parse(Api::OpenAiChat, br#"{"messages":[],"max_tokens":100}"#).unwrap();
        c.cap_tokens(10);
        assert_eq!(c.body["max_tokens"], 10);
        let mut c = Call::parse(Api::OpenAiChat, br#"{"messages":[]}"#).unwrap();
        c.cap_tokens(7);
        assert_eq!(c.body["max_tokens"], 7);
    }

    #[test]
    fn dates() {
        assert_eq!(rfc3339(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339(1_795_769_184), "2026-11-27T08:46:24Z");
    }
}
