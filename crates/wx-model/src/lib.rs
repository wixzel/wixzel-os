//! Wixzel OS AI model service (architecture §4.8, ADR-0010). One Rust
//! service for every model agents use: `llama.cpp` locally, cloud models with
//! the user's own key. Each agent task reaches it through its own socket,
//! which is how the service knows who is asking. Design notes:
//! docs/milestones/m2-model-service.md.

pub mod api;
pub mod cloud;
pub mod config;
pub mod engine;
pub mod http;
pub mod scan;

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

use capd::rpc;
use serde_json::{Value, json};

use crate::api::{Api, Call};
use crate::config::{Config, Route};

/// TypeSafe's decision model on OpenRouter (ADR-0023).
pub const JEV: &str = "typesafe/jev-1.14";
/// Its price, for when an answer gives no cost: input only, output is free.
const JEV_USD_PER_MTOK_IN: f64 = 0.042;
use crate::engine::Engine;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Where the service listens unless told otherwise.
pub fn default_socket() -> PathBuf {
    if let Some(path) = std::env::var_os("WX_MODEL_SOCKET") {
        return PathBuf::from(path);
    }
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(format!("/run/user/{}", rustix::process::getuid().as_raw()))
        });
    runtime.join("wixzel").join("models.sock")
}

/// A refused request: its HTTP status, a short kind and what to tell the agent.
#[derive(Debug, Clone, PartialEq)]
pub struct Refusal {
    pub status: u16,
    pub kind: &'static str,
    pub message: String,
}

impl Refusal {
    fn new(status: u16, kind: &'static str, message: impl Into<String>) -> Refusal {
        Refusal {
            status,
            kind,
            message: message.into(),
        }
    }
}

/// Where a request goes.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    Local(String),
    /// Backend and model.
    Cloud(String, String),
}

/// Picks the target for `agent` asking for `model`, by the agent's policy.
pub fn route(config: &Config, agent: &str, model: &str) -> Result<Target, Refusal> {
    // Nothing to think with yet: setup's download or cloud key didn't finish,
    // or was skipped. Say where to fix it, not which file.
    if config.models.is_empty() && config.backends.is_empty() {
        return Err(Refusal::new(
            503,
            "no_model",
            "No AI model is set up yet. Add a cloud account or get a model in \
             Settings > AI Models.",
        ));
    }
    let Some(policy) = config.agents.get(agent) else {
        return Err(Refusal::new(
            403,
            "no_model_access",
            format!(
                "Blocked by Wixzel OS: {agent} has no model access. Ask the user to grant it \
                 in ~/.config/wixzel/models.json."
            ),
        ));
    };
    let model = model.strip_suffix(":latest").unwrap_or(model);
    // The agent's own default: a local model, or a cloud one it may use.
    let model = match &policy.model {
        Some(own)
            if (model == "default" || model == "auto")
                && (config.models.contains_key(own) || policy.route != Route::Local) =>
        {
            own.as_str()
        }
        _ => model,
    };
    let local_refused = || {
        Refusal::new(
            403,
            "no_model_access",
            format!("Blocked by Wixzel OS: {agent} may not use local models."),
        )
    };
    if model == "default" || model == "auto" {
        let Some(d) = &config.default else {
            return Err(Refusal::new(
                404,
                "model_not_found",
                "no default model is set",
            ));
        };
        return if policy.local {
            Ok(Target::Local(d.clone()))
        } else {
            Err(local_refused())
        };
    }
    if config.models.contains_key(model) {
        return if policy.local {
            Ok(Target::Local(model.to_owned()))
        } else {
            Err(local_refused())
        };
    }
    if let Some((name, _)) = config
        .backends
        .iter()
        .find(|(_, b)| b.models.iter().any(|m| m == model))
    {
        if policy.route == Route::Local {
            return Err(Refusal::new(
                403,
                "local_only",
                format!("Blocked by Wixzel OS: {agent} is set to use local models only."),
            ));
        }
        if !policy.cloud.contains(name) {
            return Err(Refusal::new(
                403,
                "no_model_access",
                format!("Blocked by Wixzel OS: {agent} may not use {name}."),
            ));
        }
        return Ok(Target::Cloud(name.clone(), model.to_owned()));
    }
    Err(Refusal::new(
        404,
        "model_not_found",
        format!("model {model} not found"),
    ))
}

/// Where an agent's decision request goes (ADR-0023): `decide` in the
/// config when the agent may use its backend; otherwise Jev, when the model
/// the agent asked about is routed to OpenRouter anyway, so the request goes
/// nowhere it wasn't already going. Backend, model and URL.
pub fn decision_target(
    config: &Config,
    agent: &str,
    model: &str,
) -> Result<(String, String, String), Refusal> {
    let none = || Refusal::new(404, "no_decision_model", "no decision model is set up");
    let Some(policy) = config.agents.get(agent) else {
        return Err(none());
    };
    let decisions = |base: &str| {
        let b = base.trim_end_matches('/');
        format!("{}/alpha/decisions", b.strip_suffix("/v1").unwrap_or(b))
    };
    if let Some(d) = &config.decide {
        let b = &config.backends[&d.backend];
        let local = ["http://127.0.0.1", "http://localhost"]
            .iter()
            .any(|p| b.url.starts_with(p));
        if policy.cloud.contains(&d.backend) && (local || policy.route != Route::Local) {
            let url = d.url.clone().unwrap_or_else(|| decisions(&b.url));
            return Ok((d.backend.clone(), d.model.clone(), url));
        }
        return Err(none());
    }
    match route(config, agent, model) {
        Ok(Target::Cloud(name, _))
            if config.backends[&name]
                .url
                .starts_with("https://openrouter.ai/") =>
        {
            let url = decisions(&config.backends[&name].url);
            Ok((name, JEV.to_owned(), url))
        }
        _ => Err(none()),
    }
}

/// One task's counts and limits.
#[derive(Debug, Clone, Default)]
pub struct Usage {
    pub agent: String,
    pub requests: u64,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub spend_microusd: u64,
    pub refused: u64,
    pub limit_tokens: Option<u64>,
    pub limit_spend_microusd: Option<u64>,
}

impl Usage {
    fn tokens(&self) -> u64 {
        self.prompt_tokens + self.completion_tokens
    }

    /// Refuses a request once a limit is reached; otherwise the tokens left.
    pub fn check(&self) -> Result<Option<u64>, Refusal> {
        if let Some(l) = self.limit_tokens
            && self.tokens() >= l
        {
            return Err(Refusal::new(
                429,
                "token_limit",
                format!("Stopped by Wixzel OS: this task has used its {l} tokens."),
            ));
        }
        if let Some(l) = self.limit_spend_microusd
            && self.spend_microusd >= l
        {
            return Err(Refusal::new(
                429,
                "spend_limit",
                format!(
                    "Stopped by Wixzel OS: this task has spent its ${:.2} limit on cloud models.",
                    l as f64 / 1e6
                ),
            ));
        }
        Ok(self.limit_tokens.map(|l| l - self.tokens()))
    }

    fn json(&self, task: &str) -> Value {
        json!({
            "task": task,
            "agent": self.agent,
            "requests": self.requests,
            "prompt_tokens": self.prompt_tokens,
            "completion_tokens": self.completion_tokens,
            "spend_microusd": self.spend_microusd,
            "refused": self.refused,
            "limits": {
                "tokens": self.limit_tokens,
                "spend_microusd": self.limit_spend_microusd,
            },
        })
    }
}

fn usd_to_micro(usd: f64) -> u64 {
    (usd.max(0.0) * 1e6).round() as u64
}

/// A task name that's safe in a path.
fn valid_task(task: &str) -> bool {
    !task.is_empty()
        && task.len() <= 64
        && task
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// The policy part of the service: `models.json` and the cloud keys, read
/// again whenever either changes (m4-pi-issues.md R2.26).
struct Live {
    config: Config,
    keys: BTreeMap<String, String>,
}

/// When `models.json` and the keys folder last changed, to notice an edit.
type Stamp = (Option<(SystemTime, u64)>, Option<SystemTime>);

fn stamp(file: &Path, keys: Option<&Path>) -> Stamp {
    let m = std::fs::metadata(file).ok();
    (
        m.and_then(|m| Some((m.modified().ok()?, m.len()))),
        keys.and_then(|k| std::fs::metadata(k).ok()?.modified().ok()),
    )
}

pub struct Service {
    live: Mutex<Arc<Live>>,
    /// `models.json`, when the service was started from one (or from where
    /// one would be), and when it last changed.
    source: Option<(PathBuf, Mutex<Stamp>)>,
    engine: Mutex<Engine>,
    usage: Mutex<BTreeMap<String, Usage>>,
    log: Option<Mutex<File>>,
    tasks_dir: PathBuf,
    open: Mutex<BTreeMap<String, Arc<UnixListener>>>,
    /// `capd`'s main socket, told each task's totals.
    capd: PathBuf,
}

impl Service {
    /// `state` is a folder only the user can enter: task sockets and the
    /// engine's socket go in it.
    pub fn new(config: Config, state: &Path) -> std::io::Result<Arc<Service>> {
        Service::start(config, state, None)
    }

    /// Like [`Service::new`], reading `file` again whenever it (or the keys
    /// folder) changes, so a model added or a job chosen in Settings is used
    /// at once, without a restart. A file that doesn't parse keeps the last
    /// good one.
    pub fn watching(config: Config, state: &Path, file: &Path) -> std::io::Result<Arc<Service>> {
        Service::start(config, state, Some(file.to_owned()))
    }

    fn start(config: Config, state: &Path, file: Option<PathBuf>) -> std::io::Result<Arc<Service>> {
        let tasks_dir = state.join("models");
        let engine_dir = state.join("model-engine");
        for d in [&tasks_dir, &engine_dir] {
            std::fs::create_dir_all(d)?;
            std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700))?;
        }
        let log = match &config.log {
            Some(p) => Some(Mutex::new(
                OpenOptions::new().create(true).append(true).open(p)?,
            )),
            None => None,
        };
        let engine = Engine::new(
            config.engine(),
            engine_dir,
            config.threads,
            config.sandbox_engine,
        );
        let capd = config
            .capd
            .clone()
            .unwrap_or_else(capd::client::default_socket);
        let source = file.map(|f| {
            let now = stamp(&f, config.keys_dir().as_deref());
            (f, Mutex::new(now))
        });
        let service = Arc::new(Service {
            live: Mutex::new(Arc::new(Live {
                keys: config.read_keys(),
                config,
            })),
            source,
            engine: Mutex::new(engine),
            usage: Mutex::new(BTreeMap::new()),
            log,
            tasks_dir,
            open: Mutex::new(BTreeMap::new()),
            capd,
        });
        let watcher = Arc::downgrade(&service);
        std::thread::spawn(move || {
            while let Some(s) = watcher.upgrade() {
                s.unload_if_idle();
                drop(s);
                std::thread::sleep(Duration::from_millis(250));
            }
        });
        Ok(service)
    }

    /// The policy now: `models.json` read again first if it changed. Only
    /// the policy is: the engine, its sandbox, the log and capd's socket stay
    /// as the service started.
    fn live(&self) -> Arc<Live> {
        if let Some((file, last)) = &self.source {
            let keys = lock(&self.live).config.keys_dir();
            let now = stamp(file, keys.as_deref());
            let mut last = lock(last);
            if now != *last {
                *last = now;
                let read = if now.0.is_some() {
                    Config::load(file)
                } else {
                    Config::parse("{}")
                };
                match read {
                    Ok(mut c) => {
                        let old = lock(&self.live).config.clone();
                        // Kept from the start: they aren't policy.
                        c.engine = old.engine;
                        c.threads = old.threads;
                        c.sandbox_engine = old.sandbox_engine;
                        c.log = old.log;
                        c.capd = old.capd;
                        c.keys = old.keys;
                        c.idle_seconds = old.idle_seconds;
                        c.min_available_mb = old.min_available_mb;
                        let keys = c.read_keys();
                        *lock(&self.live) = Arc::new(Live { config: c, keys });
                        self.record(json!({ "event": "config", "decision": "reloaded" }));
                    }
                    Err(e) => self.record(json!({ "event": "config", "decision": "kept",
                        "message": e })),
                }
            }
        }
        Arc::clone(&lock(&self.live))
    }

    /// Stops the engine when nothing is in flight and it's been idle long
    /// enough, or memory is short.
    fn unload_if_idle(&self) {
        let mut e = lock(&self.engine);
        let Some((model, _)) = e.loaded() else { return };
        if e.in_flight > 0 {
            return;
        }
        let live = Arc::clone(&lock(&self.live));
        let idle = e.last_used.elapsed() >= Duration::from_secs(live.config.idle_seconds);
        let low = engine::mem_available_mb().is_some_and(|mb| mb < live.config.min_available_mb);
        if idle || low {
            e.stop();
            // Logged before anyone can see it unloaded.
            let why = if idle { "idle" } else { "memory pressure" };
            self.record(json!({ "event": "model.unload", "model": model, "reason": why }));
        }
    }

    /// Tells `capd` the task's totals so far (`task.charge`), which stops
    /// the task past its token or spend limit. Returns why the task is
    /// stopped, when it is (for any guardrail), and then refuses it here
    /// too. A task `capd` doesn't know, or no `capd`, changes nothing: the
    /// service's own limits still apply.
    fn charge(&self, task: &str) -> Option<String> {
        let (tokens, spend) = {
            let usage = lock(&self.usage);
            let u = usage.get(task)?;
            (u.tokens(), u.spend_microusd)
        };
        let mut c = capd::client::Client::connect(&self.capd).ok()?;
        let status = c
            .request(
                "task.charge",
                json!({ "task": task, "tokens": tokens, "spend_microusd": spend }),
                &[],
            )
            .ok()?;
        if status["state"] != "stopped" {
            return None;
        }
        if let Some(u) = lock(&self.usage).get_mut(task) {
            u.limit_tokens = Some(0);
        }
        Some(status["reason"].as_str().unwrap_or("its limit").to_owned())
    }

    fn record(&self, mut entry: Value) {
        let Some(log) = &self.log else { return };
        entry["time"] = api::unix_now().into();
        let mut line = entry.to_string();
        line.push('\n');
        let _ = lock(log).write_all(line.as_bytes());
    }

    // --- the control socket -------------------------------------------------

    /// Serves the control socket until the listener fails.
    pub fn serve(self: &Arc<Self>, listener: OwnedFd) {
        while let Ok(conn) = wx_ipc::accept(&listener) {
            let s = Arc::clone(self);
            std::thread::spawn(move || s.control(conn));
        }
    }

    fn control(self: &Arc<Self>, conn: OwnedFd) {
        let mut opened = Vec::new();
        while let Ok(Some(msg)) = wx_ipc::recv(&conn) {
            let reply = match rpc::Request::parse(&msg.bytes) {
                Err((id, e)) => rpc::error_reply(&id, e),
                Ok(req) => match self.control_call(&req.method, &req.params, &mut opened) {
                    Ok(v) => rpc::result_reply(&req.id, v),
                    Err(e) => rpc::error_reply(&req.id, e),
                },
            };
            if wx_ipc::send(&conn, reply.as_bytes(), &[]).is_err() {
                break;
            }
        }
        for task in opened {
            self.close_task(&task);
        }
    }

    fn control_call(
        self: &Arc<Self>,
        method: &str,
        p: &Value,
        opened: &mut Vec<String>,
    ) -> Result<Value, rpc::Error> {
        let task = p.get("task").and_then(Value::as_str).unwrap_or("");
        match method {
            "model.open" => {
                let agent = p.get("agent").and_then(Value::as_str).unwrap_or("");
                if !capd::identity::valid_agent_name(agent) || !valid_task(task) {
                    return Err(rpc::Error::new(
                        rpc::INVALID_PARAMS,
                        "model.open needs a valid agent and task",
                    ));
                }
                let socket = self.open_task(agent, task, &p["limits"])?;
                opened.push(task.to_owned());
                Ok(json!({ "socket": socket.display().to_string() }))
            }
            "model.limit" => {
                let mut usage = lock(&self.usage);
                let u = usage
                    .get_mut(task)
                    .ok_or_else(|| rpc::Error::new(rpc::INVALID_PARAMS, "no such task"))?;
                if let Some(t) = p.get("tokens").and_then(Value::as_u64) {
                    u.limit_tokens = Some(t);
                }
                if let Some(s) = p.get("spend_usd").and_then(Value::as_f64) {
                    u.limit_spend_microusd = Some(usd_to_micro(s));
                }
                Ok(u.json(task))
            }
            "model.usage" => {
                let usage = lock(&self.usage);
                let tasks: Vec<Value> = usage
                    .iter()
                    .filter(|(t, _)| task.is_empty() || t.as_str() == task)
                    .map(|(t, u)| u.json(t))
                    .collect();
                Ok(json!({ "tasks": tasks }))
            }
            "model.status" => {
                let mut e = lock(&self.engine);
                let loaded = e.loaded();
                let idle = e.last_used.elapsed().as_secs();
                drop(e);
                Ok(json!({
                    "loaded": loaded.is_some(),
                    "model": loaded.as_ref().map(|l| l.0.clone()),
                    "engine_pid": loaded.as_ref().map(|l| l.1),
                    "engine_rss_kb": loaded.as_ref().map(|l| engine::tree_rss_kb(l.1)),
                    "service_rss_kb": engine::rss_kb(std::process::id()),
                    "idle_seconds": idle,
                }))
            }
            "model.unload" => {
                lock(&self.engine).stop();
                Ok(json!({ "loaded": false }))
            }
            other => Err(rpc::Error::new(
                rpc::METHOD_NOT_FOUND,
                format!("no method {other}"),
            )),
        }
    }

    /// Creates the task's socket and starts serving it.
    fn open_task(
        self: &Arc<Self>,
        agent: &str,
        task: &str,
        limits: &Value,
    ) -> Result<PathBuf, rpc::Error> {
        let internal = |e: std::io::Error| rpc::Error::new(rpc::INTERNAL, e.to_string());
        let mut open = lock(&self.open);
        if open.contains_key(task) {
            return Err(rpc::Error::new(
                rpc::INVALID_PARAMS,
                "that task is already open",
            ));
        }
        let path = self.tasks_dir.join(format!("{task}.sock"));
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).map_err(internal)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
            .map_err(internal)?;
        let listener = Arc::new(listener);
        open.insert(task.to_owned(), Arc::clone(&listener));
        drop(open);

        let live = self.live();
        let policy = live.config.agents.get(agent);
        let tokens = limits
            .get("tokens")
            .and_then(Value::as_u64)
            .or(policy.and_then(|p| p.tokens_per_task));
        let spend = limits
            .get("spend_usd")
            .and_then(Value::as_f64)
            .or(policy.and_then(|p| p.spend_per_task_usd))
            .map(usd_to_micro);
        lock(&self.usage).insert(
            task.to_owned(),
            Usage {
                agent: agent.to_owned(),
                limit_tokens: tokens,
                limit_spend_microusd: spend,
                ..Usage::default()
            },
        );
        let s = Arc::clone(self);
        let (agent, task) = (agent.to_owned(), task.to_owned());
        std::thread::spawn(move || {
            // Ends when the task closes: shutting the listener down wakes accept.
            for conn in listener.incoming() {
                let Ok(conn) = conn else { break };
                let s = Arc::clone(&s);
                let (agent, task) = (agent.clone(), task.clone());
                std::thread::spawn(move || s.serve_http(conn, &agent, &task));
            }
        });
        Ok(path)
    }

    fn close_task(&self, task: &str) {
        if let Some(l) = lock(&self.open).remove(task) {
            let _ = rustix::net::shutdown(l.as_fd(), rustix::net::Shutdown::Both);
        }
        let _ = std::fs::remove_file(self.tasks_dir.join(format!("{task}.sock")));
        if let Some(u) = lock(&self.usage).get(task) {
            self.record(json!({ "event": "model.task_end", "usage": u.json(task) }));
        }
    }

    // --- the agents' HTTP APIs ----------------------------------------------

    fn serve_http(&self, mut conn: UnixStream, agent: &str, task: &str) {
        let _ = conn.set_read_timeout(Some(Duration::from_secs(60)));
        // The kernel's word on who connected, for the log; the socket itself
        // says which agent and task this is (ADR-0011).
        let pid = wx_ipc::peer(&conn).map_or(0, |p| p.pid);
        let req = match http::read_request(&conn) {
            Ok(r) => r,
            Err(http::Bad(status, why)) => {
                let _ = http::respond(
                    &mut conn,
                    status,
                    "application/json",
                    &[],
                    &api::error_body(None, "bad_request", why),
                );
                return;
            }
        };
        let (status, ct, headers, body) = self.handle(&req, agent, task, pid);
        let headers: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let _ = http::respond(&mut conn, status, ct, &headers, &body);
    }

    /// Answers one request from `agent`'s task: status, content type, extra
    /// headers and body.
    pub fn handle(
        &self,
        req: &http::Request,
        agent: &str,
        task: &str,
        pid: i32,
    ) -> (u16, &'static str, Vec<(&'static str, String)>, Vec<u8>) {
        let json_ok = |v: Value| (200, "application/json", vec![], v.to_string().into_bytes());
        let api = match (req.method.as_str(), req.path.as_str()) {
            ("GET" | "HEAD", "/") => {
                return (200, "text/plain", vec![], b"Ollama is running".to_vec());
            }
            ("GET", "/api/version") => return json_ok(json!({ "version": VERSION })),
            ("GET", "/api/tags") => {
                let models: Vec<Value> = self
                    .visible_models(agent)
                    .into_iter()
                    .map(|m| json!({ "name": m, "model": m, "details": {} }))
                    .collect();
                return json_ok(json!({ "models": models }));
            }
            ("GET", "/v1/models") => {
                let data: Vec<Value> = self
                    .visible_models(agent)
                    .into_iter()
                    .map(|m| json!({ "id": m, "object": "model", "owned_by": "wixzel" }))
                    .collect();
                return json_ok(json!({ "object": "list", "data": data }));
            }
            ("POST", "/api/show") => {
                return json_ok(json!({ "modelfile": "", "parameters": "", "details": {} }));
            }
            ("POST", "/v1/decisions") => {
                return match self.decision(&req.body, agent, task, pid) {
                    Ok(v) => json_ok(v),
                    Err(r) => {
                        if let Some(u) = lock(&self.usage).get_mut(task) {
                            u.refused += 1;
                        }
                        self.record(json!({ "event": "decision", "agent": agent, "task": task,
                            "pid": pid, "decision": "refused", "reason": r.kind,
                            "message": r.message }));
                        (
                            r.status,
                            "application/json",
                            vec![],
                            api::error_body(None, r.kind, &r.message),
                        )
                    }
                };
            }
            ("POST", "/v1/chat/completions") => Api::OpenAiChat,
            ("POST", "/v1/completions") => Api::OpenAiCompletion,
            ("POST", "/api/chat") => Api::OllamaChat,
            ("POST", "/api/generate") => Api::OllamaGenerate,
            _ => {
                return (
                    404,
                    "application/json",
                    vec![],
                    api::error_body(None, "not_found", "no such endpoint"),
                );
            }
        };
        let refuse = |r: Refusal| {
            (
                r.status,
                "application/json",
                vec![],
                api::error_body(Some(api), r.kind, &r.message),
            )
        };
        let mut call = match Call::parse(api, &req.body) {
            Ok(c) => c,
            Err(e) => return refuse(Refusal::new(400, "bad_request", e)),
        };
        match self.complete(&mut call, agent, task, pid) {
            Ok((model, reply, routed)) => {
                let (ct, body) = api::reply(&call, &model, &reply);
                let mut headers = vec![];
                if routed {
                    headers.push(("x-wixzel-routed", "local".to_owned()));
                }
                (200, ct, headers, body)
            }
            Err(r) => {
                if let Some(u) = lock(&self.usage).get_mut(task) {
                    u.refused += 1;
                }
                self.record(json!({ "event": "model", "agent": agent, "task": task,
                    "pid": pid, "model": call.model, "decision": "refused",
                    "reason": r.kind, "message": r.message }));
                refuse(r)
            }
        }
    }

    fn visible_models(&self, agent: &str) -> Vec<String> {
        let live = self.live();
        let Some(p) = live.config.agents.get(agent) else {
            return vec![];
        };
        let mut out = Vec::new();
        if p.local {
            out.extend(live.config.models.keys().cloned());
        }
        if p.route != Route::Local {
            for b in &p.cloud {
                if let Some(b) = live.config.backends.get(b) {
                    out.extend(b.models.iter().cloned());
                }
            }
        }
        out
    }

    /// Routes, checks and runs one completion. Returns the model that
    /// answered, the OpenAI-shaped reply, and whether it was rerouted to the
    /// local model.
    fn complete(
        &self,
        call: &mut Call,
        agent: &str,
        task: &str,
        pid: i32,
    ) -> Result<(String, Value, bool), Refusal> {
        let live = self.live();
        let target = route(&live.config, agent, &call.model)?;
        if let Some(reason) = self.charge(task) {
            return Err(Refusal::new(
                429,
                "task_stopped",
                format!("Stopped by Wixzel OS: this task was stopped ({reason})."),
            ));
        }
        let left = lock(&self.usage)
            .get(task)
            .map(Usage::check)
            .unwrap_or(Ok(None))?;
        if let Some(left) = left {
            call.cap_tokens(left);
        }
        let (backend, model, reply, routed) = match target {
            Target::Local(name) => {
                let reply = self.local(&name, call)?;
                ("local".to_owned(), name, reply, false)
            }
            Target::Cloud(backend, model) => {
                let b = &live.config.backends[&backend];
                let body = call.body_for(&model);
                let known: Vec<&str> = live.keys.values().map(String::as_str).collect();
                let found = scan::scan(&body, &known);
                if !found.is_empty() {
                    return Err(Refusal::new(
                        403,
                        "secret_blocked",
                        format!(
                            "Blocked by Wixzel OS: this request to {backend} contains {}. \
                             Nothing was sent. Remove it, or use a local model.",
                            found.join(", ")
                        ),
                    ));
                }
                match cloud::complete(
                    b,
                    live.keys.get(&backend).map(String::as_str),
                    call.chat,
                    &body,
                ) {
                    Ok(reply) => (backend, model, reply, false),
                    Err(cloud::Failure::Unreachable(why)) => {
                        // Offline → local, when the agent may use it.
                        let fallback = live
                            .config
                            .default
                            .clone()
                            .filter(|_| live.config.agents.get(agent).is_some_and(|p| p.local));
                        let Some(name) = fallback else {
                            return Err(Refusal::new(
                                502,
                                "backend_unreachable",
                                format!("{backend} can't be reached: {why}"),
                            ));
                        };
                        let reply = self.local(&name, call)?;
                        ("local".to_owned(), name, reply, true)
                    }
                    Err(cloud::Failure::Refused(status, why)) => {
                        return Err(Refusal::new(
                            if status == 429 { 429 } else { 502 },
                            "backend_error",
                            format!("{backend} answered {status}: {why}"),
                        ));
                    }
                }
            }
        };
        let (prompt, completion) = api::usage(&reply);
        let spend = if backend == "local" {
            0
        } else {
            let b = &live.config.backends[&backend];
            (prompt as f64 * b.usd_per_mtok_in + completion as f64 * b.usd_per_mtok_out).round()
                as u64
        };
        if let Some(u) = lock(&self.usage).get_mut(task) {
            u.requests += 1;
            u.prompt_tokens += prompt;
            u.completion_tokens += completion;
            u.spend_microusd += spend;
        }
        self.charge(task);
        self.record(
            json!({ "event": "model", "agent": agent, "task": task, "pid": pid,
            "backend": backend, "model": model, "prompt_tokens": prompt,
            "completion_tokens": completion, "spend_microusd": spend,
            "decision": "allowed", "routed_local": routed }),
        );
        Ok((model, reply, routed))
    }

    /// Sends one decision request (Jev's shape: model, state, questions) to
    /// the agent's decision model, with the same checks as a completion: the
    /// task's limits, the secret scan, its spend and the log.
    fn decision(&self, body: &[u8], agent: &str, task: &str, pid: i32) -> Result<Value, Refusal> {
        let mut call: Value = serde_json::from_slice(body)
            .ok()
            .filter(|v: &Value| v["questions"].is_object() && v["state"].is_string())
            .ok_or_else(|| {
                Refusal::new(
                    400,
                    "bad_request",
                    "a decision request has a state and questions",
                )
            })?;
        let live = self.live();
        let asked = call["model"].as_str().unwrap_or("default").to_owned();
        let (backend, model, url) = decision_target(&live.config, agent, &asked)?;
        if let Some(reason) = self.charge(task) {
            return Err(Refusal::new(
                429,
                "task_stopped",
                format!("Stopped by Wixzel OS: this task was stopped ({reason})."),
            ));
        }
        if let Some(u) = lock(&self.usage).get(task) {
            u.check()?;
        }
        call["model"] = model.clone().into();
        let known: Vec<&str> = live.keys.values().map(String::as_str).collect();
        let found = scan::scan(&call, &known);
        if !found.is_empty() {
            return Err(Refusal::new(
                403,
                "secret_blocked",
                format!(
                    "Blocked by Wixzel OS: this request to {backend} contains {}. Nothing was sent.",
                    found.join(", ")
                ),
            ));
        }
        let reply = cloud::decide(live.keys.get(&backend).map(String::as_str), &url, &call)
            .map_err(|f| match f {
                cloud::Failure::Unreachable(why) => Refusal::new(
                    502,
                    "backend_unreachable",
                    format!("{backend} can't be reached: {why}"),
                ),
                cloud::Failure::Refused(status, why) => Refusal::new(
                    if status == 429 { 429 } else { 502 },
                    "backend_error",
                    format!("{backend} answered {status}: {why}"),
                ),
            })?;
        let input = reply["usage"]["input_tokens"].as_u64().unwrap_or(0);
        let output = reply["usage"]["output_tokens"].as_u64().unwrap_or(0);
        let spend = match reply["usage"]["cost"].as_f64() {
            Some(usd) => usd_to_micro(usd),
            None if model == JEV => (input as f64 * JEV_USD_PER_MTOK_IN).round() as u64,
            None => {
                let b = &live.config.backends[&backend];
                (input as f64 * b.usd_per_mtok_in + output as f64 * b.usd_per_mtok_out).round()
                    as u64
            }
        };
        if let Some(u) = lock(&self.usage).get_mut(task) {
            u.requests += 1;
            u.prompt_tokens += input;
            u.completion_tokens += output;
            u.spend_microusd += spend;
        }
        self.charge(task);
        self.record(
            json!({ "event": "decision", "agent": agent, "task": task, "pid": pid,
            "backend": backend, "model": model, "prompt_tokens": input,
            "completion_tokens": output, "spend_microusd": spend, "decision": "allowed" }),
        );
        Ok(reply)
    }

    fn local(&self, name: &str, call: &Call) -> Result<Value, Refusal> {
        let live = Arc::clone(&lock(&self.live));
        let model = live.config.models.get(name).ok_or_else(|| {
            Refusal::new(404, "model_not_found", format!("model {name} not found"))
        })?;
        let socket = {
            let mut e = lock(&self.engine);
            if let Some((loaded, _)) = e.loaded()
                && loaded != name
                && e.in_flight > 0
            {
                return Err(Refusal::new(
                    503,
                    "engine_busy",
                    format!("the local engine is busy with {loaded}; try again shortly"),
                ));
            }
            e.ensure(name, model)
                .map_err(|m| Refusal::new(503, "model_unavailable", m))?;
            e.in_flight += 1;
            e.socket()
        };
        let path = if call.chat {
            "/v1/chat/completions"
        } else {
            "/v1/completions"
        };
        let body = call.body_for(name).to_string();
        let result = UnixStream::connect(&socket)
            .and_then(|s| http::call(s, "POST", path, Some(body.as_bytes())));
        {
            let mut e = lock(&self.engine);
            e.in_flight -= 1;
            e.last_used = std::time::Instant::now();
        }
        let r = result.map_err(|e| Refusal::new(502, "engine_error", e.to_string()))?;
        let v: Value = serde_json::from_slice(&r.body)
            .map_err(|_| Refusal::new(502, "engine_error", "the engine's reply isn't JSON"))?;
        if r.status != 200 {
            let msg = v["error"]["message"]
                .as_str()
                .unwrap_or("the engine failed");
            return Err(Refusal::new(502, "engine_error", msg));
        }
        Ok(v)
    }
}

// --- the command line -------------------------------------------------------

const USAGE: &str = "usage: wx-model serve [--config FILE] [--socket PATH] [--capd SOCKET]\n       \
wx-model status|unload [--socket PATH]\n       wx-model usage [TASK] [--socket PATH]";

pub fn cli_main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match cli(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("wx-model: {e}");
            ExitCode::FAILURE
        }
    }
}

fn cli(args: &[String]) -> Result<(), String> {
    let mut socket = default_socket();
    let mut config_path = None;
    let mut capd_socket = None;
    let mut positional = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--socket" => socket = it.next().ok_or(USAGE)?.into(),
            "--config" => config_path = Some(PathBuf::from(it.next().ok_or(USAGE)?)),
            "--capd" => capd_socket = Some(PathBuf::from(it.next().ok_or(USAGE)?)),
            a if a.starts_with('-') => return Err(USAGE.into()),
            a => positional.push(a.to_owned()),
        }
    }
    let ask = |method: &str, params: Value| -> Result<(), String> {
        let mut c = capd::client::Client::connect(&socket).map_err(|e| {
            format!(
                "the model service isn't running at {}: {e}",
                socket.display()
            )
        })?;
        let v = c.request(method, params, &[]).map_err(|e| e.to_string())?;
        println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
        Ok(())
    };
    match positional
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["serve"] => serve(config_path, capd_socket, &socket),
        ["status"] => ask("model.status", json!({})),
        ["unload"] => ask("model.unload", json!({})),
        ["usage"] => ask("model.usage", json!({})),
        ["usage", task] => ask("model.usage", json!({ "task": task })),
        _ => Err(USAGE.into()),
    }
}

fn serve(
    config_path: Option<PathBuf>,
    capd_socket: Option<PathBuf>,
    socket: &Path,
) -> Result<(), String> {
    let path = config_path.clone().or_else(|| {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config/wixzel/models.json"))
    });
    let config = match &path {
        Some(p) if p.is_file() => Config::load(p)?,
        Some(p) if config_path.is_some() => return Err(format!("{} doesn't exist", p.display())),
        _ => {
            eprintln!("wx-model: no models.json yet; every agent is refused until one is written");
            Config::parse("{}")?
        }
    };
    let state = socket.parent().ok_or("the socket needs a folder")?;
    std::fs::create_dir_all(state).map_err(|e| format!("{}: {e}", state.display()))?;
    let _ = std::fs::remove_file(socket);
    let listener =
        wx_ipc::listen(socket).map_err(|e| format!("can't listen on {}: {e}", socket.display()))?;
    std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o600))
        .map_err(|e| e.to_string())?;
    let mut config = config;
    if capd_socket.is_some() {
        config.capd = capd_socket;
    }
    let service = match &path {
        Some(p) => Service::watching(config, state, p),
        None => Service::new(config, state),
    }
    .map_err(|e| e.to_string())?;
    eprintln!("wx-model: listening on {}", socket.display());
    service.serve(listener);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> Config {
        Config::parse(
            r#"{ "default": "tiny",
            "models": { "tiny": { "file": "/m", "sha256": "270cba1bd5109f42d03350f60406024560464db173c0e387d91f0426d3bd256d" },
                        "big": { "file": "/b", "sha256": "270cba1bd5109f42d03350f60406024560464db173c0e387d91f0426d3bd256d" } },
            "backends": { "anthropic": { "kind": "anthropic", "url": "https://a", "models": ["claude-x"] },
                          "openai": { "kind": "openai", "url": "https://o", "models": ["gpt-x"] } },
            "agents": { "claude": { "local": true, "cloud": ["anthropic"] },
                        "cloudy": { "cloud": ["anthropic"] },
                        "homebody": { "local": true, "cloud": ["anthropic"], "route": "local" },
                        "asker": { "local": true, "cloud": ["anthropic"], "model": "claude-x" },
                        "stayer": { "local": true, "cloud": ["anthropic"], "model": "claude-x", "route": "local" },
                        "picker": { "local": true, "route": "local", "model": "big" } } }"#,
        )
        .unwrap()
    }

    #[test]
    fn with_no_model_at_all_it_says_where_to_get_one() {
        let c: Config = serde_json::from_str("{}").unwrap();
        let r = route(&c, "orchestrator", "default").unwrap_err();
        assert_eq!((r.status, r.kind), (503, "no_model"));
        assert!(r.message.contains("Settings > AI Models"), "{}", r.message);
        assert!(!r.message.contains("models.json"));
    }

    #[test]
    fn routes_by_each_agents_policy() {
        let c = config();
        let local = || Ok(Target::Local("tiny".into()));
        assert_eq!(route(&c, "claude", "default"), local());
        assert_eq!(route(&c, "claude", "tiny:latest"), local());
        assert_eq!(
            route(&c, "claude", "claude-x"),
            Ok(Target::Cloud("anthropic".into(), "claude-x".into()))
        );
        let kind = |a, m| route(&c, a, m).unwrap_err().kind;
        assert_eq!(kind("claude", "gpt-x"), "no_model_access");
        assert_eq!(kind("claude", "nope"), "model_not_found");
        assert_eq!(kind("stranger", "tiny"), "no_model_access");
        assert_eq!(kind("cloudy", "tiny"), "no_model_access");
        assert_eq!(kind("homebody", "claude-x"), "local_only");
        // An agent's own default goes to its cloud model, unless it's set
        // to stay local; a local model named outright stays local.
        let cloud = || Ok(Target::Cloud("anthropic".into(), "claude-x".into()));
        assert_eq!(route(&c, "asker", "default"), cloud());
        assert_eq!(route(&c, "asker", "auto"), cloud());
        assert_eq!(route(&c, "asker", "tiny"), local());
        assert_eq!(route(&c, "stayer", "default"), local());
        // A job's own model may be a local one, even set to stay local.
        assert_eq!(
            route(&c, "picker", "default"),
            Ok(Target::Local("big".into()))
        );
        assert_eq!(route(&c, "picker", "tiny"), local());
    }

    #[test]
    fn limits_refuse_once_reached() {
        let mut u = Usage {
            limit_tokens: Some(100),
            limit_spend_microusd: Some(usd_to_micro(0.5)),
            ..Usage::default()
        };
        assert_eq!(u.check(), Ok(Some(100)));
        u.prompt_tokens = 60;
        assert_eq!(u.check(), Ok(Some(40)));
        u.completion_tokens = 40;
        assert_eq!(u.check().unwrap_err().kind, "token_limit");
        u.limit_tokens = None;
        u.spend_microusd = 500_000;
        assert_eq!(u.check().unwrap_err().kind, "spend_limit");
    }

    /// ADR-0023: Jev only where the agent's model already goes to
    /// OpenRouter; a configured decision model only for agents that may use
    /// its backend; otherwise none, and the orchestrator plans instead.
    #[test]
    fn decisions_go_only_where_the_agent_already_may() {
        let c = Config::parse(
            r#"{ "backends": {
                "openrouter": { "kind": "openai", "url": "https://openrouter.ai/api/v1",
                                "models": ["anthropic/claude-haiku"] },
                "anthropic": { "kind": "anthropic", "url": "https://a", "models": ["claude-x"] } },
              "agents": { "orchestrator": { "cloud": ["openrouter", "anthropic"] },
                          "stayhome": { "cloud": ["openrouter"], "route": "local" } } }"#,
        )
        .unwrap();
        assert_eq!(
            decision_target(&c, "orchestrator", "anthropic/claude-haiku"),
            Ok((
                "openrouter".into(),
                JEV.into(),
                "https://openrouter.ai/api/alpha/decisions".into()
            ))
        );
        let none = |r: Result<_, Refusal>| r.unwrap_err().kind;
        assert_eq!(
            none(decision_target(&c, "orchestrator", "claude-x")),
            "no_decision_model"
        );
        assert_eq!(
            none(decision_target(&c, "stayhome", "anthropic/claude-haiku")),
            "no_decision_model"
        );
        assert_eq!(
            none(decision_target(&c, "nobody", "anthropic/claude-haiku")),
            "no_decision_model"
        );

        let laya = Config::parse(
            r#"{ "backends": { "laya": { "kind": "openai", "url": "http://127.0.0.1:8888/v1",
                                         "models": [] } },
                 "decide": { "backend": "laya", "model": "laya-multilingual",
                             "url": "http://127.0.0.1:8888/v1/systemone" },
                 "agents": { "orchestrator": { "local": true, "cloud": ["laya"], "route": "local" },
                             "other": { "local": true } } }"#,
        )
        .unwrap();
        assert_eq!(
            decision_target(&laya, "orchestrator", "default").unwrap().2,
            "http://127.0.0.1:8888/v1/systemone"
        );
        assert_eq!(
            none(decision_target(&laya, "other", "default")),
            "no_decision_model"
        );
    }

    #[test]
    fn a_decision_url_stays_with_its_backends_key() {
        let bad = r#"{ "backends": { "openrouter": { "kind": "openai",
                         "url": "https://openrouter.ai/api/v1", "models": [] } },
                       "decide": { "backend": "openrouter", "model": "m",
                                   "url": "https://elsewhere.example/decide" } }"#;
        assert!(
            Config::parse(bad)
                .unwrap_err()
                .contains("must be at https://openrouter.ai")
        );
        let missing = r#"{ "decide": { "backend": "gone", "model": "m" } }"#;
        assert!(Config::parse(missing).is_err());
        assert_eq!(
            config::origin("https://openrouter.ai/api/v1"),
            "https://openrouter.ai"
        );
        assert_eq!(
            config::origin("http://127.0.0.1:8888"),
            "http://127.0.0.1:8888"
        );
    }

    #[test]
    fn task_names_stay_out_of_paths() {
        assert!(valid_task("0123456789abcdef"));
        for bad in ["", "../x", "a/b", ".", &"x".repeat(65)] {
            assert!(!valid_task(bad), "{bad}");
        }
    }
}
