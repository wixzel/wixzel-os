//! Home's "Get more" (docs/milestones/m4-agents.md, M7): assistant apps and
//! models for this device, one click each, until the Store (m4.md §I) takes
//! over.
//!
//! The catalogue is `/usr/share/wixzel/get-more.json` (from
//! `crates/wx/get-more.json`). Each entry installs one of two ways:
//!
//! - `{"flatpak": "ID"}`: `flatpak install --user` from Flathub. Only
//!   offered where Flatpak is installed (it comes with the Store).
//! - `{"model": {"name", "url", "sha256", "size_mb", "context"}}`: the file
//!   is downloaded over HTTPS into `~/.local/share/wixzel/models`, checked
//!   against its pinned SHA-256 (refused on a mismatch), and added to the
//!   model service's `~/.config/wixzel/models.json`. An entry without a
//!   pinned hash isn't offered.
//!
//! `wx get list --json` says, per entry, whether it's installed and whether
//! it can be installed here (and if not, why).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{Value, json};

use crate::Result;

const CATALOGUE: &str = "/usr/share/wixzel/get-more.json";

#[derive(Debug, Clone, PartialEq)]
pub enum How {
    Flatpak(String),
    Model {
        name: String,
        url: String,
        sha256: String,
        context: u64,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Offer {
    pub id: String,
    pub title: String,
    pub maker: String,
    pub about: String,
    pub size_mb: Option<u64>,
    pub how: How,
}

fn plain(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
        && !s.starts_with(['-', '.'])
}

pub(crate) fn hex64(s: &str) -> bool {
    s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit())
}

/// The catalogue's entries; malformed ones are left out.
pub fn parse(text: &str) -> Vec<Offer> {
    let Ok(v) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    let s = |x: &Value| x.as_str().unwrap_or("").to_owned();
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let id = s(&e["id"]);
            if !plain(&id) {
                return None;
            }
            let how = if let Some(f) = e["install"]["flatpak"].as_str() {
                plain(f).then(|| How::Flatpak(f.to_owned()))?
            } else {
                let m = &e["install"]["model"];
                let name = s(&m["name"]);
                let url = s(&m["url"]);
                if !plain(&name)
                    || !url.starts_with("https://")
                    || url.contains(char::is_whitespace)
                {
                    return None;
                }
                How::Model {
                    name,
                    url,
                    sha256: s(&m["sha256"]).to_ascii_lowercase(),
                    context: m["context"].as_u64().unwrap_or(4096),
                }
            };
            Some(Offer {
                id,
                title: s(&e["title"]),
                maker: s(&e["maker"]),
                about: s(&e["about"]),
                size_mb: e["size_mb"].as_u64(),
                how,
            })
        })
        .collect()
}

pub(crate) fn models_json(home: &Path) -> PathBuf {
    home.join(".config/wixzel/models.json")
}

pub(crate) fn models_dir(home: &Path) -> PathBuf {
    home.join(".local/share/wixzel/models")
}

fn has_flatpak() -> bool {
    std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join("flatpak").is_file()))
}

/// Installed, and whether it can be installed here (with the reason if not).
fn state(home: &Path, o: &Offer, flatpak: bool) -> (bool, bool, &'static str) {
    match &o.how {
        How::Flatpak(id) => {
            if !flatpak {
                return (false, false, "Comes with the Store");
            }
            let installed = Command::new("flatpak")
                .args(["info", "--user", id])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
            (installed, true, "")
        }
        How::Model { name, sha256, .. } => {
            let installed = std::fs::read_to_string(models_json(home))
                .ok()
                .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                .is_some_and(|v| v["models"][name.as_str()].is_object());
            if !hex64(sha256) {
                return (installed, false, "Its file isn't checked yet");
            }
            (installed, true, "")
        }
    }
}

/// The system's own jobs that may use a local model once one is installed,
/// with the entry each gets: the ask bar's planner (`wx do`), and voice's
/// cleanup, which stays on this device (m3-voice.md).
const LOCAL_USERS: &[(&str, &str)] = &[
    ("orchestrator", r#"{"local": true}"#),
    ("voice", r#"{"local": true, "route": "local"}"#),
];

/// Gives the system's own jobs ([`LOCAL_USERS`]) that aren't listed in
/// `models.json`'s agents their entry; one already there is left alone.
pub(crate) fn grant_local_users(top: &mut serde_json::Map<String, Value>) -> Result<()> {
    let agents = top.entry("agents").or_insert_with(|| json!({}));
    let Value::Object(a) = agents else {
        return Err("models.json: agents isn't an object".into());
    };
    for (who, entry) in LOCAL_USERS {
        a.entry(*who)
            .or_insert_with(|| serde_json::from_str(entry).unwrap_or(Value::Null));
    }
    Ok(())
}

/// `models.json` with `name` added (everything else kept). With no default
/// yet, `name` becomes it, and the system's own jobs ([`LOCAL_USERS`]) that
/// aren't listed may use it; a choice already there is left alone.
pub fn with_model(
    text: &str,
    name: &str,
    file: &Path,
    sha256: &str,
    context: u64,
) -> Result<String> {
    let mut v: Value = if text.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(text).map_err(|e| format!("models.json: {e}"))?
    };
    let Value::Object(top) = &mut v else {
        return Err("models.json isn't an object".into());
    };
    let models = top.entry("models").or_insert_with(|| json!({}));
    let Value::Object(m) = models else {
        return Err("models.json: models isn't an object".into());
    };
    m.insert(
        name.to_owned(),
        json!({ "file": file, "sha256": sha256, "context": context }),
    );
    if top.get("default").is_none_or(Value::is_null) {
        top.insert("default".into(), name.into());
    }
    grant_local_users(top)?;
    serde_json::to_string_pretty(&v).map_err(|e| e.to_string())
}

pub(crate) fn sha256_of(file: &Path) -> Result<String> {
    let out = Command::new("sha256sum")
        .arg(file)
        .output()
        .map_err(|e| format!("sha256sum: {e}"))?;
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .next()
        .map(str::to_owned)
        .ok_or_else(|| "sha256sum said nothing".into())
}

pub(crate) fn install(home: &Path, o: &Offer) -> Result<()> {
    match &o.how {
        How::Flatpak(id) => {
            if !has_flatpak() {
                return Err(format!("{} comes with the Store", o.title));
            }
            let ok = Command::new("flatpak")
                .args(["install", "--user", "--noninteractive", "flathub", id])
                .status()
                .map_err(|e| format!("flatpak: {e}"))?
                .success();
            if ok {
                Ok(())
            } else {
                Err(format!("couldn't install {}", o.title))
            }
        }
        How::Model {
            name,
            url,
            sha256,
            context,
        } => {
            if !hex64(sha256) {
                return Err(format!("{}'s file isn't checked yet", o.title));
            }
            // Through `wx model`'s download, so Settings sees how far it is.
            crate::models::download(
                home,
                name,
                &o.title,
                url,
                Some(sha256),
                o.size_mb.map(|m| m << 20),
                *context,
            )
        }
    }
}

/// The shipped catalogue (`WX_GET_CATALOGUE` for a test).
pub fn offers() -> Vec<Offer> {
    parse(
        &std::fs::read_to_string(
            std::env::var_os("WX_GET_CATALOGUE")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(CATALOGUE)),
        )
        .unwrap_or_default(),
    )
}

/// A model's row while it downloads (here, or from setup's background job):
/// `"downloading": true`, the bytes `received` so far and the `size` in
/// bytes (the one the download noted, else the catalogue's), as `wx model
/// list --json` reads them. Home's "Getting it · 42% of 2.8 GB".
fn with_progress(
    row: &mut Value,
    o: &Offer,
    progress: impl Fn(&str) -> Option<(u64, Option<u64>)>,
) {
    let How::Model { name, .. } = &o.how else {
        return;
    };
    if let Some((received, size)) = progress(name) {
        row["downloading"] = true.into();
        // For Home's Stop: `wx model cancel MODEL`.
        row["model"] = name.as_str().into();
        row["received"] = received.into();
        row["size"] = size.or(o.size_mb.map(|m| m << 20)).into();
    }
}

/// `wx get list [--json] | install ID`.
pub fn cli(args: &[String]) -> Result<i32> {
    let home = crate::home()?;
    let offers = offers();
    match args {
        [c, rest @ ..] if c == "list" && rest.len() <= 1 => {
            let flatpak = has_flatpak();
            let rows: Vec<Value> = offers
                .iter()
                .map(|o| {
                    let (installed, available, why) = state(&home, o, flatpak);
                    let mut row = json!({
                        "id": o.id, "title": o.title, "maker": o.maker, "about": o.about,
                        "kind": if matches!(o.how, How::Flatpak(_)) { "app" } else { "model" },
                        "size_mb": o.size_mb, "installed": installed,
                        "available": available, "note": why,
                    });
                    with_progress(&mut row, o, |name| crate::models::progress(&home, name));
                    row
                })
                .collect();
            if rest.first().map(String::as_str) == Some("--json") {
                println!("{}", Value::Array(rows));
            } else {
                for r in rows {
                    println!(
                        "{:<16} {:<28} {}",
                        r["id"].as_str().unwrap_or(""),
                        r["title"].as_str().unwrap_or(""),
                        if r["installed"] == true {
                            "installed"
                        } else if r["available"] == true {
                            "available"
                        } else {
                            r["note"].as_str().unwrap_or("")
                        }
                    );
                }
            }
            Ok(0)
        }
        [c, id] if c == "install" => {
            let o = offers
                .iter()
                .find(|o| &o.id == id)
                .ok_or(format!("nothing called {id} to get"))?;
            install(&home, o)?;
            println!("{} is installed", o.title);
            Ok(0)
        }
        _ => Err("usage: wx get list [--json] | install ID".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_downloading_model_says_how_much_has_arrived() {
        let o = parse(
            r#"[{"id": "gemma", "title": "Gemma", "size_mb": 2,
                 "install": {"model": {"name": "gemma-4-e2b", "url": "https://x/g.gguf", "sha256": "ab"}}},
                {"id": "app", "title": "App", "install": {"flatpak": "org.x.App"}}]"#,
        );
        let mut row = json!({});
        with_progress(&mut row, &o[0], |n| {
            (n == "gemma-4-e2b").then_some((40, None))
        });
        // No size noted by the download: the catalogue's, in bytes.
        assert_eq!(
            row,
            json!({ "downloading": true, "model": "gemma-4-e2b", "received": 40, "size": 2 << 20 })
        );
        let mut row = json!({});
        with_progress(&mut row, &o[0], |_| Some((40, Some(100))));
        assert_eq!(row["size"], 100);
        // Not downloading, or not a model: nothing added.
        let mut row = json!({});
        with_progress(&mut row, &o[0], |_| None);
        with_progress(&mut row, &o[1], |_| Some((1, Some(2))));
        assert_eq!(row, json!({}));
    }

    #[test]
    fn the_shipped_catalogue_is_pinned() {
        let o = parse(include_str!("../get-more.json"));
        assert!(!o.is_empty());
        for e in &o {
            if let How::Model { sha256, url, .. } = &e.how {
                assert!(hex64(sha256), "{}", e.id);
                // Pinned to a revision, not a moving branch.
                assert!(!url.contains("/resolve/main/"), "{}", e.id);
            }
        }
    }

    #[test]
    fn the_catalogue_keeps_only_safe_entries() {
        let text = r#"[
          {"id": "gemma", "title": "Gemma", "install": {"model": {"name": "gemma-4-e2b",
            "url": "https://example.org/g.gguf", "sha256": "ABCDEF0123456789abcdef0123456789abcdef0123456789abcdef0123456789"}}},
          {"id": "app", "title": "App", "install": {"flatpak": "org.example.App"}},
          {"id": "../x", "install": {"flatpak": "org.example.App"}},
          {"id": "plain-http", "install": {"model": {"name": "m", "url": "http://example.org/m"}}},
          {"id": "flag", "install": {"flatpak": "--system"}},
          {"id": "bad-name", "install": {"model": {"name": "../m", "url": "https://x/m"}}}
        ]"#;
        let o = parse(text);
        assert_eq!(
            o.iter().map(|o| o.id.as_str()).collect::<Vec<_>>(),
            ["gemma", "app"]
        );
        let How::Model {
            sha256, context, ..
        } = &o[0].how
        else {
            panic!()
        };
        assert!(hex64(sha256) && sha256.chars().all(|c| !c.is_ascii_uppercase()));
        assert_eq!(*context, 4096);
        assert!(parse("not json").is_empty());
    }

    #[test]
    fn a_model_is_added_and_the_rest_kept() {
        let before = r#"{"default": "tiny", "models": {"tiny": {"file": "/t", "sha256": "x"}}, "agents": {}}"#;
        let out = with_model(before, "gemma", Path::new("/m/gemma.gguf"), "ab", 8192).unwrap();
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["default"], "tiny");
        assert_eq!(v["models"]["tiny"]["file"], "/t");
        assert_eq!(
            v["models"]["gemma"],
            json!({"file": "/m/gemma.gguf", "sha256": "ab", "context": 8192})
        );
        // The planner isn't listed there: it may now use local models.
        assert_eq!(v["agents"]["orchestrator"], json!({ "local": true }));
        // Voice's cleanup may too, and only on this device.
        assert_eq!(
            v["agents"]["voice"],
            json!({ "local": true, "route": "local" })
        );
        let fresh: Value =
            serde_json::from_str(&with_model("", "g", Path::new("/g"), "ab", 1).unwrap()).unwrap();
        assert_eq!(fresh["default"], "g");
        assert_eq!(fresh["agents"]["orchestrator"]["local"], true);
        // A planner set to cloud only stays that way.
        let cloud = r#"{"agents": {"orchestrator": {"cloud": ["anthropic"]}}}"#;
        let out: Value =
            serde_json::from_str(&with_model(cloud, "g", Path::new("/g"), "ab", 1).unwrap())
                .unwrap();
        assert_eq!(
            out["agents"]["orchestrator"],
            json!({ "cloud": ["anthropic"] })
        );
        assert!(with_model("[]", "g", Path::new("/g"), "ab", 1).is_err());
    }
}
