//! Agents in the shell (agents plan, screens 1 and 3, approved 2026-11-28):
//!
//!   wx-shell pick-agent   Super+A with no default agent: pick one. A click
//!                         runs `wx agent default ID`, then `wx agent start
//!                         ID`, and closes; Esc closes. Again: closes it.
//!   wx-shell agents       the popover over the dock's Ask pill: agent
//!                         sessions (waiting on you first) with Open, Stop
//!                         and Undo, each signed-in agent's limits and
//!                         account, and links to Settings. Again: closes it.
//!
//! Everything comes from `wx`, read off the UI thread: `wx agent list
//! --json`, `wx session list --json` and `wx agent usage --json`. The dock
//! reads the sessions too, for its waiting count and for what a click on
//! the pill opens (`Today`).

use std::{
    cell::RefCell,
    path::PathBuf,
    process::{Command, Stdio},
    rc::Rc,
    sync::mpsc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde_json::Value;
use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

use crate::{AgentPickerWindow, AgentsWindow, Icons, LimitItem, LiveItem, MeterItem, PickAgent};

// ---- Reading wx -----------------------------------------------------------------

/// `wx ARGS` held to `secs` seconds: its output as JSON when it succeeds.
pub(crate) fn wx_json(args: &[&str], secs: u32) -> Option<Value> {
    let o = Command::new("timeout")
        .arg(secs.to_string())
        .arg(crate::request::wx_path())
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !o.status.success() {
        return None;
    }
    serde_json::from_slice(&o.stdout).ok()
}

fn wx() -> String {
    crate::request::wx_path().display().to_string()
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Local midnight, in ms since 1970, from `date` (no time-zone library in
/// the shell); 0 when it can't be read.
pub fn midnight_ms() -> u64 {
    Command::new("date")
        .args(["-d", "00:00", "+%s"])
        .output()
        .ok()
        .and_then(|o| {
            String::from_utf8_lossy(&o.stdout)
                .trim()
                .parse::<u64>()
                .ok()
        })
        .map_or(0, |s| s * 1000)
}

// ---- The catalogue: `wx agent list --json` --------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct Agent {
    pub id: String,
    pub title: String,
    pub maker: String,
    pub about: String,
    pub installed: bool,
    pub default: bool,
}

/// The catalogue, in its own order; an entry without an id is left out.
pub fn parse_agents(v: &Value) -> Vec<Agent> {
    let text = |e: &Value, k: &str| e[k].as_str().unwrap_or_default().to_string();
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let id = e["id"].as_str().filter(|i| !i.is_empty())?.to_string();
            Some(Agent {
                title: e["title"].as_str().unwrap_or(&id).to_string(),
                maker: text(e, "maker"),
                about: text(e, "about"),
                installed: e["installed"].as_bool() == Some(true),
                default: e["default"].as_bool() == Some(true),
                id,
            })
        })
        .collect()
}

/// The default agent, if one is set.
pub fn default_agent(agents: &[Agent]) -> Option<&Agent> {
    agents.iter().find(|a| a.default)
}

/// The picker's cards: catalogue order (the README leaves "installed first"
/// open), installed ones saying so.
fn pick_rows(agents: &[Agent]) -> Vec<PickAgent> {
    agents
        .iter()
        .map(|a| PickAgent {
            id: a.id.as_str().into(),
            name: a.title.as_str().into(),
            maker: a.maker.as_str().into(),
            about: a.about.as_str().into(),
            note: if a.installed { "Installed" } else { "" }.into(),
        })
        .collect()
}

// ---- Sessions: `wx session list --json` ------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Working,
    /// Needs you: the bell rang, or a plan waits for Run. Only this is
    /// amber and counted (R2.52).
    Waiting,
    /// Quiet, sitting at its prompt: not a sign that it needs you.
    Idle,
    Done,
}

impl State {
    /// The popover's order: needs you, working, idle, done.
    fn rank(self) -> u8 {
        match self {
            State::Waiting => 0,
            State::Working => 1,
            State::Idle => 2,
            State::Done => 3,
        }
    }
    /// LiveItem's state: 0 working, 1 needs you, 2 done, 3 idle.
    fn index(self) -> i32 {
        match self {
            State::Working => 0,
            State::Waiting => 1,
            State::Done => 2,
            State::Idle => 3,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    pub name: String,
    pub agent: String,
    pub title: String,
    pub project: String,
    /// What it was asked, when the session says; often empty.
    pub task: String,
    pub state: State,
    /// ms since 1970; 0 when unknown.
    pub started: u64,
    pub last_output: u64,
    pub ended: u64,
}

impl Session {
    /// The agent's name as people know it.
    pub fn shown_name(&self) -> &str {
        [&self.title, &self.agent, &self.name]
            .into_iter()
            .find(|s| !s.is_empty())
            .map_or("Agent", String::as_str)
    }
}

/// Sessions as wx lists them; one without a name or a known state is left
/// out.
pub fn parse_sessions(v: &Value) -> Vec<Session> {
    let text = |e: &Value, k: &str| e[k].as_str().unwrap_or_default().to_string();
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let name = e["name"].as_str().filter(|n| !n.is_empty())?.to_string();
            let state = match e["state"].as_str()? {
                "working" => State::Working,
                "waiting" => State::Waiting,
                "idle" => State::Idle,
                "done" => State::Done,
                _ => return None,
            };
            Some(Session {
                name,
                agent: text(e, "agent"),
                title: text(e, "title"),
                project: text(e, "project"),
                task: e["task"]
                    .as_str()
                    .or(e["prompt"].as_str())
                    .unwrap_or_default()
                    .to_string(),
                state,
                started: e["started"].as_u64().unwrap_or(0),
                last_output: e["last_output"].as_u64().unwrap_or(0),
                ended: e["ended"].as_u64().unwrap_or(0),
            })
        })
        .collect()
}

/// The agent sessions, and the ask bar's request (as "Wixzel") while it
/// runs or for a while after it ends.
pub fn sessions() -> Option<Vec<Session>> {
    let mut s = wx_json(&["session", "list", "--json"], 3).map(|v| parse_sessions(&v));
    if let Some((r, alive)) = crate::request::current() {
        s.get_or_insert_with(Vec::new).push(r.session(alive));
    }
    s
}

/// Needing you first, then working, idle and done; newest first in each.
pub fn waiting_first(mut s: Vec<Session>) -> Vec<Session> {
    s.sort_by_key(|x| (x.state.rank(), std::cmp::Reverse(x.started)));
    s
}

/// The dock's amber count.
pub fn waiting_count(s: &[Session]) -> i32 {
    s.iter().filter(|x| x.state == State::Waiting).count() as i32
}

/// Whether an agent has run since `midnight`: one is still open, or one
/// started or ended today.
pub fn ran_today(s: &[Session], midnight: u64) -> bool {
    s.iter()
        .any(|x| x.state != State::Done || x.started >= midnight || x.ended >= midnight)
}

/// What a click on the dock's Ask pill opens (README, screen 3): Ask while
/// no agent has run today, the Agents popover once one has. It stays the
/// popover until midnight, after the sessions are gone. Super+Space is
/// always Ask.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Today {
    midnight: u64,
    ran: bool,
}

impl Today {
    /// See the sessions now; true when the pill opens the popover.
    pub fn see(&mut self, s: &[Session], midnight: u64) -> bool {
        if midnight != self.midnight {
            self.midnight = midnight;
            self.ran = false;
        }
        self.ran |= ran_today(s, midnight);
        self.ran
    }
}

/// "2 min", "3 h", "2 days"; empty under a minute.
fn span(secs: u64) -> String {
    match secs {
        0..60 => String::new(),
        60..3600 => format!("{} min", secs / 60),
        3600..86400 => format!("{} h", secs / 3600),
        _ => format!("{} days", secs / 86400),
    }
}

/// A path under the home folder as "~/…".
fn tilde(path: &str, home: &str) -> String {
    match path.strip_prefix(home) {
        Some(rest) if !home.is_empty() && (rest.is_empty() || rest.starts_with('/')) => {
            format!("~{rest}")
        }
        _ => path.to_string(),
    }
}

/// A popover row.
fn live_item(s: &Session, now: u64, home: &str) -> LiveItem {
    let when = match s.state {
        // How long it has run.
        State::Working if s.started > 0 => crate::request::took(now.saturating_sub(s.started)),
        State::Working => String::new(),
        // How long it has waited or sat quiet: since its last output.
        State::Waiting | State::Idle => span(now.saturating_sub(s.last_output) / 1000),
        State::Done => {
            let end = if s.ended > 0 { s.ended } else { s.last_output };
            let ago = crate::notify::age(end / 1000, now / 1000).to_lowercase();
            // And how long it took, when that's known.
            if s.started > 0 && end >= s.started + 1000 {
                format!("took {} · {ago}", crate::request::took(end - s.started))
            } else {
                ago
            }
        }
    };
    LiveItem {
        name: s.shown_name().into(),
        state: s.state.index(),
        when: when.into(),
        task: s.task.as_str().into(),
        place: tilde(&s.project, home).into(),
    }
}

// ---- Limits: `wx agent usage --json` --------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct Limit {
    pub label: String,
    /// 0 to 100.
    pub percent: f64,
    /// Seconds since 1970.
    pub resets_at: Option<u64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Balance {
    pub left: String,
    pub of: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UsageAccount {
    /// None: the agent's usual folder.
    pub account: Option<String>,
    pub in_use: bool,
    pub limits: Vec<Limit>,
    pub balance: Option<Balance>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Usage {
    pub agent: String,
    pub title: String,
    /// ms since 1970.
    pub fetched_at: u64,
    pub stale: bool,
    pub note: String,
    pub accounts: Vec<UsageAccount>,
}

pub fn parse_usage(v: &Value) -> Vec<Usage> {
    let arr = |x: &Value| x.as_array().cloned().unwrap_or_default();
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|u| {
            let agent = u["agent"].as_str().filter(|a| !a.is_empty())?.to_string();
            Some(Usage {
                title: u["title"].as_str().unwrap_or(&agent).to_string(),
                fetched_at: u["fetched_at"].as_u64().unwrap_or(0),
                stale: u["stale"].as_bool() == Some(true),
                note: u["note"].as_str().unwrap_or_default().to_string(),
                accounts: arr(&u["accounts"])
                    .iter()
                    .map(|a| UsageAccount {
                        account: a["account"].as_str().map(str::to_string),
                        in_use: a["in_use"].as_bool() == Some(true),
                        limits: arr(&a["limits"])
                            .iter()
                            .filter_map(|l| {
                                Some(Limit {
                                    label: l["label"].as_str()?.to_string(),
                                    percent: l["percent"].as_f64()?,
                                    resets_at: l["resets_at"].as_u64(),
                                })
                            })
                            .collect(),
                        balance: a["balance"]["left"].as_str().map(|left| Balance {
                            left: left.to_string(),
                            of: a["balance"]["of"].as_str().map(str::to_string),
                        }),
                    })
                    .collect(),
                agent,
            })
        })
        .collect()
}

/// One meter, as the popover draws it.
#[derive(Clone, Debug, PartialEq)]
pub struct Meter {
    pub name: String,
    /// 0 to 1.
    pub used: f32,
    pub value_text: String,
    pub resets: String,
}

/// One agent's limits in the popover.
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub agent: String,
    pub name: String,
    /// The account in use; empty with only one account (no switching).
    pub account: String,
    /// What the list to switch shows, and what `wx agent account ID use`
    /// takes for each, in the same order.
    pub accounts: Vec<String>,
    pub switch: Vec<String>,
    /// Shown when there are no meters.
    pub line: String,
    pub meters: Vec<Meter>,
}

fn account_name(a: &Option<String>) -> String {
    a.clone().unwrap_or_else(|| "Usual".into())
}

/// When a limit resets: "40 min", "1 h 12 min", or the day ("Tue").
fn resets_text(at: Option<u64>, now: u64, day: &dyn Fn(u64) -> String) -> String {
    let Some(at) = at else { return String::new() };
    let left = at.saturating_sub(now);
    match left {
        0..60 => "now".into(),
        60..3600 => format!("{} min", left / 60),
        3600..86400 => match (left / 3600, left % 3600 / 60) {
            (h, 0) => format!("{h} h"),
            (h, m) => format!("{h} h {m} min"),
        },
        _ => day(at),
    }
}

/// The number in "$14.20" or "1,200 credits".
fn amount(s: &str) -> Option<f64> {
    let n: String = s
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == ',')
        .filter(|c| *c != ',')
        .collect();
    n.parse().ok()
}

/// The popover's limit blocks: each agent with an account, its in-use
/// account's meters (or why there are none). `day` names the day for a
/// reset more than a day off.
pub fn blocks(usage: &[Usage], now: u64, day: &dyn Fn(u64) -> String) -> Vec<Block> {
    usage
        .iter()
        .filter(|u| !u.accounts.is_empty())
        .map(|u| {
            let using = u.accounts.iter().find(|a| a.in_use).or(u.accounts.first());
            let mut meters: Vec<Meter> = using
                .map(|a| a.limits.as_slice())
                .unwrap_or_default()
                .iter()
                .map(|l| Meter {
                    name: l.label.clone(),
                    used: (l.percent / 100.0).clamp(0.0, 1.0) as f32,
                    value_text: String::new(),
                    resets: resets_text(l.resets_at, now, day),
                })
                .collect();
            if let Some(b) = using.and_then(|a| a.balance.as_ref()) {
                let used = match (amount(&b.left), b.of.as_deref().and_then(amount)) {
                    (Some(left), Some(of)) if of > 0.0 => (1.0 - left / of).clamp(0.0, 1.0),
                    _ => 0.0,
                };
                meters.push(Meter {
                    name: "Balance".into(),
                    used: used as f32,
                    value_text: format!("{} left", b.left),
                    resets: b.of.as_ref().map(|o| format!("of {o}")).unwrap_or_default(),
                });
            }
            let several = u.accounts.len() > 1;
            Block {
                agent: u.agent.clone(),
                name: u.title.clone(),
                account: match (several, using) {
                    (true, Some(a)) => account_name(&a.account),
                    _ => String::new(),
                },
                accounts: if several {
                    u.accounts
                        .iter()
                        .map(|a| account_name(&a.account))
                        .collect()
                } else {
                    Vec::new()
                },
                switch: if several {
                    u.accounts
                        .iter()
                        .map(|a| a.account.clone().unwrap_or_else(|| "usual".into()))
                        .collect()
                } else {
                    Vec::new()
                },
                line: if meters.is_empty() {
                    if u.note.is_empty() {
                        "Limits not shown".into()
                    } else {
                        u.note.clone()
                    }
                } else {
                    String::new()
                },
                meters,
            }
        })
        .collect()
}

/// "4 min ago" for the newest reading, and whether it's out of date.
fn limits_when(usage: &[Usage], now_ms: u64) -> String {
    let newest = usage
        .iter()
        .filter(|u| !u.accounts.is_empty())
        .map(|u| u.fetched_at)
        .max()
        .unwrap_or(0);
    if newest == 0 {
        return String::new();
    }
    let age = crate::notify::age(newest / 1000, now_ms / 1000).to_lowercase();
    if usage.iter().any(|u| u.stale && !u.accounts.is_empty()) {
        format!("{age} · out of date")
    } else {
        age
    }
}

/// The weekday of a moment, from `date`.
fn weekday(at: u64) -> String {
    Command::new("date")
        .args(["-d", &format!("@{at}"), "+%a"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

fn limit_item(b: &Block) -> LimitItem {
    let strings = |v: &[String]| -> ModelRc<SharedString> {
        ModelRc::new(VecModel::from(
            v.iter()
                .map(|s| s.as_str().into())
                .collect::<Vec<SharedString>>(),
        ))
    };
    LimitItem {
        name: b.name.as_str().into(),
        account: b.account.as_str().into(),
        accounts: strings(&b.accounts),
        line: b.line.as_str().into(),
        meters: ModelRc::new(VecModel::from(
            b.meters
                .iter()
                .map(|m| MeterItem {
                    name: m.name.as_str().into(),
                    used: m.used,
                    value_text: m.value_text.as_str().into(),
                    resets: m.resets.as_str().into(),
                })
                .collect::<Vec<_>>(),
        )),
    }
}

// ---- Open once, again closes ------------------------------------------------------

const PICKER: &str = "pick-agent";
const POPOVER: &str = "agents";

fn pid_file(mode: &str) -> PathBuf {
    crate::home::runtime_dir().join(format!("{mode}.pid"))
}

/// The pid of `wx-shell MODE` open now, if any.
fn open_pid(mode: &str) -> Option<u32> {
    let pid: u32 = std::fs::read_to_string(pid_file(mode))
        .ok()?
        .trim()
        .parse()
        .ok()?;
    let cmd = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
    let mut args = cmd.split(|b| *b == 0);
    let exe = args.next().unwrap_or_default();
    (exe.ends_with(b"wx-shell") && args.next() == Some(mode.as_bytes())).then_some(pid)
}

/// Whether the Agents popover is open (the dock inks the pill).
pub fn popover_open() -> bool {
    open_pid(POPOVER).is_some()
}

/// Run `show`, unless `mode` is open already: then this closes it.
fn toggle(mode: &str, show: impl FnOnce() -> crate::Result<()>) -> crate::Result<()> {
    if let Some(pid) = open_pid(mode) {
        crate::spawn_args("kill", &[&pid.to_string()]);
        return Ok(());
    }
    std::fs::create_dir_all(crate::home::runtime_dir())?;
    std::fs::write(pid_file(mode), std::process::id().to_string())?;
    let result = show();
    let _ = std::fs::remove_file(pid_file(mode));
    result
}

/// `wx-shell MODE` as one at a time: a second plain one closes the open one
/// (Super+Space twice), and one with something to show (`replace`, like
/// `ask --run …`) takes its place. Without this every Super+Space stacked
/// another Ask bar over the last (Aqeel, 2026-11-29).
pub(crate) fn once(
    mode: &str,
    replace: bool,
    show: impl FnOnce() -> crate::Result<()>,
) -> crate::Result<()> {
    if !replace {
        return toggle(mode, show);
    }
    // Not through toggle: the one killed may not have gone yet, and toggle
    // would take it for open and only close it again.
    if let Some(pid) = open_pid(mode) {
        crate::spawn_args("kill", &[&pid.to_string()]);
    }
    std::fs::create_dir_all(crate::home::runtime_dir())?;
    std::fs::write(pid_file(mode), std::process::id().to_string())?;
    let result = show();
    // Only if it's still ours: a later one may have taken its place.
    if open_pid(mode) == Some(std::process::id()) {
        let _ = std::fs::remove_file(pid_file(mode));
    }
    result
}

/// The whole screen, over the dock, with the keyboard.
fn placement(namespace: &'static str) -> crate::layer::Placement {
    crate::layer::Placement {
        namespace,
        layer: Layer::Overlay,
        anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
        width: 0,
        height: 0,
        exclusive_zone: -1,
        keyboard: KeyboardInteractivity::Exclusive,
        input_height: 0,
    }
}

// ---- 1 · The picker -------------------------------------------------------------

pub fn pick(_args: &[String]) -> crate::Result<()> {
    toggle(PICKER, show_picker)
}

fn show_picker() -> crate::Result<()> {
    let window = crate::layer::install()?;
    let ui = AgentPickerWindow::new()?;
    wx_exact_icons!(ui.global::<Icons>());
    ui.set_dark(crate::dark());

    let agents: Rc<RefCell<Vec<Agent>>> = Rc::default();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(wx_json(&["agent", "list", "--json"], 5).map(|v| parse_agents(&v)));
    });
    // Set while the pick is being made: the picker closes when it's done.
    let picking: Rc<RefCell<Option<std::thread::JoinHandle<()>>>> = Rc::default();

    let poll = Timer::default();
    let (w, a, p) = (ui.as_weak(), agents.clone(), picking.clone());
    poll.start(TimerMode::Repeated, Duration::from_millis(30), move || {
        let Some(ui) = w.upgrade() else { return };
        if let Ok(list) = rx.try_recv() {
            match list {
                Some(list) if !list.is_empty() => {
                    ui.set_agents(ModelRc::new(VecModel::from(pick_rows(&list))));
                    *a.borrow_mut() = list;
                }
                _ => ui.set_problem(
                    "The list of agents couldn't be read. Try again in a moment.".into(),
                ),
            }
        }
        if p.borrow().as_ref().is_some_and(|h| h.is_finished()) {
            crate::layer::quit();
        }
    });

    let (a, p) = (agents.clone(), picking.clone());
    ui.on_pick(move |i| {
        if p.borrow().is_some() {
            return;
        }
        let Some(id) = a.borrow().get(i as usize).map(|x| x.id.clone()) else {
            return;
        };
        // Default first, so Super+A opens it from now on; then open it. It
        // installs first if it has to, in its Terminal.
        *p.borrow_mut() = Some(std::thread::spawn(move || {
            let wx = wx();
            let _ = Command::new(&wx)
                .args(["agent", "default", &id])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            crate::spawn_args(&wx, &["agent", "start", &id]);
        }));
    });
    ui.on_dismiss(crate::layer::quit);

    ui.show()?;
    let w = ui.as_weak();
    Timer::single_shot(Duration::from_millis(16), move || {
        if let Some(ui) = w.upgrade() {
            ui.set_open(true);
        }
    });
    crate::layer::run(window, placement("wx-pick-agent"))?;
    Ok(())
}

// ---- 3 · The popover ------------------------------------------------------------

/// Where the dock writes the Ask pill's centre.
pub fn pill_file() -> PathBuf {
    crate::home::runtime_dir().join("dock-ask-x")
}

pub fn popover(_args: &[String]) -> crate::Result<()> {
    toggle(POPOVER, show_popover)
}

enum Msg {
    Sessions(Vec<Session>),
    Usage(Vec<Usage>),
}

fn show_popover() -> crate::Result<()> {
    let window = crate::layer::install()?;
    let ui = AgentsWindow::new()?;
    wx_exact_icons!(ui.global::<Icons>());
    ui.set_dark(crate::dark());
    let _theme = crate::theme::follow(ui.as_weak(), |u, dark| u.set_dark(dark));
    if let Some(x) = std::fs::read_to_string(pill_file())
        .ok()
        .and_then(|v| v.trim().parse::<f32>().ok())
    {
        ui.set_pill_x(x);
    }
    let home = std::env::var("HOME").unwrap_or_default();

    // Sessions every two seconds while open; limits once, and again after
    // an account switch (they may ask a server, so they come separately).
    let (tx, rx) = mpsc::channel::<Msg>();
    let t = tx.clone();
    std::thread::spawn(move || {
        loop {
            if let Some(s) = sessions()
                && t.send(Msg::Sessions(s)).is_err()
            {
                return;
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    });
    let usage = Rc::new(move |account: Option<(String, String)>| {
        let t = tx.clone();
        std::thread::spawn(move || {
            if let Some((agent, name)) = account {
                let _ = Command::new(wx())
                    .args(["agent", "account", &agent, "use", &name])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
            // Missing or failing: the limits section stays hidden.
            let u = wx_json(&["agent", "usage", "--json"], 20)
                .map(|v| parse_usage(&v))
                .unwrap_or_default();
            let _ = t.send(Msg::Usage(u));
        });
    });
    usage(None);

    let rows: Rc<RefCell<Vec<Session>>> = Rc::default();
    let shown: Rc<RefCell<Vec<Block>>> = Rc::default();
    let pickup = Timer::default();
    let (w, r, b) = (ui.as_weak(), rows.clone(), shown.clone());
    pickup.start(TimerMode::Repeated, Duration::from_millis(40), move || {
        let Some(ui) = w.upgrade() else { return };
        while let Ok(msg) = rx.try_recv() {
            let now = now_ms();
            match msg {
                Msg::Sessions(s) => {
                    // Again each time, so "2 min" keeps counting.
                    let s = waiting_first(s);
                    let items: Vec<LiveItem> = s.iter().map(|x| live_item(x, now, &home)).collect();
                    ui.set_live(ModelRc::new(VecModel::from(items)));
                    *r.borrow_mut() = s;
                }
                Msg::Usage(u) => {
                    let list = blocks(&u, now / 1000, &weekday);
                    ui.set_limits(ModelRc::new(VecModel::from(
                        list.iter().map(limit_item).collect::<Vec<_>>(),
                    )));
                    ui.set_limits_when(limits_when(&u, now).into());
                    *b.borrow_mut() = list;
                }
            }
        }
    });

    // Open is done once the popover has gone (R2.43): while it's up it
    // holds the keyboard, and when it closed Hyprland gave focus back to
    // the window that had it, so the session's window never came forward.
    let opening: Rc<RefCell<Option<String>>> = Rc::default();
    let (r, o) = (rows.clone(), opening.clone());
    ui.on_open_row(move |i| {
        if let Some(s) = r.borrow().get(i as usize) {
            *o.borrow_mut() = Some(s.name.clone());
            crate::layer::quit();
        }
    });
    // The windows, to bring a session's forward the way the dock does.
    let watcher = crate::windows::Watcher::start();
    let r = rows.clone();
    ui.on_stop_row(move |i| {
        if let Some(s) = r.borrow().get(i as usize) {
            if s.name == crate::request::SESSION {
                crate::request::control("stop");
            } else {
                crate::spawn_args(&wx(), &["session", "close", &s.name]);
            }
        }
    });
    // Undo is per change, in Activity.
    ui.on_undo_row(|_| settings("activity"));
    let b = shown.clone();
    ui.on_use_account(move |bi, ai| {
        let pick = b.borrow().get(bi as usize).and_then(|x| {
            x.switch
                .get(ai as usize)
                .map(|name| (x.agent.clone(), name.clone()))
        });
        if pick.is_some() {
            usage(pick);
        }
    });
    ui.on_new_agent(|| {
        crate::spawn_args(&wx(), &["agent", "start"]);
        crate::layer::quit();
    });
    ui.on_activity(|| settings("activity"));
    ui.on_accounts(|| settings("agents"));
    ui.on_dismiss(crate::layer::quit);

    ui.show()?;
    let w = ui.as_weak();
    Timer::single_shot(Duration::from_millis(16), move || {
        if let Some(ui) = w.upgrade() {
            ui.set_open(true);
        }
    });
    crate::layer::run(window, placement("wx-agents"))?;
    if let Some(name) = opening.take() {
        open_session(&name, watcher.as_ref());
    }
    Ok(())
}

/// Bring session `name` forward, after the popover has gone: its window,
/// through the compositor's window list as the dock does, or else
/// `wx session show`, which finds a window by its process (an agent typed
/// in a Terminal) or opens a new one on the session.
fn open_session(name: &str, watcher: Option<&crate::windows::Watcher>) {
    if name == crate::request::SESSION {
        // The ask bar shows the request again.
        crate::me(&["ask"]);
        return;
    }
    // A moment for the compositor to finish with the popover first.
    std::thread::sleep(Duration::from_millis(80));
    let id = format!("wixzel-session-{name}");
    if let Some(w) = watcher
        && w.has(|x| x.app_id == id)
    {
        w.activate(true, |x| x.app_id == id);
        // The request is sent; give it time to leave before this exits.
        std::thread::sleep(Duration::from_millis(50));
        return;
    }
    let _ = Command::new(wx())
        .args(["session", "show", name])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

fn settings(page: &str) {
    crate::spawn_args("wx-settings", &[page]);
    crate::layer::quit();
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sessions_json() -> Value {
        json!([
            { "name": "claude-1", "agent": "claude", "title": "Claude Code", "project": "/home/a/os", "state": "working", "started": 100, "last_output": 900, "exited": null },
            { "name": "gemini-1", "agent": "gemini", "title": "Gemini CLI", "project": "/home/a/inv", "state": "done", "started": 50, "last_output": 60, "ended": 70, "exited": 0 },
            { "name": "codex-1", "agent": "codex", "title": "Codex", "project": "/srv/shop", "state": "waiting", "started": 10, "last_output": 20 },
            { "name": "codex-2", "agent": "codex", "title": "", "state": "waiting", "started": 30, "last_output": 40 },
            { "name": "antigravity-1", "agent": "antigravity", "title": "Antigravity", "state": "idle", "started": 200, "last_output": 300 },
            { "name": "odd", "state": "sleeping" },
            { "state": "working" },
        ])
    }

    #[test]
    fn sessions_parse_and_sort_waiting_first() {
        let s = parse_sessions(&sessions_json());
        assert_eq!(s.len(), 5);
        let names: Vec<String> = waiting_first(s.clone())
            .into_iter()
            .map(|x| x.name)
            .collect();
        // Needs you (newest first), then working, idle, done.
        assert_eq!(
            names,
            [
                "codex-2",
                "codex-1",
                "claude-1",
                "antigravity-1",
                "gemini-1"
            ]
        );
        // R2.52: an idle agent isn't counted as needing you.
        assert_eq!(waiting_count(&s), 2);
        assert_eq!(s[3].shown_name(), "codex");
        assert_eq!(parse_sessions(&json!({"not": "a list"})), vec![]);
    }

    #[test]
    fn the_pill_opens_ask_until_an_agent_has_run_today() {
        let s = parse_sessions(&sessions_json());
        let mut today = Today::default();
        assert!(!today.see(&[], 1000));
        // An open session counts, whenever it started.
        assert!(today.see(&s, 1000));
        // And it stays so for the rest of the day, sessions gone or not.
        assert!(today.see(&[], 1000));
        // A new day starts over.
        assert!(!today.see(&[], 2000));
        // Only finished sessions, from before midnight: still Ask.
        let done: Vec<Session> = s.into_iter().filter(|x| x.state == State::Done).collect();
        assert!(!today.see(&done, 2000));
        assert!(today.see(&done, 60));
    }

    #[test]
    fn rows_say_how_long_and_where() {
        let s = parse_sessions(&sessions_json());
        let now = 20 + 125_000;
        let waiting = live_item(&s[2], now, "/home/a");
        assert_eq!((waiting.state, waiting.when.as_str()), (1, "2 min"));
        assert_eq!(waiting.place.as_str(), "/srv/shop");
        let working = live_item(&s[0], now, "/home/a");
        assert_eq!((working.state, working.when.as_str()), (0, "2 min 4 s"));
        assert_eq!(working.place.as_str(), "~/os");
        let done = live_item(&s[1], 70 + 240_000, "/home/a");
        // Under a second's work: no "took".
        assert_eq!((done.state, done.when.as_str()), (2, "4 min ago"));
        let mut long = s[1].clone();
        long.ended = 50 + 18_000;
        let done = live_item(&long, 18_050 + 240_000, "/home/a");
        assert_eq!(done.when.as_str(), "took 18 s · 4 min ago");
        let idle = live_item(&s[4], 300 + 125_000, "/home/a");
        assert_eq!((idle.state, idle.when.as_str()), (3, "2 min"));
        assert_eq!(tilde("/home/ab/x", "/home/a"), "/home/ab/x");
        assert_eq!(tilde("/home/a", "/home/a"), "~");
    }

    #[test]
    fn the_catalogue_parses_and_finds_the_default() {
        let v = json!([
            { "id": "claude", "title": "Claude Code", "maker": "Anthropic", "about": "Writes code", "installed": false, "default": false },
            { "id": "codex", "title": "Codex", "maker": "OpenAI", "about": "x", "installed": true, "default": true },
            { "title": "no id" },
        ]);
        let a = parse_agents(&v);
        assert_eq!(a.len(), 2);
        assert_eq!(default_agent(&a).map(|x| x.id.as_str()), Some("codex"));
        let rows = pick_rows(&a);
        assert_eq!(rows[0].note.as_str(), "");
        assert_eq!(rows[1].note.as_str(), "Installed");
        assert_eq!(rows[0].name.as_str(), "Claude Code");
    }

    fn usage_json() -> Value {
        json!([
            { "agent": "claude", "title": "Claude Code", "fetched_at": 1_000_000, "stale": false, "documented": false, "note": "", "auto_switch": false,
              "accounts": [
                { "account": null, "in_use": false, "plan": "Pro", "limits": [{ "label": "5-hour", "percent": 10.0, "resets_at": 5000 }], "balance": null },
                { "account": "work", "in_use": true, "plan": "Max", "limits": [
                    { "label": "5-hour", "percent": 64.0, "resets_at": 1000 + 4320 },
                    { "label": "Week", "percent": 120.0, "resets_at": 1000 + 3 * 86400 },
                    { "label": "Soon", "percent": 5.0, "resets_at": null },
                  ], "balance": null },
              ] },
            { "agent": "ori", "title": "Ori Code", "fetched_at": 2_000_000, "stale": true, "note": "",
              "accounts": [{ "account": null, "in_use": true, "plan": null, "limits": [], "balance": { "left": "$14.20", "of": "$20.00" } }] },
            { "agent": "gemini", "title": "Gemini CLI", "fetched_at": 0, "stale": false, "note": "Limits for this agent can't be read yet.",
              "accounts": [{ "account": null, "in_use": true, "plan": null, "limits": [], "balance": null }] },
            { "agent": "kiro", "title": "Kiro", "note": "Limits for this agent can't be read yet.", "accounts": [] },
        ])
    }

    #[test]
    fn usage_parses_into_blocks_for_agents_with_accounts() {
        let u = parse_usage(&usage_json());
        assert_eq!(u.len(), 4);
        let day = |_: u64| "Tue".to_string();
        let b = blocks(&u, 1000, &day);
        // Kiro has no account: not shown.
        assert_eq!(b.len(), 3);
        // Claude: two accounts, the in-use one's meters, switching by name.
        assert_eq!(b[0].account, "work");
        assert_eq!(b[0].accounts, ["Usual", "work"]);
        assert_eq!(b[0].switch, ["usual", "work"]);
        assert_eq!(b[0].meters.len(), 3);
        assert_eq!(b[0].meters[0].resets, "1 h 12 min");
        assert!((b[0].meters[0].used - 0.64).abs() < 1e-6);
        assert_eq!(b[0].meters[1].used, 1.0);
        assert_eq!(b[0].meters[1].resets, "Tue");
        assert_eq!(b[0].meters[2].resets, "");
        // Ori: one account, so nothing to switch; a balance.
        assert_eq!(b[1].account, "");
        assert!(b[1].accounts.is_empty());
        assert_eq!(b[1].meters[0].value_text, "$14.20 left");
        assert!((b[1].meters[0].used - 0.29).abs() < 1e-3);
        // Gemini: no numbers, so its note.
        assert!(b[2].meters.is_empty());
        assert_eq!(b[2].line, "Limits for this agent can't be read yet.");
        assert_eq!(
            limits_when(&u, 2_000_000 + 240_000),
            "4 min ago · out of date"
        );
        assert_eq!(limits_when(&[], 5), "");
    }

    #[test]
    fn amounts_and_spans_read_plainly() {
        assert_eq!(amount("$14.20"), Some(14.2));
        assert_eq!(amount("1,200 credits"), Some(1200.0));
        assert_eq!(amount("none"), None);
        assert_eq!(span(30), "");
        assert_eq!(span(150), "2 min");
        assert_eq!(span(7300), "2 h");
        let day = |_: u64| "Mon".to_string();
        assert_eq!(resets_text(Some(100), 100, &day), "now");
        assert_eq!(resets_text(Some(100 + 7200), 100, &day), "2 h");
        assert_eq!(resets_text(None, 100, &day), "");
    }
}
