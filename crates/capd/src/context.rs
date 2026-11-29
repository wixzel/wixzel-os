//! The user context store (docs/milestones/m3-context.md, ADR-0013): what the
//! OS knows about the user, each item with its source, trust, sensitivity,
//! readers and expiry, sealed with XChaCha20-Poly1305 on disk. This module
//! keeps the items and decides what a given agent may see; the broker checks
//! grants, logs, and maps errors to replies. Project facts an agent offers
//! are shared with the other agents working in that project (ADR-0015).

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::identity::valid_agent_name;

pub const CATEGORIES: &[&str] = &["profile", "projects", "people", "notes"];
pub const MAX_ITEMS: usize = 4096;
pub const MAX_VALUE_BYTES: usize = 16 * 1024;
pub const MAX_READERS: usize = 32;
/// A deleted item can be put back (Settings' Undo) for this long, and
/// this many are kept, in memory only: never written to disk.
pub const RESTORE_SECS: u64 = 10 * 60;
const MAX_DELETED: usize = 32;
const MAGIC: &[u8; 6] = b"WXCTX1";
const HEADER: usize = 6 + 8;
const NONCE: usize = 24;

/// The pseudo-capability an agent's grant names to read a category.
pub fn grant_for(category: &str) -> String {
    format!("context:{category}")
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Source {
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    pub category: String,
    pub value: Value,
    pub source: Source,
    pub trust: String,
    pub sensitivity: String,
    pub readers: Vec<String>,
    #[serde(default)]
    pub expires_unix: Option<u64>,
    pub created: u64,
    #[serde(default)]
    pub read_by: BTreeMap<String, u64>,
    /// The project of the task that offered it, set by `capd` (ADR-0015).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
}

/// Who is reading: the agent, and the project its task works on.
#[derive(Debug, Clone, Copy)]
pub struct Reader<'a> {
    pub agent: &'a str,
    pub project: Option<&'a str>,
}

impl<'a> From<&'a str> for Reader<'a> {
    /// An agent with no project: only the items naming it.
    fn from(agent: &'a str) -> Reader<'a> {
        Reader {
            agent,
            project: None,
        }
    }
}

/// The user's wall: `reader` doesn't get `source`'s shared project facts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Wall {
    pub reader: String,
    pub source: String,
}

impl Item {
    fn live(&self, now: u64) -> bool {
        self.expires_unix.is_none_or(|t| now < t)
    }

    /// Whether `agent` is a reader (its category grant is checked apart).
    fn names(&self, agent: &str) -> bool {
        self.readers.iter().any(|r| r == agent)
            || (self.sensitivity != "sensitive" && self.readers.iter().any(|r| r == "*"))
    }

    /// Whether `r` may read it (its category grant is checked apart): it
    /// names the agent, or it's a project fact shared in `r`'s project
    /// (ADR-0015): `projects`, offered by another agent from a task that
    /// wasn't tainted (or vouched for by the user since), normal
    /// sensitivity, the same project, and no wall between the two.
    fn visible(&self, r: Reader, walls: &[Wall]) -> bool {
        if self.names(r.agent) {
            return true;
        }
        let Some(source) = self.source.agent.as_deref() else {
            return false;
        };
        self.category == "projects"
            && self.trust != "untrusted_content"
            && self.sensitivity == "normal"
            && self.project.is_some()
            && self.project.as_deref() == r.project
            && source != r.agent
            && !walls
                .iter()
                .any(|w| w.reader == r.agent && w.source == source)
    }

    /// What an agent is given: no readers list, no reading history.
    fn for_agent(&self) -> Value {
        json!({ "id": self.id, "category": self.category, "value": self.value,
                "source": self.source, "trust": self.trust,
                "sensitivity": self.sensitivity, "project": self.project })
    }

    fn for_user(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}

#[derive(Debug, PartialEq)]
pub enum Error {
    /// Bad parameters; the message says what.
    Invalid(String),
    /// No such item, or one this caller may not see: the same either way.
    NotFound,
    Full,
    Internal(String),
}

type Result<T> = std::result::Result<T, Error>;

pub struct Store {
    file: PathBuf,
    cipher: XChaCha20Poly1305,
    key_id: [u8; 8],
    items: Mutex<Vec<Item>>,
    /// Locked only briefly, never while waiting for `items`.
    walls: Mutex<Vec<Wall>>,
    /// Items the user deleted lately, with when, for `restore`. Locked
    /// only briefly, never while holding `items`.
    deleted: Mutex<Vec<(Item, u64)>>,
}

fn random<const N: usize>() -> std::io::Result<[u8; N]> {
    let mut bytes = [0u8; N];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes)
}

/// The store's key: created if missing, refused if the wrong size or
/// readable by anyone else.
fn load_key(path: &Path) -> std::result::Result<[u8; 32], String> {
    let show = |e: std::io::Error| format!("{}: {e}", path.display());
    if !path.exists() {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(show)?;
        }
        let key: [u8; 32] = random().map_err(show)?;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
            .map_err(show)?;
        f.write_all(&key)
            .and_then(|()| f.sync_all())
            .map_err(show)?;
        return Ok(key);
    }
    let meta = std::fs::metadata(path).map_err(show)?;
    if meta.permissions().mode() & 0o077 != 0 {
        return Err(format!(
            "{}: the context key must be readable only by its owner",
            path.display()
        ));
    }
    let bytes = std::fs::read(path).map_err(show)?;
    bytes
        .try_into()
        .map_err(|_| format!("{}: a context key is exactly 32 bytes", path.display()))
}

impl Store {
    /// Opens the store. A file that doesn't decrypt is moved aside and the
    /// store starts empty; the second value says so, for the audit log.
    pub fn open(
        file: PathBuf,
        key_path: &Path,
        now: u64,
    ) -> std::result::Result<(Store, Option<String>), String> {
        let key = load_key(key_path)?;
        let mut key_id = [0u8; 8];
        key_id.copy_from_slice(&Sha256::digest(key)[..8]);
        let store = Store {
            cipher: XChaCha20Poly1305::new_from_slice(&key)
                .map_err(|_| "bad context key".to_owned())?,
            key_id,
            file,
            items: Mutex::new(Vec::new()),
            walls: Mutex::new(Vec::new()),
            deleted: Mutex::new(Vec::new()),
        };
        if let Some(dir) = store.file.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let mut warning = None;
        match std::fs::read(&store.file) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("{}: {e}", store.file.display())),
            Ok(bytes) => match store.unseal(&bytes) {
                Ok((mut items, walls)) => {
                    items.retain(|i| i.live(now));
                    *store.items.lock().unwrap_or_else(|p| p.into_inner()) = items;
                    *store.walls.lock().unwrap_or_else(|p| p.into_inner()) = walls;
                }
                Err(why) => {
                    let aside = store.file.with_file_name(format!("context.bad-{now}"));
                    std::fs::rename(&store.file, &aside)
                        .map_err(|e| format!("{}: {e}", store.file.display()))?;
                    warning = Some(format!(
                        "the context store didn't open ({why}); it was kept as {} and the store starts empty",
                        aside.display()
                    ));
                }
            },
        }
        Ok((store, warning))
    }

    fn header(&self) -> Vec<u8> {
        let mut h = MAGIC.to_vec();
        h.extend_from_slice(&self.key_id);
        h
    }

    fn unseal(&self, bytes: &[u8]) -> std::result::Result<(Vec<Item>, Vec<Wall>), String> {
        if bytes.len() < HEADER + NONCE || &bytes[..6] != MAGIC {
            return Err("not a context store".into());
        }
        if bytes[6..HEADER] != self.key_id {
            return Err("sealed with another key".into());
        }
        let nonce = XNonce::from_slice(&bytes[HEADER..HEADER + NONCE]);
        let plain = self
            .cipher
            .decrypt(
                nonce,
                Payload {
                    msg: &bytes[HEADER + NONCE..],
                    aad: &bytes[..HEADER],
                },
            )
            .map_err(|_| "it was changed or damaged".to_owned())?;
        let v: Value = serde_json::from_slice(&plain).map_err(|e| e.to_string())?;
        if v["version"] != 0 {
            return Err("unsupported version".into());
        }
        let items = serde_json::from_value(v["items"].clone()).map_err(|e| e.to_string())?;
        let walls = match &v["walls"] {
            Value::Null => Vec::new(),
            w => serde_json::from_value(w.clone()).map_err(|e| e.to_string())?,
        };
        Ok((items, walls))
    }

    fn walls(&self) -> Vec<Wall> {
        self.walls.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    fn save(&self, items: &[Item]) -> Result<()> {
        let fail = |e: std::io::Error| Error::Internal(format!("{}: {e}", self.file.display()));
        let plain = json!({ "version": 0, "items": items, "walls": self.walls() }).to_string();
        let nonce: [u8; NONCE] = random().map_err(fail)?;
        let header = self.header();
        let sealed = self
            .cipher
            .encrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: plain.as_bytes(),
                    aad: &header,
                },
            )
            .map_err(|_| Error::Internal("can't seal the context store".into()))?;
        let tmp = self.file.with_file_name("context.tmp");
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)
            .map_err(fail)?;
        f.write_all(&header)
            .and_then(|()| f.write_all(&nonce))
            .and_then(|()| f.write_all(&sealed))
            .and_then(|()| f.sync_all())
            .map_err(fail)?;
        std::fs::rename(&tmp, &self.file).map_err(fail)
    }

    /// Runs `f` on the live items, saving if it says something changed.
    fn with<T>(&self, now: u64, f: impl FnOnce(&mut Vec<Item>) -> Result<(T, bool)>) -> Result<T> {
        let mut items = self.items.lock().unwrap_or_else(|p| p.into_inner());
        let before = items.len();
        items.retain(|i| i.live(now));
        let expired = items.len() != before;
        let (out, changed) = f(&mut items)?;
        if changed || expired {
            self.save(&items)?;
        }
        Ok(out)
    }

    // The user's methods (main socket).

    pub fn add(&self, params: &Value, now: u64) -> Result<(String, String)> {
        let p = fields(
            params,
            &[
                "category",
                "value",
                "sensitivity",
                "readers",
                "expires_unix",
            ],
        )?;
        let category = category(p.get("category"))?;
        let value = value(p.get("value"))?;
        let sensitivity = sensitivity(p.get("sensitivity"))?.unwrap_or("normal".into());
        let readers = readers(p.get("readers"))?.unwrap_or_default();
        check_sensitive(&sensitivity, &readers)?;
        let expires_unix = expires(p.get("expires_unix"))?;
        let id = new_id()?;
        let item = Item {
            id: id.clone(),
            category: category.clone(),
            value,
            source: Source {
                kind: "user".into(),
                agent: None,
                from: None,
            },
            trust: "user_entered".into(),
            sensitivity,
            readers,
            expires_unix,
            created: now,
            read_by: BTreeMap::new(),
            project: None,
        };
        self.insert(item, now)?;
        Ok((id, category))
    }

    /// The user's walls.
    pub fn wall_list(&self) -> Vec<Wall> {
        self.walls()
    }

    /// Puts up (`walled`) or takes down the wall between `reader` and
    /// `source`'s shared project facts.
    pub fn wall(&self, params: &Value, now: u64) -> Result<()> {
        let p = fields(params, &["reader", "source", "walled"])?;
        let name = |k: &str| -> Result<String> {
            p.get(k)
                .and_then(Value::as_str)
                .filter(|n| valid_agent_name(n))
                .map(str::to_owned)
                .ok_or_else(|| Error::Invalid(format!("{k} must be an agent name")))
        };
        let w = Wall {
            reader: name("reader")?,
            source: name("source")?,
        };
        let walled = p.get("walled").and_then(Value::as_bool).unwrap_or(true);
        {
            let mut walls = self.walls.lock().unwrap_or_else(|p| p.into_inner());
            walls.retain(|x| *x != w);
            if walled {
                walls.push(w);
            }
        }
        // Saved with the items (and never while holding `walls`).
        self.with(now, |_| Ok(((), true)))
    }

    fn insert(&self, item: Item, now: u64) -> Result<()> {
        self.with(now, |items| {
            if items.len() >= MAX_ITEMS {
                return Err(Error::Full);
            }
            items.push(item);
            Ok(((), true))
        })
    }

    /// Returns the item's category.
    pub fn update(&self, params: &Value, now: u64) -> Result<String> {
        let p = fields(
            params,
            &["id", "value", "sensitivity", "readers", "expires_unix"],
        )?;
        let id = p.get("id").and_then(Value::as_str).ok_or(Error::NotFound)?;
        let value = p.get("value").map(|v| value(Some(v))).transpose()?;
        let sens = sensitivity(p.get("sensitivity"))?;
        let rdrs = readers(p.get("readers"))?;
        let exp = match p.get("expires_unix") {
            None => None,
            Some(v) => Some(expires(Some(v))?),
        };
        self.with(now, |items| {
            let item = items
                .iter_mut()
                .find(|i| i.id == id)
                .ok_or(Error::NotFound)?;
            let sensitivity = sens.unwrap_or_else(|| item.sensitivity.clone());
            let readers = rdrs.unwrap_or_else(|| item.readers.clone());
            check_sensitive(&sensitivity, &readers)?;
            if let Some(v) = value {
                // The user has now vouched for this value.
                item.value = v;
                item.trust = "user_entered".into();
            }
            item.sensitivity = sensitivity;
            item.readers = readers;
            if let Some(e) = exp {
                item.expires_unix = e;
            }
            Ok((item.category.clone(), true))
        })
    }

    pub fn delete(&self, id: &str, now: u64) -> Result<String> {
        let item = self.with(now, |items| {
            let at = items
                .iter()
                .position(|i| i.id == id)
                .ok_or(Error::NotFound)?;
            Ok((items.remove(at), true))
        })?;
        let category = item.category.clone();
        let mut deleted = self.deleted.lock().unwrap_or_else(|p| p.into_inner());
        deleted.retain(|(_, at)| now.saturating_sub(*at) < RESTORE_SECS);
        if deleted.len() >= MAX_DELETED {
            deleted.remove(0);
        }
        deleted.push((item, now));
        Ok(category)
    }

    /// Puts back an item the user deleted in the last `RESTORE_SECS`,
    /// exactly as it was: its source, trust, readers and who read it. It
    /// reaches no one it didn't before. Returns its category.
    pub fn restore(&self, id: &str, now: u64) -> Result<String> {
        let item = {
            let mut deleted = self.deleted.lock().unwrap_or_else(|p| p.into_inner());
            deleted.retain(|(_, at)| now.saturating_sub(*at) < RESTORE_SECS);
            let at = deleted
                .iter()
                .position(|(i, _)| i.id == id)
                .ok_or(Error::NotFound)?;
            deleted.remove(at).0
        };
        let category = item.category.clone();
        self.insert(item, now)?;
        Ok(category)
    }

    pub fn all(&self, category: Option<&str>, now: u64) -> Result<Vec<Value>> {
        self.with(now, |items| {
            Ok((
                items
                    .iter()
                    .filter(|i| category.is_none_or(|c| i.category == c))
                    .map(Item::for_user)
                    .collect(),
                false,
            ))
        })
    }

    // Agents' methods. `granted` says whether the agent's grants cover a
    // category.

    pub fn list<'a>(
        &self,
        reader: impl Into<Reader<'a>>,
        category: Option<&str>,
        granted: &dyn Fn(&str) -> bool,
        now: u64,
    ) -> Result<Vec<Value>> {
        let r = reader.into();
        let walls = self.walls();
        self.with(now, |items| {
            let mut out = Vec::new();
            for i in items.iter_mut() {
                if category.is_none_or(|c| i.category == c)
                    && granted(&i.category)
                    && i.visible(r, &walls)
                {
                    i.read_by.insert(r.agent.to_owned(), now);
                    out.push(i.for_agent());
                }
            }
            let changed = !out.is_empty();
            Ok((out, changed))
        })
    }

    pub fn read<'a>(
        &self,
        reader: impl Into<Reader<'a>>,
        id: &str,
        granted: &dyn Fn(&str) -> bool,
        now: u64,
    ) -> Result<Value> {
        let r = reader.into();
        let walls = self.walls();
        self.with(now, |items| {
            let item = items
                .iter_mut()
                .find(|i| i.id == id && granted(&i.category) && i.visible(r, &walls))
                .ok_or(Error::NotFound)?;
            item.read_by.insert(r.agent.to_owned(), now);
            Ok((item.for_agent(), true))
        })
    }

    /// The item, if `agent` may read it, without recording a read: for
    /// checking a plan's references before it runs.
    pub fn peek<'a>(
        &self,
        reader: impl Into<Reader<'a>>,
        id: &str,
        granted: &dyn Fn(&str) -> bool,
        now: u64,
    ) -> Result<Item> {
        let r = reader.into();
        let walls = self.walls();
        let items = self.items.lock().unwrap_or_else(|p| p.into_inner());
        items
            .iter()
            .find(|i| i.id == id && i.live(now) && granted(&i.category) && i.visible(r, &walls))
            .cloned()
            .ok_or(Error::NotFound)
    }

    /// Whether any of these items (as returned to an agent) is untrusted
    /// content, which taints the task that read it.
    pub fn any_untrusted(items: &[Value]) -> bool {
        items.iter().any(|i| i["trust"] == "untrusted_content")
    }

    /// A fact an agent offers. `tainted`: its task has seen untrusted
    /// content, so the fact may have come from it. Returns `(id, category)`.
    pub fn propose<'a>(
        &self,
        reader: impl Into<Reader<'a>>,
        params: &Value,
        granted: &dyn Fn(&str) -> bool,
        tainted: bool,
        now: u64,
    ) -> Result<(String, String)> {
        let p = fields(params, &["category", "value"])?;
        let category = category(p.get("category"))?;
        if !granted(&category) {
            return Err(Error::Invalid(format!(
                "no grant for the {category} category; ask the user for it"
            )));
        }
        let value = value(p.get("value"))?;
        let Reader { agent, project } = reader.into();
        let id = new_id()?;
        let mut readers = vec![agent.to_owned()];
        if agent != "orchestrator" {
            readers.push("orchestrator".into());
        }
        let item = Item {
            id: id.clone(),
            category: category.clone(),
            value,
            source: Source {
                kind: "agent".into(),
                agent: Some(agent.to_owned()),
                from: None,
            },
            trust: if tainted {
                "untrusted_content"
            } else {
                "agent_inferred"
            }
            .into(),
            sensitivity: "normal".into(),
            readers,
            expires_unix: None,
            created: now,
            read_by: BTreeMap::new(),
            project: project.map(str::to_owned),
        };
        self.insert(item, now)?;
        Ok((id, category))
    }
}

fn new_id() -> Result<String> {
    let bytes: [u8; 16] = random().map_err(|e| Error::Internal(e.to_string()))?;
    Ok(format!(
        "ctx_{}",
        bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()
    ))
}

/// `params` as an object with only `allowed` keys.
fn fields<'a>(params: &'a Value, allowed: &[&str]) -> Result<&'a Map<String, Value>> {
    let p = params
        .as_object()
        .ok_or_else(|| Error::Invalid("params must be an object".into()))?;
    if let Some(k) = p.keys().find(|k| !allowed.contains(&k.as_str())) {
        return Err(Error::Invalid(format!("unexpected field `{k}`")));
    }
    Ok(p)
}

fn category(v: Option<&Value>) -> Result<String> {
    v.and_then(Value::as_str)
        .filter(|c| CATEGORIES.contains(c))
        .map(str::to_owned)
        .ok_or_else(|| Error::Invalid(format!("category is one of: {}", CATEGORIES.join(", "))))
}

fn value(v: Option<&Value>) -> Result<Value> {
    let v = v
        .filter(|v| v.is_object())
        .ok_or_else(|| Error::Invalid("value must be a JSON object".into()))?;
    if v.to_string().len() > MAX_VALUE_BYTES {
        return Err(Error::Invalid(format!(
            "value is over {MAX_VALUE_BYTES} bytes"
        )));
    }
    Ok(v.clone())
}

fn sensitivity(v: Option<&Value>) -> Result<Option<String>> {
    match v {
        None => Ok(None),
        Some(v) => v
            .as_str()
            .filter(|s| ["normal", "personal", "sensitive"].contains(s))
            .map(|s| Some(s.to_owned()))
            .ok_or_else(|| Error::Invalid("sensitivity is normal, personal or sensitive".into())),
    }
}

fn readers(v: Option<&Value>) -> Result<Option<Vec<String>>> {
    let Some(v) = v else { return Ok(None) };
    let bad = || {
        Error::Invalid(format!(
            "readers is a list of up to {MAX_READERS} agent names or \"*\""
        ))
    };
    let list = v
        .as_array()
        .filter(|l| l.len() <= MAX_READERS)
        .ok_or_else(bad)?;
    let mut out: Vec<String> = Vec::new();
    for r in list {
        let r = r
            .as_str()
            .filter(|r| *r == "*" || valid_agent_name(r))
            .ok_or_else(bad)?;
        if !out.iter().any(|o| o == r) {
            out.push(r.to_owned());
        }
    }
    Ok(Some(out))
}

fn check_sensitive(sensitivity: &str, readers: &[String]) -> Result<()> {
    if sensitivity == "sensitive" && readers.iter().any(|r| r == "*") {
        return Err(Error::Invalid(
            "a sensitive item must name its readers; it can't be for every agent".into(),
        ));
    }
    Ok(())
}

/// `None` for no expiry (absent or null).
fn expires(v: Option<&Value>) -> Result<Option<u64>> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .map(Some)
            .ok_or_else(|| Error::Invalid("expires_unix is a Unix time in seconds".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(dir: &Path) -> Store {
        Store::open(dir.join("context"), &dir.join("context.key"), 100)
            .unwrap()
            .0
    }

    fn dir(label: &str) -> crate::dev::TempDir {
        let d = crate::dev::temp_dir(label);
        std::fs::create_dir_all(&*d).unwrap();
        d
    }

    #[test]
    fn round_trips_sealed() {
        let d = dir("ctx-unit-rt");
        let s = store(&d);
        let (id, _) = s
            .add(
                &json!({ "category": "notes", "value": { "t": "hello-marker" } }),
                100,
            )
            .unwrap();
        let raw = std::fs::read(d.join("context")).unwrap();
        assert!(!String::from_utf8_lossy(&raw).contains("hello-marker"));
        let s2 = store(&d);
        assert_eq!(s2.all(None, 100).unwrap()[0]["id"], id);
    }

    #[test]
    fn the_key_is_private_and_exact() {
        let d = dir("ctx-unit-key");
        let key = d.join("context.key");
        store(&d);
        assert_eq!(
            std::fs::metadata(&key).unwrap().permissions().mode() & 0o777,
            0o600
        );
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(Store::open(d.join("context"), &key, 0).is_err());
    }

    #[test]
    fn readers_and_grants_both_decide() {
        let d = dir("ctx-unit-read");
        let s = store(&d);
        let add = |c: &str, r: Value| {
            s.add(&json!({ "category": c, "value": {}, "readers": r }), 100)
                .unwrap()
                .0
        };
        let a = add("projects", json!(["claude"]));
        let _b = add("projects", json!(["codex"]));
        let _c = add("notes", json!(["claude"]));
        let projects = |c: &str| c == "projects";
        let seen = s.list("claude", None, &projects, 100).unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0]["id"], a);
        assert!(seen[0].get("readers").is_none());
        assert_eq!(
            s.read("claude", "nope", &projects, 100),
            Err(Error::NotFound)
        );
    }

    #[test]
    fn project_facts_are_shared_in_their_project_only() {
        let d = dir("ctx-unit-share");
        let s = store(&d);
        let all = |_: &str| true;
        let at = |agent: &'static str, project: &'static str| Reader {
            agent,
            project: Some(project),
        };
        let fact = s
            .propose(
                at("claude", "/p/app"),
                &json!({ "category": "projects", "value": { "t": 1 } }),
                &all,
                false,
                100,
            )
            .unwrap()
            .0;
        let note = s
            .propose(
                at("claude", "/p/app"),
                &json!({ "category": "notes", "value": {} }),
                &all,
                false,
                100,
            )
            .unwrap()
            .0;
        let guess = s
            .propose(
                at("claude", "/p/app"),
                &json!({ "category": "projects", "value": {} }),
                &all,
                true,
                100,
            )
            .unwrap()
            .0;
        let seen = |r: Reader| -> Vec<String> {
            s.list(r, None, &all, 100)
                .unwrap()
                .iter()
                .map(|i| i["id"].as_str().unwrap().to_owned())
                .collect()
        };
        assert_eq!(seen(at("codex", "/p/app")), std::slice::from_ref(&fact));
        assert!(seen(at("codex", "/p/other")).is_empty());
        assert!(seen("codex".into()).is_empty());
        assert_eq!(seen("claude".into()).len(), 3, "its own, all of them");
        let only = |_: &str| false;
        assert!(
            s.list(at("codex", "/p/app"), None, &only, 100)
                .unwrap()
                .is_empty()
        );
        s.wall(&json!({ "reader": "codex", "source": "claude" }), 100)
            .unwrap();
        assert!(seen(at("codex", "/p/app")).is_empty());
        assert!(s.read(at("codex", "/p/app"), &fact, &all, 100).is_err());
        let _ = (note, guess);
    }

    #[test]
    fn bad_params_are_refused() {
        let d = dir("ctx-unit-bad");
        let s = store(&d);
        for p in [
            json!({ "category": "finance", "value": {} }),
            json!({ "category": "notes", "value": 1 }),
            json!({ "category": "notes", "value": {}, "trust": "user_entered" }),
            json!({ "category": "notes", "value": {}, "readers": ["Bad Name"] }),
            json!({ "category": "notes", "value": {}, "sensitivity": "sensitive", "readers": ["*"] }),
        ] {
            assert!(matches!(s.add(&p, 100), Err(Error::Invalid(_))), "{p}");
        }
    }

    #[test]
    fn a_deleted_item_comes_back_as_it_was_for_a_while_only() {
        let d = dir("ctx-unit-restore");
        let s = store(&d);
        let add = || {
            s.add(
                &json!({ "category": "projects", "value": { "t": "x" }, "readers": ["claude"] }),
                100,
            )
            .unwrap()
            .0
        };
        let all = |_: &str| true;
        let seen = |who: &str, now: u64| s.list(who, None, &all, now).unwrap().len();
        let a = add();
        assert_eq!(seen("claude", 100), 1);
        s.delete(&a, 110).unwrap();
        assert_eq!(seen("claude", 110), 0);
        // Not written anywhere: a new store has nothing to put back.
        assert!(matches!(store(&d).restore(&a, 120), Err(Error::NotFound)));

        assert_eq!(s.restore(&a, 120).unwrap(), "projects");
        let back = s.all(None, 120).unwrap();
        assert_eq!(back.len(), 1);
        assert_eq!(back[0]["id"], a);
        assert_eq!(back[0]["readers"], json!(["claude"]));
        // The same readers as before, and no one else.
        assert_eq!(seen("claude", 120), 1);
        assert_eq!(seen("codex", 120), 0);
        // Once only, and only what was deleted.
        assert!(matches!(s.restore(&a, 121), Err(Error::NotFound)));
        assert!(matches!(s.restore("nope", 121), Err(Error::NotFound)));

        let b = add();
        s.delete(&b, 200).unwrap();
        assert!(matches!(
            s.restore(&b, 200 + RESTORE_SECS),
            Err(Error::NotFound)
        ));
    }
}
