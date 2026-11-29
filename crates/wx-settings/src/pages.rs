//! The Agents, Activity and Context pages (ui/settings/agents.slint, the
//! approved previews in docs/previews/agents/). Everything comes from `wx`,
//! run off the UI thread; what it prints is read by `wx_settings::agents`.
//! A `wx` that fails or doesn't know a command shows the page's empty or
//! "not shown" state. Actions act at once, with no confirm step, then the
//! page is read again.

use std::{
    cell::RefCell,
    collections::HashMap,
    path::PathBuf,
    process::{Command, Stdio},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde_json::Value;
use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel, Weak};
use wx_settings::agents as ag;

use crate::{
    ActGroup, ActRow, AgAccount, AgBlock, AgCloud, AgInstalled, AgLimit, AgModel, AgentsData,
    FactGroup, FactRow, MenuItem, MenuKind, SeeChip, SeesRow, SettingsApp,
};

pub const AGENTS_PAGE: i32 = 6;
pub const MODELS_PAGE: i32 = 7;
pub const ACTIVITY_PAGE: i32 = 9;
pub const CONTEXT_PAGE: i32 = 10;

/// An action's `busy` for the models on this device (AI Models): its error
/// shows under their groups.
const MODELS: &str = "models";
/// An action's `busy` for a cloud account's key (AI Models): its error
/// shows under the Cloud group.
const CLOUD: &str = "cloud";
/// An action's `busy` for a job's model (Agents): its error shows under
/// Models for each job.
const JOBS: &str = "jobs";

/// Answers from work done off the UI thread.
enum Msg {
    Agents {
        agents: Vec<ag::Agent>,
        crash: Option<ag::Crash>,
        folder: String,
    },
    Usage(Vec<ag::Usage>),
    /// `wx model list --json`.
    Models(Value),
    /// `wx model latest --json`, or why it couldn't be read.
    Latest(Result<Value, String>),
    /// A cloud account's models (`wx model cloud ID --json`), or why not.
    Cloud(String, Result<Vec<(String, String)>, String>),
    Activity {
        agents: Vec<ag::Agent>,
        timeline: Value,
        sessions: Vec<ag::Session>,
    },
    Context {
        agents: Vec<ag::Agent>,
        all: Value,
        walls: Vec<(String, String)>,
    },
    /// An action that shows the toast finished (Activity's Undo, Context's
    /// Delete): the page to read again, and the toast's words and what its
    /// Undo runs, or what went wrong.
    Toasted {
        page: i32,
        toast: Result<(String, Option<Vec<String>>), String>,
    },
    /// An action finished: the page to read again, the agent whose row
    /// spun, whether to close the open text field, and what went wrong.
    Done {
        page: i32,
        busy: Option<String>,
        close: bool,
        error: Option<String>,
    },
}

#[derive(Default)]
struct State {
    agents: Vec<ag::Agent>,
    /// Where agents start when there's no project (`wx agent folder`).
    folder: String,
    usage: Vec<ag::Usage>,
    usage_read: bool,
    crash: Option<ag::Crash>,
    /// Agents being updated or removed: "Updating", "Removing".
    busy: HashMap<String, &'static str>,
    /// Activity's filters: one agent, and yesterday instead of today.
    act_agent: Option<String>,
    act_yesterday: bool,
    walls: Vec<(String, String)>,
    /// The models on this device, and Hugging Face's newest once asked for.
    models: Vec<ag::LocalModel>,
    /// `wx model list --json` as read last: jobs, keys, sizes.
    list: Value,
    latest: Option<Vec<ag::LocalModel>>,
    /// Each keyed cloud account's models, once read (None while reading).
    clouds: HashMap<String, ag::CloudList>,
    /// Context's facts by id, as their rows read, for the toast.
    fact_titles: HashMap<String, String>,
    /// What the toast's Undo runs, and the page to read again after.
    toast_undo: Option<(i32, Vec<String>)>,
}

/// What the callbacks share.
#[derive(Clone)]
struct Ctx {
    ui: Weak<SettingsApp>,
    state: Rc<RefCell<State>>,
    tx: mpsc::Sender<Msg>,
    /// Seconds east of UTC, for clock times.
    offset: i64,
    /// A thread is reading the model list again while a download runs.
    watching: Arc<AtomicBool>,
}

/// Kept alive while the window is open.
pub struct Pages {
    ctx: Ctx,
    _poll: Timer,
}

impl Pages {
    pub fn new(ui: &SettingsApp) -> Pages {
        let (tx, rx) = mpsc::channel::<Msg>();
        let offset = Command::new("date")
            .arg("+%z")
            .stdin(Stdio::null())
            .output()
            .ok()
            .and_then(|o| ag::parse_offset(&String::from_utf8_lossy(&o.stdout)))
            .unwrap_or(0);
        let ctx = Ctx {
            ui: ui.as_weak(),
            state: Rc::default(),
            tx,
            offset,
            watching: Arc::default(),
        };
        wire(ui, &ctx);
        let poll = Timer::default();
        {
            let ctx = ctx.clone();
            poll.start(TimerMode::Repeated, Duration::from_millis(200), move || {
                while let Ok(msg) = rx.try_recv() {
                    ctx.answer(msg);
                }
            });
        }
        Pages { ctx, _poll: poll }
    }

    /// A page was opened: read what it shows.
    pub fn opened(&self, page: i32) {
        self.ctx.load(page);
    }
}

// ---------------------------------------------------------------- wx

fn wx_path() -> PathBuf {
    if let Some(p) = std::env::var_os("WX") {
        return PathBuf::from(p);
    }
    let beside = std::env::current_exe().ok().map(|e| e.with_file_name("wx"));
    beside
        .into_iter()
        .chain([PathBuf::from("/usr/bin/wx")])
        .find(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from("wx"))
}

/// Runs `wx ARGS`: Ok(what it printed), or Err(why, as a sentence).
fn wx<S: AsRef<str>>(args: &[S]) -> Result<String, String> {
    let out = Command::new(wx_path())
        .args(args.iter().map(AsRef::<str>::as_ref))
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Couldn't run wx ({e})."))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(ag::wx_error(&String::from_utf8_lossy(&out.stderr)))
    }
}

/// Runs `wx` with `input` on its standard input (a key, never an argument).
fn wx_input(args: &[&str], input: &str) -> Result<String, String> {
    use std::io::Write;
    let mut child = Command::new(wx_path())
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Couldn't run wx ({e})."))?;
    if let Some(mut i) = child.stdin.take() {
        i.write_all(input.as_bytes())
            .map_err(|e| format!("Couldn't run wx ({e})."))?;
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("Couldn't run wx ({e})."))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(ag::wx_error(&String::from_utf8_lossy(&out.stderr)))
    }
}

fn home_dir() -> String {
    std::env::var("HOME").unwrap_or_default()
}

fn agent_list() -> Vec<ag::Agent> {
    ag::parse_agents(&wx(&["agent", "list", "--json"]).unwrap_or_default())
}

fn model_list() -> Value {
    wx(&["model", "list", "--json"])
        .ok()
        .and_then(|j| serde_json::from_str(&j).ok())
        .unwrap_or(Value::Null)
}

fn ag_model(m: &ag::LocalModel) -> AgModel {
    AgModel {
        name: m.name.as_str().into(),
        title: m.title.as_str().into(),
        detail: m.detail.as_str().into(),
        state: m.state.as_str().into(),
        progress: m.progress,
        get: m.get.as_str().into(),
    }
}

fn now() -> (i64, u64) {
    let d = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    (d.as_secs() as i64, d.as_millis() as u64)
}

fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}

fn radio(id: String, label: &str, checked: bool) -> MenuItem {
    MenuItem {
        kind: MenuKind::Radio,
        id: id.into(),
        label: label.into(),
        checked,
        ..Default::default()
    }
}

fn header(label: &str) -> MenuItem {
    MenuItem {
        kind: MenuKind::Header,
        label: label.into(),
        ..Default::default()
    }
}

fn note(label: &str) -> MenuItem {
    MenuItem {
        kind: MenuKind::Action,
        id: "none".into(),
        label: label.into(),
        disabled: true,
        ..Default::default()
    }
}

/// A job's drop-down: the models on this device, then each account with a
/// key (its small model first), then the way to AI Models. Ids are
/// "job:JOB:local:NAME" and "job:JOB:cloud:ACCOUNT/MODEL".
fn job_items(s: &State, job: &str) -> Vec<MenuItem> {
    let chosen = ag::job(&s.list, job, &s.models, &s.clouds).choice;
    let mut items = vec![header("On this device")];
    let here: Vec<&ag::LocalModel> = s.models.iter().filter(|m| m.state == "installed").collect();
    if here.is_empty() {
        items.push(note("None yet"));
    }
    for m in here {
        let choice = format!("local:{}", m.name);
        items.push(radio(
            format!("job:{job}:{choice}"),
            &m.title,
            choice == chosen,
        ));
    }
    for a in ag::cloud_rows(&s.list, &s.clouds, 0)
        .iter()
        .filter(|a| a.keyed)
    {
        items.push(header(&a.name));
        match s.clouds.get(&a.id) {
            Some(Some(Ok(ms))) => {
                // The small one first, then a few more.
                for (id, name) in ms.iter().take(12) {
                    let choice = format!("cloud:{}/{id}", a.id);
                    items.push(radio(format!("job:{job}:{choice}"), name, choice == chosen));
                }
            }
            Some(Some(Err(e))) => items.push(note(e)),
            _ => items.push(note(&format!("Reading {}'s models…", a.name))),
        }
    }
    items.push(MenuItem {
        kind: MenuKind::Separator,
        ..Default::default()
    });
    items.push(MenuItem {
        kind: MenuKind::Action,
        id: "page:models".into(),
        label: "Manage in AI Models".into(),
        ..Default::default()
    });
    items
}

// ---------------------------------------------------------------- reading

impl Ctx {
    fn load(&self, page: i32) {
        let tx = self.tx.clone();
        match page {
            AGENTS_PAGE => {
                std::thread::spawn(move || {
                    let agents = agent_list();
                    let crash = wx(&["crash", "status", "--json"])
                        .ok()
                        .and_then(|j| ag::parse_crash(&j));
                    let folder = wx(&["agent", "folder"])
                        .map(|f| f.trim_end().to_owned())
                        .unwrap_or_default();
                    let _ = tx.send(Msg::Agents {
                        agents,
                        crash,
                        folder,
                    });
                    let _ = tx.send(Msg::Models(model_list()));
                    // Can reach a vendor (at most every 15 minutes): last.
                    let usage =
                        ag::parse_usage(&wx(&["agent", "usage", "--json"]).unwrap_or_default());
                    let _ = tx.send(Msg::Usage(usage));
                });
            }
            ACTIVITY_PAGE => {
                let (agent, yesterday) = {
                    let s = self.state.borrow();
                    (s.act_agent.clone(), s.act_yesterday)
                };
                let (secs, _) = now();
                // The user's day, not UTC's (`--offset`).
                let offset = self.offset;
                let day = ag::local_day(if yesterday { secs - 86_400 } else { secs }, offset);
                std::thread::spawn(move || {
                    let agents = agent_list();
                    let mut args = vec![
                        "timeline".to_owned(),
                        "--json".into(),
                        "--day".into(),
                        day,
                        "--offset".into(),
                        offset.to_string(),
                    ];
                    if let Some(a) = agent {
                        args.extend(["--agent".into(), a]);
                    }
                    let timeline = match Command::new(wx_path())
                        .args(&args)
                        .stdin(Stdio::null())
                        .output()
                    {
                        Ok(o) => ag::timeline_value(
                            o.status.success(),
                            &String::from_utf8_lossy(&o.stdout),
                            &String::from_utf8_lossy(&o.stderr),
                        ),
                        Err(_) => Value::Null,
                    };
                    let sessions =
                        ag::parse_sessions(&wx(&["session", "list", "--json"]).unwrap_or_default());
                    let _ = tx.send(Msg::Activity {
                        agents,
                        timeline,
                        sessions,
                    });
                });
            }
            MODELS_PAGE => {
                std::thread::spawn(move || {
                    let _ = tx.send(Msg::Models(model_list()));
                });
            }
            CONTEXT_PAGE => {
                std::thread::spawn(move || {
                    let agents = agent_list();
                    let all = wx(&["context", "--json"])
                        .ok()
                        .and_then(|j| serde_json::from_str(&j).ok())
                        .unwrap_or(Value::Null);
                    let walls =
                        ag::parse_walls(&wx(&["context", "walls", "--json"]).unwrap_or_default());
                    let _ = tx.send(Msg::Context { agents, all, walls });
                });
            }
            _ => {}
        }
    }

    /// Reads the model list every two seconds while a download runs (one
    /// thread at a time), so its row shows how far it is.
    fn watch_models(&self) {
        if self.watching.swap(true, Ordering::SeqCst) {
            return;
        }
        let tx = self.tx.clone();
        let watching = self.watching.clone();
        std::thread::spawn(move || {
            // The download's lock may not be taken yet on the first read.
            let mut quiet = 0;
            while quiet < 3 {
                std::thread::sleep(Duration::from_secs(2));
                let v = model_list();
                if ag::any_downloading(&ag::local_models(&v)) {
                    quiet = 0;
                } else {
                    quiet += 1;
                }
                if tx.send(Msg::Models(v)).is_err() {
                    break;
                }
            }
            watching.store(false, Ordering::SeqCst);
        });
    }

    /// Runs an action off the UI thread; the page is read again after.
    fn act(&self, page: i32, busy: Option<String>, close: bool, args: Vec<String>) {
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let error = wx(&args).err();
            let _ = tx.send(Msg::Done {
                page,
                busy,
                close,
                error,
            });
        });
    }

    /// Runs an action that shows the toast after (no confirm step before):
    /// `toast` turns what `wx` printed into the toast's words and what its
    /// Undo runs.
    fn act_toast(
        &self,
        page: i32,
        args: Vec<String>,
        toast: impl FnOnce(&str) -> (String, Option<Vec<String>>) + Send + 'static,
    ) {
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let toast = wx(&args).map(|out| toast(&out));
            let _ = tx.send(Msg::Toasted { page, toast });
        });
    }

    fn answer(&self, msg: Msg) {
        let Some(ui) = self.ui.upgrade() else { return };
        let d = ui.global::<AgentsData>();
        match msg {
            Msg::Agents {
                agents,
                crash,
                folder,
            } => {
                {
                    let mut s = self.state.borrow_mut();
                    s.agents = agents;
                    s.crash = crash;
                    s.folder = folder;
                }
                self.render_agents(&ui);
            }
            Msg::Usage(usage) => {
                {
                    let mut s = self.state.borrow_mut();
                    s.usage = usage;
                    s.usage_read = true;
                }
                self.render_agents(&ui);
            }
            Msg::Models(v) => {
                let models = ag::local_models(&v);
                if ag::any_downloading(&models) {
                    self.watch_models();
                }
                {
                    let mut st = self.state.borrow_mut();
                    st.models = models;
                    st.list = v;
                }
                self.read_clouds();
                self.render_models(&ui);
            }
            Msg::Cloud(id, r) => {
                self.state.borrow_mut().clouds.insert(id, Some(r));
                self.render_models(&ui);
            }
            Msg::Latest(r) => {
                match r {
                    Ok(v) => self.state.borrow_mut().latest = Some(ag::latest_models(&v, 8)),
                    Err(e) => {
                        d.set_latest_shown(false);
                        d.set_models_error(e.into());
                    }
                }
                self.render_models(&ui);
            }
            Msg::Activity {
                agents,
                timeline,
                sessions,
            } => {
                self.state.borrow_mut().agents = agents;
                let s = self.state.borrow();
                d.set_agent_filter(
                    s.act_agent
                        .as_deref()
                        .map_or("All agents", |a| ag::title_of(&s.agents, a))
                        .into(),
                );
                d.set_day_filter(
                    if s.act_yesterday {
                        "Yesterday"
                    } else {
                        "Today"
                    }
                    .into(),
                );
                match ag::activity(&timeline, &s.agents, &sessions, &home_dir(), self.offset) {
                    None => {
                        d.set_tampered(true);
                        d.set_activity(model(Vec::new()));
                    }
                    Some(groups) => {
                        d.set_tampered(false);
                        d.set_activity(model(groups.into_iter().map(act_group).collect()));
                    }
                }
                d.set_activity_ready(true);
            }
            Msg::Context { agents, all, walls } => {
                {
                    let mut s = self.state.borrow_mut();
                    s.agents = agents;
                    s.walls = walls;
                }
                let groups = ag::context_groups(&all, &self.state.borrow().agents);
                self.state.borrow_mut().fact_titles = groups
                    .iter()
                    .flat_map(|g| g.facts.iter())
                    .map(|f| (f.id.clone(), f.title.clone()))
                    .collect();
                let s = self.state.borrow();
                d.set_facts(model(groups.into_iter().map(fact_group).collect()));
                d.set_sees(model(
                    ag::who_sees(&s.agents, &s.walls)
                        .into_iter()
                        .map(|w| SeesRow {
                            name: ag::title_of(&s.agents, &w.reader).into(),
                            sees: model(
                                w.sees
                                    .iter()
                                    .map(|id| SeeChip {
                                        id: id.as_str().into(),
                                        name: ag::title_of(&s.agents, id).into(),
                                    })
                                    .collect(),
                            ),
                            can_add: !w.walled.is_empty(),
                            id: w.reader.into(),
                        })
                        .collect(),
                ));
                d.set_context_ready(true);
            }
            Msg::Toasted { page, toast } => {
                match toast {
                    Ok((text, undo)) => {
                        d.set_toast_text(text.into());
                        d.set_toast_action(if undo.is_some() { "Undo" } else { "" }.into());
                        self.state.borrow_mut().toast_undo = undo.map(|a| (page, a));
                        ui.invoke_show_toast();
                    }
                    Err(e) if page == ACTIVITY_PAGE => d.set_activity_error(e.into()),
                    Err(e) => d.set_context_error(e.into()),
                }
                if page == ACTIVITY_PAGE {
                    d.set_undoing("".into());
                }
                self.load(page);
            }
            Msg::Done {
                page,
                busy,
                close,
                error,
            } => {
                let cloud = busy.as_deref() == Some(CLOUD);
                let jobs = busy.as_deref() == Some(JOBS);
                if let Some(b) = busy {
                    self.state.borrow_mut().busy.remove(&b);
                }
                let error: SharedString = error
                    .filter(|e| !ag::is_cancelled(e))
                    .unwrap_or_default()
                    .into();
                match page {
                    MODELS_PAGE if cloud => {
                        if close && error.is_empty() {
                            d.set_editing("".into());
                            d.set_draft("".into());
                        }
                        d.set_cloud_error(error);
                    }
                    MODELS_PAGE => d.set_models_error(error),
                    AGENTS_PAGE if jobs => d.set_jobs_error(error),
                    AGENTS_PAGE => {
                        if close && error.is_empty() {
                            d.set_editing("".into());
                        }
                        d.set_agents_error(error);
                    }
                    ACTIVITY_PAGE => {
                        d.set_undoing("".into());
                        d.set_activity_error(error);
                    }
                    CONTEXT_PAGE => {
                        if close && error.is_empty() {
                            d.set_fact_editing("".into());
                        }
                        d.set_context_error(error);
                    }
                    _ => {}
                }
                self.load(page);
            }
        }
    }

    /// Reads the models of each cloud account with a key, once, off the UI
    /// thread: AI Models shows what the account said, and the job
    /// drop-downs list them.
    fn read_clouds(&self) {
        let ids: Vec<String> = {
            let mut st = self.state.borrow_mut();
            let keyed: Vec<String> = st.list["keys"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|k| k.as_str().map(str::to_owned))
                .collect();
            let new: Vec<String> = keyed
                .into_iter()
                .filter(|id| !st.clouds.contains_key(id))
                .collect();
            for id in &new {
                st.clouds.insert(id.clone(), None);
            }
            new
        };
        for id in ids {
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let r =
                    wx(&["model", "cloud", id.as_str(), "--json"]).map(|t| ag::cloud_models(&t));
                let _ = tx.send(Msg::Cloud(id, r));
            });
        }
    }

    fn render_models(&self, ui: &SettingsApp) {
        let d = ui.global::<AgentsData>();
        let s = self.state.borrow();
        d.set_models_ready(true);
        d.set_clouds(model(
            ag::cloud_rows(&s.list, &s.clouds, self.offset)
                .into_iter()
                .map(|a| AgCloud {
                    id: a.id.into(),
                    name: a.name.into(),
                    line: a.line.into(),
                    keyed: a.keyed,
                    state: a.state.into(),
                })
                .collect(),
        ));
        // On this device: installed, then under way. To get: the rest.
        let mut here: Vec<AgModel> = Vec::new();
        for m in s.models.iter().filter(|m| m.state == "installed") {
            let mut row = ag_model(m);
            row.detail = ag::installed_line(&s.list, &m.name).into();
            here.push(row);
        }
        here.extend(
            s.models
                .iter()
                .filter(|m| m.state == "downloading")
                .map(ag_model),
        );
        d.set_device_models(model(here));
        d.set_models(model(
            s.models
                .iter()
                .filter(|m| m.state == "failed" || m.state == "available")
                .map(ag_model)
                .collect(),
        ));
        d.set_latest_ready(s.latest.is_some());
        d.set_latest(model(s.latest.iter().flatten().map(ag_model).collect()));
        // Agents: the model each job uses.
        let ask = ag::job(&s.list, "ask", &s.models, &s.clouds);
        let voice = ag::job(&s.list, "voice", &s.models, &s.clouds);
        d.set_ask_source(ask.source.into());
        d.set_ask_model(ask.model.into());
        d.set_voice_source(voice.source.into());
        d.set_voice_model(voice.model.into());
        let (shown, on, line) = ag::offline_row(&s.list, &s.models);
        d.set_offline_shown(shown);
        d.set_offline_on(on);
        d.set_offline_line(line.into());
    }

    fn render_agents(&self, ui: &SettingsApp) {
        let d = ui.global::<AgentsData>();
        let s = self.state.borrow();
        let (secs, ms) = now();
        let default = s.agents.iter().find(|a| a.default);
        d.set_ready(true);
        d.set_default_name(default.map_or("", |a| a.title.as_str()).into());
        d.set_crash_agent(default.map_or("", |a| a.title.as_str()).into());
        d.set_folder_name(ag::shown_folder(&s.folder, &home_dir()).into());
        match &s.crash {
            Some(c) => {
                d.set_crash_ready(true);
                d.set_crash_on(c.enabled);
                d.set_muted(model(c.muted.iter().map(|m| m.as_str().into()).collect()));
            }
            None => {
                d.set_crash_ready(false);
                d.set_muted(model(Vec::new()));
            }
        }
        // The default agent first, then the catalogue's order.
        let mut installed: Vec<&ag::Agent> = s.agents.iter().filter(|a| a.installed).collect();
        installed.sort_by_key(|a| !a.default);
        d.set_installed(model(
            installed
                .iter()
                .map(|a| AgInstalled {
                    id: a.id.as_str().into(),
                    name: a.title.as_str().into(),
                    detail: [a.maker.as_str(), a.about.as_str()]
                        .into_iter()
                        .filter(|x| !x.is_empty())
                        .collect::<Vec<_>>()
                        .join(" · ")
                        .into(),
                    updatable: a.installs_on_first_use,
                    busy: s.busy.get(&a.id).copied().unwrap_or("").into(),
                    sandboxed: a.sandboxed,
                })
                .collect(),
        ));
        d.set_more_line(ag::more_line(&s.agents).into());
        d.set_limits_ready(s.usage_read);
        d.set_limits_note(if s.usage_read {
            ag::limits_note(ms, &s.usage).into()
        } else {
            SharedString::new()
        });
        d.set_blocks(model(
            installed
                .iter()
                .map(|a| {
                    block(
                        a,
                        s.usage.iter().find(|u| u.agent == a.id),
                        secs,
                        self.offset,
                    )
                })
                .collect(),
        ));
    }
}

/// One agent's Limits block.
fn block(a: &ag::Agent, u: Option<&ag::Usage>, now: i64, offset: i64) -> AgBlock {
    let find = |name: Option<&str>| {
        u.and_then(|u| u.accounts.iter().find(|x| x.account.as_deref() == name))
    };
    // The numbers shown are the account in use's.
    let current = find(a.account.as_deref())
        .or_else(|| u.and_then(|u| u.accounts.iter().find(|x| x.in_use).or(u.accounts.first())));
    let mut limits: Vec<AgLimit> = current
        .map(|c| {
            c.limits
                .iter()
                .map(|l| AgLimit {
                    name: l.label.as_str().into(),
                    used: (l.percent / 100.0) as f32,
                    tone: ag::meter_tone(l.percent),
                    value: ag::used_text(l.percent).into(),
                    resets: ag::resets_text(now, l.resets_at, offset).into(),
                    bar: true,
                })
                .collect()
        })
        .unwrap_or_default();
    if let Some(b) = current.and_then(|c| c.balance.as_ref()) {
        let used = ag::balance_used(b);
        limits.push(AgLimit {
            name: "Balance".into(),
            used: used.unwrap_or(0.0),
            tone: 0,
            value: ag::balance_text(b).into(),
            resets: SharedString::new(),
            bar: used.is_some(),
        });
    }
    let counts = u.filter(|u| !u.counted.is_empty());
    let (counted, counted_note) = if let (true, Some(u)) = (limits.is_empty(), counts) {
        (u.counted.as_str().into(), u.why.as_str().into())
    } else if limits.is_empty() {
        let note = u
            .map(|u| u.note.trim())
            .filter(|n| !n.is_empty())
            .unwrap_or("This agent doesn't show its limits to other apps yet.");
        ("Limits not shown".into(), note.into())
    } else {
        (SharedString::new(), SharedString::new())
    };
    let accounts: Vec<AgAccount> = if a.accounts_supported {
        std::iter::once(None)
            .chain(a.accounts.iter().map(|n| Some(n.as_str())))
            .map(|name| {
                let active = name == a.account.as_deref();
                let rec = find(name);
                AgAccount {
                    id: name.unwrap_or("").into(),
                    name: ag::account_label(name).into(),
                    detail: rec.and_then(|r| r.plan.as_deref()).unwrap_or("").into(),
                    active,
                    room: if active {
                        SharedString::new()
                    } else {
                        rec.map(ag::room_text).unwrap_or_default().into()
                    },
                }
            })
            .collect()
    } else {
        Vec::new()
    };
    AgBlock {
        id: a.id.as_str().into(),
        name: a.title.as_str().into(),
        plan: ag::plan_line(
            current.and_then(|c| c.plan.as_deref()),
            a.account.as_deref(),
            a.accounts_supported,
        )
        .into(),
        ink: a.default,
        limits: model(limits),
        counted,
        counted_note,
        accounts: model(accounts),
        multi: a.accounts_supported,
        auto_switch: u.is_some_and(|u| u.auto_switch),
    }
}

fn act_group(g: ag::ActGroup) -> ActGroup {
    ActGroup {
        title: g.title.into(),
        note: g.note.into(),
        rows: model(
            g.lines
                .into_iter()
                .map(|l| ActRow {
                    kind: l.kind.index(),
                    title: l.title.into(),
                    subtitle: l.subtitle.into(),
                    undo: l.undo.unwrap_or_default().into(),
                    open: l.open.unwrap_or_default().into(),
                })
                .collect(),
        ),
    }
}

fn fact_group(g: ag::FactGroup) -> FactGroup {
    FactGroup {
        title: g.title.into(),
        note: g.note.into(),
        facts: model(
            g.facts
                .into_iter()
                .map(|f| FactRow {
                    id: f.id.into(),
                    title: f.title.into(),
                    subtitle: f.subtitle.into(),
                    mark: f.mark.index(),
                    text: f.editable.into(),
                })
                .collect(),
        ),
    }
}

// ---------------------------------------------------------------- actions

fn args(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| (*s).to_owned()).collect()
}

fn wire(ui: &SettingsApp, ctx: &Ctx) {
    let d = ui.global::<AgentsData>();

    // Agents: accounts.
    {
        let c = ctx.clone();
        d.on_use_account(move |agent, account| {
            if let Some(a) = c
                .state
                .borrow_mut()
                .agents
                .iter_mut()
                .find(|a| a.id == agent.as_str())
            {
                a.account = (!account.is_empty()).then(|| account.to_string());
            }
            if let Some(ui) = c.ui.upgrade() {
                c.render_agents(&ui);
            }
            let how: Vec<&str> = if account.is_empty() {
                vec!["usual"]
            } else {
                vec!["use", account.as_str()]
            };
            let mut a = args(&["agent", "account", agent.as_str()]);
            a.extend(how.iter().map(|s| (*s).to_owned()));
            c.act(AGENTS_PAGE, None, false, a);
        });
    }
    {
        let c = ctx.clone();
        d.on_rename_account(move |agent, old, typed| {
            let Some(ui) = c.ui.upgrade() else { return };
            let d = ui.global::<AgentsData>();
            match ag::account_name(&typed) {
                Ok(new) if new == old.as_str() => d.set_editing("".into()),
                Ok(new) => c.act(
                    AGENTS_PAGE,
                    None,
                    true,
                    args(&[
                        "agent",
                        "account",
                        agent.as_str(),
                        "rename",
                        old.as_str(),
                        &new,
                    ]),
                ),
                Err(e) => d.set_agents_error(e.into()),
            }
        });
    }
    {
        let c = ctx.clone();
        d.on_remove_account(move |agent, account| {
            c.act(
                AGENTS_PAGE,
                None,
                false,
                args(&[
                    "agent",
                    "account",
                    agent.as_str(),
                    "remove",
                    account.as_str(),
                ]),
            );
        });
    }
    {
        let c = ctx.clone();
        d.on_add_account(move |agent, typed| {
            let Some(ui) = c.ui.upgrade() else { return };
            match ag::account_name(&typed) {
                Ok(name) => c.act(
                    AGENTS_PAGE,
                    None,
                    true,
                    args(&["agent", "account", agent.as_str(), "add", &name]),
                ),
                Err(e) => ui.global::<AgentsData>().set_agents_error(e.into()),
            }
        });
    }
    {
        let c = ctx.clone();
        d.on_auto_switch(move |agent, on| {
            if let Some(u) = c
                .state
                .borrow_mut()
                .usage
                .iter_mut()
                .find(|u| u.agent == agent.as_str())
            {
                u.auto_switch = on;
            }
            c.act(
                AGENTS_PAGE,
                None,
                false,
                args(&[
                    "agent",
                    "usage",
                    "auto",
                    agent.as_str(),
                    if on { "on" } else { "off" },
                ]),
            );
        });
    }

    // Agents: run sandboxed or as the user (ADR-0022).
    {
        let c = ctx.clone();
        d.on_sandboxed(move |agent, on| {
            if let Some(a) = c
                .state
                .borrow_mut()
                .agents
                .iter_mut()
                .find(|a| a.id == agent.as_str())
            {
                a.sandboxed = on;
            }
            c.act(
                AGENTS_PAGE,
                None,
                false,
                args(&[
                    "agent",
                    "sandbox",
                    agent.as_str(),
                    if on { "on" } else { "off" },
                ]),
            );
        });
    }

    // Agents: installed.
    for (remove, word) in [(false, "Updating"), (true, "Removing")] {
        let c = ctx.clone();
        let run = move |agent: SharedString| {
            c.state.borrow_mut().busy.insert(agent.to_string(), word);
            if let Some(ui) = c.ui.upgrade() {
                c.render_agents(&ui);
            }
            c.act(
                AGENTS_PAGE,
                Some(agent.to_string()),
                false,
                args(&[
                    "agent",
                    if remove { "remove" } else { "update" },
                    agent.as_str(),
                ]),
            );
        };
        if remove {
            d.on_remove_agent(run);
        } else {
            d.on_update_agent(run);
        }
    }
    // The agent picker, to install more (wx-shell's, as Super+A opens it).
    d.on_more_agents(|| {
        std::thread::spawn(|| {
            if let Err(e) = Command::new("wx-shell")
                .arg("pick-agent")
                .stdin(Stdio::null())
                .status()
            {
                eprintln!("wx-settings: wx-shell pick-agent: {e}");
            }
        });
    });

    // AI Models: on this device.
    {
        let c = ctx.clone();
        d.on_get_model(move |what| {
            if let Some(ui) = c.ui.upgrade() {
                ui.global::<AgentsData>().set_models_error("".into());
            }
            // The download runs on in `wx` if Settings closes.
            c.act(
                MODELS_PAGE,
                Some(MODELS.into()),
                false,
                args(&["model", "get", what.as_str()]),
            );
            c.watch_models();
        });
    }
    {
        let c = ctx.clone();
        d.on_show_latest(move || {
            if let Some(ui) = c.ui.upgrade() {
                let d = ui.global::<AgentsData>();
                d.set_models_error("".into());
                d.set_latest_shown(true);
            }
            let tx = c.tx.clone();
            std::thread::spawn(move || {
                let r = wx(&["model", "latest", "--json"]).and_then(|j| {
                    serde_json::from_str(&j)
                        .map_err(|_| "Hugging Face's list didn't make sense.".into())
                });
                let _ = tx.send(Msg::Latest(r));
            });
        });
    }
    {
        let c = ctx.clone();
        d.on_add_model(move |typed| {
            let Some(ui) = c.ui.upgrade() else { return };
            let d = ui.global::<AgentsData>();
            match ag::model_source(&typed, &home_dir()) {
                Ok(src) => {
                    d.set_models_error("".into());
                    d.set_editing("".into());
                    c.act(
                        MODELS_PAGE,
                        Some(MODELS.into()),
                        false,
                        args(&["model", "add", &src]),
                    );
                    c.watch_models();
                }
                Err(e) => d.set_models_error(e.into()),
            }
        });
    }

    {
        let c = ctx.clone();
        d.on_cancel_model(move |name| {
            if let Some(ui) = c.ui.upgrade() {
                ui.global::<AgentsData>().set_models_error("".into());
            }
            c.act(
                MODELS_PAGE,
                Some(MODELS.into()),
                false,
                args(&["model", "cancel", name.as_str()]),
            );
        });
    }
    {
        let c = ctx.clone();
        d.on_remove_model(move |name| {
            if let Some(ui) = c.ui.upgrade() {
                ui.global::<AgentsData>().set_models_error("".into());
            }
            c.act(
                MODELS_PAGE,
                Some(MODELS.into()),
                false,
                args(&["model", "remove", name.as_str()]),
            );
        });
    }

    // AI Models: cloud accounts.
    {
        let c = ctx.clone();
        d.on_remove_key(move |id| {
            if let Some(ui) = c.ui.upgrade() {
                ui.global::<AgentsData>().set_cloud_error("".into());
            }
            c.state.borrow_mut().clouds.remove(id.as_str());
            c.act(
                MODELS_PAGE,
                Some(CLOUD.into()),
                false,
                args(&["model", "key", id.as_str(), "--remove"]),
            );
        });
    }
    {
        let c = ctx.clone();
        d.on_save_key(move |id, key| {
            let Some(ui) = c.ui.upgrade() else { return };
            let d = ui.global::<AgentsData>();
            let key = key.trim().to_owned();
            if key.len() < 8 || key.len() > 512 || !key.bytes().all(|b| b.is_ascii_graphic()) {
                d.set_cloud_error(
                    "That doesn't look like a key. Copy it again and paste it here.".into(),
                );
                return;
            }
            d.set_cloud_error("".into());
            // Its models are read again with the new key.
            c.state.borrow_mut().clouds.remove(id.as_str());
            let tx = c.tx.clone();
            let id = id.to_string();
            std::thread::spawn(move || {
                let error = wx_input(&["model", "key", id.as_str()], &key).err();
                let _ = tx.send(Msg::Done {
                    page: MODELS_PAGE,
                    busy: Some(CLOUD.into()),
                    close: true,
                    error,
                });
            });
        });
    }

    // Agents: models for each job.
    {
        let c = ctx.clone();
        d.on_offline_toggled(move |on| {
            if let Some(ui) = c.ui.upgrade() {
                ui.global::<AgentsData>().set_jobs_error("".into());
            }
            c.act(
                AGENTS_PAGE,
                Some(JOBS.into()),
                false,
                args(&["model", "offline", if on { "on" } else { "off" }]),
            );
        });
    }

    // Agents: crash help.
    {
        let c = ctx.clone();
        d.on_crash_toggled(move |on| {
            if let Some(cr) = c.state.borrow_mut().crash.as_mut() {
                cr.enabled = on;
            }
            c.act(
                AGENTS_PAGE,
                None,
                false,
                args(&["crash", if on { "on" } else { "off" }]),
            );
        });
    }
    {
        let c = ctx.clone();
        d.on_unmute(move |name| {
            if let Some(cr) = c.state.borrow_mut().crash.as_mut() {
                cr.muted.retain(|m| m != name.as_str());
            }
            if let Some(ui) = c.ui.upgrade() {
                c.render_agents(&ui);
            }
            c.act(
                AGENTS_PAGE,
                None,
                false,
                args(&["crash", "unmute", name.as_str()]),
            );
        });
    }

    // Activity.
    {
        let c = ctx.clone();
        d.on_undo(move |id| {
            let Some(ui) = c.ui.upgrade() else { return };
            let d = ui.global::<AgentsData>();
            d.set_activity_error("".into());
            d.set_undoing(id.clone());
            // A file's undo says what it kept, which takes the undo back.
            let file = id.starts_with("f-");
            let mut a = args(&["undo", id.as_str()]);
            if file {
                a.push("--json".into());
            }
            c.act_toast(ACTIVITY_PAGE, a, move |out| {
                if file {
                    ag::undo_toast(out)
                } else {
                    (ag::first_line(out), None)
                }
            });
        });
    }
    {
        let c = ctx.clone();
        d.on_open_session(move |name| {
            let tx = c.tx.clone();
            std::thread::spawn(move || {
                let error = wx(&["session", "show", name.as_str()]).err();
                let _ = tx.send(Msg::Done {
                    page: ACTIVITY_PAGE,
                    busy: None,
                    close: false,
                    error,
                });
            });
        });
    }
    {
        let c = ctx.clone();
        d.on_toast_acted(move || {
            let Some((page, a)) = c.state.borrow_mut().toast_undo.take() else {
                return;
            };
            c.act(page, None, false, a);
        });
    }

    // Context.
    {
        let c = ctx.clone();
        d.on_correct(move |id, typed| match ag::fact_json(&typed) {
            Some(json) => c.act(
                CONTEXT_PAGE,
                None,
                true,
                args(&["context", "edit", id.as_str(), &json]),
            ),
            None => {
                if let Some(ui) = c.ui.upgrade() {
                    ui.global::<AgentsData>()
                        .set_context_error("Type what it should say, or delete it.".into());
                }
            }
        });
    }
    {
        let c = ctx.clone();
        d.on_delete_fact(move |id| {
            if let Some(ui) = c.ui.upgrade() {
                ui.global::<AgentsData>().set_context_error("".into());
            }
            let title = c
                .state
                .borrow()
                .fact_titles
                .get(id.as_str())
                .cloned()
                .unwrap_or_default();
            let id = id.to_string();
            c.act_toast(
                CONTEXT_PAGE,
                args(&["context", "rm", id.as_str()]),
                move |_| {
                    (
                        ag::deleted_toast(&title),
                        Some(args(&["context", "restore", id.as_str()])),
                    )
                },
            );
        });
    }
    {
        let c = ctx.clone();
        d.on_add_fact(move |typed| match ag::fact_json(&typed) {
            Some(json) => c.act(
                CONTEXT_PAGE,
                None,
                true,
                args(&["context", "add", "notes", &json]),
            ),
            None => {
                if let Some(ui) = c.ui.upgrade() {
                    ui.global::<AgentsData>().set_fact_editing("".into());
                }
            }
        });
    }
    {
        let c = ctx.clone();
        d.on_wall(move |reader, source| {
            c.act(
                CONTEXT_PAGE,
                None,
                false,
                args(&["context", "wall", reader.as_str(), source.as_str()]),
            );
        });
    }

    // The drop-downs.
    {
        let c = ctx.clone();
        d.on_pick_open(move |what| {
            let Some(ui) = c.ui.upgrade() else { return };
            let s = c.state.borrow();
            let items: Vec<MenuItem> = match what.as_str() {
                "default" => s
                    .agents
                    .iter()
                    .map(|a| radio(format!("default:{}", a.id), &a.title, a.default))
                    .collect(),
                w if w.starts_with("job:") => {
                    let job = &w["job:".len()..];
                    job_items(&s, job)
                }
                "folder" => {
                    let home = home_dir();
                    ag::folder_choices(std::path::Path::new(&home), &s.folder)
                        .into_iter()
                        .map(|p| {
                            let label = ag::shown_folder(&p, &home);
                            radio(format!("folder:{p}"), &label, p == s.folder)
                        })
                        .collect()
                }
                "act-agent" => std::iter::once(radio(
                    "act-agent:".into(),
                    "All agents",
                    s.act_agent.is_none(),
                ))
                .chain(s.agents.iter().filter(|a| a.installed).map(|a| {
                    radio(
                        format!("act-agent:{}", a.id),
                        &a.title,
                        s.act_agent.as_deref() == Some(a.id.as_str()),
                    )
                }))
                .collect(),
                "act-day" => vec![
                    radio("act-day:0".into(), "Today", !s.act_yesterday),
                    radio("act-day:1".into(), "Yesterday", s.act_yesterday),
                ],
                w => match w.strip_prefix("unwall:") {
                    Some(reader) => s
                        .walls
                        .iter()
                        .filter(|(r, _)| r == reader)
                        .map(|(_, src)| MenuItem {
                            kind: MenuKind::Action,
                            id: format!("unwall:{reader}:{src}").into(),
                            label: ag::title_of(&s.agents, src).into(),
                            ..Default::default()
                        })
                        .collect(),
                    None => Vec::new(),
                },
            };
            ui.global::<AgentsData>().set_pick_items(model(items));
        });
    }
    {
        let c = ctx.clone();
        d.on_picked(move |id| {
            let Some((kind, rest)) = id.split_once(':') else {
                return;
            };
            match kind {
                "default" => {
                    for a in c.state.borrow_mut().agents.iter_mut() {
                        a.default = a.id == rest;
                    }
                    if let Some(ui) = c.ui.upgrade() {
                        c.render_agents(&ui);
                    }
                    c.act(AGENTS_PAGE, None, false, args(&["agent", "default", rest]));
                }
                "folder" => {
                    let path = rest.to_owned();
                    if let Err(e) = std::fs::create_dir_all(&path) {
                        if let Some(ui) = c.ui.upgrade() {
                            ui.global::<AgentsData>()
                                .set_agents_error(format!("Couldn't make {path} ({e}).").into());
                        }
                        return;
                    }
                    c.state.borrow_mut().folder = path.clone();
                    if let Some(ui) = c.ui.upgrade() {
                        c.render_agents(&ui);
                    }
                    c.act(
                        AGENTS_PAGE,
                        None,
                        false,
                        args(&["agent", "folder", path.as_str()]),
                    );
                }
                "job" => {
                    if let Some((job, choice)) = rest.split_once(':') {
                        if let Some(ui) = c.ui.upgrade() {
                            ui.global::<AgentsData>().set_jobs_error("".into());
                        }
                        c.act(
                            AGENTS_PAGE,
                            Some(JOBS.into()),
                            false,
                            args(&["model", "job", job, choice]),
                        );
                    }
                }
                "page" if rest == "models" => {
                    if let Some(ui) = c.ui.upgrade() {
                        ui.set_page(MODELS_PAGE);
                        ui.invoke_page_opened(MODELS_PAGE);
                    }
                }
                "act-agent" => {
                    c.state.borrow_mut().act_agent = (!rest.is_empty()).then(|| rest.to_owned());
                    c.load(ACTIVITY_PAGE);
                }
                "act-day" => {
                    c.state.borrow_mut().act_yesterday = rest == "1";
                    c.load(ACTIVITY_PAGE);
                }
                "unwall" => {
                    if let Some((reader, source)) = rest.split_once(':') {
                        c.act(
                            CONTEXT_PAGE,
                            None,
                            false,
                            args(&["context", "unwall", reader, source]),
                        );
                    }
                }
                _ => {}
            }
        });
    }
}
