//! Default-deny policy. In v0 it's a static file of grants.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::RwLock;
use std::path::Path;

use serde::Deserialize;
use serde_json::Value;

use crate::identity::Subject;

fn any_task() -> String {
    "*".into()
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grant {
    pub subject: String,
    pub capability: String,
    #[serde(default = "any_task")]
    pub task: String,
    /// JSON pointer into the input → the values allowed there.
    #[serde(default)]
    pub constraints: BTreeMap<String, Vec<Value>>,
    #[serde(default)]
    pub expires_unix: Option<u64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub version: u32,
    #[serde(default)]
    pub grants: Vec<Grant>,
    /// Grants the user revoked since (subject, capability), which match
    /// nothing until the policy file drops them (m3-permissions.md).
    #[serde(skip)]
    revoked: RwLock<BTreeSet<(String, String)>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Allow,
    Deny(String),
}

impl Policy {
    pub fn load(path: &Path) -> Result<Policy, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let policy: Policy =
            serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        if policy.version != 0 {
            return Err(format!("{}: unsupported policy version", path.display()));
        }
        for g in &policy.grants {
            if let Some(bad) = g.constraints.keys().find(|k| !k.starts_with('/')) {
                return Err(format!("constraint `{bad}` must be a JSON pointer"));
            }
        }
        Ok(policy)
    }

    fn candidates<'a>(
        &'a self,
        who: &'a Subject,
        capability: &'a str,
    ) -> impl Iterator<Item = &'a Grant> + 'a {
        self.grants.iter().filter(move |g| {
            g.subject == who.id
                && g.capability == capability
                && (g.task == "*" || g.task == who.task)
                && !self.is_revoked(&g.subject, &g.capability)
        })
    }

    pub fn is_revoked(&self, subject: &str, capability: &str) -> bool {
        self.revoked
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .contains(&(subject.to_owned(), capability.to_owned()))
    }

    /// Revokes every grant of `capability` to `subject`. Returns how many
    /// grants that covers.
    pub fn revoke(&self, subject: &str, capability: &str) -> usize {
        let n = self
            .grants
            .iter()
            .filter(|g| g.subject == subject && g.capability == capability)
            .count();
        if n > 0 {
            self.revoked
                .write()
                .unwrap_or_else(|p| p.into_inner())
                .insert((subject.to_owned(), capability.to_owned()));
        }
        n
    }

    /// The revoked list, to save; and to load it back.
    pub fn revoked(&self) -> Vec<(String, String)> {
        let set = self.revoked.read().unwrap_or_else(|p| p.into_inner());
        set.iter().cloned().collect()
    }

    pub fn set_revoked(&self, list: Vec<(String, String)>) {
        *self.revoked.write().unwrap_or_else(|p| p.into_inner()) = list.into_iter().collect();
    }

    /// Whether `who` may see `capability` at all.
    pub fn may_discover(&self, who: &Subject, capability: &str, now: u64) -> bool {
        self.candidates(who, capability)
            .any(|g| g.expires_unix.is_none_or(|t| now < t))
    }

    /// Decides one call.
    pub fn decide(&self, who: &Subject, capability: &str, input: &Value, now: u64) -> Decision {
        let mut reason = format!("{} has no grant for {capability}", who.id);
        for g in self.candidates(who, capability) {
            if g.expires_unix.is_some_and(|t| now >= t) {
                reason = "the grant has expired".into();
                continue;
            }
            let unmet = g.constraints.iter().find(|(pointer, allowed)| {
                !input.pointer(pointer).is_some_and(|v| allowed.contains(v))
            });
            match unmet {
                None => return Decision::Allow,
                Some((pointer, allowed)) => {
                    let list: Vec<String> = allowed
                        .iter()
                        .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_owned))
                        .collect();
                    reason = format!("{pointer} must be one of: {}", list.join(", "));
                }
            }
        }
        Decision::Deny(reason)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn subject(id: &str, task: &str) -> Subject {
        Subject {
            id: id.into(),
            task: task.into(),
            pid: 1,
            uid: 1000,
        }
    }

    fn policy() -> Policy {
        serde_json::from_value(json!({
            "version": 0,
            "grants": [
                { "subject": "uid/1000", "capability": "os.fs.metadata.read" },
                { "subject": "agent/claude", "capability": "fs.create_directory", "task": "t1",
                  "constraints": { "/location": ["desktop"] } },
                { "subject": "agent/old", "capability": "os.fs.metadata.read", "expires_unix": 100 }
            ]
        }))
        .unwrap()
    }

    #[test]
    fn default_deny() {
        let p = policy();
        let d = p.decide(
            &subject("uid/1001", "-"),
            "os.fs.metadata.read",
            &json!({}),
            0,
        );
        assert!(matches!(d, Decision::Deny(_)));
        assert!(!p.may_discover(&subject("uid/1001", "-"), "os.fs.metadata.read", 0));
    }

    #[test]
    fn grants_allow() {
        let p = policy();
        let d = p.decide(
            &subject("uid/1000", "-"),
            "os.fs.metadata.read",
            &json!({}),
            0,
        );
        assert_eq!(d, Decision::Allow);
    }

    #[test]
    fn constraints_and_tasks_are_enforced() {
        let p = policy();
        let claude = subject("agent/claude", "t1");
        let ok = json!({"location": "desktop", "name": "a"});
        let bad = json!({"location": "documents", "name": "a"});
        assert_eq!(
            p.decide(&claude, "fs.create_directory", &ok, 0),
            Decision::Allow
        );
        let d = p.decide(&claude, "fs.create_directory", &bad, 0);
        assert_eq!(
            d,
            Decision::Deny("/location must be one of: desktop".into())
        );
        let other_task = subject("agent/claude", "t2");
        assert!(matches!(
            p.decide(&other_task, "fs.create_directory", &ok, 0),
            Decision::Deny(_)
        ));
    }

    #[test]
    fn expired_grants_deny() {
        let p = policy();
        let old = subject("agent/old", "-");
        assert_eq!(
            p.decide(&old, "os.fs.metadata.read", &json!({}), 50),
            Decision::Allow
        );
        assert_eq!(
            p.decide(&old, "os.fs.metadata.read", &json!({}), 100),
            Decision::Deny("the grant has expired".into())
        );
        assert!(!p.may_discover(&old, "os.fs.metadata.read", 100));
    }
}
