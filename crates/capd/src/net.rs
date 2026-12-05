//! Requests waiting for the user, and remembered answers
//! (docs/milestones/m2-levels.md, m2-os-mcp.md). Kinds:
//!
//! - `net`: a host the egress filter asks about;
//! - `call`: a consequential capability an agent calls;
//! - `ask`: a permission an agent asks for in words;
//! - `suggest`: a command an agent suggests the user runs (never remembered);
//! - `pause`: a task paused by loop detection, resumed or stopped by the
//!   answer (never remembered; docs/milestones/m2-guardrails.md).
//!
//! The user answers with `wx allow` or `wx deny`, for the waiting call, the
//! task, the project or always. The most specific answer wins. Answers unused
//! for 30 days lapse; they're kept for 14 more days so the user can restore
//! them (docs/milestones/m3-permissions.md).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// Most requests waiting for the user at once.
const MAX_PENDING: usize = 100;
/// Most from one task, so one agent can't crowd out the rest.
const MAX_PENDING_TASK: usize = 20;
/// Longest a filter may wait for an answer.
pub const MAX_WAIT: Duration = Duration::from_secs(30);
/// Remembered answers not used for this long are forgotten.
pub const EXPIRY_SECS: u64 = 30 * 24 * 3600;
/// Lapsed answers are kept this long, for `permissions.restore`.
pub const KEEP_EXPIRED_SECS: u64 = 14 * 24 * 3600;
/// A remembered answer's last use is saved when it moves by this much.
const USED_SAVE_SECS: u64 = 3600;

pub struct Net {
    file: PathBuf,
    inner: Mutex<Inner>,
    changed: Condvar,
}

#[derive(Default)]
struct Inner {
    rules: Vec<Rule>,
    /// task → host → allowed, forgotten with the task.
    task_rules: BTreeMap<String, BTreeMap<String, bool>>,
    pending: BTreeMap<u64, Pending>,
    next: u64,
    /// Answers that lapsed unused, with when (m3-permissions.md).
    expired: Vec<(Rule, u64)>,
    /// Something to save: a last-used time moved far enough.
    dirty: bool,
}

/// A remembered answer: for one project, or (`project` empty) everywhere.
#[derive(Clone, Debug, PartialEq)]
struct Rule {
    kind: String,
    agent: String,
    project: String,
    host: String,
    allowed: bool,
    used: u64,
}

struct Pending {
    kind: String,
    /// What the agent said, and the call's input: shown to the user.
    detail: Value,
    agent: String,
    project: String,
    task: String,
    host: String,
    ts: u64,
    answer: Option<bool>,
    /// What the user's own run of an approved change produced.
    result: Option<Value>,
}

pub enum Verdict {
    /// With the result, when the user carried the call out themself.
    Allow(Option<Value>),
    Deny,
    /// Still waiting for the user; this is the request's number.
    Pending(u64),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scope {
    Once,
    Task,
    Project,
    Always,
}

impl Scope {
    pub fn parse(s: &str) -> Option<Scope> {
        Some(match s {
            "once" => Scope::Once,
            "task" => Scope::Task,
            "project" => Scope::Project,
            "always" => Scope::Always,
            _ => return None,
        })
    }
}

/// Host names as the egress filter sees them: DNS characters only.
pub fn valid_host(host: &str) -> bool {
    (1..=253).contains(&host.len())
        && host
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-')
}

impl Net {
    pub fn open(file: PathBuf, now: u64) -> Result<Net, String> {
        let mut inner = Inner {
            next: 1,
            ..Inner::default()
        };
        if let Ok(text) = std::fs::read_to_string(&file) {
            let v: Value =
                serde_json::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?;
            for r in v["rules"].as_array().into_iter().flatten() {
                inner.rules.push(Rule::from_json(r));
            }
            for e in v["expired"].as_array().into_iter().flatten() {
                let at = e["expired"].as_u64().unwrap_or(0);
                if now.saturating_sub(at) < KEEP_EXPIRED_SECS {
                    inner.expired.push((Rule::from_json(&e["rule"]), at));
                }
            }
            inner.lapse(now);
        }
        Ok(Net {
            file,
            inner: Mutex::new(inner),
            changed: Condvar::new(),
        })
    }

    /// The most specific answer, or a pending request waited on for up to
    /// `wait`. `host` is what's asked about: a host for `net`, a capability
    /// for `call`, the permission for `ask`, the command for `suggest`; a
    /// suggestion is never answered from memory.
    #[allow(clippy::too_many_arguments)]
    pub fn decide(
        &self,
        kind: &str,
        agent: &str,
        project: &str,
        task: &str,
        host: &str,
        detail: Value,
        now: u64,
        wait: Duration,
    ) -> Verdict {
        let key = format!("{kind}:{host}");
        let remember = !matches!(kind, "suggest" | "pause" | "plan" | "sink");
        let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if remember {
            if let Some(&allowed) = inner.task_rules.get(task).and_then(|h| h.get(&key)) {
                return verdict(allowed);
            }
            if let Some(allowed) = inner.remembered(kind, agent, project, host, now) {
                self.save_if_dirty(&mut inner);
                return verdict(allowed);
            }
        }
        let same = |p: &Pending| {
            p.kind == kind
                && p.agent == agent
                && p.project == project
                && p.task == task
                && p.host == host
                && (kind == "tool" || p.detail == detail)
        };
        // A call refused while it waited is made again once the user has
        // answered: that answer (even `once`) is for this repeat, and used up.
        if kind != "net" {
            let answered = inner
                .pending
                .iter()
                .find(|(_, p)| same(p) && p.answer.is_some())
                .map(|(id, p)| (*id, p.answer));
            if let Some((id, Some(allowed))) = answered {
                let result = inner.pending.remove(&id).and_then(|p| p.result);
                return with_result(allowed, result);
            }
        }
        let existing = inner
            .pending
            .iter()
            .find(|(_, p)| same(p) && p.answer.is_none())
            .map(|(id, _)| *id);
        let id = match existing {
            Some(id) => id,
            None => {
                let waiting = inner
                    .pending
                    .values()
                    .filter(|p| p.answer.is_none())
                    .count();
                let this_task = inner
                    .pending
                    .values()
                    .filter(|p| p.answer.is_none() && p.task == task)
                    .count();
                if waiting >= MAX_PENDING || this_task >= MAX_PENDING_TASK {
                    return Verdict::Deny;
                }
                let id = inner.next;
                inner.next += 1;
                inner.pending.insert(
                    id,
                    Pending {
                        kind: kind.into(),
                        detail,
                        agent: agent.into(),
                        project: project.into(),
                        task: task.into(),
                        host: host.into(),
                        ts: now,
                        answer: None,
                        result: None,
                    },
                );
                id
            }
        };
        let deadline = Instant::now() + wait.min(MAX_WAIT);
        loop {
            if let Some(allowed) = inner.pending.get(&id).and_then(|p| p.answer) {
                if kind != "net" {
                    let result = inner.pending.remove(&id).and_then(|p| p.result);
                    return with_result(allowed, result); // used up by this call
                }
                return verdict(allowed);
            }
            // An answer for the task, project or agent also counts.
            if remember {
                let task_answer = inner
                    .task_rules
                    .get(task)
                    .and_then(|h| h.get(&key))
                    .copied();
                if let Some(allowed) =
                    task_answer.or_else(|| inner.remembered(kind, agent, project, host, now))
                {
                    return verdict(allowed);
                }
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
                json!({ "id": id, "kind": p.kind, "agent": p.agent, "project": p.project,
                        "task": p.task, "host": p.host, "detail": p.detail, "ts": p.ts })
            })
            .collect();
        json!({ "requests": list })
    }

    /// The kind and subject of waiting request `id`.
    pub fn pending(&self, id: u64) -> Option<(String, String)> {
        let inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        inner
            .pending
            .get(&id)
            .filter(|p| p.answer.is_none())
            .map(|p| (p.kind.clone(), p.host.clone()))
    }

    /// Answers request `id` with `scope` (a suggestion only ever `once`),
    /// and the result when the user carried it out. Returns (kind, agent,
    /// project, host).
    pub fn answer(
        &self,
        id: u64,
        allowed: bool,
        scope: Scope,
        now: u64,
        result: Option<Value>,
    ) -> Result<(String, String, String, String), String> {
        let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let p = inner
            .pending
            .get_mut(&id)
            .filter(|p| p.answer.is_none())
            .ok_or(format!("no request {id} is waiting"))?;
        p.answer = Some(allowed);
        p.result = result;
        let (kind, agent, project, task, host) = (
            p.kind.clone(),
            p.agent.clone(),
            p.project.clone(),
            p.task.clone(),
            p.host.clone(),
        );
        let scope = if matches!(kind.as_str(), "suggest" | "pause" | "plan" | "sink") {
            Scope::Once
        } else {
            scope
        };
        match scope {
            Scope::Once => {}
            Scope::Task => {
                inner
                    .task_rules
                    .entry(task)
                    .or_default()
                    .insert(format!("{kind}:{host}"), allowed);
            }
            Scope::Project => inner.set(&kind, &agent, &project, &host, allowed, now),
            Scope::Always => inner.set(&kind, &agent, "", &host, allowed, now),
        }
        if matches!(scope, Scope::Project | Scope::Always) {
            self.save(&inner)?;
        }
        // Answered requests are kept briefly so waiting filters see them.
        let cutoff = inner.next.saturating_sub(1000);
        inner
            .pending
            .retain(|id, p| p.answer.is_none() || *id > cutoff);
        self.changed.notify_all();
        Ok((kind, agent, project, host))
    }

    /// Sets an answer ahead of any request: `project` empty for everywhere.
    pub fn set(
        &self,
        kind: &str,
        agent: &str,
        project: &str,
        host: &str,
        allowed: bool,
        now: u64,
    ) -> Result<(), String> {
        let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        inner.set(kind, agent, project, host, allowed, now);
        self.save(&inner)?;
        self.changed.notify_all();
        Ok(())
    }

    /// Removes remembered answers for `agent` and `host` (in `project`, or
    /// everywhere when `project` is None). Returns how many went.
    pub fn revoke(
        &self,
        kind: &str,
        agent: &str,
        host: &str,
        project: Option<&str>,
    ) -> Result<usize, String> {
        let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let before = inner.rules.len();
        inner.rules.retain(|r| {
            !(r.kind == kind
                && r.agent == agent
                && r.host == host
                && project.is_none_or(|p| r.project == p))
        });
        let gone = before - inner.rules.len();
        let key = format!("{kind}:{host}");
        for hosts in inner.task_rules.values_mut() {
            hosts.remove(&key);
        }
        // An answered request nobody has spent would allow one more call.
        inner.pending.retain(|_, p| {
            !(p.answer.is_some()
                && p.kind == kind
                && p.agent == agent
                && p.host == host
                && project.is_none_or(|project| p.project == project))
        });
        self.save(&inner)?;
        Ok(gone)
    }

    pub fn permissions(&self, agent: Option<&str>) -> Value {
        let inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let list: Vec<Value> = inner
            .rules
            .iter()
            .filter(|r| agent.is_none_or(|a| r.agent == a))
            .map(|r| {
                json!({ "kind": r.kind, "agent": r.agent, "project": r.project,
                        "host": r.host, "allowed": r.allowed, "used": r.used })
            })
            .collect();
        json!({ "permissions": list })
    }

    /// The task of waiting request `id`.
    pub fn task_of(&self, id: u64) -> Option<String> {
        let inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        inner
            .pending
            .get(&id)
            .filter(|p| p.answer.is_none())
            .map(|p| p.task.clone())
    }

    /// Drops request `id`, answered or not.
    pub fn forget(&self, id: u64) {
        let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        inner.pending.remove(&id);
        self.changed.notify_all();
    }

    /// Forgets a task's own answers, and its requests nobody answered.
    pub fn end_task(&self, task: &str) {
        let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        inner.task_rules.remove(task);
        // A tool request goes too: nobody is left to use it. A blocked host
        // stays, to be allowed ahead of the next run (m2-levels.md).
        inner.pending.retain(|_, p| {
            p.task != task || !matches!(p.kind.as_str(), "pause" | "plan" | "sink" | "tool")
        });
    }

    fn save_if_dirty(&self, inner: &mut Inner) {
        if std::mem::take(&mut inner.dirty)
            && let Err(e) = self.save(inner)
        {
            eprintln!("capd: {e}");
        }
    }

    /// The answer already given for this, if any, without asking: the
    /// task's, then the project's, then the agent's everywhere answer.
    pub fn lookup(
        &self,
        kind: &str,
        agent: &str,
        project: &str,
        task: &str,
        host: &str,
        now: u64,
    ) -> Option<bool> {
        let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let key = format!("{kind}:{host}");
        if let Some(&allowed) = inner.task_rules.get(task).and_then(|h| h.get(&key)) {
            return Some(allowed);
        }
        let found = inner.remembered(kind, agent, project, host, now);
        self.save_if_dirty(&mut inner);
        found
    }

    /// Every remembered answer still in force.
    pub fn rules(&self, now: u64) -> Vec<Value> {
        let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if inner.lapse(now) {
            let _ = self.save(&inner);
        }
        inner
            .rules
            .iter()
            .map(|r| {
                let mut v = r.to_json();
                v["expires"] = (r.used + EXPIRY_SECS).into();
                v
            })
            .collect()
    }

    /// Answers that lapsed in the last 14 days.
    pub fn expired(&self, now: u64) -> Vec<Value> {
        let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if inner.lapse(now) {
            let _ = self.save(&inner);
        }
        inner
            .expired
            .iter()
            .map(|(r, at)| {
                let mut v = r.to_json();
                v["expired"] = (*at).into();
                v
            })
            .collect()
    }

    /// Puts lapsed answers back, as if just used. `project` None: any.
    /// Returns how many came back.
    pub fn restore(
        &self,
        kind: &str,
        agent: &str,
        host: &str,
        project: Option<&str>,
        now: u64,
    ) -> Result<usize, String> {
        let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let (back, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut inner.expired)
            .into_iter()
            .partition(|(r, _)| {
                r.kind == kind
                    && r.agent == agent
                    && r.host == host
                    && project.is_none_or(|p| r.project == p)
            });
        inner.expired = keep;
        let n = back.len();
        for (r, _) in back {
            inner.set(&r.kind, &r.agent, &r.project, &r.host, r.allowed, now);
        }
        self.save(&inner)?;
        self.changed.notify_all();
        Ok(n)
    }

    fn save(&self, inner: &Inner) -> Result<(), String> {
        let rules: Vec<Value> = inner.rules.iter().map(Rule::to_json).collect();
        let expired: Vec<Value> = inner
            .expired
            .iter()
            .map(|(r, at)| json!({ "rule": r.to_json(), "expired": at }))
            .collect();
        let text = json!({ "rules": rules, "expired": expired }).to_string();
        let tmp = self.file.with_extension("tmp");
        std::fs::write(&tmp, text)
            .and_then(|()| std::fs::rename(&tmp, &self.file))
            .map_err(|e| format!("can't save {}: {e}", self.file.display()))
    }
}

impl Rule {
    fn from_json(r: &Value) -> Rule {
        let s = |k: &str| r[k].as_str().unwrap_or("").to_owned();
        Rule {
            kind: match s("kind").as_str() {
                "" => "net".to_owned(),
                k => k.to_owned(),
            },
            agent: s("agent"),
            project: s("project"),
            host: s("host"),
            allowed: r["allowed"].as_bool().unwrap_or(false),
            used: r["used"].as_u64().unwrap_or(0),
        }
    }

    fn to_json(&self) -> Value {
        json!({ "kind": self.kind, "agent": self.agent, "project": self.project,
                "host": self.host, "allowed": self.allowed, "used": self.used })
    }

    fn live(&self, now: u64) -> bool {
        now.saturating_sub(self.used) < EXPIRY_SECS
    }
}

impl Inner {
    /// Moves answers unused for 30 days to the expired list, and forgets
    /// expired ones past 14 days. Says whether anything moved.
    fn lapse(&mut self, now: u64) -> bool {
        let before = (self.rules.len(), self.expired.len());
        let (live, stale): (Vec<Rule>, Vec<Rule>) = std::mem::take(&mut self.rules)
            .into_iter()
            .partition(|r| r.live(now));
        self.rules = live;
        for r in stale {
            let at = r.used + EXPIRY_SECS;
            self.expired.push((r, at));
        }
        self.expired
            .retain(|(_, at)| now.saturating_sub(*at) < KEEP_EXPIRED_SECS);
        before != (self.rules.len(), self.expired.len())
    }

    /// The project's answer, else the agent's everywhere answer; marks it used.
    fn remembered(
        &mut self,
        kind: &str,
        agent: &str,
        project: &str,
        host: &str,
        now: u64,
    ) -> Option<bool> {
        let found = self
            .rules
            .iter_mut()
            .filter(|r| r.kind == kind && r.agent == agent && r.host == host)
            .filter(|r| r.live(now))
            .filter(|r| r.project == project || r.project.is_empty())
            .max_by_key(|r| !r.project.is_empty())?;
        if now.saturating_sub(found.used) >= USED_SAVE_SECS {
            self.dirty = true;
        }
        found.used = now;
        Some(found.allowed)
    }

    fn set(&mut self, kind: &str, agent: &str, project: &str, host: &str, allowed: bool, now: u64) {
        self.rules.retain(|r| {
            !(r.kind == kind && r.agent == agent && r.project == project && r.host == host)
        });
        self.rules.push(Rule {
            kind: kind.into(),
            agent: agent.into(),
            project: project.into(),
            host: host.into(),
            allowed,
            used: now,
        });
    }
}

fn verdict(allowed: bool) -> Verdict {
    with_result(allowed, None)
}

fn with_result(allowed: bool, result: Option<Value>) -> Verdict {
    if allowed {
        Verdict::Allow(result)
    } else {
        Verdict::Deny
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn net(label: &str) -> (Net, PathBuf) {
        let dir = std::env::temp_dir().join(format!("capd-net-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("net.json");
        (Net::open(file.clone(), 1000).unwrap(), file)
    }

    fn ask(n: &Net, project: &str, task: &str) -> &'static str {
        match n.decide(
            "net",
            "claude",
            project,
            task,
            "x.example",
            Value::Null,
            1000,
            Duration::ZERO,
        ) {
            Verdict::Allow(_) => "allow",
            Verdict::Deny => "deny",
            Verdict::Pending(_) => "pending",
        }
    }

    fn pending_id(n: &Net) -> u64 {
        n.requests()["requests"][0]["id"].as_u64().unwrap()
    }

    #[test]
    fn scopes_reach_as_far_as_they_say() {
        let (n, _) = net("scopes");
        assert_eq!(ask(&n, "/a", "t1"), "pending");
        n.answer(pending_id(&n), true, Scope::Task, 1000, None)
            .unwrap();
        assert_eq!(ask(&n, "/a", "t1"), "allow");
        assert_eq!(
            ask(&n, "/a", "t2"),
            "pending",
            "a task answer stays with the task"
        );
        n.answer(pending_id(&n), true, Scope::Project, 1000, None)
            .unwrap();
        assert_eq!(ask(&n, "/a", "t3"), "allow");
        assert_eq!(
            ask(&n, "/b", "t4"),
            "pending",
            "a project answer stays with the project"
        );
        n.answer(pending_id(&n), false, Scope::Always, 1000, None)
            .unwrap();
        assert_eq!(ask(&n, "/c", "t5"), "deny");
        assert_eq!(
            ask(&n, "/a", "t6"),
            "allow",
            "the project's answer beats the agent's"
        );
    }

    #[test]
    fn answers_persist_and_expire() {
        let (n, file) = net("persist");
        n.set("net", "claude", "", "x.example", true, 1000).unwrap();
        let again = Net::open(file.clone(), 1000 + EXPIRY_SECS - 1).unwrap();
        assert_eq!(ask(&again, "/a", "t"), "allow");
        let later = Net::open(file, 1000 + EXPIRY_SECS + 1).unwrap();
        assert_eq!(ask(&later, "/a", "t"), "pending");
    }

    #[test]
    fn kinds_keep_their_own_answers_and_suggestions_are_never_remembered() {
        let (n, _) = net("kinds");
        n.set("call", "claude", "", "x.example", true, 1000)
            .unwrap();
        assert_eq!(
            ask(&n, "/a", "t"),
            "pending",
            "a call answer isn't a host answer"
        );
        let suggest = |task: &str| {
            n.decide(
                "suggest",
                "claude",
                "/a",
                task,
                "rm -rf build",
                json!({}),
                1000,
                Duration::ZERO,
            )
        };
        let Verdict::Pending(id) = suggest("t") else {
            panic!("not pending")
        };
        n.answer(id, true, Scope::Always, 1000, None).unwrap();
        assert!(
            matches!(suggest("t"), Verdict::Allow(_)),
            "the answer, used up"
        );
        assert!(matches!(suggest("t"), Verdict::Pending(_)), "asked again");
        assert!(
            n.permissions(None)["permissions"]
                .as_array()
                .unwrap()
                .iter()
                .all(|r| r["kind"] != "suggest")
        );
    }

    #[test]
    fn revoke_removes_answers() {
        let (n, _) = net("revoke");
        n.set("net", "claude", "/a", "x.example", true, 1000)
            .unwrap();
        n.set("net", "claude", "", "x.example", true, 1000).unwrap();
        assert_eq!(
            n.revoke("net", "claude", "x.example", Some("/a")).unwrap(),
            1
        );
        assert_eq!(ask(&n, "/a", "t"), "allow");
        assert_eq!(n.revoke("net", "claude", "x.example", None).unwrap(), 1);
        assert_eq!(ask(&n, "/a", "t"), "pending");
    }
}
