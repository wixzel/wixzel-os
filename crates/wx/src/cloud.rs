//! `wx model cloud …`, `wx model job …`, `wx model offline …` and `wx model
//! key …`: cloud accounts (Settings > AI Models) and the model each job uses
//! (Settings > Agents, "Models for each job"; docs/milestones/m4-agents.md).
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

/// The system's own jobs that get a model in Settings > Agents, and the
/// agent entry each one uses: the ask bar's planner and voice's cleanup.
pub const JOBS: &[(&str, &str)] = &[("ask", "orchestrator"), ("voice", "voice")];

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
    rows.sort_by_key(|x| std::cmp::Reverse(x.1));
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

/// A model's name as its account shows it (Anthropic's `display_name`,
/// OpenRouter's `name`), or its id.
pub fn model_name(v: &Value, id: &str) -> String {
    v["data"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|m| {
            m["id"]
                .as_str()
                .is_some_and(|x| x.strip_prefix("models/").unwrap_or(x) == id)
        })
        .and_then(|m| m["display_name"].as_str().or(m["name"].as_str()))
        .filter(|n| !n.is_empty() && n.len() <= 120 && !n.contains('\n'))
        .unwrap_or(id)
        .to_owned()
}

/// Reads `a`'s model list with the key saved for it: ids and names.
fn fetch_models(home: &Path, a: &Account) -> Result<Vec<(String, String)>> {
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
    Ok(ids
        .into_iter()
        .map(|id| {
            let n = model_name(&v, &id);
            (id, n)
        })
        .collect())
}

fn plain_model(m: &str) -> bool {
    !m.is_empty() && m.len() <= 200 && m.bytes().all(|b| b.is_ascii_graphic() && b != b'"')
}

fn parse(text: &str) -> Result<Value> {
    let v: Value = if text.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(text).map_err(|e| format!("models.json: {e}"))?
    };
    if !v.is_object() {
        return Err("models.json isn't an object".into());
    }
    Ok(v)
}

fn agent_of(job: &str) -> Result<&'static str> {
    JOBS.iter()
        .find(|(j, _)| *j == job)
        .map(|(_, a)| *a)
        .ok_or_else(|| format!("{job} isn't a job (ask or voice)"))
}

/// Whether a job's entry sends it to the cloud.
fn in_cloud(e: &Value) -> bool {
    e["route"] != "local"
        && e["model"].is_string()
        && e["cloud"].as_array().is_some_and(|c| !c.is_empty())
}

/// Whether jobs in the cloud fall back to this device when it can't be
/// reached: as the cloud jobs already are, else on.
fn offline_now(v: &Value) -> bool {
    !JOBS
        .iter()
        .map(|(_, a)| &v["agents"][*a])
        .any(|e| in_cloud(e) && e["local"] == false)
}

/// `models.json` with `job` (ask or voice) using `choice`: `local:NAME`, a
/// model on this device, or `cloud:ACCOUNT/MODEL`, which adds the model to
/// that account's backend. Other entries are left alone.
pub fn with_job(text: &str, job: &str, choice: &str) -> Result<String> {
    let who = agent_of(job)?;
    let mut v = parse(text)?;
    let offline = offline_now(&v);
    if !v["agents"].is_object() {
        v["agents"] = json!({});
    }
    let mut e = v["agents"][who].take();
    if !e.is_object() {
        e = json!({});
    }
    let o = e.as_object_mut().ok_or("not an object")?;
    if let Some(name) = choice.strip_prefix("local:") {
        if !v["models"][name].is_object() {
            return Err(format!("{name} isn't on this device"));
        }
        o.remove("cloud");
        o.insert("local".into(), true.into());
        o.insert("route".into(), "local".into());
        o.insert("model".into(), name.into());
    } else if let Some((id, model)) = choice
        .strip_prefix("cloud:")
        .and_then(|c| c.split_once('/'))
    {
        let a = account(id)?;
        if !plain_model(model) {
            return Err(format!("{model:?} isn't a model name"));
        }
        if !v["backends"].is_object() {
            v["backends"] = json!({});
        }
        let b = &mut v["backends"][a.id];
        if !b.is_object() || b["kind"] != a.kind || b["url"] != a.url {
            *b = json!({ "kind": a.kind, "url": a.url, "key_file": a.id, "models": [] });
        }
        if !b["models"].is_array() {
            b["models"] = json!([]);
        }
        if let Some(ms) = b["models"].as_array_mut()
            && !ms.iter().any(|m| m == model)
        {
            ms.push(model.into());
        }
        o.insert("cloud".into(), json!([a.id]));
        o.insert("local".into(), offline.into());
        o.insert("route".into(), "auto".into());
        o.insert("model".into(), model.into());
    } else {
        return Err("choose local:NAME or cloud:ACCOUNT/MODEL".into());
    }
    v["agents"][who] = e;
    serde_json::to_string_pretty(&v).map_err(|e| e.to_string())
}

/// `models.json` with every job in the cloud using this device when the
/// cloud can't be reached (`on`), or not answering then.
pub fn with_offline(text: &str, on: bool) -> Result<String> {
    let mut v = parse(text)?;
    for (_, who) in JOBS {
        let e = &mut v["agents"][*who];
        if in_cloud(e) {
            e["local"] = on.into();
        }
    }
    serde_json::to_string_pretty(&v).map_err(|e| e.to_string())
}

/// `models.json` without account `id`: its backend goes, every agent loses
/// it, and a job that used it goes back to the model on this device.
pub fn without_account(text: &str, id: &str) -> Result<String> {
    let mut v = parse(text)?;
    if let Some(b) = v["backends"].as_object_mut() {
        b.remove(id);
    }
    if let Some(agents) = v["agents"].as_object_mut() {
        for (who, e) in agents.iter_mut() {
            let Some(c) = e["cloud"].as_array_mut() else {
                continue;
            };
            let had = c.iter().any(|x| x == id);
            c.retain(|x| x != id);
            if had && JOBS.iter().any(|(_, a)| a == who) {
                *e = json!({ "local": true, "route": "local" });
            } else if had && let Some(o) = e.as_object_mut() {
                // Its own model was on that account.
                if !o
                    .get("cloud")
                    .and_then(Value::as_array)
                    .is_some_and(|c| !c.is_empty())
                {
                    o.remove("model");
                }
            }
        }
    }
    serde_json::to_string_pretty(&v).map_err(|e| e.to_string())
}

/// `models.json` with the ask bar and voice both on `model` from `a`
/// (setup's Cloud or Both).
pub fn with_cloud(text: &str, a: &Account, model: &str) -> Result<String> {
    let mut t = text.to_owned();
    for (job, _) in JOBS {
        t = with_job(&t, job, &format!("cloud:{}/{model}", a.id))?;
    }
    Ok(t)
}

/// What each job uses, for Settings: `{ask: {kind, account, model}, voice:
/// …}` (kind "local" or "cloud", or null with no model at all), and
/// `offline`: whether jobs in the cloud fall back to this device (null when
/// none is in the cloud).
pub fn jobs(installed: &Value) -> Value {
    let default = installed["default"]
        .as_str()
        .filter(|d| installed["models"][*d].is_object());
    let mut out = serde_json::Map::new();
    let mut any_cloud = false;
    for (job, who) in JOBS {
        let e = &installed["agents"][*who];
        let row = if in_cloud(e) {
            any_cloud = true;
            json!({ "kind": "cloud", "account": e["cloud"][0], "model": e["model"] })
        } else if e["local"] == true {
            let own = e["model"]
                .as_str()
                .filter(|m| installed["models"][*m].is_object());
            match own.or(default) {
                Some(m) => json!({ "kind": "local", "model": m }),
                None => json!({ "kind": null }),
            }
        } else {
            json!({ "kind": null })
        };
        out.insert((*job).into(), row);
    }
    let offline = if any_cloud {
        Value::Bool(offline_now(installed))
    } else {
        Value::Null
    };
    json!({ "jobs": out, "offline": offline })
}

/// When each account's key was saved (seconds since 1970).
pub fn keys_added(home: &Path) -> Value {
    let mut m = serde_json::Map::new();
    for id in keyed(home) {
        let t = std::fs::symlink_metadata(keys_dir(home).join(id))
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs());
        m.insert(id.into(), json!(t));
    }
    Value::Object(m)
}

/// Deletes `id`'s key and takes the account out of `models.json`.
fn remove_key(home: &Path, id: &str) -> Result<()> {
    match std::fs::remove_file(keys_dir(home).join(id)) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.to_string()),
    }
    let text = std::fs::read_to_string(get::models_json(home)).unwrap_or_default();
    crate::models::write_models(home, &without_account(&text, id)?)
}

pub const USAGE: &str = "\
  cloud ACCOUNT [--json]
                       the chat models a cloud account offers with its key,
                       the small, fast one first (ACCOUNT: anthropic, openai,
                       gemini, openrouter)
  cloud use ACCOUNT [MODEL]
                       the ask bar and voice both use MODEL (else the small
                       one) from ACCOUNT
  job ask|voice local:NAME|cloud:ACCOUNT/MODEL
                       the model one job uses
  offline on|off       whether jobs in the cloud use the model on this
                       device when the cloud can't be reached
  key ACCOUNT          saves the key read from standard input
  key ACCOUNT --remove deletes it; jobs using it go back to this device";

/// `wx model cloud|job|offline|key …`; `None` when `args` isn't one of these.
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
                None => fetch_models(home, a)?.remove(0).0,
            };
            write(with_cloud(&current(), a, &model)?)?;
            println!("The ask bar and voice use {model} from {}", a.name);
            Ok(0)
        })(),
        ["cloud", id] => (|| -> Result<i32> {
            let a = account(id)?;
            let ids = fetch_models(home, a)?;
            if json_out {
                let rows: Vec<Value> = ids
                    .iter()
                    .map(|(id, name)| json!({ "id": id, "name": name }))
                    .collect();
                println!("{}", Value::Array(rows));
            } else {
                for (id, name) in ids {
                    println!("{id:<40} {name}");
                }
            }
            Ok(0)
        })(),
        ["job", job, choice] => (|| -> Result<i32> {
            write(with_job(&current(), job, choice)?)?;
            println!("The {job} job uses {choice}");
            Ok(0)
        })(),
        ["offline", on @ ("on" | "off")] => (|| -> Result<i32> {
            write(with_offline(&current(), *on == "on")?)?;
            println!("Offline, jobs in the cloud use this device: {on}");
            Ok(0)
        })(),
        ["key", id, "--remove"] => (|| -> Result<i32> {
            let a = account(id)?;
            remove_key(home, a.id)?;
            println!("The {} key is removed", a.name);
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
    fn each_job_gets_a_local_or_cloud_model() {
        let start = r#"{"default": "g", "models": {"g": {"file": "/g", "sha256": "x"},
                                                  "q": {"file": "/q", "sha256": "y"}},
            "agents": {"orchestrator": {"local": true, "tokens_per_task": 9},
                       "voice": {"local": true, "route": "local"},
                       "claude": {"local": true}}}"#;
        let v: Value = serde_json::from_str(start).unwrap();
        assert_eq!(
            jobs(&v),
            json!({ "jobs": { "ask": { "kind": "local", "model": "g" },
                              "voice": { "kind": "local", "model": "g" } },
                    "offline": null })
        );
        assert!(with_job(start, "ask", "local:nope").is_err());
        assert!(with_job(start, "terminal", "local:g").is_err());
        assert!(with_job(start, "ask", "cloud:../x/m").is_err());
        assert!(with_job(start, "ask", "cloud:openai/bad name").is_err());
        assert!(with_job(start, "ask", "g").is_err());

        let t = with_job(start, "ask", "cloud:anthropic/claude-haiku-5-5").unwrap();
        let t = with_job(&t, "voice", "local:q").unwrap();
        let v: Value = serde_json::from_str(&t).unwrap();
        assert_eq!(
            v["backends"]["anthropic"],
            json!({ "kind": "anthropic", "url": "https://api.anthropic.com",
                    "key_file": "anthropic", "models": ["claude-haiku-5-5"] })
        );
        // The rest of the entry stays; offline it falls back to this device.
        assert_eq!(
            v["agents"]["orchestrator"],
            json!({ "local": true, "route": "auto", "cloud": ["anthropic"],
                    "model": "claude-haiku-5-5", "tokens_per_task": 9 })
        );
        assert_eq!(
            v["agents"]["voice"],
            json!({ "local": true, "route": "local", "model": "q" })
        );
        assert_eq!(v["agents"]["claude"], json!({ "local": true }));
        assert_eq!(
            jobs(&v),
            json!({ "jobs": { "ask": { "kind": "cloud", "account": "anthropic",
                                       "model": "claude-haiku-5-5" },
                              "voice": { "kind": "local", "model": "q" } },
                    "offline": true })
        );

        // Offline off: the cloud job may not use this device at all; a
        // second model for the same account joins its backend.
        let off = with_offline(&t, false).unwrap();
        let off: Value = serde_json::from_str(&off).unwrap();
        assert_eq!(off["agents"]["orchestrator"]["local"], false);
        assert_eq!(off["agents"]["voice"]["local"], true);
        assert_eq!(jobs(&off)["offline"], false);
        let two = with_job(&off.to_string(), "voice", "cloud:anthropic/claude-opus-5-5").unwrap();
        let two: Value = serde_json::from_str(&two).unwrap();
        assert_eq!(two["agents"]["voice"]["local"], false);
        assert_eq!(
            two["backends"]["anthropic"]["models"],
            json!(["claude-haiku-5-5", "claude-opus-5-5"])
        );

        // Removing the account sends its jobs back to this device.
        let gone: Value =
            serde_json::from_str(&without_account(&two.to_string(), "anthropic").unwrap()).unwrap();
        assert!(gone["backends"]["anthropic"].is_null());
        assert_eq!(
            gone["agents"]["voice"],
            json!({ "local": true, "route": "local" })
        );
        assert_eq!(
            jobs(&gone)["jobs"]["ask"],
            json!({ "kind": "local", "model": "g" })
        );

        // Setup's Cloud: both jobs on one model.
        let both = with_cloud(start, account("openai").unwrap(), "gpt-x-mini").unwrap();
        let both: Value = serde_json::from_str(&both).unwrap();
        assert_eq!(both["agents"]["voice"]["cloud"], json!(["openai"]));
        assert_eq!(both["agents"]["orchestrator"]["model"], "gpt-x-mini");
        assert_eq!(both["backends"]["openai"]["models"], json!(["gpt-x-mini"]));
        assert_eq!(jobs(&json!({}))["jobs"]["ask"], json!({ "kind": null }));
    }

    #[test]
    fn models_show_by_their_own_names() {
        let v = json!({ "data": [
            { "id": "claude-haiku-5-5", "display_name": "Claude Haiku 5.5" },
            { "id": "models/gemini-x", "name": "Gemini X" }, { "id": "gpt-x" } ] });
        assert_eq!(model_name(&v, "claude-haiku-5-5"), "Claude Haiku 5.5");
        assert_eq!(model_name(&v, "gemini-x"), "Gemini X");
        assert_eq!(model_name(&v, "gpt-x"), "gpt-x");
    }
}
