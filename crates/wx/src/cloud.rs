//! `wx model cloud …`, `wx model where …` and `wx model key …`: cloud models
//! for the ask bar and voice (Settings > Agents, "Where models run";
//! docs/milestones/m4-agents.md, "Cloud models").
//!
//! Keys live in `~/.config/wixzel/keys/<account>` (folder 0700, file 0600),
//! where the model service reads them; `~/.config/wixzel` is hidden from
//! every agent. A key is never put on a command line: curl reads it from
//! its standard input.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{Value, json};

use crate::Result;
use crate::get;

/// A cloud account setup and Settings offer.
pub struct Account {
    /// The key's file name, and the backend's name in `models.json`.
    pub id: &'static str,
    pub name: &'static str,
    /// The model service's backend kind.
    kind: &'static str,
    /// The backend's URL (the model service adds the path).
    url: &'static str,
    /// Where the account lists its models.
    list: &'static str,
    /// Words that mark the account's small, fast models, best first.
    small: &'static [&'static str],
}

/// The same four accounts as setup's "Where should Wixzel think?"
/// (`wx_welcome::CLOUDS`).
pub const ACCOUNTS: &[Account] = &[
    Account {
        id: "anthropic",
        name: "Claude",
        kind: "anthropic",
        url: "https://api.anthropic.com",
        list: "https://api.anthropic.com/v1/models?limit=1000",
        small: &["haiku"],
    },
    Account {
        id: "openai",
        name: "OpenAI",
        kind: "openai",
        url: "https://api.openai.com",
        list: "https://api.openai.com/v1/models",
        small: &["nano", "mini"],
    },
    Account {
        id: "gemini",
        name: "Gemini",
        kind: "openai",
        url: "https://generativelanguage.googleapis.com/v1beta/openai",
        list: "https://generativelanguage.googleapis.com/v1beta/openai/models",
        small: &["flash-lite", "flash"],
    },
    Account {
        id: "openrouter",
        name: "OpenRouter",
        kind: "openai",
        url: "https://openrouter.ai/api/v1",
        list: "https://openrouter.ai/api/v1/models",
        small: &["claude-haiku", "haiku", "flash", "mini"],
    },
];

pub fn account(id: &str) -> Result<&'static Account> {
    ACCOUNTS
        .iter()
        .find(|a| a.id == id)
        .ok_or_else(|| format!("{id} isn't a cloud account Wixzel knows"))
}

/// The system's own jobs that use the model chosen for your requests: the
/// ask bar's planner and voice's cleanup.
const REQUESTERS: &[&str] = &["orchestrator", "voice"];

fn keys_dir(home: &Path) -> PathBuf {
    home.join(".config/wixzel/keys")
}

/// The accounts with a key on this device.
pub fn keyed(home: &Path) -> Vec<&'static str> {
    ACCOUNTS
        .iter()
        .filter(|a| std::fs::symlink_metadata(keys_dir(home).join(a.id)).is_ok_and(|m| m.is_file()))
        .map(|a| a.id)
        .collect()
}

/// A pasted key, as the model service sends it (setup's own check).
pub fn check_key(key: &str) -> Result<&str> {
    let k = key.trim();
    if k.len() < 8 || k.len() > 512 || !k.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("That doesn't look like a key. Copy it again and paste it here.".into());
    }
    Ok(k)
}

/// Saves `key` for `id`: the folder 0700 and the file 0600, written beside
/// and renamed into place, never through a symlink.
fn save_key(home: &Path, id: &str, key: &str) -> Result<()> {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
    let dir = keys_dir(home);
    if let Some(p) = dir.parent() {
        std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
    }
    match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(format!("{}: {e}", dir.display())),
    }
    let meta = std::fs::symlink_metadata(&dir).map_err(|e| e.to_string())?;
    if !meta.is_dir() {
        return Err(format!("{} isn't a folder", dir.display()));
    }
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))
        .map_err(|e| e.to_string())?;
    let tmp = dir.join(format!(".{id}.tmp"));
    let _ = std::fs::remove_file(&tmp);
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
        .open(&tmp)
        .map_err(|e| format!("{}: {e}", tmp.display()))?;
    f.write_all(key.as_bytes()).map_err(|e| e.to_string())?;
    f.sync_all().map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, dir.join(id)).map_err(|e| e.to_string())
}

/// A value for curl's config file, quoted.
fn quoted(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// curl's config for listing `a`'s models with `key` (fed on stdin).
pub fn list_config(a: &Account, key: &str) -> String {
    let mut c = format!("url = {}\n", quoted(a.list));
    if a.kind == "anthropic" {
        c += &format!("header = {}\n", quoted(&format!("x-api-key: {key}")));
        c += "header = \"anthropic-version: 2023-06-01\"\n";
    } else {
        c += &format!(
            "header = {}\n",
            quoted(&format!("Authorization: Bearer {key}"))
        );
    }
    c
}

/// Words in a model's id that mark it as something other than a chat model.
const NOT_CHAT: &[&str] = &[
    "embed",
    "tts",
    "whisper",
    "dall-e",
    "image",
    "audio",
    "realtime",
    "transcribe",
    "moderation",
    "search",
    "davinci",
    "babbage",
    "sora",
    "veo",
    "imagen",
    "aqa",
    "speech",
];

/// The chat models in an account's list, its small, fast one first, then
/// the rest newest first (as listed, or by `created` when given).
pub fn chat_models(a: &Account, v: &Value) -> Vec<String> {
    let mut rows: Vec<(String, i64)> = v["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let id = m["id"].as_str()?;
            let id = id.strip_prefix("models/").unwrap_or(id);
            let lower = id.to_ascii_lowercase();
            let ok = !id.is_empty()
                && id.len() <= 200
                && id.bytes().all(|b| b.is_ascii_graphic())
                && !NOT_CHAT.iter().any(|w| lower.contains(w));
            ok.then(|| (id.to_owned(), m["created"].as_i64().unwrap_or(0)))
        })
        .collect();
    // A stable sort keeps the account's own order where `created` is absent.
    rows.sort_by(|x, y| y.1.cmp(&x.1));
    let mut ids: Vec<String> = Vec::new();
    for (id, _) in rows {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    let small = a.small.iter().find_map(|w| {
        ids.iter()
            .position(|id| id.to_ascii_lowercase().contains(w))
    });
    if let Some(i) = small {
        let s = ids.remove(i);
        ids.insert(0, s);
    }
    ids
}

/// Reads `a`'s model list with the key saved for it.
fn fetch_models(home: &Path, a: &Account) -> Result<Vec<String>> {
    let key = std::fs::read_to_string(keys_dir(home).join(a.id))
        .map_err(|_| format!("There's no {} key on this device.", a.name))?;
    let key = check_key(&key)?;
    let mut child = Command::new("curl")
        .args([
            "-sS",
            "--proto",
            "=https",
            "--max-time",
            "30",
            "-w",
            "\n%{http_code}",
            "-K",
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("curl: {e}"))?;
    if let Some(mut i) = child.stdin.take() {
        i.write_all(list_config(a, key).as_bytes())
            .map_err(|e| e.to_string())?;
    }
    let mut out = String::new();
    if let Some(mut o) = child.stdout.take() {
        o.read_to_string(&mut out).map_err(|e| e.to_string())?;
    }
    let ok = child.wait().map_err(|e| e.to_string())?.success();
    let (body, code) = out.rsplit_once('\n').unwrap_or(("", out.as_str()));
    match code.trim() {
        "200" => {}
        "401" | "403" => return Err(format!("{} didn't accept the key.", a.name)),
        _ if !ok => return Err(format!("Couldn't reach {} (offline?).", a.name)),
        c => return Err(format!("{} answered {c}.", a.name)),
    }
    let v: Value = serde_json::from_str(body)
        .map_err(|_| format!("{}'s list of models didn't make sense.", a.name))?;
    let ids = chat_models(a, &v);
    if ids.is_empty() {
        return Err(format!("{} lists no chat models for this key.", a.name));
    }
    Ok(ids)
}

fn plain_model(m: &str) -> bool {
    !m.is_empty() && m.len() <= 200 && m.bytes().all(|b| b.is_ascii_graphic() && b != b'"')
}

/// `models.json` with `a`'s backend offering `model`, and the ask bar and
/// voice using it when they run in the cloud. Where they run is left as it
/// was (this device, the first time): choosing a model sends nothing out.
pub fn with_cloud(text: &str, a: &Account, model: &str) -> Result<String> {
    if !plain_model(model) {
        return Err(format!("{model:?} isn't a model name"));
    }
    let mut v: Value = if text.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(text).map_err(|e| format!("models.json: {e}"))?
    };
    if !v.is_object() {
        return Err("models.json isn't an object".into());
    }
    let before = place(&v)["where"].as_str().unwrap_or("device").to_owned();
    if !v["backends"].is_object() {
        v["backends"] = json!({});
    }
    v["backends"][a.id] = json!({ "kind": a.kind, "url": a.url, "key_file": a.id,
        "models": [model] });
    if !v["agents"].is_object() {
        v["agents"] = json!({});
    }
    for who in REQUESTERS {
        let e = &mut v["agents"][*who];
        if !e.is_object() {
            *e = json!({ "local": true, "route": "local" });
        }
        e["cloud"] = json!([a.id]);
        e["model"] = model.into();
    }
    let text = serde_json::to_string(&v).map_err(|e| e.to_string())?;
    with_where(&text, &before)
}

/// `models.json` with the ask bar and voice running `place`: "device",
/// "cloud" or "both" (cloud first, this device when offline).
pub fn with_where(text: &str, place: &str) -> Result<String> {
    let mut v: Value = if text.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(text).map_err(|e| format!("models.json: {e}"))?
    };
    if !v.is_object() {
        return Err("models.json isn't an object".into());
    }
    if !v["agents"].is_object() {
        v["agents"] = json!({});
    }
    for who in REQUESTERS {
        let e = &mut v["agents"][*who];
        if !e.is_object() {
            *e = json!({});
        }
        let has_cloud =
            e["model"].is_string() && e["cloud"].as_array().is_some_and(|c| !c.is_empty());
        match place {
            "device" => {
                e["local"] = true.into();
                e["route"] = "local".into();
            }
            "cloud" | "both" if !has_cloud => {
                return Err("Choose a cloud model first.".into());
            }
            "cloud" => {
                e["local"] = false.into();
                e["route"] = "auto".into();
            }
            "both" => {
                e["local"] = true.into();
                e["route"] = "auto".into();
            }
            _ => return Err("where is device, cloud or both".into()),
        }
    }
    serde_json::to_string_pretty(&v).map_err(|e| e.to_string())
}

/// Where the ask bar's planner runs, from its entry: "device", "cloud",
/// "both", or null when it has no model at all; and its cloud model.
pub fn place(installed: &Value) -> Value {
    let e = &installed["agents"]["orchestrator"];
    let local = e["local"] == true;
    let cloud = e["route"] != "local"
        && e["model"].is_string()
        && e["cloud"].as_array().is_some_and(|c| !c.is_empty());
    let place = match (local, cloud) {
        (true, true) => "both",
        (false, true) => "cloud",
        (true, false) => "device",
        (false, false) => return json!({ "where": null, "cloud_model": cloud_model(e) }),
    };
    json!({ "where": place, "cloud_model": cloud_model(e) })
}

fn cloud_model(e: &Value) -> Value {
    match (e["cloud"][0].as_str(), e["model"].as_str()) {
        (Some(a), Some(m)) => json!({ "account": a, "model": m }),
        _ => Value::Null,
    }
}

pub const USAGE: &str = "\
  cloud ACCOUNT [--json]
                       the chat models a cloud account offers with its key,
                       the small, fast one first (ACCOUNT: anthropic, openai,
                       gemini, openrouter)
  cloud use ACCOUNT [MODEL]
                       the ask bar and voice use MODEL (else the small one)
                       when they run in the cloud
  where device|cloud|both
                       where the ask bar and voice run (both: the cloud
                       first, this device when offline)
  key ACCOUNT          saves the key read from standard input";

/// `wx model cloud|where|key …`; `None` when `args` isn't one of these.
pub fn cli(home: &Path, args: &[String], json_out: bool) -> Option<Result<i32>> {
    let words: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .filter(|a| *a != "--json")
        .collect();
    let write = |text: String| crate::models::write_models(home, &text);
    let current = || std::fs::read_to_string(get::models_json(home)).unwrap_or_default();
    Some(match words.as_slice() {
        ["cloud", "use", id, rest @ ..] if rest.len() <= 1 => (|| -> Result<i32> {
            let a = account(id)?;
            let model = match rest.first() {
                Some(m) => (*m).to_owned(),
                None => fetch_models(home, a)?.remove(0),
            };
            write(with_cloud(&current(), a, &model)?)?;
            println!(
                "The ask bar and voice use {model} from {} in the cloud",
                a.name
            );
            Ok(0)
        })(),
        ["cloud", id] => (|| -> Result<i32> {
            let a = account(id)?;
            let ids = fetch_models(home, a)?;
            if json_out {
                println!("{}", json!(ids));
            } else {
                for m in ids {
                    println!("{m}");
                }
            }
            Ok(0)
        })(),
        ["where", place] => (|| -> Result<i32> {
            write(with_where(&current(), place)?)?;
            println!("Your requests run: {place}");
            Ok(0)
        })(),
        ["key", id] => (|| -> Result<i32> {
            let a = account(id)?;
            let mut key = String::new();
            std::io::stdin()
                .take(4096)
                .read_to_string(&mut key)
                .map_err(|e| e.to_string())?;
            save_key(home, a.id, check_key(&key)?)?;
            println!("The {} key is saved", a.name);
            Ok(0)
        })(),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_small_chat_model_comes_first() {
        let claude = account("anthropic").unwrap();
        let v = json!({ "data": [{ "id": "claude-opus-5-5" }, { "id": "claude-sonnet-5-5" },
            { "id": "claude-haiku-5-5" }, { "id": "claude-haiku-4-5" }] });
        assert_eq!(
            chat_models(claude, &v),
            [
                "claude-haiku-5-5",
                "claude-opus-5-5",
                "claude-sonnet-5-5",
                "claude-haiku-4-5"
            ]
        );
        let openai = account("openai").unwrap();
        let v = json!({ "data": [
            { "id": "text-embedding-3", "created": 9 }, { "id": "gpt-x", "created": 5 },
            { "id": "gpt-x-mini", "created": 4 }, { "id": "gpt-x-realtime", "created": 8 },
            { "id": "has space", "created": 7 } ] });
        assert_eq!(chat_models(openai, &v), ["gpt-x-mini", "gpt-x"]);
        let gemini = account("gemini").unwrap();
        let v =
            json!({ "data": [{ "id": "models/gemini-x-pro" }, { "id": "models/gemini-x-flash" }] });
        assert_eq!(chat_models(gemini, &v), ["gemini-x-flash", "gemini-x-pro"]);
        assert!(chat_models(gemini, &json!({ "error": "no" })).is_empty());
        assert!(account("../x").is_err());
    }

    #[test]
    fn the_key_goes_in_curls_config_quoted() {
        let c = list_config(account("anthropic").unwrap(), r#"sk-a"b\c"#);
        assert!(c.contains(r#"header = "x-api-key: sk-a\"b\\c""#));
        assert!(c.contains("anthropic-version"));
        let c = list_config(account("openrouter").unwrap(), "sk-or-1");
        assert!(c.starts_with("url = \"https://openrouter.ai/api/v1/models\"\n"));
        assert!(c.contains("Authorization: Bearer sk-or-1"));
        assert!(check_key(" sk-12345678 \n").is_ok());
        assert!(check_key("short").is_err() && check_key("sk with spaces").is_err());
    }

    #[test]
    fn choosing_a_cloud_model_and_where_requests_run() {
        let start = r#"{"default": "g", "models": {"g": {"file": "/g", "sha256": "x"}},
            "agents": {"orchestrator": {"local": true}, "voice": {"local": true, "route": "local"},
                       "claude": {"local": true}}}"#;
        // Before a cloud model, only this device can be chosen.
        assert!(with_where(start, "cloud").is_err());
        assert!(with_where(start, "both").is_err());
        assert!(with_where(start, "elsewhere").is_err());
        let t = with_cloud(start, account("anthropic").unwrap(), "claude-haiku-5-5").unwrap();
        let v: Value = serde_json::from_str(&t).unwrap();
        assert_eq!(
            v["backends"]["anthropic"],
            json!({ "kind": "anthropic", "url": "https://api.anthropic.com",
                    "key_file": "anthropic", "models": ["claude-haiku-5-5"] })
        );
        assert_eq!(v["agents"]["orchestrator"]["model"], "claude-haiku-5-5");
        assert_eq!(v["agents"]["voice"]["cloud"], json!(["anthropic"]));
        // Another agent's entry is left alone, and nothing goes to the
        // cloud until it's chosen.
        assert_eq!(v["agents"]["claude"], json!({ "local": true }));
        assert_eq!(place(&v)["where"], "device");
        assert_eq!(v["agents"]["orchestrator"]["route"], "local");
        let voice: Value = serde_json::from_str(&with_where(&t, "device").unwrap()).unwrap();
        assert_eq!(voice["agents"]["voice"]["route"], "local");
        assert_eq!(place(&voice)["where"], "device");
        let cloud: Value = serde_json::from_str(&with_where(&t, "cloud").unwrap()).unwrap();
        assert_eq!(cloud["agents"]["voice"]["local"], false);
        assert_eq!(place(&cloud)["where"], "cloud");
        assert_eq!(
            place(&cloud)["cloud_model"],
            json!({ "account": "anthropic", "model": "claude-haiku-5-5" })
        );
        let both: Value = serde_json::from_str(&with_where(&t, "both").unwrap()).unwrap();
        assert_eq!(both["agents"]["orchestrator"]["route"], "auto");
        assert_eq!(place(&both)["where"], "both");
        // Another model later keeps where they run.
        let again = with_cloud(
            &with_where(&t, "cloud").unwrap(),
            account("openai").unwrap(),
            "gpt-x-mini",
        );
        let again: Value = serde_json::from_str(&again.unwrap()).unwrap();
        assert_eq!(place(&again)["where"], "cloud");
        assert_eq!(again["agents"]["voice"]["cloud"], json!(["openai"]));
        assert_eq!(
            again["backends"]["anthropic"]["models"],
            json!(["claude-haiku-5-5"])
        );
        assert_eq!(place(&json!({}))["where"], Value::Null);
        assert!(with_cloud(start, account("openai").unwrap(), "bad name").is_err());
    }
}
