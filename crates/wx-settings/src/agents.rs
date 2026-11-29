//! What the Agents, Activity and Context pages read from `wx`, and the words
//! and numbers they show (docs/milestones/m4-agents.md; the approved
//! previews in docs/previews/agents/02, 05 and 08). Pure: the window runs
//! `wx` and hands its output here.

use std::collections::BTreeMap;

use serde_json::Value;

// ---------------------------------------------------------------- wx

/// What went wrong, from `wx`'s error output, as a sentence for the page:
/// "wx: no agent pi" → "No agent pi.".
pub fn wx_error(stderr: &str) -> String {
    let line = stderr
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let line = line.strip_prefix("wx: ").unwrap_or(line);
    if line.is_empty() {
        return "That didn't work.".into();
    }
    let mut s = sentence(line);
    if !s.ends_with(['.', '!', '?']) {
        s.push('.');
    }
    s
}

/// A download stopped with Cancel (`wx model cancel`): not an error to show.
pub fn is_cancelled(error: &str) -> bool {
    error.trim_end_matches('.').ends_with(" was cancelled")
}

/// `wx`'s first line of output as a sentence: "put back ~/a" → "Put back ~/a".
pub fn first_line(out: &str) -> String {
    sentence(
        out.lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("Done"),
    )
}

/// The toast after Activity's Undo, from `wx undo ID --json`: "Put back
/// a.rs", and what takes it back (`wx undo KEPT --json`, when the undo kept
/// what was there).
pub fn undo_toast(out: &str) -> (String, Option<Vec<String>>) {
    let v: Value = serde_json::from_str(out.trim()).unwrap_or(Value::Null);
    let path = v["path"].as_str().unwrap_or("");
    let name = path
        .rsplit('/')
        .find(|p| !p.is_empty())
        .unwrap_or("the file");
    let undo = v["kept"]
        .as_str()
        .filter(|k| !k.is_empty())
        .map(|k| vec!["undo".to_owned(), k.to_owned(), "--json".to_owned()]);
    (format!("Put back {name}"), undo)
}

/// The toast after Context's Delete: `Deleted “…”`, the fact cut short.
pub fn deleted_toast(title: &str) -> String {
    const MAX: usize = 40;
    if title.is_empty() {
        return "Deleted".into();
    }
    let mut t: String = title.chars().take(MAX).collect();
    if title.chars().count() > MAX {
        t = format!("{}…", t.trim_end());
    }
    format!("Deleted “{t}”")
}

/// `wx timeline --json`'s answer. A tampered log makes wx fail with an
/// error naming it, and then nothing is shown; any other failure is an
/// empty day.
pub fn timeline_value(ok: bool, stdout: &str, stderr: &str) -> Value {
    if ok {
        return serde_json::from_str(stdout).unwrap_or(Value::Null);
    }
    if stderr.contains("tampered") {
        return serde_json::json!({ "tampered": true });
    }
    Value::Null
}

// ---------------------------------------------------------------- agents

/// One catalogue agent, from `wx agent list --json`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Agent {
    pub id: String,
    pub title: String,
    pub maker: String,
    pub about: String,
    pub installed: bool,
    pub installs_on_first_use: bool,
    pub default: bool,
    pub accounts_supported: bool,
    /// Runs in its sandbox; off, it runs as the user (ADR-0022).
    pub sandboxed: bool,
    /// The accounts made for it, besides its usual one.
    pub accounts: Vec<String>,
    /// The one in use; None is its usual account.
    pub account: Option<String>,
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or("").to_owned()
}

/// `wx agent list --json`; anything else is no agents.
pub fn parse_agents(json: &str) -> Vec<Agent> {
    let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| {
            let id = a["id"].as_str()?.to_owned();
            if id.is_empty() {
                return None;
            }
            Some(Agent {
                title: a["title"].as_str().unwrap_or(&id).to_owned(),
                id,
                maker: text(&a["maker"]),
                about: text(&a["about"]),
                installed: a["installed"].as_bool() == Some(true),
                installs_on_first_use: a["installs_on_first_use"].as_bool() == Some(true),
                default: a["default"].as_bool() == Some(true),
                accounts_supported: a["accounts_supported"].as_bool() == Some(true),
                sandboxed: a["sandboxed"].as_bool() == Some(true),
                accounts: a["accounts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|n| n.as_str().map(str::to_owned))
                    .collect(),
                account: a["account"].as_str().map(str::to_owned),
            })
        })
        .collect()
}

/// An agent's name as people know it: its title, or the id when it isn't
/// in the catalogue.
pub fn title_of<'a>(agents: &'a [Agent], id: &'a str) -> &'a str {
    agents
        .iter()
        .find(|a| a.id == id)
        .map_or(id, |a| a.title.as_str())
}

/// "12 more: GitHub Copilot CLI, Cursor CLI, Amp…", for the agents not
/// installed; empty when every one is.
pub fn more_line(agents: &[Agent]) -> String {
    let rest: Vec<&str> = agents
        .iter()
        .filter(|a| !a.installed)
        .map(|a| a.title.as_str())
        .collect();
    if rest.is_empty() {
        return String::new();
    }
    let shown = rest.iter().take(4).copied().collect::<Vec<_>>().join(", ");
    let tail = if rest.len() > 4 { "…" } else { "" };
    format!("{} more: {shown}{tail}", rest.len())
}

// ---------------------------------------------------------------- accounts

/// How an account is named on screen: "Usual" for the agent's own folder,
/// otherwise its name with a capital ("work-2" → "Work-2").
pub fn account_label(name: Option<&str>) -> String {
    match name {
        None | Some("") => "Usual".into(),
        Some(n) => {
            let mut c = n.chars();
            match c.next() {
                Some(f) => f.to_uppercase().chain(c).collect(),
                None => String::new(),
            }
        }
    }
}

/// What was typed as an account name, made into one `wx` takes
/// (lower-case letters, digits and dashes, at most 32): "Work 2" → "work-2".
pub fn account_name(typed: &str) -> Result<String, String> {
    let name: String = typed
        .trim()
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_whitespace() || c == '_' {
                '-'
            } else {
                c
            }
        })
        .collect();
    let ok = !name.is_empty()
        && name.len() <= 32
        && name.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if ok {
        Ok(name)
    } else if name.is_empty() {
        Err("Type a name for the account.".into())
    } else {
        Err("Use letters, digits and dashes for an account name.".into())
    }
}

// ---------------------------------------------------------------- limits

#[derive(Debug, Clone, PartialEq)]
pub struct Limit {
    pub label: String,
    /// 0 to 100.
    pub percent: f64,
    /// Unix seconds.
    pub resets_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Balance {
    pub left: String,
    pub of: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UsageAccount {
    /// None: the agent's usual account.
    pub account: Option<String>,
    pub in_use: bool,
    pub plan: Option<String>,
    pub limits: Vec<Limit>,
    pub balance: Option<Balance>,
    pub stale: bool,
}

/// One agent's record from `wx agent usage --json`.
#[derive(Debug, Clone, PartialEq)]
pub struct Usage {
    pub agent: String,
    /// Milliseconds since 1970.
    pub fetched_at: u64,
    pub stale: bool,
    pub documented: bool,
    pub note: String,
    /// For an agent without limits: "Last 24 hours: 2 sessions · 18.2k
    /// tokens", and why its limits can't be read.
    pub counted: String,
    pub why: String,
    pub auto_switch: bool,
    pub accounts: Vec<UsageAccount>,
}

/// `wx agent usage --json`; anything else is no records.
pub fn parse_usage(json: &str) -> Vec<Usage> {
    let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| {
            let agent = r["agent"].as_str()?.to_owned();
            let accounts = r["accounts"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|a| UsageAccount {
                    account: a["account"].as_str().map(str::to_owned),
                    in_use: a["in_use"].as_bool() == Some(true),
                    plan: a["plan"]
                        .as_str()
                        .filter(|p| !p.is_empty())
                        .map(str::to_owned),
                    limits: a["limits"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|l| {
                            Some(Limit {
                                label: l["label"].as_str()?.to_owned(),
                                percent: l["percent"].as_f64().unwrap_or(0.0).clamp(0.0, 100.0),
                                resets_at: l["resets_at"].as_i64(),
                            })
                        })
                        .collect(),
                    balance: a["balance"]["left"].as_str().map(|left| Balance {
                        left: left.to_owned(),
                        of: a["balance"]["of"].as_str().map(str::to_owned),
                    }),
                    stale: a["stale"].as_bool() == Some(true),
                })
                .collect();
            Some(Usage {
                agent,
                fetched_at: r["fetched_at"].as_u64().unwrap_or(0),
                stale: r["stale"].as_bool() == Some(true),
                documented: r["documented"].as_bool() == Some(true),
                note: text(&r["note"]),
                counted: text(&r["counted"]),
                why: text(&r["why"]),
                auto_switch: r["auto_switch"].as_bool() == Some(true),
                accounts,
            })
        })
        .collect()
}

/// A meter's colour: 0 ink, 1 amber from 80%, 2 red from 95%.
pub fn meter_tone(percent: f64) -> i32 {
    if percent >= 95.0 {
        2
    } else if percent >= 80.0 {
        1
    } else {
        0
    }
}

/// "64% used".
pub fn used_text(percent: f64) -> String {
    format!("{}% used", percent.round() as i64)
}

const WEEKDAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];

/// "09:05" for Unix seconds, `offset` seconds east of UTC.
pub fn clock(ts: i64, offset: i64) -> String {
    let s = (ts + offset).rem_euclid(86_400);
    format!("{:02}:{:02}", s / 3600, (s / 60) % 60)
}

/// "Tue 09:00" for Unix seconds, `offset` seconds east of UTC.
pub fn weekday_clock(ts: i64, offset: i64) -> String {
    let day = (ts + offset).div_euclid(86_400);
    format!(
        "{} {}",
        WEEKDAYS[day.rem_euclid(7) as usize],
        clock(ts, offset)
    )
}

/// When a limit resets: "resets in 1 h 12 min" within a day, "resets Tue
/// 09:00" after; empty when it didn't say.
pub fn resets_text(now: i64, at: Option<i64>, offset: i64) -> String {
    let Some(at) = at else {
        return String::new();
    };
    let left = at - now;
    if left <= 0 {
        return "resets now".into();
    }
    if left >= 86_400 {
        return format!("resets {}", weekday_clock(at, offset));
    }
    let mins = (left + 59) / 60;
    let (h, m) = (mins / 60, mins % 60);
    match (h, m) {
        (0, m) => format!("resets in {m} min"),
        (h, 0) => format!("resets in {h} h"),
        (h, m) => format!("resets in {h} h {m} min"),
    }
}

/// "4 min ago", "just now", "2 h ago", "3 days ago".
pub fn ago(secs: u64) -> String {
    match secs {
        0..60 => "just now".into(),
        60..3600 => format!("{} min ago", secs / 60),
        3600..86_400 => format!("{} h ago", secs / 3600),
        _ if secs < 2 * 86_400 => "a day ago".into(),
        _ => format!("{} days ago", secs / 86_400),
    }
}

/// The Limits group's note: when the numbers were read; stale ones say
/// they're from then.
pub fn limits_note(now_ms: u64, records: &[Usage]) -> String {
    let read: Vec<&Usage> = records.iter().filter(|r| r.fetched_at > 0).collect();
    let Some(oldest) = read.iter().map(|r| r.fetched_at).min() else {
        return String::new();
    };
    let when = ago(now_ms.saturating_sub(oldest) / 1000);
    if read.iter().any(|r| r.stale) {
        if when == "just now" {
            "Couldn't check again just now".into()
        } else {
            format!("These numbers are from {when}")
        }
    } else if when == "just now" {
        "Updated just now".into()
    } else {
        format!("Updated {when}")
    }
}

/// How full a balance is (0 to 1), when both sides are amounts:
/// "$14.20" of "$20.00" is 0.29 used.
pub fn balance_used(b: &Balance) -> Option<f32> {
    let num = |s: &str| -> Option<f64> {
        let n: String = s
            .chars()
            .skip_while(|c| !c.is_ascii_digit())
            .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == ',')
            .filter(|c| *c != ',')
            .collect();
        n.parse().ok()
    };
    let (left, of) = (num(&b.left)?, num(b.of.as_deref()?)?);
    if of <= 0.0 || left < 0.0 || left > of {
        return None;
    }
    Some((1.0 - left / of) as f32)
}

/// "$14.20 left of $20.00", or "1,200 credits left".
pub fn balance_text(b: &Balance) -> String {
    match &b.of {
        Some(of) => format!("{} left of {of}", b.left),
        None => format!("{} left", b.left),
    }
}

/// An account that isn't in use, in one line: "5-hour 12% used · This
/// week 20% used", or its balance.
pub fn room_text(a: &UsageAccount) -> String {
    if a.limits.is_empty() {
        return a.balance.as_ref().map(balance_text).unwrap_or_default();
    }
    a.limits
        .iter()
        .map(|l| format!("{} {}", l.label, used_text(l.percent)))
        .collect::<Vec<_>>()
        .join(" · ")
}

/// The block's line under the agent's name: "Max plan · Usual account".
pub fn plan_line(plan: Option<&str>, account: Option<&str>, has_accounts: bool) -> String {
    let who = has_accounts.then(|| format!("{} account", account_label(account)));
    match (plan, who) {
        (Some(p), Some(w)) => format!("{p} · {w}"),
        (Some(p), None) => p.to_owned(),
        (None, Some(w)) => w,
        (None, None) => String::new(),
    }
}

/// `date +%z`: "+0530" → 19800 seconds east of UTC.
pub fn parse_offset(s: &str) -> Option<i64> {
    let s = s.trim();
    let (sign, rest) = match s.as_bytes().first()? {
        b'+' => (1, &s[1..]),
        b'-' => (-1, &s[1..]),
        _ => return None,
    };
    if rest.len() != 4 || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let h: i64 = rest[..2].parse().ok()?;
    let m: i64 = rest[2..].parse().ok()?;
    Some(sign * (h * 3600 + m * 60))
}

// ---------------------------------------------------------------- crashes

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Crash {
    pub enabled: bool,
    pub muted: Vec<String>,
}

/// `wx crash status --json`; None when it didn't answer.
pub fn parse_crash(json: &str) -> Option<Crash> {
    let v: Value = serde_json::from_str(json).ok()?;
    Some(Crash {
        enabled: v["enabled"].as_bool()?,
        muted: v["muted"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| m.as_str().map(str::to_owned))
            .collect(),
    })
}

// ---------------------------------------------------------------- activity

/// What a timeline line is, for its icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Done,
    Blocked,
    Waiting,
    Other,
    /// The sites an agent reached (m3-timeline.md §10).
    Reached,
}

impl Kind {
    pub fn index(self) -> i32 {
        match self {
            Kind::Done => 0,
            Kind::Blocked => 1,
            Kind::Waiting => 2,
            Kind::Other => 3,
            Kind::Reached => 4,
        }
    }
}

/// An agent session, from `wx session list --json`: where Open goes.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Session {
    pub name: String,
    pub agent: String,
    pub project: String,
    /// "working", "waiting" or "done".
    pub state: String,
    pub started: u64,
}

pub fn parse_sessions(json: &str) -> Vec<Session> {
    let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| {
            Some(Session {
                name: s["name"].as_str().filter(|n| !n.is_empty())?.to_owned(),
                agent: text(&s["agent"]),
                project: text(&s["project"]),
                state: text(&s["state"]),
                started: s["started"].as_u64().unwrap_or(0),
            })
        })
        .collect()
}

/// The session Open brings forward for an agent waiting on you in
/// `project` (as the timeline shows it, with `~`): a running one of that
/// agent, the same project first, then one waiting, then the newest.
pub fn session_for<'a>(
    sessions: &'a [Session],
    agent: &str,
    project: &str,
    home: &str,
) -> Option<&'a Session> {
    sessions
        .iter()
        .filter(|s| s.agent == agent && s.state != "done")
        .max_by_key(|s| {
            (
                shown_folder(&s.project, home) == project,
                s.state == "waiting",
                s.started,
            )
        })
}

/// "Reached crates.io", "Reached crates.io and github.com", "Reached a, b,
/// c and 2 more sites".
pub fn reached_title(hosts: &[String]) -> String {
    let list = match hosts {
        [] => "a site".to_owned(),
        [a] => a.clone(),
        [a, b] => format!("{a} and {b}"),
        [a, b, c] => format!("{a}, {b} and {c}"),
        [a, b, c, rest @ ..] => format!(
            "{a}, {b}, {c} and {}",
            plural(rest.len(), "more site", "more sites")
        ),
    };
    format!("Reached {list}")
}

#[derive(Debug, Clone, PartialEq)]
pub struct ActLine {
    pub kind: Kind,
    pub title: String,
    pub subtitle: String,
    /// What `wx undo` takes to put it back.
    pub undo: Option<String>,
    /// The session Open brings forward (a line waiting on you).
    pub open: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ActGroup {
    pub title: String,
    pub note: String,
    pub lines: Vec<ActLine>,
}

/// The day's words without the CLI's hint: "… (a copy is kept: wx undo
/// f-12)" becomes "…", since the row has its own Undo.
pub fn without_undo_hint(text: &str) -> String {
    match text.find(" (a copy is kept: wx undo ") {
        Some(i) => {
            let rest = &text[i..];
            let end = rest.find(')').map_or(text.len(), |j| i + j + 1);
            format!("{}{}", &text[..i], &text[end..])
        }
        None => text.to_owned(),
    }
}

/// A line's first letter in capitals, as a row's title.
fn sentence(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// One agent's day while it's gathered: its latest time and state, its
/// lines with their times, and the sites it reached (with the latest
/// reach's time and project).
struct AgentDay {
    started: u64,
    state: String,
    lines: Vec<(u64, ActLine)>,
    hosts: Vec<String>,
    reached: (u64, String),
}

/// "PROJECT · AT", or AT alone.
fn at_place(project: &str, at: String) -> String {
    if project.is_empty() {
        at
    } else {
        format!("{project} · {at}")
    }
}

/// `wx timeline --json` as one group per agent, newest first, plus "You";
/// None when the log was tampered with (then nothing of it is shown). An
/// agent's sites reached are one row; a line waiting on you gets Open when
/// one of `sessions` is that agent's (`home` shows projects as `~`).
pub fn activity(
    v: &Value,
    agents: &[Agent],
    sessions: &[Session],
    home: &str,
    offset: i64,
) -> Option<Vec<ActGroup>> {
    if v["tampered"].as_bool() == Some(true) {
        return None;
    }
    let mut by: BTreeMap<String, AgentDay> = BTreeMap::new();
    for t in v["tasks"].as_array().into_iter().flatten() {
        let agent = t["agent"].as_str().unwrap_or("").to_owned();
        let project = t["project"].as_str().unwrap_or("");
        let started = t["started"].as_u64().unwrap_or(0);
        let state = t["state"].as_str().unwrap_or("").to_owned();
        let open = session_for(sessions, &agent, project, home).map(|s| s.name.clone());
        let entry = by.entry(agent).or_insert_with(|| AgentDay {
            started: 0,
            state: String::new(),
            lines: Vec::new(),
            hosts: Vec::new(),
            reached: (0, String::new()),
        });
        if started >= entry.started {
            entry.started = started;
            entry.state = state;
        }
        for item in t["items"].as_array().into_iter().flatten() {
            let ts = item["ts"].as_u64().unwrap_or(0);
            let kind = match item["kind"].as_str().unwrap_or("") {
                "done" => Kind::Done,
                "blocked" => Kind::Blocked,
                "waiting" => Kind::Waiting,
                "reached" => Kind::Reached,
                _ => Kind::Other,
            };
            if kind == Kind::Reached {
                for h in item["hosts"].as_array().into_iter().flatten() {
                    if let Some(h) = h.as_str()
                        && !entry.hosts.iter().any(|x| x == h)
                    {
                        entry.hosts.push(h.to_owned());
                    }
                }
                let until = item["until"].as_u64().unwrap_or(ts).max(ts);
                if until >= entry.reached.0 {
                    entry.reached = (until, project.to_owned());
                }
                continue;
            }
            let at = clock(ts as i64, offset);
            let waiting = kind == Kind::Waiting;
            entry.lines.push((
                ts,
                ActLine {
                    kind,
                    title: sentence(&without_undo_hint(item["text"].as_str().unwrap_or(""))),
                    subtitle: at_place(
                        project,
                        if waiting {
                            format!("waiting since {at}")
                        } else {
                            at
                        },
                    ),
                    undo: item["undo"]
                        .as_str()
                        .filter(|u| !u.is_empty())
                        .map(str::to_owned),
                    open: if waiting { open.clone() } else { None },
                },
            ));
        }
    }
    for day in by.values_mut() {
        if !day.hosts.is_empty() {
            let (ts, project) = &day.reached;
            day.lines.push((
                *ts,
                ActLine {
                    kind: Kind::Reached,
                    title: reached_title(&day.hosts),
                    subtitle: at_place(project, clock(*ts as i64, offset)),
                    undo: None,
                    open: None,
                },
            ));
        }
    }
    let mut groups: Vec<(u64, ActGroup)> = by
        .into_iter()
        .filter(|(_, day)| !day.lines.is_empty())
        .map(|(agent, day)| {
            let AgentDay {
                started,
                state,
                mut lines,
                hosts,
                ..
            } = day;
            lines.sort_by_key(|(ts, _)| std::cmp::Reverse(*ts));
            let latest = lines.first().map_or(started, |(ts, _)| *ts);
            let waiting = lines.iter().any(|(_, l)| l.kind == Kind::Waiting);
            let blocked = lines
                .iter()
                .filter(|(_, l)| l.kind == Kind::Blocked)
                .count();
            let undo = lines.iter().filter(|(_, l)| l.undo.is_some()).count();
            let mut note = vec![
                match (waiting, state.as_str()) {
                    (true, _) => "Waiting on you",
                    (_, "running") => "Working",
                    (_, "stopped") => "Stopped",
                    _ => "Done",
                }
                .to_owned(),
            ];
            note.push(plural(lines.len(), "step", "steps"));
            if undo > 0 {
                note.push(format!("{undo} you can undo"));
            }
            if blocked > 0 {
                note.push(format!("{blocked} stopped by Wixzel"));
            }
            if !hosts.is_empty() {
                note.push(format!("reached {}", plural(hosts.len(), "site", "sites")));
            }
            let title = if agent.is_empty() {
                "Agent".to_owned()
            } else {
                title_of(agents, &agent).to_owned()
            };
            (
                latest,
                ActGroup {
                    title,
                    note: note.join(" · "),
                    lines: lines.into_iter().map(|(_, l)| l).collect(),
                },
            )
        })
        .collect();
    groups.sort_by_key(|(ts, _)| std::cmp::Reverse(*ts));
    let mut out: Vec<ActGroup> = groups.into_iter().map(|(_, g)| g).collect();
    let mut you: Vec<(u64, ActLine)> = v["you"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|item| {
            let ts = item["ts"].as_u64().unwrap_or(0);
            (
                ts,
                ActLine {
                    kind: Kind::Other,
                    title: sentence(&without_undo_hint(item["text"].as_str().unwrap_or(""))),
                    subtitle: clock(ts as i64, offset),
                    undo: None,
                    open: None,
                },
            )
        })
        .collect();
    if !you.is_empty() {
        you.sort_by_key(|(ts, _)| std::cmp::Reverse(*ts));
        out.push(ActGroup {
            title: "You".into(),
            note: plural(you.len(), "thing", "things"),
            lines: you.into_iter().map(|(_, l)| l).collect(),
        });
    }
    Some(out)
}

/// "YYYY-MM-DD" of the local day `offset` seconds east of UTC, for
/// `wx timeline --day D --offset OFFSET`.
pub fn local_day(ts: i64, offset: i64) -> String {
    utc_day(ts + offset)
}

/// "YYYY-MM-DD" (UTC) for Unix seconds, as `wx timeline --day` takes it.
pub fn utc_day(ts: i64) -> String {
    let days = ts.div_euclid(86_400);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

// ---------------------------------------------------------------- context

/// A fact's mark: none, an agent's guess, or read from the web.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    None,
    Guess,
    Web,
}

impl Mark {
    pub fn index(self) -> i32 {
        match self {
            Mark::None => 0,
            Mark::Guess => 1,
            Mark::Web => 2,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Fact {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub mark: Mark,
    /// The fact as text to correct (a string value's own text).
    pub editable: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FactGroup {
    pub title: String,
    pub note: String,
    pub facts: Vec<Fact>,
}

/// A stored value as one line: a string as it is, `{"name": "Aqeel"}` as
/// "Name: Aqeel", anything else as compact JSON.
pub fn fact_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Object(m) if m.get("text").is_some_and(Value::is_string) => text(&m["text"]),
        Value::Object(m) if m.len() == 1 => match m.iter().next() {
            Some((k, Value::String(s))) => format!("{}: {s}", sentence(&k.replace('_', " "))),
            Some((k, other)) => format!("{}: {other}", sentence(&k.replace('_', " "))),
            None => String::new(),
        },
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn names(list: &[String], agents: &[Agent]) -> String {
    let t: Vec<&str> = list.iter().map(|a| title_of(agents, a)).collect();
    match t.len() {
        0 => String::new(),
        1 => t[0].to_owned(),
        n => format!("{} and {}", t[..n - 1].join(", "), t[n - 1]),
    }
}

/// Who said it, from what, and who read it: "Codex guessed it · read by
/// Claude Code", "You entered it · read by Claude Code and Codex".
pub fn fact_source(item: &Value, agents: &[Agent]) -> (String, Mark) {
    let source = item["source"]["agent"].as_str();
    let from = item["source"]["from"].as_str().filter(|f| !f.is_empty());
    let trust = item["trust"].as_str().unwrap_or("");
    let who = source.map(|a| title_of(agents, a).to_owned());
    let (said, mark) = match (trust, &who) {
        ("untrusted_content", Some(w)) => {
            (format!("{w}, from a web page · kept to {w}"), Mark::Web)
        }
        ("untrusted_content", None) => ("From a web page".to_owned(), Mark::Web),
        ("agent_inferred", Some(w)) => (
            match from {
                Some(f) => format!("{w} guessed it from {f}"),
                None => format!("{w} guessed it"),
            },
            Mark::Guess,
        ),
        (_, Some(w)) => (
            match from {
                Some(f) => format!("{w}, from {f}"),
                None => w.clone(),
            },
            Mark::None,
        ),
        (_, None) => ("You entered it".to_owned(), Mark::None),
    };
    let read: Vec<String> = item["read_by"]
        .as_object()
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();
    let line = if read.is_empty() {
        said
    } else {
        format!("{said} · read by {}", names(&read, agents))
    };
    (line, mark)
}

/// The last part of a folder: "~/Aqeel/ai-native-os" → "ai-native-os".
fn folder_name(p: &str) -> &str {
    p.trim_end_matches('/').rsplit('/').next().unwrap_or(p)
}

/// `{"items": [...]}` (context.all) as one group per project, then "About
/// you" for the rest; facts in the order they were stored.
pub fn context_groups(all: &Value, agents: &[Agent]) -> Vec<FactGroup> {
    let mut projects: BTreeMap<String, Vec<Fact>> = BTreeMap::new();
    let mut about = Vec::new();
    for i in all["items"].as_array().into_iter().flatten() {
        let Some(id) = i["id"].as_str() else { continue };
        let (subtitle, mark) = fact_source(i, agents);
        let fact = Fact {
            id: id.to_owned(),
            title: fact_text(&i["value"]),
            subtitle,
            mark,
            editable: match &i["value"] {
                Value::String(s) => s.clone(),
                other => fact_text(other),
            },
        };
        match i["project"].as_str().filter(|p| !p.is_empty()) {
            Some(p) => projects.entry(p.to_owned()).or_default().push(fact),
            None => about.push(fact),
        }
    }
    let mut out: Vec<FactGroup> = projects
        .into_iter()
        .map(|(p, facts)| FactGroup {
            title: folder_name(&p).to_owned(),
            note: format!("{p} · {}", plural(facts.len(), "fact", "facts")),
            facts,
        })
        .collect();
    out.push(FactGroup {
        title: "About you".into(),
        note: "Only the agents you pick".into(),
        facts: about,
    });
    out
}

/// A correction or a new fact, as the JSON `wx context edit|add` takes:
/// the text as a JSON string.
pub fn fact_json(typed: &str) -> Option<String> {
    let t = typed.trim();
    (!t.is_empty()).then(|| Value::String(t.to_owned()).to_string())
}

/// `{"walls": [{reader, source}]}` as pairs.
pub fn parse_walls(json: &str) -> Vec<(String, String)> {
    let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    v["walls"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|w| {
            Some((
                w["reader"].as_str()?.to_owned(),
                w["source"].as_str()?.to_owned(),
            ))
        })
        .collect()
}

/// One agent's line in "Who sees whose": the installed agents whose
/// project facts it gets, and those it's walled off from (Add brings one
/// back).
#[derive(Debug, Clone, PartialEq)]
pub struct Sees {
    pub reader: String,
    pub sees: Vec<String>,
    pub walled: Vec<String>,
}

pub fn who_sees(agents: &[Agent], walls: &[(String, String)]) -> Vec<Sees> {
    let ids: Vec<&str> = agents
        .iter()
        .filter(|a| a.installed)
        .map(|a| a.id.as_str())
        .collect();
    if ids.len() < 2 {
        return Vec::new();
    }
    ids.iter()
        .map(|&r| {
            let (walled, sees): (Vec<&str>, Vec<&str>) = ids
                .iter()
                .copied()
                .filter(|&s| s != r)
                .partition(|&s| walls.iter().any(|(wr, ws)| wr == r && ws == s));
            Sees {
                reader: r.to_owned(),
                sees: sees.into_iter().map(str::to_owned).collect(),
                walled: walled.into_iter().map(str::to_owned).collect(),
            }
        })
        .collect()
}

/// A folder as the page shows it: `~/Projects` for one in the home.
pub fn shown_folder(path: &str, home: &str) -> String {
    let home = home.trim_end_matches('/');
    match path.strip_prefix(home) {
        Some(rest) if !home.is_empty() && (rest.is_empty() || rest.starts_with('/')) => {
            format!("~{rest}")
        }
        _ => path.to_owned(),
    }
}

/// The "Agents start in" choices: the home's own folders (not hidden), with
/// `~/Projects` (made when picked) and the current one, sorted by name.
pub fn folder_choices(home: &std::path::Path, current: &str) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(home)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .map(|e| e.path().display().to_string())
        .collect();
    v.push(home.join("Projects").display().to_string());
    if !current.is_empty() {
        v.push(current.to_owned());
    }
    v.sort_by_key(|p| {
        let name = std::path::Path::new(p)
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase());
        (name, p.clone())
    });
    v.dedup();
    v
}

// ---------------------------------------------------------------- models

/// A model row on Agents' "On this device" group, from `wx model list
/// --json` or `wx model latest --json`. state: "installed", "downloading",
/// "failed", "available". get: what `wx model get` takes ("" when it can't
/// be fetched again from here).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LocalModel {
    pub name: String,
    pub title: String,
    pub detail: String,
    pub state: String,
    pub progress: f32,
    pub get: String,
    pub default: bool,
}

/// "2.6 GB", "840 MB".
pub fn size_text(bytes: u64) -> String {
    let mb = bytes as f64 / (1u64 << 20) as f64;
    if mb >= 1000.0 {
        format!("{:.1} GB", mb / 1024.0)
    } else {
        format!("{} MB", mb.round().max(1.0) as u64)
    }
}

/// `wx model list --json`'s rows, in its order.
pub fn local_models(v: &Value) -> Vec<LocalModel> {
    let s = |x: &Value| x.as_str().unwrap_or("").to_owned();
    v["models"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|m| {
            let state = s(&m["state"]);
            let size = m["size"].as_u64();
            let got = m["received"].as_u64().unwrap_or(0);
            let about = s(&m["about"]);
            let detail = match state.as_str() {
                "downloading" => match size {
                    Some(t) if t > 0 => {
                        let shown = size_text(t);
                        // "1.2 of 2.6 GB": one unit, the total's.
                        let unit = shown.rsplit(' ').next().unwrap_or("");
                        let part = size_text(got.max(1));
                        let part = if part.ends_with(unit) {
                            part.rsplit_once(' ')
                                .map_or(part.clone(), |(n, _)| n.to_owned())
                        } else {
                            part
                        };
                        format!("Downloading, {part} of {shown}")
                    }
                    _ => format!("Downloading, {} so far", size_text(got.max(1))),
                },
                "failed" => sentence(s(&m["error"]).lines().next().unwrap_or("Didn't download")),
                "available" => [about.clone(), size.map(size_text).unwrap_or_default()]
                    .into_iter()
                    .filter(|x| !x.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · "),
                _ => about,
            };
            let progress = match size {
                Some(t) if t > 0 && state == "downloading" => {
                    (got as f64 / t as f64).min(1.0) as f32
                }
                _ => 0.0,
            };
            let name = s(&m["name"]);
            LocalModel {
                title: if m["title"].as_str().is_some_and(|t| !t.is_empty()) {
                    s(&m["title"])
                } else {
                    name.clone()
                },
                name,
                detail,
                state,
                progress,
                get: s(&m["id"]),
                default: m["default"] == true,
            }
        })
        .collect()
}

/// A cloud account's models, as `wx model cloud ID --json` lists them: id
/// and name. None while being read.
pub type CloudList = Option<Result<Vec<(String, String)>, String>>;

/// A cloud account on AI Models: whether its key is here and what its
/// account said about it. state: "" (no key), "reading", "connected",
/// "refused" or "unchecked" (couldn't reach it).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Cloud {
    pub id: String,
    pub name: String,
    pub line: String,
    pub keyed: bool,
    pub state: String,
}

/// The accounts setup offers (`wx_welcome::CLOUDS`), in its order: id,
/// name, who makes it (when that isn't the name), and the line shown
/// before a key is added.
pub const CLOUDS: &[(&str, &str, &str, &str)] = &[
    ("anthropic", "Claude", "Anthropic", "An Anthropic API key"),
    ("openai", "OpenAI", "", "An OpenAI API key"),
    (
        "gemini",
        "Gemini",
        "Google",
        "A Gemini API key, from Google AI Studio",
    ),
    ("openrouter", "OpenRouter", "", "One key for many models"),
];

/// A cloud account's name as people know it.
pub fn cloud_name(id: &str) -> String {
    CLOUDS
        .iter()
        .find(|(i, ..)| *i == id)
        .map_or_else(|| id.to_owned(), |(_, n, ..)| (*n).to_owned())
}

/// "29 Nov" for Unix seconds, `offset` seconds east of UTC.
pub fn day_month(ts: i64, offset: i64) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let day = utc_day(ts + offset);
    let m: usize = day.get(5..7).and_then(|m| m.parse().ok()).unwrap_or(1);
    let d: u32 = day.get(8..10).and_then(|d| d.parse().ok()).unwrap_or(1);
    format!("{d} {}", MONTHS[m.clamp(1, 12) - 1])
}

/// AI Models' Cloud rows, from `wx model list --json`'s `keys` and
/// `keys_added`, and each keyed account's list once read.
pub fn cloud_rows(
    v: &Value,
    lists: &std::collections::HashMap<String, CloudList>,
    offset: i64,
) -> Vec<Cloud> {
    let keys: Vec<&str> = v["keys"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    CLOUDS
        .iter()
        .map(|(id, name, maker, line)| {
            let keyed = keys.contains(id);
            let added = v["keys_added"][*id]
                .as_i64()
                .map(|t| format!("key added {}", day_month(t, offset)));
            let (state, line) = if !keyed {
                ("", (*line).to_owned())
            } else {
                match lists.get(*id) {
                    None | Some(None) => ("reading", "Checking the key…".to_owned()),
                    Some(Some(Ok(ms))) => {
                        let parts = [
                            (*maker).to_owned(),
                            plural(ms.len(), "model", "models"),
                            added.unwrap_or_default(),
                        ];
                        let line = parts
                            .into_iter()
                            .filter(|p| !p.is_empty())
                            .collect::<Vec<_>>()
                            .join(" · ");
                        ("connected", line)
                    }
                    Some(Some(Err(e))) if e.contains("didn't accept") => (
                        "refused",
                        format!("Didn't accept the key. Replace it to use {name}"),
                    ),
                    Some(Some(Err(e))) => ("unchecked", sentence(e.trim_end_matches('.'))),
                }
            };
            Cloud {
                id: (*id).into(),
                name: (*name).into(),
                line,
                keyed,
                state: state.into(),
            }
        })
        .collect()
}

/// What one job uses, from `wx model list --json`'s `jobs`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Job {
    /// Where the model is shown from: "On this device", "Claude", or "".
    pub source: String,
    /// The model's name, or "Choose".
    pub model: String,
    /// The drop-down's radio id for it: "local:NAME", "cloud:ACCOUNT/MODEL".
    pub choice: String,
}

/// A local model's title, from the list's rows.
fn local_title(models: &[LocalModel], name: &str) -> String {
    models
        .iter()
        .find(|m| m.name == name)
        .map_or_else(|| name.to_owned(), |m| m.title.clone())
}

/// A cloud model's name, from its account's list once read.
pub fn cloud_title(
    lists: &std::collections::HashMap<String, CloudList>,
    a: &str,
    m: &str,
) -> String {
    match lists.get(a) {
        Some(Some(Ok(ms))) => ms
            .iter()
            .find(|(id, _)| id == m)
            .map_or_else(|| m.to_owned(), |(_, n)| n.clone()),
        _ => m.to_owned(),
    }
}

pub fn job(
    v: &Value,
    which: &str,
    models: &[LocalModel],
    lists: &std::collections::HashMap<String, CloudList>,
) -> Job {
    let j = &v["jobs"][which];
    let s = |x: &Value| x.as_str().unwrap_or("").to_owned();
    match j["kind"].as_str() {
        Some("local") => Job {
            source: "On this device".into(),
            model: local_title(models, &s(&j["model"])),
            choice: format!("local:{}", s(&j["model"])),
        },
        Some("cloud") => {
            let (a, m) = (s(&j["account"]), s(&j["model"]));
            Job {
                source: cloud_name(&a),
                model: cloud_title(lists, &a, &m),
                choice: format!("cloud:{a}/{m}"),
            }
        }
        _ => Job {
            source: String::new(),
            model: "Choose".into(),
            choice: String::new(),
        },
    }
}

/// The offline row: whether it's shown (a job is in the cloud), on, and
/// its line.
pub fn offline_row(v: &Value, models: &[LocalModel]) -> (bool, bool, String) {
    let shown = v["offline"].is_boolean();
    let on = v["offline"] == true;
    let local = models.iter().find(|m| m.default && m.state == "installed");
    let line = match local {
        Some(m) => format!("Use {} on this device instead", m.title),
        None => "Get a model for this device in AI Models first".into(),
    };
    (shown, on, line)
}

/// An installed model's line on AI Models: its size and the jobs using it.
pub fn installed_line(v: &Value, name: &str) -> String {
    let row = v["models"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|m| m["name"] == name);
    let size = row.and_then(|m| m["size"].as_u64()).map(size_text);
    let default = v["default"] == name;
    let mut users: Vec<&str> = Vec::new();
    for (job, title) in [("ask", "the Ask bar"), ("voice", "Voice")] {
        let j = &v["jobs"][job];
        if j["kind"] == "local" && j["model"] == name {
            users.push(title);
        }
    }
    let mut when_offline: Vec<&str> = Vec::new();
    if default && v["offline"] == true {
        for (job, title) in [("ask", "the Ask bar"), ("voice", "Voice")] {
            if v["jobs"][job]["kind"] == "cloud" {
                when_offline.push(title);
            }
        }
    }
    let used = match (users.as_slice(), when_offline.as_slice()) {
        ([], []) => String::new(),
        (u, []) => format!("used by {}", u.join(" and ")),
        ([], o) => format!("used by {} when offline", o.join(" and ")),
        (u, o) => format!(
            "used by {}, and {} when offline",
            u.join(" and "),
            o.join(" and ")
        ),
    };
    [size.unwrap_or_default(), used]
        .into_iter()
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

/// The models a cloud account offers, from `wx model cloud ID --json`.
pub fn cloud_models(text: &str) -> Vec<(String, String)> {
    serde_json::from_str::<Vec<Value>>(text)
        .unwrap_or_default()
        .iter()
        .filter_map(|m| {
            let id = m["id"].as_str()?;
            Some((id.to_owned(), m["name"].as_str().unwrap_or(id).to_owned()))
        })
        .collect()
}

/// Whether a download is under way (the page reads the list again).
pub fn any_downloading(models: &[LocalModel]) -> bool {
    models.iter().any(|m| m.state == "downloading")
}

/// `wx model latest --json`: newest first, at most `n`, with the date it
/// was published.
pub fn latest_models(v: &Value, n: usize) -> Vec<LocalModel> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let repo = m["repo"].as_str()?;
            let day = m["created"].as_str().unwrap_or("").get(..10).unwrap_or("");
            Some(LocalModel {
                name: repo.to_owned(),
                title: m["title"].as_str().unwrap_or(repo).to_owned(),
                detail: if day.is_empty() {
                    repo.to_owned()
                } else {
                    format!("{repo} · {day}")
                },
                state: "available".into(),
                get: format!("hf:{repo}"),
                ..Default::default()
            })
        })
        .take(n)
        .collect()
}

/// What's typed in "Your own model", for `wx model add`: an https link, or
/// a .gguf path (with ~ for the home folder).
pub fn model_source(typed: &str, home: &str) -> Result<String, String> {
    let t = typed.trim();
    if t.is_empty() {
        return Err("Type where the model is: a .gguf file or an https link.".into());
    }
    if t.starts_with("https://") {
        if t.contains(char::is_whitespace) {
            return Err("That link has a space in it.".into());
        }
        return Ok(t.to_owned());
    }
    if t.contains("://") {
        return Err("Models are only downloaded over https.".into());
    }
    let path = match t.strip_prefix("~/") {
        Some(rest) => format!("{}/{rest}", home.trim_end_matches('/')),
        None => t.to_owned(),
    };
    if !path.starts_with('/') {
        return Err("Give the whole path, like ~/Models/model.gguf.".into());
    }
    if !path.to_lowercase().ends_with(".gguf") {
        return Err("A model file ends in .gguf.".into());
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_start_folder_shows_under_the_home_and_offers_its_folders() {
        assert_eq!(shown_folder("/home/a/Projects", "/home/a"), "~/Projects");
        assert_eq!(shown_folder("/home/a/x/y", "/home/a/"), "~/x/y");
        assert_eq!(shown_folder("/home/ab/x", "/home/a"), "/home/ab/x");
        assert_eq!(shown_folder("/srv/w", "/home/a"), "/srv/w");
        let home = std::env::temp_dir().join(format!("wx-settings-folders-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        for d in ["work", "Music", ".cache"] {
            std::fs::create_dir_all(home.join(d)).unwrap();
        }
        std::fs::write(home.join("notes.txt"), "").unwrap();
        let h = home.display().to_string();
        let got: Vec<String> = folder_choices(&home, "/srv/w")
            .iter()
            .map(|p| shown_folder(p, &h))
            .collect();
        assert_eq!(got, ["~/Music", "~/Projects", "/srv/w", "~/work"]);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn wx_errors_read_as_sentences_and_a_tampered_timeline_is_noticed() {
        assert_eq!(wx_error("wx: no agent pi\n"), "No agent pi.");
        assert_eq!(
            wx_error("\n  wx: can't rename a to b.\nmore"),
            "Can't rename a to b."
        );
        assert_eq!(wx_error(""), "That didn't work.");
        assert_eq!(
            timeline_value(
                false,
                "",
                "wx: the audit log has been tampered with, from entry 2"
            ),
            json!({ "tampered": true })
        );
        assert_eq!(
            timeline_value(false, "", "wx: capd isn't running"),
            Value::Null
        );
        assert_eq!(
            timeline_value(true, r#"{"tampered":false,"tasks":[]}"#, ""),
            json!({ "tampered": false, "tasks": [] })
        );
    }

    #[test]
    fn the_agent_list_is_read_and_junk_is_no_agents() {
        let list = r#"[{"id":"claude","title":"Claude Code","maker":"Anthropic","about":"x",
            "installed":true,"installs_on_first_use":true,"default":true,
            "accounts_supported":true,"accounts":["work"],"account":"work","sandboxed":true},
            {"id":"ori","title":"Ori Code","installed":false,"accounts":[],"account":null},
            {"title":"no id"}]"#;
        let a = parse_agents(list);
        assert_eq!(a.len(), 2);
        assert!(a[0].default && a[0].installed && a[0].accounts_supported);
        assert_eq!(a[0].accounts, vec!["work".to_owned()]);
        assert_eq!(a[0].account.as_deref(), Some("work"));
        assert_eq!(a[1].account, None);
        // Run as the user unless the list says otherwise (ADR-0022).
        assert!(a[0].sandboxed && !a[1].sandboxed);
        assert!(parse_agents("wx: not found").is_empty());
        assert!(parse_agents("").is_empty());
        assert_eq!(title_of(&a, "claude"), "Claude Code");
        assert_eq!(title_of(&a, "pi"), "pi");
    }

    #[test]
    fn more_agents_names_a_few_of_those_not_installed() {
        let mk = |t: &str, installed| Agent {
            id: t.to_lowercase(),
            title: t.into(),
            installed,
            ..Agent::default()
        };
        let a = vec![
            mk("Claude Code", true),
            mk("Amp", false),
            mk("Crush", false),
            mk("Kiro", false),
            mk("Pi", false),
            mk("Devin", false),
        ];
        assert_eq!(more_line(&a), "5 more: Amp, Crush, Kiro, Pi…");
        assert_eq!(more_line(&a[..3]), "2 more: Amp, Crush");
        assert_eq!(more_line(&a[..1]), "");
    }

    #[test]
    fn account_names_are_shown_with_a_capital_and_typed_ones_made_plain() {
        assert_eq!(account_label(None), "Usual");
        assert_eq!(account_label(Some("work-2")), "Work-2");
        assert_eq!(account_name(" Work 2 ").as_deref(), Ok("work-2"));
        assert_eq!(account_name("my_job").as_deref(), Ok("my-job"));
        assert!(account_name("").is_err());
        assert!(account_name("-x").is_err());
        assert!(account_name("../x").is_err());
        assert!(account_name("é").is_err());
        assert!(account_name(&"a".repeat(33)).is_err());
    }

    #[test]
    fn the_usage_records_are_read() {
        let json = r#"[{"agent":"claude","title":"Claude Code","fetched_at":1000,"stale":false,
            "documented":false,"auto_switch":true,"note":"",
            "accounts":[{"account":null,"in_use":true,"plan":"Max plan",
                "limits":[{"label":"5-hour","percent":64.2,"resets_at":5000},
                          {"label":"This week","percent":180,"resets_at":null}],"balance":null},
              {"account":"work","in_use":false,"plan":null,"limits":[],"stale":true,
                "balance":{"left":"$14.20","of":"$20.00"}}]},
            {"agent":"gemini","fetched_at":0,"accounts":[],"note":"Limits for this agent can't be read yet.",
             "counted":"Last 24 hours: 2 sessions","why":"No source, so this is what Wixzel counted."}]"#;
        let u = parse_usage(json);
        assert_eq!(u.len(), 2);
        assert!(u[0].auto_switch);
        let a = &u[0].accounts[0];
        assert_eq!(a.account, None);
        assert!(a.in_use);
        assert_eq!(a.plan.as_deref(), Some("Max plan"));
        assert_eq!(a.limits[0].resets_at, Some(5000));
        assert_eq!(a.limits[1].percent, 100.0);
        assert_eq!(a.limits[1].resets_at, None);
        let w = &u[0].accounts[1];
        assert!(w.stale && !w.in_use);
        assert_eq!(
            w.balance,
            Some(Balance {
                left: "$14.20".into(),
                of: Some("$20.00".into())
            })
        );
        assert!(u[1].accounts.is_empty());
        assert!(u[1].note.starts_with("Limits"));
        assert_eq!(u[1].counted, "Last 24 hours: 2 sessions");
        assert!(u[1].why.ends_with("counted."));
        assert_eq!(u[0].counted, "");
        assert!(parse_usage("usage: wx agent ...").is_empty());
    }

    #[test]
    fn meters_turn_amber_at_80_and_red_at_95() {
        assert_eq!(meter_tone(0.0), 0);
        assert_eq!(meter_tone(79.9), 0);
        assert_eq!(meter_tone(80.0), 1);
        assert_eq!(meter_tone(94.9), 1);
        assert_eq!(meter_tone(95.0), 2);
        assert_eq!(meter_tone(100.0), 2);
        assert_eq!(used_text(63.6), "64% used");
    }

    #[test]
    fn reset_times_are_in_plain_words() {
        let now = 1_000_000;
        assert_eq!(resets_text(now, None, 0), "");
        assert_eq!(resets_text(now, Some(now - 5), 0), "resets now");
        assert_eq!(resets_text(now, Some(now + 30), 0), "resets in 1 min");
        assert_eq!(resets_text(now, Some(now + 12 * 60), 0), "resets in 12 min");
        assert_eq!(resets_text(now, Some(now + 3600), 0), "resets in 1 h");
        assert_eq!(
            resets_text(now, Some(now + 3600 + 12 * 60), 0),
            "resets in 1 h 12 min"
        );
        // 2026-12-01 09:00 UTC is a Tuesday.
        let tue = 1_796_115_600;
        assert_eq!(
            resets_text(tue - 3 * 86_400, Some(tue), 0),
            "resets Tue 09:00"
        );
        // In India (+05:30) it's 14:30.
        assert_eq!(
            resets_text(tue - 3 * 86_400, Some(tue), 19_800),
            "resets Tue 14:30"
        );
        assert_eq!(weekday_clock(0, 0), "Thu 00:00");
        assert_eq!(clock(-60, 0), "23:59");
    }

    #[test]
    fn the_limits_note_says_when_and_whether_its_stale() {
        let rec = |at, stale| Usage {
            agent: "a".into(),
            fetched_at: at,
            stale,
            documented: true,
            note: String::new(),
            counted: String::new(),
            why: String::new(),
            auto_switch: false,
            accounts: Vec::new(),
        };
        let now = 10_000_000;
        assert_eq!(limits_note(now, &[]), "");
        assert_eq!(limits_note(now, &[rec(0, false)]), "");
        assert_eq!(
            limits_note(now, &[rec(now - 10_000, false)]),
            "Updated just now"
        );
        assert_eq!(
            limits_note(now, &[rec(now - 240_000, false), rec(now - 60_000, false)]),
            "Updated 4 min ago"
        );
        assert_eq!(
            limits_note(now, &[rec(now - 1_200_000, true)]),
            "These numbers are from 20 min ago"
        );
        assert_eq!(ago(7200), "2 h ago");
        assert_eq!(ago(3 * 86_400), "3 days ago");
    }

    #[test]
    fn balances_and_room_read_plainly() {
        let b = Balance {
            left: "$14.20".into(),
            of: Some("$20.00".into()),
        };
        assert_eq!(balance_text(&b), "$14.20 left of $20.00");
        let used = balance_used(&b).unwrap();
        assert!((used - 0.29).abs() < 0.001);
        let credits = Balance {
            left: "1,200 credits".into(),
            of: None,
        };
        assert_eq!(balance_text(&credits), "1,200 credits left");
        assert_eq!(balance_used(&credits), None);
        let a = UsageAccount {
            account: Some("work".into()),
            in_use: false,
            plan: None,
            limits: vec![
                Limit {
                    label: "5-hour".into(),
                    percent: 12.0,
                    resets_at: None,
                },
                Limit {
                    label: "This week".into(),
                    percent: 20.4,
                    resets_at: None,
                },
            ],
            balance: None,
            stale: false,
        };
        assert_eq!(room_text(&a), "5-hour 12% used · This week 20% used");
        assert_eq!(
            plan_line(Some("Max plan"), None, true),
            "Max plan · Usual account"
        );
        assert_eq!(plan_line(Some("Plus plan"), None, false), "Plus plan");
        assert_eq!(plan_line(None, Some("work"), true), "Work account");
        assert_eq!(plan_line(None, None, false), "");
    }

    #[test]
    fn the_time_zone_offset_is_read() {
        assert_eq!(parse_offset("+0530\n"), Some(19_800));
        assert_eq!(parse_offset("-0800"), Some(-28_800));
        assert_eq!(parse_offset("+0000"), Some(0));
        assert_eq!(parse_offset("UTC"), None);
        assert_eq!(parse_offset("+05:30"), None);
        assert_eq!(parse_offset(""), None);
    }

    #[test]
    fn crash_status_is_read() {
        assert_eq!(
            parse_crash(r#"{"enabled":true,"muted":["foot"]}"#),
            Some(Crash {
                enabled: true,
                muted: vec!["foot".into()]
            })
        );
        assert_eq!(parse_crash("usage: wx crash"), None);
        assert_eq!(parse_crash("{}"), None);
    }

    #[test]
    fn activity_is_grouped_by_agent_and_a_tampered_log_shows_nothing() {
        let agents = vec![Agent {
            id: "claude".into(),
            title: "Claude Code".into(),
            ..Agent::default()
        }];
        let v = json!({ "tampered": false, "tasks": [
            { "agent": "claude", "project": "~/app", "started": 100, "state": "running", "items": [
                { "kind": "done", "text": "Claude Code listed 3 files in ~/app", "ts": 3600 },
                { "kind": "done", "text": "Claude Code overwrote ~/app/a.rs (a copy is kept: wx undo f-12)", "ts": 7200, "undo": "f-12" },
                { "kind": "blocked", "text": "Claude Code was stopped reading ~/.ssh", "ts": 5400 },
            ]},
            { "agent": "codex", "project": "", "started": 50, "state": "ended", "items": [
                { "kind": "waiting", "text": "codex asks to reach crates.io (waiting for you)", "ts": 60 },
            ]},
            { "agent": "pi", "project": "", "started": 10, "state": "ended", "items": [] },
        ], "you": [{ "kind": "you", "text": "you put back ~/app/a.rs", "ts": 7300 }]});
        let g = activity(&v, &agents, &[], "", 0).unwrap();
        assert_eq!(g.len(), 3);
        assert_eq!(g[0].title, "Claude Code");
        assert_eq!(
            g[0].note,
            "Working · 3 steps · 1 you can undo · 1 stopped by Wixzel"
        );
        assert_eq!(g[0].lines[0].title, "Claude Code overwrote ~/app/a.rs");
        assert_eq!(g[0].lines[0].undo.as_deref(), Some("f-12"));
        assert_eq!(g[0].lines[0].subtitle, "~/app · 02:00");
        assert_eq!(g[0].lines[1].kind, Kind::Blocked);
        assert_eq!(g[1].title, "codex");
        assert_eq!(g[1].note, "Waiting on you · 1 step");
        assert_eq!(g[1].lines[0].subtitle, "waiting since 00:01");
        assert_eq!(g[2].title, "You");
        assert_eq!(g[2].lines[0].title, "You put back ~/app/a.rs");

        assert_eq!(
            activity(&json!({ "tampered": true, "at": 2 }), &agents, &[], "", 0),
            None
        );
        assert_eq!(
            activity(&Value::Null, &agents, &[], "", 0),
            Some(Vec::new())
        );
        assert_eq!(
            without_undo_hint("a (a copy is kept: wx undo f-1) (you approved)"),
            "a (you approved)"
        );
        assert_eq!(utc_day(0), "1970-01-01");
        assert_eq!(utc_day(1_796_115_600), "2026-12-01");
    }

    #[test]
    fn sites_reached_are_one_row_and_waiting_rows_open_their_session() {
        let agents = vec![Agent {
            id: "codex".into(),
            title: "Codex".into(),
            ..Agent::default()
        }];
        let v = json!({ "tampered": false, "tasks": [
            { "agent": "codex", "project": "~/shop", "started": 100, "state": "running", "items": [
                { "kind": "reached", "text": "Codex reached crates.io", "hosts": ["crates.io"], "ts": 3600, "until": 3600 },
                { "kind": "done", "text": "Codex listed 1 file", "ts": 3700 },
                { "kind": "reached", "text": "x", "hosts": ["github.com", "crates.io"], "ts": 3800, "until": 4000 },
                { "kind": "waiting", "text": "Codex suggested you run `npm install` (waiting for you)", "ts": 4200 },
            ]},
        ]});
        let sessions = parse_sessions(
            r#"[{"name":"codex-old","agent":"codex","project":"/h/other","state":"waiting","started":1},
                {"name":"codex-2","agent":"codex","project":"/h/shop","state":"working","started":2},
                {"name":"codex-3","agent":"codex","project":"/h/shop","state":"done","started":3},
                {"name":"","agent":"codex"}]"#,
        );
        assert_eq!(sessions.len(), 3);
        let g = activity(&v, &agents, &sessions, "/h", 0).unwrap();
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].note, "Waiting on you · 3 steps · reached 2 sites");
        let l = &g[0].lines;
        assert_eq!(l[0].kind, Kind::Waiting);
        assert_eq!(l[0].subtitle, "~/shop · waiting since 01:10");
        // The running session in the same project, not the done one.
        assert_eq!(l[0].open.as_deref(), Some("codex-2"));
        assert_eq!(l[1].kind, Kind::Reached);
        assert_eq!(l[1].title, "Reached crates.io and github.com");
        assert_eq!(l[1].subtitle, "~/shop · 01:06");
        assert_eq!((l[1].undo.clone(), l[1].open.clone()), (None, None));
        assert_eq!(l[2].open, None);
        // No running session: no Open.
        let g = activity(&v, &agents, &[], "/h", 0).unwrap();
        assert_eq!(g[0].lines[0].open, None);
        // Another project's session still opens, when it's the only one.
        let other = &sessions[..1];
        assert_eq!(
            session_for(other, "codex", "~/shop", "/h").map(|s| s.name.as_str()),
            Some("codex-old")
        );
        assert_eq!(session_for(other, "claude", "~/shop", "/h"), None);

        let hosts = |n: usize| -> Vec<String> { (0..n).map(|i| format!("h{i}.io")).collect() };
        assert_eq!(reached_title(&hosts(1)), "Reached h0.io");
        assert_eq!(reached_title(&hosts(3)), "Reached h0.io, h1.io and h2.io");
        assert_eq!(
            reached_title(&hosts(4)),
            "Reached h0.io, h1.io, h2.io and 1 more site"
        );
        assert_eq!(
            reached_title(&hosts(6)),
            "Reached h0.io, h1.io, h2.io and 3 more sites"
        );
    }

    #[test]
    fn toasts_say_what_was_done_and_how_to_take_it_back() {
        assert_eq!(
            undo_toast(r#"{"path":"~/app/src/main.rs","kept":"f-31"}"#),
            (
                "Put back main.rs".to_owned(),
                Some(vec!["undo".into(), "f-31".into(), "--json".into()])
            )
        );
        // A deleted file put back: nothing was there, so nothing to take back.
        assert_eq!(
            undo_toast(r#"{"path":"~/notes.txt","kept":null}"#),
            ("Put back notes.txt".to_owned(), None)
        );
        assert_eq!(undo_toast("junk").0, "Put back the file");
        assert_eq!(first_line("\nput back /etc/x\nmore"), "Put back /etc/x");
        assert_eq!(
            deleted_toast("Prices are stored in pence"),
            "Deleted “Prices are stored in pence”"
        );
        assert_eq!(
            deleted_toast(&"a".repeat(50)),
            format!("Deleted “{}…”", "a".repeat(40))
        );
        assert_eq!(deleted_toast(""), "Deleted");
        assert!(is_cancelled("Qwen3 4B was cancelled."));
        assert!(!is_cancelled("Couldn't download Qwen3 4B (offline?)."));
    }

    #[test]
    fn the_day_is_the_local_one() {
        // 2026-12-01 00:30 UTC: still 30 November in New York, and 1
        // December in Kolkata.
        let t = 1_796_083_200 + 1800;
        assert_eq!(local_day(t, 0), "2026-12-01");
        assert_eq!(local_day(t, -5 * 3600), "2026-11-30");
        assert_eq!(local_day(t, 19_800), "2026-12-01");
        assert_eq!(local_day(t - 86_400, -5 * 3600), "2026-11-29");
    }

    #[test]
    fn facts_say_where_they_came_from_and_who_read_them() {
        let agents = vec![
            Agent {
                id: "claude".into(),
                title: "Claude Code".into(),
                installed: true,
                ..Agent::default()
            },
            Agent {
                id: "codex".into(),
                title: "Codex".into(),
                installed: true,
                ..Agent::default()
            },
            Agent {
                id: "gemini".into(),
                title: "Gemini CLI".into(),
                installed: true,
                ..Agent::default()
            },
        ];
        let all = json!({ "items": [
            { "id": "ctx_1", "category": "projects", "value": "Run the tests with dev/vm-cargo.sh test",
              "source": { "kind": "agent", "agent": "claude" }, "trust": "agent_inferred",
              "project": "/home/u/ai-native-os", "read_by": { "codex": 5, "gemini": 6 } },
            { "id": "ctx_2", "category": "projects", "value": "Slint 2.0 is out",
              "source": { "kind": "agent", "agent": "gemini" }, "trust": "untrusted_content",
              "project": "/home/u/ai-native-os", "read_by": {} },
            { "id": "ctx_3", "category": "profile", "value": { "name": "Aqeel" },
              "source": { "kind": "user" }, "trust": "user_entered", "read_by": { "claude": 1 } },
        ]});
        let g = context_groups(&all, &agents);
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].title, "ai-native-os");
        assert_eq!(g[0].note, "/home/u/ai-native-os · 2 facts");
        assert_eq!(
            g[0].facts[0].subtitle,
            "Claude Code guessed it · read by Codex and Gemini CLI"
        );
        assert_eq!(g[0].facts[0].mark, Mark::Guess);
        assert_eq!(
            g[0].facts[1].subtitle,
            "Gemini CLI, from a web page · kept to Gemini CLI"
        );
        assert_eq!(g[0].facts[1].mark, Mark::Web);
        assert_eq!(g[1].title, "About you");
        assert_eq!(g[1].facts[0].title, "Name: Aqeel");
        assert_eq!(
            g[1].facts[0].subtitle,
            "You entered it · read by Claude Code"
        );
        assert_eq!(g[1].facts[0].mark, Mark::None);
        // Nothing stored (or wx said nothing): only an empty About you.
        let none = context_groups(&Value::Null, &agents);
        assert_eq!(none.len(), 1);
        assert!(none[0].facts.is_empty());

        assert_eq!(
            fact_json("  Prices are in pence "),
            Some("\"Prices are in pence\"".into())
        );
        assert_eq!(fact_json("say \"hi\""), Some(r#""say \"hi\"""#.into()));
        assert_eq!(fact_json("  "), None);
        assert_eq!(fact_text(&json!([1, 2])), "[1,2]");
    }

    #[test]
    fn who_sees_whose_follows_the_walls() {
        let mk = |id: &str, installed| Agent {
            id: id.into(),
            title: id.into(),
            installed,
            ..Agent::default()
        };
        let agents = vec![
            mk("claude", true),
            mk("codex", true),
            mk("gemini", true),
            mk("pi", false),
        ];
        let walls = parse_walls(r#"{"walls":[{"reader":"gemini","source":"codex"}]}"#);
        assert_eq!(walls, vec![("gemini".to_owned(), "codex".to_owned())]);
        let s = who_sees(&agents, &walls);
        assert_eq!(s.len(), 3);
        assert_eq!(s[0].reader, "claude");
        assert_eq!(s[0].sees, vec!["codex".to_owned(), "gemini".to_owned()]);
        assert_eq!(s[2].reader, "gemini");
        assert_eq!(s[2].sees, vec!["claude".to_owned()]);
        assert_eq!(s[2].walled, vec!["codex".to_owned()]);
        assert!(who_sees(&agents[..1], &[]).is_empty());
        assert!(parse_walls("usage").is_empty());
    }

    #[test]
    fn model_rows_show_how_far_a_download_is() {
        let v = serde_json::json!({ "default": "gemma-4-e2b", "models": [
            { "name": "gemma-4-e2b", "title": "Gemma 4 E2B", "state": "installed", "default": true, "id": "gemma" },
            { "name": "qwen3-4b", "title": "Qwen3 4B", "state": "downloading",
              "size": 2_497_000_000u64, "received": 1_250_000_000u64, "id": "qwen3-4b" },
            { "name": "mine", "state": "failed", "error": "couldn't download mine (offline?)" },
            { "name": "qwen3-1.7b", "title": "Qwen3 1.7B", "about": "Small and quick", "state": "available",
              "size": 1_282_408_448u64, "id": "qwen3-1.7b" }
        ]});
        let m = local_models(&v);
        assert!(m[0].default && m[0].state == "installed" && m[0].get == "gemma");
        assert_eq!(m[1].detail, "Downloading, 1.2 of 2.3 GB");
        assert!((m[1].progress - 0.5).abs() < 0.01);
        assert!(any_downloading(&m));
        assert_eq!(m[2].title, "mine");
        assert_eq!(m[2].detail, "Couldn't download mine (offline?)");
        assert_eq!(m[2].get, "");
        assert_eq!(m[3].detail, "Small and quick · 1.2 GB");
        assert_eq!(size_text(5 << 20), "5 MB");
        assert!(!any_downloading(&m[..1]));
    }

    #[test]
    fn ai_models_and_each_jobs_model_in_words() {
        use std::collections::HashMap;
        let v = serde_json::json!({
            "default": "g",
            "keys": ["anthropic", "openai", "gemini"],
            "keys_added": { "anthropic": 1_796_000_000 },
            "jobs": { "ask": { "kind": "cloud", "account": "anthropic", "model": "claude-haiku-5-5" },
                      "voice": { "kind": "local", "model": "g" } },
            "offline": true,
            "models": [{ "name": "g", "title": "Gemma 4 E2B", "state": "installed", "default": true,
                         "size": 3_435_973_837u64 }] });
        let models = local_models(&v);
        let mut lists: HashMap<String, CloudList> = HashMap::new();
        lists.insert(
            "anthropic".into(),
            Some(Ok(vec![
                ("claude-haiku-5-5".into(), "Claude Haiku 5.5".into()),
                ("claude-opus-5-5".into(), "Claude Opus 5.5".into()),
            ])),
        );
        lists.insert(
            "openai".into(),
            Some(Err("OpenAI didn't accept the key.".into())),
        );
        lists.insert("gemini".into(), None);
        let rows = cloud_rows(&v, &lists, 0);
        assert_eq!(rows[0].state, "connected");
        assert_eq!(rows[0].line, "Anthropic · 2 models · key added 30 Nov");
        assert_eq!(rows[1].state, "refused");
        assert_eq!(
            rows[1].line,
            "Didn't accept the key. Replace it to use OpenAI"
        );
        assert_eq!(rows[2].state, "reading");
        assert!(!rows[3].keyed && rows[3].state.is_empty());
        assert_eq!(rows[3].line, "One key for many models");
        lists.insert(
            "gemini".into(),
            Some(Err("Couldn't reach Gemini (offline?).".into())),
        );
        assert_eq!(
            cloud_rows(&v, &lists, 0)[2].line,
            "Couldn't reach Gemini (offline?)"
        );

        let ask = job(&v, "ask", &models, &lists);
        assert_eq!(
            ask,
            Job {
                source: "Claude".into(),
                model: "Claude Haiku 5.5".into(),
                choice: "cloud:anthropic/claude-haiku-5-5".into(),
            }
        );
        let voice = job(&v, "voice", &models, &lists);
        assert_eq!(voice.source, "On this device");
        assert_eq!(voice.model, "Gemma 4 E2B");
        assert_eq!(voice.choice, "local:g");
        assert_eq!(
            job(&serde_json::json!({}), "ask", &[], &lists).model,
            "Choose"
        );

        assert_eq!(
            offline_row(&v, &models),
            (true, true, "Use Gemma 4 E2B on this device instead".into())
        );
        assert!(!offline_row(&serde_json::json!({ "offline": null }), &[]).0);
        assert_eq!(
            installed_line(&v, "g"),
            "3.2 GB · used by Voice, and the Ask bar when offline"
        );
        assert_eq!(day_month(0, 0), "1 Jan");
        assert_eq!(
            cloud_models(r#"[{"id":"a","name":"A"},{"id":"b"}]"#),
            [
                ("a".to_owned(), "A".to_owned()),
                ("b".to_owned(), "b".to_owned())
            ]
        );
        assert!(cloud_models("nope").is_empty());
    }

    #[test]
    fn the_latest_models_are_offered_by_repository() {
        let v = serde_json::json!([
            { "repo": "ggml-org/Qwen3-4B-GGUF", "title": "Qwen3 4B", "created": "2026-11-01T10:00:00.000Z" },
            { "repo": "ggml-org/x-GGUF", "title": "x" },
            { "title": "no repo" }
        ]);
        let l = latest_models(&v, 1);
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].get, "hf:ggml-org/Qwen3-4B-GGUF");
        assert_eq!(l[0].detail, "ggml-org/Qwen3-4B-GGUF · 2026-11-01");
        assert_eq!(latest_models(&v, 9).len(), 2);
    }

    #[test]
    fn your_own_model_is_a_gguf_path_or_an_https_link() {
        assert_eq!(
            model_source(" ~/M/a.gguf ", "/home/a/").unwrap(),
            "/home/a/M/a.gguf"
        );
        assert_eq!(
            model_source("https://x/a.gguf", "/h").unwrap(),
            "https://x/a.gguf"
        );
        assert!(model_source("http://x/a.gguf", "/h").is_err());
        assert!(model_source("M/a.gguf", "/h").is_err());
        assert!(model_source("/m/a.bin", "/h").is_err());
        assert!(model_source("", "/h").is_err());
    }
}
