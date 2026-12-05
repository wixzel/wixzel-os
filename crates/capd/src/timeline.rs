//! The activity timeline: the audit log told as a story, grouped by task, in
//! plain words (architecture §4.16; design notes in
//! docs/milestones/m3-timeline.md). The log is verified first, on the same
//! bytes that are then told; a broken chain gets `{tampered: true}` and no
//! story. Owner only: `server.rs` checks that before calling `answer`.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Value, json};

use crate::audit;
use crate::identity;
use crate::manifest::{EffectClass, Registry, ResourceKind};
use crate::rpc;

/// What the timeline needs to know about an installed capability.
#[derive(Debug, Clone)]
pub struct CapInfo {
    pub name: String,
    pub class: EffectClass,
    /// The directory resource: the input pointer, and named location → path.
    pub place: Option<(String, BTreeMap<String, String>)>,
}

pub type Caps = BTreeMap<String, CapInfo>;

pub fn caps(registry: &Registry) -> Caps {
    registry
        .capabilities
        .iter()
        .map(|(id, c)| {
            let m = &c.manifest;
            let place = m
                .resources
                .iter()
                .find(|r| r.kind == ResourceKind::Directory)
                .map(|r| (r.from_input.clone(), r.locations.clone()));
            let info = CapInfo {
                name: m.name.clone(),
                class: m.effect_class,
                place,
            };
            (id.clone(), info)
        })
        .collect()
}

/// `audit.timeline {day?, agent?, task?}`: reads and verifies the log in
/// `dir`, then tells it. `home` is the caller's home folder, shown as `~`.
pub fn answer(
    dir: &Path,
    params: &Value,
    registry: &Registry,
    home: Option<&Path>,
) -> Result<Value, rpc::Error> {
    let filter = Filter::parse(params).map_err(|e| rpc::Error::new(rpc::INVALID_PARAMS, e))?;
    let (text, head) = audit::read(dir).map_err(|e| rpc::Error::new(rpc::INTERNAL, e))?;
    Ok(build(
        &text,
        head.as_deref(),
        &filter,
        &caps(registry),
        home,
    ))
}

/// What to keep.
#[derive(Debug, Default, Clone)]
pub struct Filter {
    /// [start, end) in seconds, UTC.
    pub day: Option<(u64, u64)>,
    pub agent: Option<String>,
    pub task: Option<String>,
}

impl Filter {
    pub fn parse(params: &Value) -> Result<Filter, String> {
        let usage =
            "params are {day?: \"YYYY-MM-DD\", offset?: SECONDS, agent?: NAME, task?: TASK}";
        let map = match params {
            Value::Null => return Ok(Filter::default()),
            Value::Object(m) => m,
            _ => return Err(usage.into()),
        };
        let mut f = Filter::default();
        let mut offset = 0i64;
        for (key, value) in map {
            // Seconds east of UTC: `day` is then that local day.
            if key == "offset" {
                offset = value
                    .as_i64()
                    .filter(|o| o.abs() <= MAX_OFFSET)
                    .ok_or("offset must be seconds east of UTC, at most 14 hours")?;
                continue;
            }
            let Some(text) = value.as_str() else {
                return Err(usage.into());
            };
            match key.as_str() {
                "day" => f.day = Some(day_bounds(text).ok_or("day must be a date, YYYY-MM-DD")?),
                "agent" if identity::valid_agent_name(text) => f.agent = Some(text.into()),
                "agent" => return Err("agent isn't a valid agent name".into()),
                "task" if valid_task(text) => f.task = Some(text.into()),
                "task" => return Err("task must be a task id (32 hex digits)".into()),
                _ => return Err(usage.into()),
            }
        }
        if let Some((a, b)) = f.day {
            let shift = |t: u64| t.saturating_add_signed(-offset);
            f.day = Some((shift(a), shift(b)));
        }
        Ok(f)
    }
}

/// The furthest a time zone is from UTC.
const MAX_OFFSET: i64 = 14 * 3600;

fn valid_task(t: &str) -> bool {
    t.len() == 32 && t.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'))
}

/// The day's first second and the next day's, UTC.
pub fn day_bounds(day: &str) -> Option<(u64, u64)> {
    let b = day.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let num = |s: &str| {
        s.parse::<i64>()
            .ok()
            .filter(|_| s.bytes().all(|c| c.is_ascii_digit()))
    };
    let (y, m, d) = (num(&day[..4])?, num(&day[5..7])?, num(&day[8..])?);
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let month_days = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if !(1970..=9999).contains(&y)
        || !(1..=12).contains(&m)
        || d < 1
        || d > month_days[m as usize - 1]
    {
        return None;
    }
    // Days since 1970-01-01 (Howard Hinnant's days_from_civil).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let start = u64::try_from(days).ok()? * 86_400;
    Some((start, start + 86_400))
}

/// Agent-written text, safe for a terminal and the UI: no control
/// characters, at most 300 characters (the rule `wx log` uses).
fn shown(text: &str) -> String {
    let mut out: String = text
        .chars()
        .map(|c| if c.is_control() { '?' } else { c })
        .take(300)
        .collect();
    if text.chars().count() > 300 {
        out.push('…');
    }
    out
}

/// "claude" → "Claude".
fn display(agent: &str) -> String {
    let mut c = agent.chars();
    match c.next() {
        Some(first) => first.to_uppercase().chain(c).collect(),
        None => "An agent".into(),
    }
}

fn str_at<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

/// One line of the story, while it's being built.
struct Item {
    kind: &'static str,
    text: String,
    capability: String,
    count: u64,
    ts: u64,
    until: u64,
    seq: (u64, u64),
    approved: bool,
    undo: Option<String>,
    fold: Option<Fold>,
    /// A request waiting for the user: (kind, target), and its text once answered.
    waiting: Option<((String, String), String)>,
    /// For `reached`: the hosts, in the order first reached.
    hosts: Vec<String>,
}

/// How a line reads when several like it are folded into it.
#[derive(Clone)]
struct Fold {
    key: String,
    /// "Claude listed", then " 3 folders in ~/Documents" is added.
    lead: String,
    noun: Option<String>,
    place: Option<String>,
    /// "the system's details", for "checked the system's details 3 times".
    object: String,
}

impl Fold {
    fn text(&self, n: u64) -> String {
        match (&self.noun, &self.place) {
            (Some(noun), Some(place)) => format!("{} {n} {noun} {place}", self.lead),
            (Some(noun), None) => format!("{} {n} {noun}", self.lead),
            (None, _) => format!("{} {} {n} times", self.lead, self.object),
        }
    }
}

impl Item {
    fn new(kind: &'static str, text: String, capability: &str, e: &Value) -> Item {
        let ts = e["ts"].as_u64().unwrap_or(0);
        let seq = e["seq"].as_u64().unwrap_or(0);
        Item {
            kind,
            text,
            capability: capability.to_owned(),
            count: 1,
            ts,
            until: ts,
            seq: (seq, seq),
            approved: false,
            undo: None,
            fold: None,
            waiting: None,
            hosts: Vec::new(),
        }
    }

    fn to_json(&self) -> Value {
        let mut v = json!({
            "kind": self.kind, "text": self.text, "capability": self.capability,
            "count": self.count, "ts": self.ts, "until": self.until,
            "seq": [self.seq.0, self.seq.1],
        });
        if self.approved {
            v["approved"] = true.into();
        }
        if let Some(u) = &self.undo {
            v["undo"] = u.clone().into();
        }
        if self.kind == "reached" {
            v["hosts"] = json!(self.hosts);
        }
        v
    }
}

struct Task {
    id: String,
    agent: String,
    /// As `agent.start` gave it, to match answers; and as shown.
    project_raw: String,
    project: String,
    plan_only: bool,
    request: Option<String>,
    started: u64,
    ended: Option<u64>,
    stopped: Option<String>,
    items: Vec<Item>,
    /// Answers the user gave that a later entry used: (kind, target, once).
    approvals: Vec<(String, String, bool)>,
    /// Whether the agent and task filters keep this task.
    kept_by_task: bool,
    /// Whether it's in the answer: kept, and started or active on the day.
    kept: bool,
}

impl Task {
    fn about(&self) -> String {
        if self.plan_only {
            match &self.request {
                Some(r) => format!("wx do: \"{}\"", shown(r)),
                None => "wx do".into(),
            }
        } else if self.project.is_empty() {
            display(&self.agent)
        } else {
            format!("{} in {}", display(&self.agent), self.project)
        }
    }

    /// Adds a line, folding it into the last one when they're alike.
    fn push(&mut self, item: Item) {
        // A run of sites reached is one line.
        if item.kind == "reached"
            && let Some(last) = self.items.last_mut()
            && last.kind == "reached"
        {
            for h in item.hosts {
                if !last.hosts.contains(&h) {
                    last.hosts.push(h);
                }
            }
            last.count = last.hosts.len() as u64;
            last.until = item.until;
            last.seq.1 = item.seq.1;
            last.text = reached_text(&display(&self.agent), &last.hosts);
            return;
        }
        if let (Some(last), Some(fold)) = (self.items.last_mut(), &item.fold)
            && last.fold.as_ref().is_some_and(|f| f.key == fold.key)
        {
            last.count += 1;
            last.until = item.until;
            last.seq.1 = item.seq.1;
            last.text = fold.text(last.count);
            return;
        }
        self.items.push(item);
    }

    /// Uses up an answer that let `target` through, if there is one.
    fn approved(&mut self, kind: &str, target: &str) -> bool {
        let Some(i) = self
            .approvals
            .iter()
            .position(|(k, t, _)| k == kind && t == target)
        else {
            return false;
        };
        if self.approvals[i].2 {
            self.approvals.remove(i);
        }
        true
    }

    /// The request the user just answered is no longer waiting.
    fn answered(&mut self, kind: &str, target: &str) {
        let key = (kind.to_owned(), target.to_owned());
        if let Some(item) = self
            .items
            .iter_mut()
            .rev()
            .find(|i| i.waiting.as_ref().is_some_and(|(k, _)| *k == key))
            && let Some((_, text)) = item.waiting.take()
        {
            item.text = text;
            item.kind = "asked";
        }
    }

    fn to_json(&self) -> Value {
        let state = if self.stopped.is_some() {
            "stopped"
        } else if self.ended.is_some() {
            "ended"
        } else {
            "running"
        };
        json!({
            "task": self.id, "agent": self.agent, "project": self.project,
            "plan_only": self.plan_only, "request": self.request, "about": self.about(),
            "started": self.started, "ended": self.ended, "state": state,
            "reason": self.stopped,
            "items": self.items.iter().map(Item::to_json).collect::<Vec<_>>(),
        })
    }
}

/// What a capability call did, in words: "listed" "~/Documents/a".
struct Act {
    past: &'static str,
    base: &'static str,
    object: String,
    /// For folding: the plural noun and the place ("in ~/Documents").
    fold: Option<(Option<&'static str>, Option<String>)>,
}

/// Where a call happened, from the manifest: the named location's path,
/// then `/folder`, then `name_key`'s file.
fn place(info: Option<&CapInfo>, input: &Value, project: &str) -> (String, String) {
    let location = info
        .and_then(|i| i.place.as_ref())
        .and_then(|(ptr, locations)| {
            let name = input.pointer(ptr).and_then(Value::as_str)?;
            locations.get(name).cloned()
        })
        .map(|l| {
            if l == "@project" {
                project.to_owned()
            } else {
                l
            }
        })
        .unwrap_or_else(|| "a folder".into());
    let mut path = location.clone();
    if let Some(f) = input.get("folder").and_then(Value::as_str) {
        path = format!("{path}/{}", shown(f));
    }
    (location, path)
}

fn act(capability: &str, info: Option<&CapInfo>, input: &Value, project: &str) -> Act {
    let (location, folder) = place(info, input, project);
    let file = |key: &str| format!("{folder}/{}", shown(str_at(input, key)));
    let a = |past, base, object: String, fold| Act {
        past,
        base,
        object,
        fold,
    };
    let into = |prep: &str| Some(format!("{prep} {location}"));
    match capability {
        "fs.list_directory" => a(
            "listed",
            "list",
            folder,
            Some((Some("folders"), into("in"))),
        ),
        "fs.read_text" => a(
            "read",
            "read",
            "a file you handed it".into(),
            Some((Some("files you handed it"), None)),
        ),
        "fs.search" => a(
            "searched",
            "search",
            format!("{location} for \"{}\"", shown(str_at(input, "query"))),
            Some((Some("times"), into("in"))),
        ),
        "os.fs.metadata.read" => a(
            "looked at",
            "look at",
            "a file's details".into(),
            Some((Some("files' details"), None)),
        ),
        "os.system.info" => a(
            "checked",
            "check",
            "the system's details".into(),
            Some((None, None)),
        ),
        "fs.create_text_file" => a(
            "created",
            "create",
            file("name"),
            Some((Some("files"), into("in"))),
        ),
        "fs.create_directory" => a(
            "made",
            "make",
            format!("the folder {}", file("name")),
            Some((Some("folders"), into("in"))),
        ),
        "fs.copy_into" => a(
            "copied",
            "copy",
            format!("a file into {}", file("name")),
            Some((Some("files"), into("into"))),
        ),
        "fs.replace_text_file" => a("replaced", "replace", file("name"), None),
        "fs.delete" => a("deleted", "delete", file("name"), None),
        "fs.trash" => a(
            "moved",
            "move",
            format!("{} to the Trash", file("name")),
            None,
        ),
        "fs.rename" if !str_at(input, "to_folder").is_empty() => a(
            "moved",
            "move",
            format!(
                "{} into {}",
                file("from"),
                shown(str_at(input, "to_folder"))
            ),
            None,
        ),
        "fs.rename" => a(
            "renamed",
            "rename",
            format!("{} to {}", file("from"), shown(str_at(input, "to"))),
            None,
        ),
        "git.push" => a(
            "pushed",
            "push",
            format!(
                "{} to {}",
                shown(str_at(input, "branch")),
                shown(str_at(input, "url"))
            ),
            None,
        ),
        "settings.read" => a(
            "checked",
            "check",
            "your settings".into(),
            Some((None, None)),
        ),
        other => match settings_area(other) {
            Some(area) => a(
                "changed",
                "change",
                format!("the {} settings", area.replace('_', " ")),
                Some((None, None)),
            ),
            None => a("used", "use", quoted_name(other, info), Some((None, None))),
        },
    }
}

/// The area of an everyday settings capability, `settings.<area>.set`
/// (ADR-0020).
fn settings_area(capability: &str) -> Option<&str> {
    capability
        .strip_prefix("settings.")?
        .strip_suffix(".set")
        .filter(|area| !area.is_empty())
}

fn quoted_name(capability: &str, info: Option<&CapInfo>) -> String {
    format!(
        "\"{}\"",
        shown(info.map_or(capability, |i| i.name.as_str()))
    )
}

fn class_words(class: &str) -> &'static str {
    match class {
        "read" => "that only reads",
        "local_write" => "that changes your files",
        "external" => "that reaches outside this computer",
        _ => "with consequences beyond this computer",
    }
}

fn scope_words(scope: &str) -> &'static str {
    match scope {
        "once" => "once",
        "task" => "for this task",
        "always" => "always",
        _ => "for this project",
    }
}

/// The request number in a refusal that waits for the user.
fn request_number(reason: &str) -> Option<u64> {
    let rest = &reason[reason.find("wx allow ")? + 9..];
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// "Claude reached a.com", "… a.com and b.com", "… a, b, c and 2 more sites".
fn reached_text(name: &str, hosts: &[String]) -> String {
    let list = match hosts {
        [] => "a site".to_owned(),
        [a] => a.clone(),
        [a, b] => format!("{a} and {b}"),
        [a, b, c] => format!("{a}, {b} and {c}"),
        [a, b, c, rest @ ..] => format!(
            "{a}, {b}, {c} and {} more {}",
            rest.len(),
            if rest.len() == 1 { "site" } else { "sites" }
        ),
    };
    format!("{name} reached {list}")
}

/// Methods that are reads or bookkeeping, not anyone's doing.
const UNTOLD: &[&str] = &[
    "audit.tail",
    "audit.verify",
    "audit.timeline",
    "net.requests",
    "net.permissions",
    "task.status",
    "task.charge",
    "undo.list",
    "capd.hello",
];

/// Builds the story from the log's text and head, after checking them.
pub fn build(
    text: &str,
    head: Option<&str>,
    filter: &Filter,
    caps: &Caps,
    home: Option<&Path>,
) -> Value {
    let verified = match audit::check_text(text, head) {
        Ok(v) => v,
        Err(b) => return json!({ "tampered": true, "at": b.at, "error": b.why }),
    };
    let mut story = Story {
        filter,
        caps,
        home: home.map(|h| h.display().to_string()),
        tasks: Vec::new(),
        index: BTreeMap::new(),
        you: Vec::new(),
    };
    for line in text.lines() {
        // Verified above, so every line is a JSON object.
        if let Ok(e) = serde_json::from_str::<Value>(line) {
            story.entry(&e);
        }
    }
    let tasks: Vec<Value> = story
        .tasks
        .iter()
        .filter(|t| t.kept)
        .map(Task::to_json)
        .collect();
    let you: Vec<Value> = story.you.iter().map(Item::to_json).collect();
    json!({ "tampered": false, "entries": verified.entries, "tasks": tasks, "you": you })
}

struct Story<'a> {
    filter: &'a Filter,
    caps: &'a Caps,
    home: Option<String>,
    tasks: Vec<Task>,
    index: BTreeMap<String, usize>,
    you: Vec<Item>,
}

impl Story<'_> {
    fn on_day(&self, e: &Value) -> bool {
        let ts = e["ts"].as_u64().unwrap_or(0);
        self.filter.day.is_none_or(|(a, b)| (a..b).contains(&ts))
    }

    fn task_mut(&mut self, id: &str) -> Option<&mut Task> {
        let i = *self.index.get(id)?;
        self.tasks.get_mut(i)
    }

    /// Adds a line to a task, if the filters keep it.
    fn tell(&mut self, task: &str, item: Item, e: &Value) {
        let on_day = self.on_day(e);
        if let Some(t) = self.task_mut(task)
            && t.kept_by_task
            && on_day
        {
            t.kept = true;
            t.push(item);
        }
    }

    /// Adds a line to the user's own group, if the filters keep it.
    fn tell_you(&mut self, item: Item, e: &Value, agent: Option<&str>) {
        if self.filter.task.is_some() || !self.on_day(e) {
            return;
        }
        if let Some(a) = &self.filter.agent
            && agent != Some(a.as_str())
        {
            return;
        }
        self.you.push(item);
    }

    fn shorten(&self, path: &str) -> String {
        match &self.home {
            Some(h) if path == h => "~".into(),
            Some(h) => match path
                .strip_prefix(h.as_str())
                .and_then(|r| r.strip_prefix('/'))
            {
                Some(rest) => format!("~/{}", shown(rest)),
                None => shown(path),
            },
            None => shown(path),
        }
    }

    fn entry(&mut self, e: &Value) {
        let method = str_at(e, "capability");
        let input = &e["input"];
        let outcome = str_at(e, "outcome");
        let reason = shown(str_at(e, "reason"));
        let subject = str_at(e, "subject");
        let own_task = str_at(e, "task").to_owned();
        let named_task = str_at(input, "task").to_owned();
        if UNTOLD.contains(&method) {
            return;
        }
        match method {
            "agent.start" => self.start(e),
            "agent.end" => {
                let ts = e["ts"].as_u64().unwrap_or(0);
                if let Some(t) = self.task_mut(&named_task) {
                    t.ended = Some(ts);
                    for item in &mut t.items {
                        if let Some((_, text)) = item.waiting.take() {
                            item.text = text.replacen(')', ", not answered)", 1);
                            item.kind = "asked";
                        }
                    }
                }
                self.tell(
                    &named_task,
                    Item::new("ended", "Ended.".into(), method, e),
                    e,
                );
            }
            "task.stopped" => {
                if let Some(t) = self.task_mut(&named_task) {
                    t.stopped = Some(reason.clone());
                }
                let item = Item::new("stopped", format!("Stopped: {reason}"), method, e);
                self.tell(&named_task, item, e);
            }
            "task.paused" => {
                let item = Item::new("paused", format!("Paused: {reason}"), method, e);
                self.tell(&named_task, item, e);
            }
            "task.resumed" => {
                let name = display(str_at(input, "agent"));
                let item = Item::new("resumed", format!("You let {name} carry on"), method, e);
                self.tell(&named_task, item, e);
            }
            "plan.submit" => {
                let n = input["steps"].as_array().map_or(0, Vec::len);
                let steps = if n == 1 { "step" } else { "steps" };
                let text = format!(
                    "The orchestrator proposed a plan of {n} {steps} {}",
                    class_words(str_at(input, "effect_class"))
                );
                self.tell(&own_task, Item::new("plan", text, method, e), e);
            }
            "plan.run" => self.plan_run(e, &own_task, &reason),
            "os.permission.request" | "os.command.suggest" => self.request(e, &own_task),
            "net.allow" | "net.deny" => self.answer(e),
            "net.reached" => {
                // Only a plain host name is told (capd checked it when logging).
                let host = str_at(input, "host");
                if crate::net::valid_host(host) {
                    let mut item = Item::new(
                        "reached",
                        reached_text(&display(str_at(input, "agent")), &[host.to_owned()]),
                        method,
                        e,
                    );
                    item.hosts.push(host.to_owned());
                    self.tell(&named_task, item, e);
                }
            }
            "net.set" | "net.revoke" => {
                let agent = str_at(input, "agent");
                let name = display(agent);
                let target = self.target_words(str_at(input, "kind"), str_at(input, "host"));
                let text = if method == "net.revoke" {
                    format!("You took back {name}'s permission to {target}")
                } else if input["allowed"] == false {
                    format!("You refused {name} permission to {target}, ahead of time")
                } else {
                    format!("You allowed {name} to {target}, ahead of time")
                };
                self.tell_you(Item::new("you", text, method, e), e, Some(agent));
            }
            "undo.restore" => {
                let text = format!("You put back {}", self.shorten(str_at(input, "path")));
                self.tell_you(Item::new("you", text, method, e), e, None);
            }
            capability if subject.starts_with("agent/") => {
                self.call(e, capability, &own_task, outcome, &reason)
            }
            capability => {
                let name = quoted_name(capability, self.caps.get(capability));
                let text = match outcome {
                    "ok" => format!("You used {name}"),
                    _ => format!("Your call to {name} was refused: {reason}"),
                };
                self.tell_you(Item::new("you", text, capability, e), e, None);
            }
        }
    }

    fn start(&mut self, e: &Value) {
        let input = &e["input"];
        let id = str_at(input, "task").to_owned();
        let agent = str_at(input, "agent").to_owned();
        let project_raw = str_at(input, "project").to_owned();
        let filter = self.filter;
        let kept_by_task = filter.task.as_ref().is_none_or(|t| *t == id)
            && filter.agent.as_ref().is_none_or(|a| *a == agent);
        let task = Task {
            project: if project_raw.is_empty() {
                String::new()
            } else {
                self.shorten(&project_raw)
            },
            id: id.clone(),
            agent,
            project_raw,
            plan_only: input["plan_only"] == true,
            request: input.get("request").and_then(Value::as_str).map(shown),
            started: e["ts"].as_u64().unwrap_or(0),
            ended: None,
            stopped: None,
            items: Vec::new(),
            approvals: Vec::new(),
            // A task started on the day is told even if it did nothing.
            kept: kept_by_task && self.on_day(e),
            kept_by_task,
        };
        self.index.insert(id, self.tasks.len());
        self.tasks.push(task);
    }

    /// "use \"Send a test message\"", "reach example.com", "run `ls`".
    fn target_words(&self, kind: &str, target: &str) -> String {
        match kind {
            "call" | "pause" => format!("use {}", quoted_name(target, self.caps.get(target))),
            "tool" => {
                let (id, folder) = match target.split_once('@') {
                    Some((id, folder)) => (id, format!(" in {}", shown(folder))),
                    None => (target, String::new()),
                };
                format!("use {}{folder}", quoted_name(id, self.caps.get(id)))
            }
            "suggest" => format!("run `{}`", shown(target)),
            "plan" => "run the plan".into(),
            _ => format!("reach {}", shown(target)),
        }
    }

    fn plan_run(&mut self, e: &Value, task: &str, reason: &str) {
        let plan = str_at(&e["input"], "plan").to_owned();
        let method = "plan.run";
        let mut item = match str_at(e, "outcome") {
            "ok" => {
                let approved = self
                    .task_mut(task)
                    .is_some_and(|t| t.approved("plan", &plan));
                let mut i = Item::new("plan", "Ran the plan".into(), method, e);
                if approved {
                    i.text.push_str(" (you approved)");
                    i.approved = true;
                }
                i
            }
            "pending" => {
                let mut i = Item::new(
                    "waiting",
                    "The plan is waiting for your approval".into(),
                    method,
                    e,
                );
                i.waiting = Some((
                    ("plan".into(), plan.clone()),
                    "The plan asked for your approval".into(),
                ));
                i
            }
            _ if reason.contains("said no") => Item::new(
                "blocked",
                "Blocked: you said no to the plan".into(),
                method,
                e,
            ),
            _ => Item::new(
                "blocked",
                format!("Blocked: the plan couldn't run: {reason}"),
                method,
                e,
            ),
        };
        item.capability = method.into();
        self.tell(task, item, e);
    }

    fn request(&mut self, e: &Value, task: &str) {
        let input = &e["input"];
        let method = str_at(e, "capability");
        let agent = self
            .task_mut(task)
            .map(|t| t.agent.clone())
            .unwrap_or_default();
        let name = display(&agent);
        let kind = str_at(input, "kind").to_owned();
        let target = str_at(input, "target").to_owned();
        let why = shown(str_at(&input["detail"], "reason"));
        let why = if why.is_empty() {
            String::new()
        } else {
            format!(": \"{why}\"")
        };
        let lead = if kind == "suggest" {
            format!("{name} suggested you run `{}`{why}", shown(&target))
        } else {
            format!("{name} asked to {}{why}", self.target_words(&kind, &target))
        };
        let (yes, no) = if kind == "suggest" {
            ("you ran it", "you didn't")
        } else {
            ("allowed", "refused")
        };
        let mut item = match str_at(e, "outcome") {
            "allow" => Item::new("asked", format!("{lead} ({yes})"), method, e),
            "deny" => Item::new("asked", format!("{lead} ({no})"), method, e),
            _ => {
                let mut i = Item::new("waiting", format!("{lead} (waiting for you)"), method, e);
                i.waiting = Some(((kind, target), lead));
                i
            }
        };
        item.capability = method.into();
        self.tell(task, item, e);
    }

    /// The user's answer, tied to the latest running task of that agent in
    /// that project (m3-timeline.md §5).
    fn answer(&mut self, e: &Value) {
        let input = &e["input"];
        let method = str_at(e, "capability");
        let allowed = method == "net.allow";
        let kind = str_at(input, "kind").to_owned();
        let agent = str_at(input, "agent").to_owned();
        let project = str_at(input, "project");
        let target = str_at(input, "host").to_owned();
        let scope = str_at(input, "scope");
        if kind == "pause" {
            return; // told by task.resumed or task.stopped
        }
        let task = self
            .tasks
            .iter()
            .rev()
            .find(|t| t.ended.is_none() && t.agent == agent && t.project_raw == project)
            .map(|t| t.id.clone());
        let name = display(&agent);
        let text = match (kind.as_str(), allowed) {
            ("plan", true) => "You approved the plan".to_owned(),
            ("plan", false) => "You said no to the plan".to_owned(),
            ("suggest", true) => format!("You ran the command {name} suggested"),
            ("suggest", false) => format!("You didn't run the command {name} suggested"),
            (_, true) => format!(
                "You allowed {name} to {}, {}",
                self.target_words(&kind, &target),
                scope_words(scope)
            ),
            (_, false) => format!(
                "You refused {name} permission to {}",
                self.target_words(&kind, &target)
            ),
        };
        let item = Item::new("answer", text, method, e);
        match task {
            Some(id) => {
                if let Some(t) = self.task_mut(&id) {
                    t.answered(&kind, &target);
                    if allowed {
                        t.approvals.push((kind, target, scope == "once"));
                    }
                }
                self.tell(&id, item, e);
            }
            None => self.tell_you(item, e, Some(&agent)),
        }
    }

    fn call(&mut self, e: &Value, capability: &str, task: &str, outcome: &str, reason: &str) {
        let Some(t) = self.task_mut(task) else {
            return;
        };
        let (agent, project, plan_only) = (t.agent.clone(), t.project.clone(), t.plan_only);
        let input = &e["input"];
        let caps = self.caps;
        let info = caps.get(capability);
        let a = act(capability, info, input, &project);
        let step = e
            .get("step")
            .and_then(Value::as_u64)
            .filter(|_| e.get("plan").is_some());
        let subject = match step {
            Some(n) => format!("Step {}:", n + 1),
            None if plan_only => "The orchestrator".into(),
            None => display(&agent),
        };
        let mut item = match outcome {
            "ok" => {
                let mut i = Item::new(
                    "done",
                    format!("{subject} {} {}", a.past, a.object),
                    capability,
                    e,
                );
                if let Some(u) = e.get("undo").and_then(Value::as_str) {
                    i.text
                        .push_str(&format!(" (a copy is kept: wx undo {})", shown(u)));
                    i.undo = Some(shown(u));
                }
                // A tool permission is answered per tool and folder (ADR-0028).
                let tool = match info
                    .and_then(|c| c.place.as_ref())
                    .and_then(|(pointer, _)| input.pointer(pointer))
                    .and_then(Value::as_str)
                {
                    Some(folder) => format!("{capability}@{folder}"),
                    None => capability.to_owned(),
                };
                let approved = step.is_none()
                    && self.task_mut(task).is_some_and(|t| {
                        t.approved("call", capability) || t.approved("tool", &tool)
                    });
                if approved {
                    i.text.push_str(" (you approved)");
                    i.approved = true;
                }
                let small = info.is_none_or(|c| c.class <= EffectClass::LocalWrite);
                if let (Some((noun, place)), true) = (
                    a.fold,
                    small && step.is_none() && !approved && i.undo.is_none(),
                ) {
                    i.fold = Some(Fold {
                        key: format!("{capability} {}", place.clone().unwrap_or_default()),
                        lead: format!("{subject} {}", a.past),
                        noun: noun.map(str::to_owned),
                        place,
                        object: a.object.clone(),
                    });
                }
                i
            }
            "denied" => match request_number(reason) {
                Some(n) => {
                    let lead = format!("{subject} asked to use {}", quoted_name(capability, info));
                    let mut i = Item::new(
                        "waiting",
                        format!("{lead} and is waiting for you (request {n})"),
                        capability,
                        e,
                    );
                    // A tool permission is answered by its target, which the
                    // refusal starts with (ADR-0028).
                    let key = match reason.split_once(" needs the user's permission") {
                        Some((target, _)) => ("tool".into(), target.to_owned()),
                        None => ("call".into(), capability.to_owned()),
                    };
                    i.waiting = Some((key, format!("{lead} (request {n})")));
                    i
                }
                None => {
                    let text = match step {
                        Some(n) => format!(
                            "Blocked: step {} tried to {} {}: {reason}",
                            n + 1,
                            a.base,
                            a.object
                        ),
                        None => format!(
                            "Blocked: {subject} tried to {} {}: {reason}",
                            a.base, a.object
                        ),
                    };
                    Item::new("blocked", text, capability, e)
                }
            },
            "invalid" => Item::new(
                "invalid",
                format!(
                    "{subject} sent a bad request to {}: {reason}",
                    quoted_name(capability, info)
                ),
                capability,
                e,
            ),
            _ => Item::new(
                "failed",
                format!("{subject} couldn't {} {}: {reason}", a.base, a.object),
                capability,
                e,
            ),
        };
        item.capability = capability.into();
        self.tell(task, item, e);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everyday_settings_read_as_plain_words() {
        let read = act("settings.read", None, &json!({ "area": "all" }), "");
        assert_eq!(
            (read.past, read.object.as_str()),
            ("checked", "your settings")
        );
        let set = act("settings.default_apps.set", None, &json!({}), "");
        assert_eq!(
            (set.past, set.object.as_str()),
            ("changed", "the default apps settings")
        );
        assert_eq!(settings_area("settings..set"), None);
        assert_eq!(settings_area("settings.read"), None);
    }

    fn caps() -> Caps {
        let docs: BTreeMap<String, String> =
            [("documents".to_owned(), "~/Documents".to_owned())].into();
        let info = |name: &str, class| CapInfo {
            name: name.into(),
            class,
            place: Some(("/location".into(), docs.clone())),
        };
        [
            (
                "fs.list_directory".to_owned(),
                info("List a folder", EffectClass::Read),
            ),
            (
                "fs.delete".to_owned(),
                info("Delete a file", EffectClass::LocalWrite),
            ),
            (
                "fs.rename".to_owned(),
                info("Rename or move a file or folder", EffectClass::LocalWrite),
            ),
        ]
        .into()
    }

    #[test]
    fn a_rename_into_a_folder_reads_as_a_move() {
        let rename = |ts: u64, input: Value| {
            json!({ "ts": ts, "subject": "agent/claude", "task": T, "capability": "fs.rename",
                    "input": input, "outcome": "ok" })
        };
        let v = tell(
            &[
                start(1),
                rename(
                    2,
                    json!({ "location": "documents", "from": "a.txt", "to": "b.txt" }),
                ),
                rename(
                    3,
                    json!({ "location": "documents", "from": "a.pdf", "to": "a.pdf",
                            "to_folder": "PDFs" }),
                ),
            ],
            &Filter::default(),
        );
        assert_eq!(
            texts(&v),
            [
                "Claude renamed ~/Documents/a.txt to b.txt",
                "Claude moved ~/Documents/a.pdf into PDFs",
            ]
        );
    }

    /// A verified log of these entries, as `capd` would write them.
    fn log(entries: &[Value]) -> (String, String) {
        let dir = crate::dev::temp_dir("timeline");
        let mut a = audit::Audit::open(&dir).unwrap();
        for e in entries {
            a.append(e.as_object().unwrap().clone()).unwrap();
        }
        let (text, head) = audit::read(&dir).unwrap();
        (text, head.unwrap())
    }

    const T: &str = "0123456789abcdef0123456789abcdef";

    fn start(ts: u64) -> Value {
        json!({ "ts": ts, "subject": "uid/1000", "task": "-", "capability": "agent.start",
                "input": { "agent": "claude", "task": T, "project": "/home/u/app" }, "outcome": "ok" })
    }

    fn list(ts: u64, folder: &str, outcome: &str) -> Value {
        json!({ "ts": ts, "subject": "agent/claude", "task": T, "capability": "fs.list_directory",
                "input": { "location": "documents", "folder": folder }, "outcome": outcome,
                "reason": "no" })
    }

    fn texts(v: &Value) -> Vec<String> {
        v["tasks"][0]["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["text"].as_str().unwrap().to_owned())
            .collect()
    }

    fn tell(entries: &[Value], filter: &Filter) -> Value {
        let (text, head) = log(entries);
        build(
            &text,
            Some(&head),
            filter,
            &caps(),
            Some(Path::new("/home/u")),
        )
    }

    #[test]
    fn runs_fold_and_refusals_break_them() {
        let v = tell(
            &[
                start(10),
                list(11, "a", "ok"),
                list(12, "b", "ok"),
                list(13, "c", "denied"),
                list(14, "d", "ok"),
            ],
            &Filter::default(),
        );
        assert_eq!(v["tasks"][0]["about"], "Claude in ~/app");
        assert_eq!(
            texts(&v),
            [
                "Claude listed 2 folders in ~/Documents",
                "Blocked: Claude tried to list ~/Documents/c: no",
                "Claude listed ~/Documents/d",
            ]
        );
        let first = &v["tasks"][0]["items"][0];
        assert_eq!(
            (first["ts"].as_u64(), first["until"].as_u64()),
            (Some(11), Some(12))
        );
        assert_eq!(first["seq"], json!([2, 3]));
    }

    #[test]
    fn days_filter_lines_but_keep_the_task_heading() {
        let day2 = 86_400 * 2;
        let v = tell(
            &[
                start(day2 - 5),
                list(day2 - 1, "a", "ok"),
                list(day2 + 1, "b", "ok"),
            ],
            &Filter {
                day: Some((day2, day2 + 86_400)),
                ..Filter::default()
            },
        );
        assert_eq!(texts(&v), ["Claude listed ~/Documents/b"]);
        assert_eq!(v["tasks"][0]["started"], day2 - 5);
    }

    #[test]
    fn a_break_is_reported_with_no_story() {
        let (text, head) = log(&[start(1), list(2, "a", "ok")]);
        let changed = text.replace("\"folder\":\"a\"", "\"folder\":\"z\"");
        let v = build(&changed, Some(&head), &Filter::default(), &caps(), None);
        assert_eq!(
            v,
            json!({ "tampered": true, "at": 2, "error": "line 2 was changed" })
        );
    }

    #[test]
    fn agent_text_is_made_safe() {
        let v = tell(
            &[start(1), list(2, "a\u{1b}[2Jb", "ok")],
            &Filter::default(),
        );
        assert_eq!(texts(&v), ["Claude listed ~/Documents/a?[2Jb"]);
    }

    #[test]
    fn day_bounds_are_checked() {
        assert_eq!(day_bounds("1970-01-02"), Some((86_400, 172_800)));
        assert_eq!(
            day_bounds("2026-11-27"),
            Some((1_795_737_600, 1_795_824_000))
        );
        assert_eq!(day_bounds("2024-02-29").map(|d| d.0 % 86_400), Some(0));
        for bad in [
            "2023-02-29",
            "2026-13-01",
            "2026-1-01",
            "26-11-27",
            "2026-11-2x",
            "+026-11-27",
        ] {
            assert_eq!(day_bounds(bad), None, "{bad}");
        }
    }

    #[test]
    fn params_are_checked() {
        assert!(
            Filter::parse(&json!({ "day": "2026-11-27", "agent": "claude", "task": T })).is_ok()
        );
        for bad in [
            json!({ "agent": "Claude" }),
            json!({ "task": "x" }),
            json!({ "day": 5 }),
            json!({ "other": "x" }),
            json!([1]),
        ] {
            assert!(Filter::parse(&bad).is_err(), "{bad}");
        }
    }

    fn reached(ts: u64, host: &str) -> Value {
        json!({ "ts": ts, "subject": "uid/1000", "task": "-", "capability": "net.reached",
                "input": { "task": T, "agent": "claude", "host": host }, "outcome": "ok" })
    }

    fn items(v: &Value) -> Vec<Value> {
        v["tasks"][0]["items"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    }

    #[test]
    fn a_run_of_sites_reached_is_one_line_with_its_hosts() {
        let v = tell(
            &[
                start(1),
                reached(2, "crates.io"),
                reached(3, "github.com"),
                list(4, "a", "ok"),
                reached(5, "a.example"),
                reached(6, "b.example"),
                reached(7, "c.example"),
                reached(8, "d.example"),
                reached(9, "e.example"),
            ],
            &Filter::default(),
        );
        let i = items(&v);
        assert_eq!(i.len(), 3, "{v:#}");
        assert_eq!(i[0]["kind"], "reached");
        assert_eq!(i[0]["text"], "Claude reached crates.io and github.com");
        assert_eq!(i[0]["hosts"], json!(["crates.io", "github.com"]));
        assert_eq!(
            (i[0]["ts"].as_u64(), i[0]["until"].as_u64()),
            (Some(2), Some(3))
        );
        assert_eq!(
            i[2]["text"],
            "Claude reached a.example, b.example, c.example and 2 more sites"
        );
        assert_eq!(i[2]["count"], 5);
    }

    #[test]
    fn only_plain_host_names_are_told() {
        // capd refuses these when logging; a log that has one anyway still
        // never shows a path, a query or a capital.
        let v = tell(
            &[
                start(1),
                reached(2, "crates.io/api?token=1"),
                reached(3, "Evil.example"),
                reached(4, "ok.example"),
            ],
            &Filter::default(),
        );
        let i = items(&v);
        assert_eq!(i.len(), 1, "{v:#}");
        assert_eq!(i[0]["hosts"], json!(["ok.example"]));
    }

    #[test]
    fn an_offset_makes_the_day_a_local_one() {
        let day = 86_400 * 10;
        // 01:00 UTC on day 10 is still day 9 at UTC-02:00, and day 10 at +02:00.
        let entries = [start(day - 7200), reached(day + 3600, "crates.io")];
        let local = |d: &str, offset: i64| {
            let f = Filter::parse(&json!({ "day": d, "offset": offset })).unwrap();
            items(&tell(&entries, &f)).len()
        };
        assert_eq!(local("1970-01-11", 0), 1);
        assert_eq!(local("1970-01-10", -7200), 1);
        assert_eq!(local("1970-01-11", -7200), 0);
        assert_eq!(local("1970-01-11", 7200), 1);
        assert_eq!(
            Filter::parse(&json!({ "day": "1970-01-11", "offset": 19_800 }))
                .unwrap()
                .day,
            Some((day - 19_800, day + 86_400 - 19_800))
        );
        for bad in [
            json!({ "offset": 14 * 3600 + 1 }),
            json!({ "offset": "3600" }),
            json!({ "offset": 1.5 }),
        ] {
            assert!(Filter::parse(&bad).is_err(), "{bad}");
        }
    }
}
