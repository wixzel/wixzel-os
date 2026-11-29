//! `wx model`: the models that run on this device (Settings > Agents, "On
//! this device"; docs/milestones/m4-agents.md, Part 2 item 1).
//!
//! Three places a model comes from, each pinned to a SHA-256 before it's
//! used, so the model service's hash check (m2-model-service.md) always has
//! something to check against:
//!
//! - **The catalogue** (`/usr/share/wixzel/get-more.json`, `wx get`):
//!   reviewed entries, pinned to a revision and a hash in the image.
//! - **Latest** (`wx model latest`): the newest GGUF repositories of
//!   Hugging Face's `ggml-org` (llama.cpp's own organisation, so they run on
//!   the engine). Picking one reads the repository at its current revision
//!   and pins that revision and the file's SHA-256 from Hugging Face's own
//!   listing before downloading.
//! - **Your own** (`wx model add PATH|URL`): a `.gguf` on this device or at
//!   an HTTPS address; its SHA-256 is taken when it's added (or given with
//!   `--sha256`), and a file that changes later is refused by the service.
//!
//! Files go in `~/.local/share/wixzel/models` (outside every sandbox), and
//! `~/.config/wixzel/models.json` gets the entry (the first one becomes the
//! default). While a download runs, `~/.local/state/wixzel/models/NAME.lock`
//! is held and `NAME.json` says what's coming, so `wx model list` can show
//! how far it is; a failure leaves `NAME.error`. `wx model cancel NAME`
//! leaves `NAME.cancel`, which the download sees within a fifth of a
//! second: it stops curl, deletes the `.part` file and clears its notes.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{Value, json};

use crate::Result;
use crate::get::{self, How};

/// Where Hugging Face's API is (a test can point elsewhere).
fn hf_api() -> String {
    std::env::var("WX_HF_API").unwrap_or_else(|_| "https://huggingface.co".into())
}

fn state_dir(home: &Path) -> PathBuf {
    home.join(".local/state/wixzel/models")
}

/// A model name: plain, short, and safe as a file name.
pub fn plain(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "-_.".contains(c))
        && !s.starts_with(['-', '.'])
}

/// A plain model name from a repository or file name: "Qwen3-4B-GGUF" →
/// "qwen3-4b".
pub fn name_from(s: &str) -> String {
    let base = s.rsplit('/').next().unwrap_or(s);
    let base = base.strip_suffix(".gguf").unwrap_or(base);
    let base = base
        .strip_suffix("-GGUF")
        .or_else(|| base.strip_suffix("-gguf"))
        .unwrap_or(base);
    let mut out = String::new();
    for c in base.chars() {
        let c = c.to_ascii_lowercase();
        if c.is_ascii_alphanumeric() || c == '.' || c == '_' {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_matches(['-', '.']).to_owned();
    out.chars().take(64).collect()
}

/// The file to take from a repository's GGUF files (name, size, SHA-256):
/// a 4-bit one that runs on a small machine, by preference; never the
/// vision projector or the speculative-decoding head.
pub fn pick_gguf(files: &[(String, u64, String)]) -> Option<&(String, u64, String)> {
    let usable: Vec<&(String, u64, String)> = files
        .iter()
        .filter(|(n, _, sha)| {
            let l = n.to_lowercase();
            l.ends_with(".gguf")
                && !l.starts_with("mmproj")
                && !l.starts_with("mtp")
                && !l.contains("/mmproj")
                && get::hex64(sha)
        })
        .collect();
    for want in ["q4_k_m", "q4_0", "iq4_xs", "q4_k_s", "iq4_nl"] {
        if let Some(f) = usable
            .iter()
            .find(|(n, _, _)| n.to_lowercase().contains(want))
        {
            return Some(*f);
        }
    }
    usable.into_iter().min_by_key(|(_, size, _)| *size)
}

/// Hugging Face's model list, newest first, as {repo, title, created}: only
/// GGUF repositories.
pub fn parse_latest(v: &Value) -> Vec<Value> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let repo = m["id"].as_str().or_else(|| m["modelId"].as_str())?;
            let (_, name) = repo.split_once('/')?;
            if !name.to_lowercase().ends_with("-gguf") || !repo_ok(repo) {
                return None;
            }
            let title = name[..name.len() - 5].replace('-', " ");
            Some(json!({
                "repo": repo,
                "title": title,
                "created": m["createdAt"].as_str().unwrap_or(""),
            }))
        })
        .collect()
}

/// `owner/name`, nothing that could step out of the API's path.
fn repo_ok(repo: &str) -> bool {
    let mut parts = repo.split('/');
    let ok = |p: Option<&str>| {
        p.is_some_and(|p| {
            !p.is_empty()
                && p.len() <= 96
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
                && !p.starts_with('.')
        })
    };
    ok(parts.next()) && ok(parts.next()) && parts.next().is_none()
}

fn fetch_json(url: &str) -> Result<Value> {
    let out = Command::new("curl")
        .args([
            "-fsSL",
            "--proto",
            "=https",
            "--retry",
            "2",
            "--max-time",
            "30",
        ])
        .arg(url)
        .output()
        .map_err(|e| format!("curl: {e}"))?;
    if !out.status.success() {
        return Err("couldn't reach Hugging Face (offline?)".into());
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("Hugging Face's answer: {e}"))
}

/// The newest GGUF repositories from llama.cpp's own organisation.
pub fn latest() -> Result<Vec<Value>> {
    let v = fetch_json(&format!(
        "{}/api/models?author=ggml-org&filter=gguf&sort=createdAt&direction=-1&limit=40",
        hf_api()
    ))?;
    Ok(parse_latest(&v))
}

/// A repository's model, pinned: (name, title, url, sha256, size).
fn resolve_hf(repo: &str) -> Result<(String, String, String, String, u64)> {
    if !repo_ok(repo) {
        return Err(format!("{repo} isn't a Hugging Face repository"));
    }
    let api = hf_api();
    let info = fetch_json(&format!("{api}/api/models/{repo}"))?;
    let rev = info["sha"]
        .as_str()
        .filter(|s| s.len() == 40 && s.chars().all(|c| c.is_ascii_hexdigit()))
        .ok_or("Hugging Face gave no revision")?
        .to_owned();
    let tree = fetch_json(&format!("{api}/api/models/{repo}/tree/{rev}"))?;
    let files: Vec<(String, u64, String)> = tree
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| {
            Some((
                f["path"].as_str()?.to_owned(),
                f["lfs"]["size"].as_u64().or(f["size"].as_u64())?,
                f["lfs"]["oid"].as_str()?.to_lowercase(),
            ))
        })
        .collect();
    let (file, size, sha) = pick_gguf(&files)
        .cloned()
        .ok_or(format!("{repo} has no model file Wixzel can run"))?;
    let name = name_from(repo);
    if !plain(&name) {
        return Err(format!("{repo}: no usable name"));
    }
    let title = repo
        .split_once('/')
        .map_or(repo, |(_, n)| n)
        .trim_end_matches("-GGUF")
        .replace('-', " ");
    Ok((
        name,
        title,
        format!("{api}/{repo}/resolve/{rev}/{file}"),
        sha,
        size,
    ))
}

/// What's coming, for `list` while it downloads.
fn note_coming(home: &Path, name: &str, title: &str, size: Option<u64>) {
    let d = state_dir(home);
    let _ = std::fs::create_dir_all(&d);
    let _ = std::fs::remove_file(d.join(format!("{name}.error")));
    let _ = std::fs::write(
        d.join(format!("{name}.json")),
        json!({ "title": title, "size": size }).to_string(),
    );
}

/// Holds `name`'s download lock: one download of a model at a time.
fn lock(home: &Path, name: &str) -> Result<File> {
    let d = state_dir(home);
    std::fs::create_dir_all(&d).map_err(|e| format!("{}: {e}", d.display()))?;
    let p = d.join(format!("{name}.lock"));
    let f = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&p)
        .map_err(|e| format!("{}: {e}", p.display()))?;
    match f.try_lock() {
        Ok(()) => Ok(f),
        Err(std::fs::TryLockError::WouldBlock) => {
            eprintln!("{name} is already being downloaded; waiting for it…");
            f.lock().map_err(|e| format!("{}: {e}", p.display()))?;
            Ok(f)
        }
        Err(std::fs::TryLockError::Error(e)) => Err(format!("{}: {e}", p.display())),
    }
}

fn downloading(home: &Path, name: &str) -> bool {
    let p = state_dir(home).join(format!("{name}.lock"));
    std::fs::OpenOptions::new()
        .write(true)
        .open(p)
        .is_ok_and(|f| matches!(f.try_lock(), Err(std::fs::TryLockError::WouldBlock)))
}

/// How far `name`'s download is while it runs: the bytes that have arrived
/// (the `.part` file's size, as `list` reads it) and the size it's expected
/// to be, if known. None when no download of it is under way.
pub(crate) fn progress(home: &Path, name: &str) -> Option<(u64, Option<u64>)> {
    if !plain(name) || !downloading(home, name) {
        return None;
    }
    let received = std::fs::metadata(get::models_dir(home).join(format!("{name}.gguf.part")))
        .map_or(0, |m| m.len());
    let size = std::fs::read_to_string(state_dir(home).join(format!("{name}.json")))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v["size"].as_u64());
    Some((received, size))
}

fn installed_models(home: &Path) -> Value {
    std::fs::read_to_string(get::models_json(home))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .unwrap_or(Value::Null)
}

pub(crate) fn write_models(home: &Path, text: &str) -> Result<()> {
    let cfg = get::models_json(home);
    if let Some(d) = cfg.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let tmp = cfg.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &cfg).map_err(|e| e.to_string())?;
    // The model service reads models.json when it starts; started here if
    // it wasn't running, so a new model is usable at once.
    let _ = Command::new("systemctl")
        .args(["--user", "restart", "wixzel-model.service"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    Ok(())
}

/// Downloads `url` as model `name`, refused unless its SHA-256 is `sha256`
/// (or, with none given, pinned to what arrived), then adds it.
pub fn download(
    home: &Path,
    name: &str,
    title: &str,
    url: &str,
    sha256: Option<&str>,
    size: Option<u64>,
    context: u64,
) -> Result<()> {
    if !plain(name) {
        return Err(format!("{name:?} isn't a usable model name"));
    }
    if !url.starts_with("https://") || url.contains(char::is_whitespace) {
        return Err("a model is only downloaded over https".into());
    }
    if let Some(s) = sha256
        && !get::hex64(s)
    {
        return Err("the SHA-256 should be 64 hex digits".into());
    }
    let _lock = lock(home, name)?;
    // A cancel meant for an earlier download isn't for this one.
    let cancel = state_dir(home).join(format!("{name}.cancel"));
    let _ = std::fs::remove_file(&cancel);
    if installed_models(home)["models"][name].is_object() {
        return Ok(());
    }
    note_coming(home, name, title, size);
    let mut cancelled = false;
    let r = (|| {
        let dir = get::models_dir(home);
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let file = dir.join(format!("{name}.gguf"));
        let part = dir.join(format!("{name}.gguf.part"));
        let mut curl = Command::new("curl")
            .args(["-fL", "--proto", "=https", "--retry", "3", "-C", "-", "-o"])
            .arg(&part)
            .arg(url)
            .spawn()
            .map_err(|e| format!("curl: {e}"))?;
        let ok = loop {
            if let Some(status) = curl.try_wait().map_err(|e| format!("curl: {e}"))? {
                break status.success();
            }
            if cancel.exists() {
                let _ = curl.kill();
                let _ = curl.wait();
                let _ = std::fs::remove_file(&part);
                cancelled = true;
                return Err(format!("{title} was cancelled"));
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        };
        if !ok {
            return Err(format!("couldn't download {title} (offline?)"));
        }
        let got = get::sha256_of(&part)?;
        if let Some(want) = sha256
            && got != want.to_lowercase()
        {
            let _ = std::fs::remove_file(&part);
            return Err(format!(
                "{title}: the file isn't the one expected, so it's refused"
            ));
        }
        std::fs::rename(&part, &file).map_err(|e| e.to_string())?;
        let text = std::fs::read_to_string(get::models_json(home)).unwrap_or_default();
        write_models(home, &get::with_model(&text, name, &file, &got, context)?)
    })();
    let d = state_dir(home);
    match &r {
        Ok(()) => {
            let _ = std::fs::remove_file(d.join(format!("{name}.json")));
        }
        // Nothing is left of a cancelled one: no row, no error.
        Err(_) if cancelled => clear_notes(home, name),
        Err(e) => {
            let _ = std::fs::write(d.join(format!("{name}.error")), e);
        }
    }
    r
}

/// Forgets a download that isn't running: its notes, its error, its lock
/// file and what arrived.
fn clear_notes(home: &Path, name: &str) {
    let d = state_dir(home);
    for ext in ["json", "error", "cancel", "lock"] {
        let _ = std::fs::remove_file(d.join(format!("{name}.{ext}")));
    }
    let _ = std::fs::remove_file(get::models_dir(home).join(format!("{name}.gguf.part")));
}

/// `wx model cancel NAME`: stops `name`'s download and deletes what
/// arrived; a failed or stale one is cleared away. Waits up to ten seconds
/// for the download to stop.
pub fn cancel(home: &Path, name: &str) -> Result<()> {
    if !plain(name) {
        return Err(format!("{name:?} isn't a model name"));
    }
    let d = state_dir(home);
    let known = d.join(format!("{name}.lock")).exists()
        || d.join(format!("{name}.json")).exists()
        || d.join(format!("{name}.error")).exists();
    if !known {
        return Err(format!("{name} isn't being downloaded"));
    }
    if downloading(home, name) {
        std::fs::write(d.join(format!("{name}.cancel")), b"")
            .map_err(|e| format!("{}: {e}", d.display()))?;
        let mut waited = 0;
        while downloading(home, name) {
            if waited >= 50 {
                return Err(format!("{name}'s download didn't stop"));
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
            waited += 1;
        }
    }
    clear_notes(home, name);
    Ok(())
}

/// A model file already on this device, pinned to its SHA-256 now.
fn add_file(home: &Path, path: &Path, name: &str, context: u64) -> Result<()> {
    let path = std::fs::canonicalize(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !path.is_file() || path.extension().and_then(|e| e.to_str()) != Some("gguf") {
        return Err(format!("{} isn't a .gguf model file", path.display()));
    }
    let sha = get::sha256_of(&path)?;
    let text = std::fs::read_to_string(get::models_json(home)).unwrap_or_default();
    write_models(home, &get::with_model(&text, name, &path, &sha, context)?)
}

/// models.json with `name` as the default; it must be there.
pub fn with_default(text: &str, name: &str) -> Result<String> {
    let mut v: Value = serde_json::from_str(text).map_err(|e| format!("models.json: {e}"))?;
    if !v["models"][name].is_object() {
        return Err(format!("{name} isn't installed"));
    }
    v["default"] = name.into();
    if let Value::Object(top) = &mut v {
        get::grant_local_users(top)?;
    }
    serde_json::to_string_pretty(&v).map_err(|e| e.to_string())
}

/// Who may use the local model for the user's requests (the ask bar's
/// planner and voice's cleanup), and the cloud accounts `models.json` names.
/// The ask bar and voice only ask for the `default` model, so a cloud
/// account isn't used by them yet.
pub fn requests(installed: &Value) -> Value {
    let has_default = installed["default"]
        .as_str()
        .is_some_and(|d| installed["models"][d].is_object());
    let local =
        |who: &str| has_default && installed["agents"][who]["local"].as_bool() == Some(true);
    let cloud: Vec<&String> = installed["backends"]
        .as_object()
        .map(|b| b.keys().collect())
        .unwrap_or_default();
    let mut out = json!({ "requests": { "ask": local("orchestrator"), "voice": local("voice") },
        "cloud": cloud });
    let jobs = crate::cloud::jobs(installed);
    out["jobs"] = jobs["jobs"].clone();
    out["offline"] = jobs["offline"].clone();
    out
}

/// models.json without local model `name`, and its file when it's one of
/// ours (in `ours`) to delete. A job that used it goes back to the default;
/// the default moves to another installed model, or none.
pub fn without_model(text: &str, name: &str, ours: &Path) -> Result<(String, Option<PathBuf>)> {
    let mut v: Value = serde_json::from_str(text).map_err(|e| format!("models.json: {e}"))?;
    let Some(m) = v["models"].as_object_mut().and_then(|m| m.remove(name)) else {
        return Err(format!("{name} isn't on this device"));
    };
    let file = m["file"]
        .as_str()
        .map(PathBuf::from)
        .filter(|f| f.parent() == Some(ours));
    if v["default"] == name {
        let next = v["models"]
            .as_object()
            .and_then(|m| m.keys().next().cloned());
        match next {
            Some(n) => v["default"] = n.into(),
            None => {
                if let Some(o) = v.as_object_mut() {
                    o.remove("default");
                }
            }
        }
    }
    if let Some(agents) = v["agents"].as_object_mut() {
        for e in agents.values_mut() {
            if e["model"] == name
                && let Some(o) = e.as_object_mut()
            {
                o.remove("model");
            }
        }
    }
    Ok((
        serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?,
        file,
    ))
}

/// Everything `list` shows: installed models, the catalogue's, and any
/// download under way or failed. `received` gives a part file's size.
pub fn view(
    installed: &Value,
    offers: &[get::Offer],
    coming: &[(String, Value, bool, Option<String>)],
    received: impl Fn(&str) -> Option<u64>,
) -> Value {
    let default = installed["default"].as_str().unwrap_or("");
    let mut rows: Vec<Value> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let empty = serde_json::Map::new();
    let have = installed["models"].as_object().unwrap_or(&empty);
    let catalogue: Vec<(&get::Offer, &str)> = offers
        .iter()
        .filter_map(|o| match &o.how {
            How::Model { name, .. } => Some((o, name.as_str())),
            How::Flatpak(_) => None,
        })
        .collect();
    let mut push = |name: &str, row: Value| {
        if !seen.iter().any(|s| s == name) {
            seen.push(name.to_owned());
            rows.push(row);
        }
    };
    // Installed first, the default at the top.
    let mut names: Vec<&String> = have.keys().collect();
    names.sort_by_key(|n| (n.as_str() != default, n.to_string()));
    for n in names {
        let from = catalogue.iter().find(|(_, m)| *m == n.as_str());
        push(
            n.as_str(),
            json!({
                "name": n,
                "title": from.map_or_else(|| n.to_string(), |(o, _)| o.title.clone()),
                "about": from.map_or("", |(o, _)| o.about.as_str()),
                "state": "installed",
                "default": n == default,
                "id": from.map(|(o, _)| o.id.clone()),
            }),
        );
    }
    for (n, note, busy, error) in coming {
        let size = note["size"].as_u64();
        let row = if *busy {
            json!({ "name": n, "title": note["title"], "state": "downloading",
                    "size": size, "received": received(n.as_str()).unwrap_or(0) })
        } else if let Some(e) = error {
            json!({ "name": n, "title": note["title"], "state": "failed", "error": e,
                    "size": size })
        } else {
            continue;
        };
        let id = catalogue
            .iter()
            .find(|(_, m)| *m == n.as_str())
            .map(|(o, _)| o.id.clone());
        let mut row = row;
        row["id"] = id.into();
        push(n.as_str(), row);
    }
    for (o, n) in &catalogue {
        push(
            n,
            json!({
                "name": n, "title": o.title, "about": o.about, "state": "available",
                "size": o.size_mb.map(|m| m << 20), "id": o.id,
            }),
        );
    }
    let default = if default.is_empty() {
        Value::Null
    } else {
        default.into()
    };
    let mut out = requests(installed);
    out["default"] = default;
    out["models"] = rows.into();
    out
}

fn list(home: &Path, offers: &[get::Offer]) -> Value {
    let d = state_dir(home);
    let mut coming = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&d) {
        for e in entries.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("lock") {
                continue;
            }
            let Some(name) = p.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if !plain(name) {
                continue;
            }
            let note = std::fs::read_to_string(d.join(format!("{name}.json")))
                .ok()
                .and_then(|t| serde_json::from_str(&t).ok())
                .unwrap_or(json!({ "title": name }));
            let error = std::fs::read_to_string(d.join(format!("{name}.error"))).ok();
            coming.push((name.to_owned(), note, downloading(home, name), error));
        }
    }
    let dir = get::models_dir(home);
    let mut v = view(&installed_models(home), offers, &coming, |n| {
        std::fs::metadata(dir.join(format!("{n}.gguf.part")))
            .ok()
            .map(|m| m.len())
    });
    // Each installed model's size on disk.
    let have = installed_models(home);
    if let Some(rows) = v["models"].as_array_mut() {
        for r in rows.iter_mut().filter(|r| r["state"] == "installed") {
            let name = r["name"].as_str().unwrap_or("").to_owned();
            let size = have["models"][&name]["file"]
                .as_str()
                .and_then(|f| std::fs::metadata(f).ok())
                .map(|m| m.len());
            r["size"] = json!(size);
        }
    }
    // The cloud accounts with a key here, and when each was saved, for
    // Settings > AI Models.
    v["keys"] = json!(crate::cloud::keyed(home));
    v["keys_added"] = crate::cloud::keys_added(home);
    v
}

const USAGE: &str = "\
usage: wx model COMMAND

  list [--json]        the models on this device, the catalogue's, and any
                       download under way (with how much has arrived)
  latest [--json]      the newest models llama.cpp's organisation publishes
                       on Hugging Face
  get ID | hf:OWNER/REPO
                       download one, checked against its pinned SHA-256
  add PATH|URL [--sha256 HEX] [--name NAME]
                       your own .gguf, pinned to its SHA-256 when added
  use NAME             the model the ask bar and others use by default
  remove NAME          deletes a model from this device (your own file stays
                       where it is); jobs using it use the default
  cancel NAME          stops a download and deletes what arrived";

/// The whole usage, with the cloud commands.
fn usage() -> String {
    format!("{USAGE}\n{}", crate::cloud::USAGE)
}

/// `wx model …`.
pub fn cli(args: &[String]) -> Result<i32> {
    let home = crate::home()?;
    let offers = get::offers();
    let json_out = args.iter().any(|a| a == "--json");
    if let Some(r) = crate::cloud::cli(&home, args, json_out) {
        return r;
    }
    match args.first().map(String::as_str) {
        Some("list") => {
            let v = list(&home, &offers);
            if json_out {
                println!("{v}");
            } else {
                for m in v["models"].as_array().into_iter().flatten() {
                    println!(
                        "{:<20} {:<12} {}{}",
                        m["name"].as_str().unwrap_or(""),
                        m["state"].as_str().unwrap_or(""),
                        m["title"].as_str().unwrap_or(""),
                        if m["default"] == true {
                            " (default)"
                        } else {
                            ""
                        }
                    );
                }
            }
            Ok(0)
        }
        Some("latest") => {
            let v = latest()?;
            if json_out {
                println!("{}", Value::Array(v));
            } else {
                for m in v {
                    println!(
                        "{:<48} {}",
                        m["repo"].as_str().unwrap_or(""),
                        m["created"].as_str().unwrap_or("")
                    );
                }
            }
            Ok(0)
        }
        Some("get") if args.len() == 2 => {
            let what = &args[1];
            if let Some(repo) = what.strip_prefix("hf:") {
                let (name, title, url, sha, size) = resolve_hf(repo)?;
                download(&home, &name, &title, &url, Some(&sha), Some(size), 4096)?;
                println!("{title} is installed as {name}");
            } else {
                let o = offers
                    .iter()
                    .find(|o| &o.id == what && matches!(o.how, How::Model { .. }))
                    .ok_or(format!("no model called {what} to get"))?;
                get::install(&home, o)?;
                println!("{} is installed", o.title);
            }
            Ok(0)
        }
        Some("add") if args.len() >= 2 => {
            let src = &args[1];
            let mut sha = None;
            let mut name = None;
            let mut it = args[2..].iter();
            while let Some(a) = it.next() {
                match a.as_str() {
                    "--sha256" => sha = Some(it.next().ok_or("--sha256 needs a hash")?.clone()),
                    "--name" => name = Some(it.next().ok_or("--name needs a name")?.clone()),
                    _ => return Err(usage()),
                }
            }
            let name = name.unwrap_or_else(|| name_from(src));
            if !plain(&name) {
                return Err(format!(
                    "{name:?} isn't a usable name; give one with --name"
                ));
            }
            if src.starts_with("https://") {
                download(&home, &name, &name, src, sha.as_deref(), None, 4096)?;
            } else if src.contains("://") {
                return Err("a model is only downloaded over https".into());
            } else {
                add_file(&home, Path::new(src), &name, 4096)?;
            }
            println!("{name} is added");
            Ok(0)
        }
        Some("remove") if args.len() == 2 => {
            let name = &args[1];
            let text = std::fs::read_to_string(get::models_json(&home)).unwrap_or_default();
            let (text, file) = without_model(&text, name, &get::models_dir(&home))?;
            write_models(&home, &text)?;
            if let Some(f) = file {
                match std::fs::remove_file(&f) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(format!("{}: {e}", f.display())),
                }
            }
            println!("{name} is removed");
            Ok(0)
        }
        Some("cancel") if args.len() == 2 => {
            cancel(&home, &args[1])?;
            println!("{} is cancelled", args[1]);
            Ok(0)
        }
        Some("use") if args.len() == 2 => {
            let text = std::fs::read_to_string(get::models_json(&home)).unwrap_or_default();
            write_models(&home, &with_default(&text, &args[1])?)?;
            println!("{} is the model on this device", args[1]);
            Ok(0)
        }
        _ => Err(usage()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_come_out_plain() {
        assert_eq!(name_from("ggml-org/Qwen3-4B-GGUF"), "qwen3-4b");
        assert_eq!(name_from("/home/a/Models/My Model Q4.gguf"), "my-model-q4");
        assert_eq!(
            name_from("https://x/y/gemma-4-E2B-it-Q4_0.gguf"),
            "gemma-4-e2b-it-q4_0"
        );
        assert!(plain("qwen3-4b") && !plain("../x") && !plain("") && !plain("A"));
        assert!(!plain(&name_from("../../..")));
    }

    #[test]
    fn a_4_bit_file_is_picked_and_never_the_projector() {
        let sha = "a".repeat(64);
        let f = |n: &str, s: u64| (n.to_owned(), s, sha.clone());
        let files = vec![
            f("mmproj-x-Q8_0.gguf", 10),
            f("x-BF16.gguf", 900),
            f("x-Q8_0.gguf", 500),
            f("x-Q4_0.gguf", 300),
            f("mtp-x-Q4_0.gguf", 5),
            f("README.md", 1),
        ];
        assert_eq!(pick_gguf(&files).unwrap().0, "x-Q4_0.gguf");
        let only_big = vec![f("x-BF16.gguf", 900), f("x-Q8_0.gguf", 500)];
        assert_eq!(pick_gguf(&only_big).unwrap().0, "x-Q8_0.gguf");
        // A file without a proper hash can't be pinned, so it isn't offered.
        let unpinned = vec![("x-Q4_0.gguf".to_owned(), 3, "nope".to_owned())];
        assert!(pick_gguf(&unpinned).is_none());
        assert!(pick_gguf(&[f("mmproj-only.gguf", 1)]).is_none());
    }

    #[test]
    fn latest_keeps_gguf_repositories_with_safe_names() {
        let v = json!([
            { "id": "ggml-org/Qwen3-4B-GGUF", "createdAt": "2026-11-01" },
            { "id": "ggml-org/some-dataset" },
            { "id": "ggml-org/../../x-GGUF" },
            { "id": "ggml-org/a/b-GGUF" },
            { "modelId": "ggml-org/gemma-4-E2B-it-GGUF" }
        ]);
        let l = parse_latest(&v);
        let repos: Vec<&str> = l.iter().map(|m| m["repo"].as_str().unwrap()).collect();
        assert_eq!(
            repos,
            ["ggml-org/Qwen3-4B-GGUF", "ggml-org/gemma-4-E2B-it-GGUF"]
        );
        assert_eq!(l[0]["title"], "Qwen3 4B");
    }

    #[test]
    fn the_list_shows_installed_downloading_failed_and_available() {
        let offers = get::parse(
            r#"[{"id": "gemma", "title": "Gemma", "about": "a",
                 "install": {"model": {"name": "gemma-4-e2b", "url": "https://x/g.gguf", "sha256": "ab"}}, "size_mb": 2},
                {"id": "qwen", "title": "Qwen", "install": {"model": {"name": "qwen3", "url": "https://x/q.gguf"}}}]"#,
        );
        let installed = json!({ "default": "mine", "models": {
            "mine": { "file": "/m", "sha256": "x" },
            "gemma-4-e2b": { "file": "/g", "sha256": "ab" } } });
        let coming = vec![
            (
                "qwen3".to_owned(),
                json!({ "title": "Qwen", "size": 100 }),
                true,
                None,
            ),
            (
                "bad".to_owned(),
                json!({ "title": "Bad" }),
                false,
                Some("offline".to_owned()),
            ),
            ("old".to_owned(), json!({ "title": "Old" }), false, None),
        ];
        let v = view(&installed, &offers, &coming, |n| {
            (n == "qwen3").then_some(40)
        });
        let rows: Vec<(&str, &str)> = v["models"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| (m["name"].as_str().unwrap(), m["state"].as_str().unwrap()))
            .collect();
        assert_eq!(
            rows,
            [
                ("mine", "installed"),
                ("gemma-4-e2b", "installed"),
                ("qwen3", "downloading"),
                ("bad", "failed"),
            ]
        );
        assert_eq!(v["default"], "mine");
        assert_eq!(v["models"][0]["default"], true);
        assert_eq!(v["models"][1]["title"], "Gemma");
        assert_eq!(v["models"][2]["received"], 40);
        assert_eq!(v["models"][2]["id"], "qwen");
        assert_eq!(v["models"][3]["error"], "offline");
        // No agent has access in this models.json, and there's no cloud.
        assert_eq!(v["requests"], json!({ "ask": false, "voice": false }));
        assert_eq!(v["cloud"], json!([]));
        assert_eq!(v["offline"], Value::Null);
    }

    #[test]
    fn says_who_may_use_the_local_model_and_which_cloud_accounts_exist() {
        let both = json!({ "default": "g", "models": { "g": { "file": "/g", "sha256": "x" } },
            "backends": { "anthropic": {}, "openai": {} },
            "agents": { "orchestrator": { "local": true },
                        "voice": { "local": true, "route": "local" } } });
        assert_eq!(
            requests(&both),
            json!({ "requests": { "ask": true, "voice": true }, "cloud": ["anthropic", "openai"],
                    "jobs": { "ask": { "kind": "local", "model": "g" },
                              "voice": { "kind": "local", "model": "g" } },
                    "offline": null })
        );
        // Access to a model that isn't there is no access.
        let gone = json!({ "default": "x", "agents": { "orchestrator": { "local": true } } });
        assert_eq!(requests(&gone)["requests"]["ask"], false);
        // A cloud-only planner, and no file at all.
        let cloud = json!({ "default": "g", "models": { "g": {} },
            "agents": { "orchestrator": { "cloud": ["anthropic"] } } });
        assert_eq!(
            requests(&cloud)["requests"],
            json!({ "ask": false, "voice": false })
        );
        assert_eq!(requests(&Value::Null)["requests"]["ask"], false);
    }

    #[test]
    fn only_an_installed_model_can_be_the_default() {
        let t = r#"{"default": "a", "models": {"a": {"file": "/a", "sha256": "x"}, "b": {"file": "/b", "sha256": "y"}}}"#;
        let v: Value = serde_json::from_str(&with_default(t, "b").unwrap()).unwrap();
        assert_eq!(v["default"], "b");
        assert_eq!(v["models"]["a"]["file"], "/a");
        // Choosing one gives the ask bar and voice access if they had none.
        assert_eq!(v["agents"]["voice"]["route"], "local");
        assert_eq!(v["agents"]["orchestrator"]["local"], true);
        assert!(with_default(t, "c").is_err());
    }

    #[test]
    fn removing_a_model_moves_its_jobs_and_the_default() {
        let ours = Path::new("/h/.local/share/wixzel/models");
        let t = r#"{"default": "a",
            "models": {"a": {"file": "/h/.local/share/wixzel/models/a.gguf", "sha256": "x"},
                       "b": {"file": "/elsewhere/b.gguf", "sha256": "y"}},
            "agents": {"voice": {"local": true, "route": "local", "model": "a"},
                       "orchestrator": {"local": true, "model": "b"}}}"#;
        let (out, file) = without_model(t, "a", ours).unwrap();
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(file, Some(ours.join("a.gguf")));
        assert!(v["models"]["a"].is_null());
        assert_eq!(v["default"], "b");
        assert_eq!(
            v["agents"]["voice"],
            json!({ "local": true, "route": "local" })
        );
        assert_eq!(v["agents"]["orchestrator"]["model"], "b");
        // Your own file is left where it is; the last model leaves no default.
        let (out, file) = without_model(&out, "b", ours).unwrap();
        assert_eq!(file, None);
        let v: Value = serde_json::from_str(&out).unwrap();
        assert!(v["default"].is_null());
        assert!(v["agents"]["orchestrator"]["model"].is_null());
        assert!(without_model(&out, "b", ours).is_err());
    }

    #[test]
    fn a_model_is_only_fetched_over_https_and_with_a_real_hash() {
        let home = std::env::temp_dir().join(format!("wx-model-{}", std::process::id()));
        assert!(download(&home, "m", "M", "http://x/m.gguf", None, None, 1).is_err());
        assert!(download(&home, "m", "M", "https://x/m.gguf", Some("zz"), None, 1).is_err());
        assert!(download(&home, "../m", "M", "https://x/m.gguf", None, None, 1).is_err());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_download_says_how_much_has_arrived_only_while_it_runs() {
        let home = std::env::temp_dir().join(format!("wx-progress-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        assert_eq!(progress(&home, "m"), None);
        let held = lock(&home, "m").unwrap();
        // Nothing has arrived yet, and the size isn't known.
        assert_eq!(progress(&home, "m"), Some((0, None)));
        note_coming(&home, "m", "M", Some(1000));
        std::fs::create_dir_all(get::models_dir(&home)).unwrap();
        std::fs::write(get::models_dir(&home).join("m.gguf.part"), [0u8; 420]).unwrap();
        assert_eq!(progress(&home, "m"), Some((420, Some(1000))));
        assert_eq!(progress(&home, "../m"), None);
        // The download ended: no progress, whatever files are left.
        drop(held);
        assert_eq!(progress(&home, "m"), None);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn cancel_stops_a_download_and_clears_what_arrived() {
        let home = std::env::temp_dir().join(format!("wx-model-cancel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let d = state_dir(&home);
        let part = get::models_dir(&home).join("m.gguf.part");
        assert!(cancel(&home, "m").is_err(), "nothing to cancel");
        assert!(cancel(&home, "../m").is_err());

        // A download, played by a thread: it holds the lock until it sees
        // the cancel, as `download`'s curl loop does.
        note_coming(&home, "m", "M", Some(10));
        std::fs::create_dir_all(get::models_dir(&home)).unwrap();
        std::fs::write(&part, b"half").unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let h = home.clone();
        let t = std::thread::spawn(move || {
            let held = lock(&h, "m").unwrap();
            tx.send(()).unwrap();
            let marker = state_dir(&h).join("m.cancel");
            for _ in 0..100 {
                if marker.exists() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            drop(held);
        });
        rx.recv().unwrap();
        assert!(downloading(&home, "m"));
        cancel(&home, "m").unwrap();
        t.join().unwrap();
        assert!(!downloading(&home, "m"));
        for ext in ["json", "error", "cancel", "lock"] {
            assert!(!d.join(format!("m.{ext}")).exists(), "{ext}");
        }
        assert!(!part.exists());
        let rows = list(&home, &[]);
        assert!(
            rows["models"]
                .as_array()
                .into_iter()
                .flatten()
                .all(|r| r["name"] != "m"),
            "{rows}"
        );

        // A failed one, with nothing running, is cleared at once.
        note_coming(&home, "f", "F", None);
        std::fs::write(d.join("f.error"), "offline").unwrap();
        cancel(&home, "f").unwrap();
        assert!(!d.join("f.error").exists() && !d.join("f.json").exists());
        let _ = std::fs::remove_dir_all(&home);
    }
}
