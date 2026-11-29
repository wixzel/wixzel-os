//! The service's settings: models, cloud backends and each agent's access.
//! Read from `~/.config/wixzel/models.json`, outside every sandbox.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;

/// Where the engine is installed in the image.
pub const ENGINE: &str = "/usr/libexec/wixzel/llama/llama";

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// The `llama` program from llama.cpp.
    #[serde(default)]
    pub engine: Option<PathBuf>,
    #[serde(default = "idle_default")]
    pub idle_seconds: u64,
    #[serde(default = "min_available_default")]
    pub min_available_mb: u64,
    /// The local model used for `default` and for offline fallback.
    #[serde(default)]
    pub default: Option<String>,
    #[serde(default)]
    pub models: BTreeMap<String, LocalModel>,
    #[serde(default)]
    pub backends: BTreeMap<String, Backend>,
    #[serde(default)]
    pub agents: BTreeMap<String, AgentPolicy>,
    /// The activity log (JSON lines).
    #[serde(default)]
    pub log: Option<PathBuf>,
    /// The folder holding cloud keys; `~/.config/wixzel/keys` by default.
    #[serde(default)]
    pub keys: Option<PathBuf>,
    #[serde(default)]
    pub threads: Option<u32>,
    /// `capd`'s main socket, where each task's usage is reported (`task.charge`);
    /// `capd`'s default socket when unset.
    #[serde(default)]
    pub capd: Option<PathBuf>,
    /// Runs the engine in bubblewrap when it's installed.
    #[serde(default = "yes")]
    pub sandbox_engine: bool,
    /// The decision model the ask bar asks first (ADR-0023). Unset, it's Jev
    /// on OpenRouter for an agent whose model is already an OpenRouter one.
    #[serde(default)]
    pub decide: Option<Decide>,
}

/// A decision model that answers Jev's API: a backend in `backends` (for its
/// key and who may use it), the model, and the full URL to post to when it
/// isn't the backend's own `/alpha/decisions`. A local server such as
/// Laya's is a backend at `http://127.0.0.1`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Decide {
    pub backend: String,
    pub model: String,
    #[serde(default)]
    pub url: Option<String>,
}

/// Where a URL goes: its scheme, host and port.
pub fn origin(url: &str) -> &str {
    let after = url.find("://").map_or(0, |i| i + 3);
    url[after..].find('/').map_or(url, |i| &url[..after + i])
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalModel {
    pub file: PathBuf,
    pub sha256: String,
    #[serde(default = "context_default")]
    pub context: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// OpenAI's chat completions (also Gemini's OpenAI-compatible endpoint).
    Openai,
    /// Anthropic's Messages API.
    Anthropic,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Backend {
    pub kind: Kind,
    pub url: String,
    /// A file name in the keys folder.
    #[serde(default)]
    pub key_file: Option<String>,
    pub models: Vec<String>,
    #[serde(default)]
    pub usd_per_mtok_in: f64,
    #[serde(default)]
    pub usd_per_mtok_out: f64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Route {
    #[default]
    Auto,
    /// "Always local": every cloud model is refused.
    Local,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentPolicy {
    #[serde(default)]
    pub local: bool,
    #[serde(default)]
    pub cloud: Vec<String>,
    #[serde(default)]
    pub route: Route,
    /// What `default` means for this agent: a local model in `models` (which
    /// needs `local`), or a model in one of its `cloud` backends (ignored with
    /// `route: local`). Unset, `default` is the config's local default.
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub tokens_per_task: Option<u64>,
    #[serde(default)]
    pub spend_per_task_usd: Option<f64>,
}

fn idle_default() -> u64 {
    300
}
fn min_available_default() -> u64 {
    512
}
fn context_default() -> u32 {
    2048
}
fn yes() -> bool {
    true
}

impl Config {
    pub fn parse(text: &str) -> Result<Config, String> {
        let c: Config = serde_json::from_str(text).map_err(|e| format!("models config: {e}"))?;
        c.check()?;
        Ok(c)
    }

    pub fn load(path: &Path) -> Result<Config, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Config::parse(&text)
    }

    fn check(&self) -> Result<(), String> {
        if let Some(d) = &self.default
            && !self.models.contains_key(d)
        {
            return Err(format!("the default model {d} isn't in models"));
        }
        for (name, m) in &self.models {
            if m.sha256.len() != 64 || !m.sha256.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err(format!("model {name}: sha256 must be 64 hex digits"));
            }
        }
        for (name, b) in &self.backends {
            if self.models.contains_key(name) {
                return Err(format!("{name} is both a local model and a backend"));
            }
            let local = ["http://127.0.0.1", "http://localhost"]
                .iter()
                .any(|p| b.url.starts_with(p));
            if !b.url.starts_with("https://") && !local {
                return Err(format!(
                    "backend {name}: the URL must be https:// (plain http only for 127.0.0.1)"
                ));
            }
            if let Some(k) = &b.key_file
                && (k.is_empty() || k.contains('/') || k.starts_with('.'))
            {
                return Err(format!(
                    "backend {name}: key_file must be a plain file name"
                ));
            }
        }
        if let Some(d) = &self.decide {
            let Some(b) = self.backends.get(&d.backend) else {
                return Err(format!("decide: no backend {}", d.backend));
            };
            // The backend's key goes only where the backend is.
            if let Some(u) = &d.url
                && origin(u) != origin(&b.url)
            {
                return Err(format!(
                    "decide: the URL must be at {}, where its backend is",
                    origin(&b.url)
                ));
            }
        }
        for (agent, p) in &self.agents {
            for b in &p.cloud {
                if !self.backends.contains_key(b) {
                    return Err(format!("agent {agent}: no backend {b}"));
                }
            }
            if let Some(m) = &p.model {
                if self.models.contains_key(m) {
                    if !p.local {
                        return Err(format!(
                            "agent {agent}: {m} is a local model, but local isn't allowed"
                        ));
                    }
                } else if !p
                    .cloud
                    .iter()
                    .any(|b| self.backends[b].models.iter().any(|x| x == m))
                {
                    return Err(format!(
                        "agent {agent}: {m} isn't a local model or in its cloud backends"
                    ));
                }
            }
        }
        Ok(())
    }

    pub fn engine(&self) -> PathBuf {
        self.engine.clone().unwrap_or_else(|| PathBuf::from(ENGINE))
    }

    /// The folder holding cloud keys.
    pub fn keys_dir(&self) -> Option<PathBuf> {
        self.keys.clone().or_else(|| {
            std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config/wixzel/keys"))
        })
    }

    /// Reads each backend's key. A missing key file is an error only when a
    /// request needs that backend.
    pub fn read_keys(&self) -> BTreeMap<String, String> {
        let mut keys = BTreeMap::new();
        let Some(dir) = self.keys_dir() else {
            return keys;
        };
        for (name, b) in &self.backends {
            if let Some(file) = &b.key_file
                && let Ok(k) = std::fs::read_to_string(dir.join(file))
            {
                let k = k.trim().to_owned();
                if !k.is_empty() {
                    keys.insert(name.clone(), k);
                }
            }
        }
        keys
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_checks() {
        let ok = r#"{ "default": "tiny",
            "models": { "tiny": { "file": "/m.gguf", "sha256": "270cba1bd5109f42d03350f60406024560464db173c0e387d91f0426d3bd256d" } },
            "backends": { "anthropic": { "kind": "anthropic", "url": "https://api.anthropic.com", "key_file": "anthropic", "models": ["claude-x"] } },
            "agents": { "claude": { "local": true, "cloud": ["anthropic"], "route": "auto" } } }"#;
        let c = Config::parse(ok).unwrap();
        assert_eq!(c.idle_seconds, 300);
        assert_eq!(c.agents["claude"].route, Route::Auto);

        for bad in [
            r#"{ "default": "missing" }"#,
            r#"{ "models": { "m": { "file": "/m", "sha256": "abc" } } }"#,
            r#"{ "backends": { "b": { "kind": "openai", "url": "http://evil.example", "models": [] } } }"#,
            r#"{ "backends": { "b": { "kind": "openai", "url": "https://x", "key_file": "../../.ssh/id", "models": [] } } }"#,
            r#"{ "agents": { "a": { "cloud": ["nowhere"] } } }"#,
            r#"{ "backends": { "b": { "kind": "openai", "url": "https://x", "models": ["m"] } },
                 "agents": { "a": { "cloud": ["b"], "model": "other" } } }"#,
            r#"{ "models": { "tiny": { "file": "/m", "sha256": "270cba1bd5109f42d03350f60406024560464db173c0e387d91f0426d3bd256d" } },
                 "agents": { "a": { "model": "tiny" } } }"#,
            r#"{ "surprise": 1 }"#,
        ] {
            assert!(Config::parse(bad).is_err(), "{bad}");
        }
    }
}
