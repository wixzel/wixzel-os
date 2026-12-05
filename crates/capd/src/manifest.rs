//! Capability manifests (v0, architecture §4.2) and the provider registry.
//!
//! A manifest is refused, with a reason, when anything about it is unclear or
//! weaker than it claims. Accepted providers are pinned by SHA-256 and copied
//! into `capd`'s own store, so the file that runs is the file that was checked.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::schema;

/// How much a capability can affect, from least to most sensitive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EffectClass {
    Read,
    LocalWrite,
    External,
    Consequential,
    HardwareActuation,
    Kernel,
    Firmware,
}

/// The highest effect class that runs without the user's approval.
pub const MAX_V0_CLASS: EffectClass = EffectClass::LocalWrite;
/// The highest effect class M2 can run at all, with `confirmation: "always"`.
pub const MAX_APPROVED_CLASS: EffectClass = EffectClass::Consequential;

/// A directory location that means the agent task's project.
pub const PROJECT: &str = "@project";
/// The handle name a `trash` resource is passed under (ADR-0024).
pub const TRASH_HANDLE: &str = "trash";
/// Where the user's home Trash is, under their home (the freedesktop.org
/// Trash spec's `$XDG_DATA_HOME/Trash`, at its default).
pub const TRASH_DIR: &str = ".local/share/Trash";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourceKind {
    File,
    Directory,
    /// Read-only system state (`/sys`) in the provider's sandbox. No handle.
    System,
    /// The user's SSH agent, `~/.ssh/known_hosts` and the network in the
    /// provider's sandbox, for pushing (m2-os-mcp.md). No handle.
    SshAgent,
    /// A task on the model service, its socket at `/run/wx/model.sock` in the
    /// provider's sandbox, and still no network (m3-provenance.md). No handle.
    Model,
    /// The user's desktop session, for the everyday settings (ADR-0020):
    /// PipeWire's, Hyprland's and the system D-Bus sockets, a read-only
    /// `/sys`, and a short list of the user's settings files (written only
    /// with `write`). No network, and nothing else of the home. No handle.
    Session,
    /// The user's home Trash (`~/.local/share/Trash`), write only, made by
    /// `capd` when it's missing and passed as the handle `trash`, never
    /// through a symlink (ADR-0024). Takes no input.
    Trash,
}

/// Whether a capability's output can be trusted like the user's own words.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Trust {
    #[default]
    Trusted,
    /// The output carries outside content, such as a file's text (prompt injection risk).
    Untrusted,
}

/// How `capd` talks to the provider: its own one-request protocol, or MCP
/// over stdio for a third-party server behind the gateway (m2-os-mcp.md).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Protocol {
    #[default]
    Wx,
    Mcp,
}

/// Every gateway tool's output: the text the server returned, untrusted.
pub fn mcp_output_schema() -> Value {
    serde_json::json!({
        "type": "object",
        "properties": { "text": { "type": "string" }, "is_error": { "type": "boolean" } },
        "required": ["text", "is_error"]
    })
}

/// Who carries out a call: a provider `capd` runs, or the user, who applies
/// an approved system change with `sudo` (m2-os-mcp.md, option A).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppliedBy {
    #[default]
    Capd,
    User,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    Read,
    Write,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Resource {
    pub kind: ResourceKind,
    pub access: Access,
    /// JSON pointer to the input property this resource comes from. Empty for `system`.
    #[serde(default)]
    pub from_input: String,
    /// For directories: named location → path under the caller's home
    /// (`~/…`), or `@project`.
    #[serde(default)]
    pub locations: BTreeMap<String, String>,
    /// For write directories: the input property naming a file a call may
    /// delete or overwrite there. `capd` keeps a copy first when the
    /// location is outside the project (docs/milestones/m2-guardrails.md §3).
    #[serde(default)]
    pub destroys: Option<String>,
}

impl Resource {
    fn effect_class(&self) -> EffectClass {
        match (self.kind, self.access) {
            (ResourceKind::SshAgent, _) => EffectClass::Consequential,
            (_, Access::Read) => EffectClass::Read,
            (_, Access::Write) => EffectClass::LocalWrite,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderRef {
    pub exec: String,
    pub sha256: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    pub timeout_ms: u64,
    pub memory_mb: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub id: String,
    pub version: String,
    pub name: String,
    pub description: String,
    pub provider: ProviderRef,
    pub input_schema: Value,
    pub output_schema: Value,
    #[serde(default)]
    pub resources: Vec<Resource>,
    pub effect_class: EffectClass,
    pub confirmation: String,
    pub limits: Limits,
    #[serde(default)]
    pub output_trust: Trust,
    /// Input parameters that decide where something goes or how much
    /// (JSON pointers): untrusted values can't reach them unflagged.
    #[serde(default)]
    pub sinks: Vec<String>,
    #[serde(default)]
    pub applied_by: AppliedBy,
    /// Whether a sandboxed agent without a grant sees this tool and may ask
    /// the user for it (ADR-0028). Off unless the manifest says so.
    #[serde(default)]
    pub agent_request: bool,
    #[serde(default)]
    pub protocol: Protocol,
    /// For `mcp`: the tool's name on the server.
    #[serde(default)]
    pub mcp_tool: String,
    /// For `mcp`: the server's arguments.
    #[serde(default)]
    pub args: Vec<String>,
}

impl Manifest {
    /// Whether the provider's sandbox gets the read-only system view.
    pub fn needs_system(&self) -> bool {
        self.resources
            .iter()
            .any(|r| r.kind == ResourceKind::System)
    }

    /// Whether the provider's sandbox gets the user's SSH agent.
    pub fn needs_ssh(&self) -> bool {
        self.resources
            .iter()
            .any(|r| r.kind == ResourceKind::SshAgent)
    }

    /// Whether the provider's sandbox gets a model task.
    pub fn needs_model(&self) -> bool {
        self.resources.iter().any(|r| r.kind == ResourceKind::Model)
    }

    /// Whether the provider's sandbox gets the user's session, and whether
    /// it may write the settings files there.
    pub fn needs_session(&self) -> Option<Access> {
        self.resources
            .iter()
            .find(|r| r.kind == ResourceKind::Session)
            .map(|r| r.access)
    }
}

/// A manifest that passed every check, with its provider in the store.
#[derive(Debug)]
pub struct Capability {
    pub manifest: Manifest,
    pub exec: PathBuf,
}

/// The loaded capabilities, and the manifests that were refused.
#[derive(Debug, Default)]
pub struct Registry {
    pub capabilities: BTreeMap<String, Capability>,
    pub refused: Vec<String>,
}

impl Registry {
    /// Loads every `*.json` manifest in `dir`, pinning providers into `store`.
    pub fn load(dir: &Path, store: &Path) -> Result<Registry, String> {
        fs::create_dir_all(store).map_err(|e| format!("{}: {e}", store.display()))?;
        fs::set_permissions(store, fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("{}: {e}", store.display()))?;
        let mut paths: Vec<PathBuf> = fs::read_dir(dir)
            .map_err(|e| format!("{}: {e}", dir.display()))?
            .filter_map(|entry| entry.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "json"))
            .collect();
        paths.sort();

        let mut registry = Registry::default();
        for path in paths {
            let name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            match load_one(&path, store) {
                Ok(cap) if registry.capabilities.contains_key(&cap.manifest.id) => {
                    registry
                        .refused
                        .push(format!("{name}: duplicate id {}", cap.manifest.id));
                }
                Ok(cap) => {
                    registry.capabilities.insert(cap.manifest.id.clone(), cap);
                }
                Err(reason) => registry.refused.push(format!("{name}: {reason}")),
            }
        }
        Ok(registry)
    }
}

fn load_one(path: &Path, store: &Path) -> Result<Capability, String> {
    let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
    let manifest: Manifest = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    check(&manifest)?;

    let exec = Path::new(&manifest.provider.exec);
    let exec = if exec.is_absolute() {
        exec.to_path_buf()
    } else {
        path.parent().unwrap_or(Path::new(".")).join(exec)
    };
    let bytes = fs::read(&exec).map_err(|e| format!("provider {}: {e}", exec.display()))?;
    let actual = crate::sha256_hex(&bytes);
    if actual != manifest.provider.sha256 {
        return Err(format!(
            "provider {} doesn't match its pinned hash (expected {}, found {actual})",
            exec.display(),
            manifest.provider.sha256
        ));
    }

    // Write the checked bytes into the store under their hash, and run that copy.
    let pinned = store.join(&actual);
    let tmp = store.join(format!("{actual}.tmp"));
    fs::write(&tmp, &bytes).map_err(|e| format!("store: {e}"))?;
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o500))
        .map_err(|e| format!("store: {e}"))?;
    fs::rename(&tmp, &pinned).map_err(|e| format!("store: {e}"))?;

    Ok(Capability {
        manifest,
        exec: pinned,
    })
}

/// Every rule a manifest must meet before it's loaded.
pub fn check(m: &Manifest) -> Result<(), String> {
    let id_ok = !m.id.is_empty()
        && m.id.split('.').all(|part| {
            !part.is_empty()
                && part
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        });
    if !id_ok {
        return Err(format!("invalid id `{}`", m.id));
    }
    let sha_ok = m.provider.sha256.len() == 64
        && m.provider
            .sha256
            .chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c));
    if !sha_ok {
        return Err("provider.sha256 must be 64 lowercase hex characters".into());
    }
    if Path::new(&m.provider.exec)
        .components()
        .any(|c| c == std::path::Component::ParentDir)
    {
        return Err("provider.exec may not contain `..`".into());
    }

    schema::check(&m.input_schema).map_err(|e| format!("input_schema: {e}"))?;
    schema::check(&m.output_schema).map_err(|e| format!("output_schema: {e}"))?;
    if m.input_schema["type"] != "object" {
        return Err("input_schema must describe an object".into());
    }

    let mut derived = EffectClass::Read;
    let mut used = Vec::new();
    for r in &m.resources {
        check_resource(r, &m.input_schema)?;
        if used.contains(&r.from_input) {
            return Err(format!("resource {} is declared twice", r.from_input));
        }
        used.push(r.from_input.clone());
        derived = derived.max(r.effect_class());
    }
    // Every handle in the input must be backed by a declared resource.
    if let Some(props) = m.input_schema.get("properties").and_then(Value::as_object) {
        for (name, prop) in props {
            if prop.get("x-handle").is_some() && !used.contains(&format!("/{name}")) {
                return Err(format!("handle /{name} has no matching resource"));
            }
        }
    }

    if m.effect_class < derived {
        return Err(format!(
            "declares effect class {} but its resources need {}",
            class_name(m.effect_class),
            class_name(derived)
        ));
    }
    check_sinks(m)?;
    if !matches!(m.confirmation.as_str(), "never" | "always") {
        return Err("confirmation must be `never` or `always`".into());
    }
    if m.agent_request && m.protocol == Protocol::Mcp {
        return Err("a third-party MCP tool can't be askable by agents yet".into());
    }
    if m.effect_class > MAX_APPROVED_CLASS {
        return Err(format!(
            "effect class {} isn't supported yet",
            class_name(m.effect_class)
        ));
    }
    if m.effect_class > MAX_V0_CLASS && m.confirmation != "always" {
        return Err(format!(
            "effect class {} needs `confirmation: always`",
            class_name(m.effect_class)
        ));
    }
    if m.applied_by == AppliedBy::User
        && (m.effect_class != EffectClass::Consequential
            || m.confirmation != "always"
            || !m.resources.is_empty())
    {
        return Err(
            "applied_by user needs effect class consequential, `confirmation: always` and no resources"
                .into(),
        );
    }
    match m.protocol {
        Protocol::Wx if !m.mcp_tool.is_empty() || !m.args.is_empty() => {
            return Err("mcp_tool and args are for `protocol: mcp`".into());
        }
        Protocol::Wx => {}
        Protocol::Mcp => {
            let tool_ok = (1..=128).contains(&m.mcp_tool.len())
                && m.mcp_tool
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/'));
            if !tool_ok {
                return Err("mcp_tool must be the tool's plain name".into());
            }
            if m.args.len() > 16 || m.args.iter().any(|a| a.len() > 256 || a.contains('\0')) {
                return Err("args: at most 16, each at most 256 bytes".into());
            }
            if m.output_trust != Trust::Untrusted
                || !m.resources.is_empty()
                || m.applied_by != AppliedBy::Capd
                || m.output_schema != mcp_output_schema()
            {
                return Err(
                    "an mcp tool's output is untrusted {text, is_error}, with no resources".into(),
                );
            }
        }
    }
    if !(1..=30_000).contains(&m.limits.timeout_ms) {
        return Err("limits.timeout_ms must be 1–30000".into());
    }
    if !(1..=1024).contains(&m.limits.memory_mb) {
        return Err("limits.memory_mb must be 1–1024".into());
    }
    Ok(())
}

fn check_resource(r: &Resource, input_schema: &Value) -> Result<(), String> {
    if r.destroys.is_some() && (r.kind != ResourceKind::Directory || r.access != Access::Write) {
        return Err(format!(
            "resource {}: only write directories take destroys",
            r.from_input
        ));
    }
    if let Some(pointer) = &r.destroys {
        let target = pointer
            .strip_prefix('/')
            .filter(|n| !n.is_empty() && !n.contains('/'));
        let ok = target.is_some_and(|n| {
            let prop = &input_schema["properties"][n];
            let required = input_schema["required"]
                .as_array()
                .is_some_and(|req| req.iter().any(|v| v == n));
            required && prop["type"] == "string" && prop["x-filename"] == true
        });
        if !ok {
            return Err(format!(
                "resource {}: destroys must name a required x-filename input property",
                r.from_input
            ));
        }
    }
    if matches!(
        r.kind,
        ResourceKind::System | ResourceKind::SshAgent | ResourceKind::Model
    ) {
        if r.access != Access::Read || !r.from_input.is_empty() || !r.locations.is_empty() {
            return Err(
                "system, ssh_agent and model resources are read-only, with no from_input or locations"
                    .into(),
            );
        }
        return Ok(());
    }
    if r.kind == ResourceKind::Session {
        if !r.from_input.is_empty() || !r.locations.is_empty() {
            return Err("session resources take no from_input or locations".into());
        }
        return Ok(());
    }
    if r.kind == ResourceKind::Trash {
        if r.access != Access::Write || !r.from_input.is_empty() || !r.locations.is_empty() {
            return Err("a trash resource is write, with no from_input or locations".into());
        }
        return Ok(());
    }
    let name = r
        .from_input
        .strip_prefix('/')
        .filter(|n| !n.is_empty() && !n.contains('/'))
        .ok_or_else(|| {
            format!(
                "resource {}: from_input must be a top-level /name",
                r.from_input
            )
        })?;
    let prop = input_schema
        .get("properties")
        .and_then(|p| p.get(name))
        .ok_or_else(|| format!("resource {}: no such input property", r.from_input))?;
    let required = input_schema
        .get("required")
        .and_then(Value::as_array)
        .is_some_and(|req| req.iter().any(|v| v == name));
    if !required {
        return Err(format!(
            "resource {}: the input property must be required",
            r.from_input
        ));
    }

    match r.kind {
        ResourceKind::File => {
            if r.access != Access::Read {
                return Err(format!("resource {}: v0 files are read-only", r.from_input));
            }
            if prop.get("x-handle").and_then(Value::as_str) != Some("file:read") {
                return Err(format!(
                    "resource {}: the input must be an x-handle of kind file:read",
                    r.from_input
                ));
            }
            if !r.locations.is_empty() {
                return Err(format!(
                    "resource {}: files don't take locations",
                    r.from_input
                ));
            }
        }
        ResourceKind::System
        | ResourceKind::SshAgent
        | ResourceKind::Model
        | ResourceKind::Session
        | ResourceKind::Trash => {
            unreachable!("handled above")
        }
        ResourceKind::Directory => {
            if r.locations.is_empty() {
                return Err(format!(
                    "resource {}: directories need named locations",
                    r.from_input
                ));
            }
            let mut names: Vec<&str> = r.locations.keys().map(String::as_str).collect();
            let mut listed: Vec<&str> = prop
                .get("enum")
                .and_then(Value::as_array)
                .map(|e| e.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            names.sort_unstable();
            listed.sort_unstable();
            if prop["type"] != "string" || names != listed {
                return Err(format!(
                    "resource {}: the input must be a string enum of exactly the location names",
                    r.from_input
                ));
            }
            for (loc, path) in &r.locations {
                if path == PROJECT {
                    continue;
                }
                let rest = path.strip_prefix("~/").unwrap_or("");
                let clean = !rest.is_empty() && rest.split('/').all(schema::is_filename);
                if !clean {
                    return Err(format!(
                        "location {loc}: must be a plain path under ~/, or {PROJECT}"
                    ));
                }
            }
        }
    }
    Ok(())
}

pub fn class_name(class: EffectClass) -> &'static str {
    match class {
        EffectClass::Read => "read",
        EffectClass::LocalWrite => "local_write",
        EffectClass::External => "external",
        EffectClass::Consequential => "consequential",
        EffectClass::HardwareActuation => "hardware_actuation",
        EffectClass::Kernel => "kernel",
        EffectClass::Firmware => "firmware",
    }
}

/// Most sink parameters one capability may have.
pub const MAX_SINKS: usize = 8;

/// Each sink names a string, a number, or a list of strings in the input.
fn check_sinks(m: &Manifest) -> Result<(), String> {
    if m.sinks.len() > MAX_SINKS {
        return Err(format!("at most {MAX_SINKS} sinks"));
    }
    for (n, s) in m.sinks.iter().enumerate() {
        if m.sinks[..n].contains(s) {
            return Err(format!("sink {s} is listed twice"));
        }
        let ty = (s.len() > 1)
            .then(|| crate::plan::schema_at(&m.input_schema, s))
            .flatten()
            .map(|schema| {
                let t = schema.get("type").and_then(Value::as_str).unwrap_or("");
                let items = schema
                    .get("items")
                    .and_then(|i| i.get("type"))
                    .and_then(Value::as_str);
                (t, items)
            });
        match ty {
            Some(("string" | "number" | "integer", _)) | Some(("array", Some("string"))) => {}
            _ => {
                return Err(format!(
                    "sink {s} must name a string, a number or a list of strings in the input"
                ));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn manifest(v: Value) -> Result<Manifest, String> {
        let m: Manifest = serde_json::from_value(v).map_err(|e| e.to_string())?;
        check(&m)?;
        Ok(m)
    }

    fn create_dir(class: &str) -> Value {
        json!({
            "id": "fs.create_directory", "version": "0.1.0",
            "name": "Create a folder", "description": "d",
            "provider": { "exec": "p", "sha256": "0".repeat(64) },
            "input_schema": { "type": "object",
                "properties": {
                    "location": { "type": "string", "enum": ["desktop"] },
                    "name": { "type": "string", "x-filename": true } },
                "required": ["location", "name"] },
            "output_schema": { "type": "object" },
            "resources": [ { "kind": "directory", "access": "write", "from_input": "/location",
                             "locations": { "desktop": "~/Desktop" } } ],
            "effect_class": class, "confirmation": "never",
            "limits": { "timeout_ms": 2000, "memory_mb": 64 }
        })
    }

    #[test]
    fn accepts_a_correct_manifest() {
        manifest(create_dir("local_write")).unwrap();
    }

    #[test]
    fn refuses_understated_effect_class() {
        let err = manifest(create_dir("read")).unwrap_err();
        assert!(err.contains("need local_write"), "{err}");
    }

    #[test]
    fn refuses_classes_that_need_approval() {
        let err = manifest(create_dir("consequential")).unwrap_err();
        assert!(err.contains("confirmation: always"), "{err}");
        let mut v = create_dir("consequential");
        v["confirmation"] = json!("always");
        manifest(v).unwrap();
    }

    #[test]
    fn a_location_is_a_plain_path_under_home_or_the_project() {
        let mut v = create_dir("local_write");
        v["resources"][0]["locations"]["desktop"] = json!("@project");
        manifest(v.clone()).unwrap();
        v["resources"][0]["locations"]["desktop"] = json!("@home");
        assert!(manifest(v).is_err());
    }

    #[test]
    fn refuses_unknown_fields() {
        let mut v = create_dir("local_write");
        v["network"] = json!(true);
        assert!(manifest(v).is_err());
    }

    #[test]
    fn destroys_must_name_a_required_file_name_on_a_write_directory() {
        let base = || {
            let mut v = create_dir("local_write");
            v["resources"][0]["destroys"] = json!("/name");
            v
        };
        manifest(base()).unwrap();
        let mut v = base();
        v["resources"][0]["destroys"] = json!("/location");
        assert!(manifest(v).is_err());
        let mut v = base();
        v["input_schema"]["required"] = json!(["location"]);
        assert!(manifest(v).is_err());
        let mut v = base();
        v["resources"][0]["access"] = json!("read");
        v["effect_class"] = json!("read");
        assert!(manifest(v).is_err());
    }

    #[test]
    fn refuses_locations_outside_home() {
        for bad in ["/etc", "~/../../etc", "~/", "Desktop"] {
            let mut v = create_dir("local_write");
            v["resources"][0]["locations"]["desktop"] = json!(bad);
            assert!(manifest(v).is_err(), "{bad} was accepted");
        }
    }

    #[test]
    fn system_resources_are_read_only() {
        let mut v = create_dir("local_write");
        v["resources"] = json!([{ "kind": "system", "access": "read" }]);
        v["effect_class"] = json!("read");
        assert!(manifest(v.clone()).unwrap().needs_system());
        v["resources"][0]["access"] = json!("write");
        assert!(manifest(v).is_err());
    }

    #[test]
    fn a_session_resource_is_read_or_write_and_writing_is_local_write() {
        let mut v = create_dir("local_write");
        v["input_schema"]["properties"] =
            json!({ "theme": { "type": "string", "enum": ["dark"] } });
        v["input_schema"]["required"] = json!([]);
        v["resources"] = json!([{ "kind": "session", "access": "write" }]);
        let m = manifest(v.clone()).unwrap();
        assert_eq!(m.needs_session(), Some(Access::Write));
        v["effect_class"] = json!("read");
        let err = manifest(v.clone()).unwrap_err();
        assert!(err.contains("need local_write"), "{err}");
        v["resources"][0]["access"] = json!("read");
        assert_eq!(
            manifest(v.clone()).unwrap().needs_session(),
            Some(Access::Read)
        );
        v["resources"][0]["from_input"] = json!("/theme");
        assert!(manifest(v).is_err());
    }

    #[test]
    fn refuses_handles_without_resources() {
        let mut v = create_dir("local_write");
        v["input_schema"]["properties"]["secret"] = json!({ "x-handle": "file:read" });
        let err = manifest(v).unwrap_err();
        assert!(err.contains("no matching resource"), "{err}");
    }
}
