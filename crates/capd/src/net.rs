//! Network decisions for agents' egress filters (docs/milestones/m2-launcher.md,
//! "Network"). The filter asks about each host not on its own list; a host
//! with no decision becomes a pending request that the user answers with
//! `wx allow` or `wx deny`. Remembered answers are kept per agent.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// Most requests waiting for the user at once.
const MAX_PENDING: usize = 100;
/// Longest a filter may wait for an answer.
pub const MAX_WAIT: Duration = Duration::from_secs(30);

pub struct Net {
    file: PathBuf,
    inner: Mutex<Inner>,
    changed: Condvar,
}

#[derive(Default)]
struct Inner {
    /// agent → host → allowed.
    remembered: BTreeMap<String, BTreeMap<String, bool>>,
    pending: BTreeMap<u64, Pending>,
    next: u64,
}

struct Pending {
    agent: String,
    task: String,
    host: String,
    ts: u64,
    answer: Option<bool>,
}

pub enum Verdict {
    Allow,
    Deny,
    /// Still waiting for the user; this is the request's number.
    Pending(u64),
}

/// Host names as the egress filter sees them: DNS characters only.
pub fn valid_host(host: &str) -> bool {
    (1..=253).contains(&host.len())
        && host
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-')
}

impl Net {
    pub fn open(file: PathBuf) -> Result<Net, String> {
        let mut inner = Inner {
            next: 1,
            ..Inner::default()
        };
        if let Ok(text) = std::fs::read_to_string(&file) {
            let v: Value =
                serde_json::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?;
            if let Some(agents) = v["remembered"].as_object() {
                for (agent, hosts) in agents {
                    let hosts = hosts.as_object().into_iter().flatten();
                    let map = hosts
                        .filter_map(|(h, a)| a.as_bool().map(|a| (h.clone(), a)))
                        .collect();
                    inner.remembered.insert(agent.clone(), map);
                }
            }
        }
        Ok(Net {
            file,
            inner: Mutex::new(inner),
            changed: Condvar::new(),
        })
    }

    /// The remembered answer, or a pending request waited on for up to `wait`.
    pub fn decide(&self, agent: &str, task: &str, host: &str, now: u64, wait: Duration) -> Verdict {
        let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(&allowed) = inner.remembered.get(agent).and_then(|h| h.get(host)) {
            return if allowed {
                Verdict::Allow
            } else {
                Verdict::Deny
            };
        }
        let existing = inner
            .pending
            .iter()
            .find(|(_, p)| p.agent == agent && p.host == host && p.answer.is_none())
            .map(|(id, _)| *id);
        let id = match existing {
            Some(id) => id,
            None => {
                let waiting = inner
                    .pending
                    .values()
                    .filter(|p| p.answer.is_none())
                    .count();
                if waiting >= MAX_PENDING {
                    return Verdict::Deny;
                }
                let id = inner.next;
                inner.next += 1;
                inner.pending.insert(
                    id,
                    Pending {
                        agent: agent.into(),
                        task: task.into(),
                        host: host.into(),
                        ts: now,
                        answer: None,
                    },
                );
                id
            }
        };
        let deadline = Instant::now() + wait.min(MAX_WAIT);
        loop {
            match inner.pending.get(&id).and_then(|p| p.answer) {
                Some(true) => return Verdict::Allow,
                Some(false) => return Verdict::Deny,
                None => {}
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Verdict::Pending(id);
            }
            inner = self
                .changed
                .wait_timeout(inner, left)
                .unwrap_or_else(|p| p.into_inner())
                .0;
        }
    }

    pub fn requests(&self) -> Value {
        let inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let list: Vec<Value> = inner
            .pending
            .iter()
            .filter(|(_, p)| p.answer.is_none())
            .map(|(id, p)| {
                json!({ "id": id, "agent": p.agent, "task": p.task, "host": p.host, "ts": p.ts })
            })
            .collect();
        json!({ "requests": list })
    }

    /// Answers request `id`, or `agent`'s requests for `host`. Remembered
    /// answers also apply to every later request. Returns what was answered.
    pub fn answer(
        &self,
        id: Option<u64>,
        target: Option<(&str, &str)>,
        allowed: bool,
        remember: bool,
    ) -> Result<(String, String), String> {
        let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let (agent, host) = match (id, target) {
            (Some(id), _) => {
                let p = inner
                    .pending
                    .get(&id)
                    .filter(|p| p.answer.is_none())
                    .ok_or(format!("no request {id} is waiting"))?;
                (p.agent.clone(), p.host.clone())
            }
            (None, Some((a, h))) => (a.to_owned(), h.to_owned()),
            (None, None) => return Err("give a request number, or an agent and a host".into()),
        };
        for p in inner.pending.values_mut() {
            if p.agent == agent && p.host == host && p.answer.is_none() {
                p.answer = Some(allowed);
            }
        }
        if remember {
            inner
                .remembered
                .entry(agent.clone())
                .or_default()
                .insert(host.clone(), allowed);
            let text = json!({ "remembered": inner.remembered }).to_string();
            let tmp = self.file.with_extension("tmp");
            std::fs::write(&tmp, text)
                .and_then(|()| std::fs::rename(&tmp, &self.file))
                .map_err(|e| format!("can't save {}: {e}", self.file.display()))?;
        }
        // Answered requests are kept briefly so waiting filters see them.
        let cutoff = inner.next.saturating_sub(1000);
        inner
            .pending
            .retain(|id, p| p.answer.is_none() || *id > cutoff);
        self.changed.notify_all();
        Ok((agent, host))
    }
}
