//! The broker: one JSON-RPC 2.0 request per packet, one thread per connection.

use std::collections::BTreeMap;
use std::io::Read;
use std::os::fd::OwnedFd;
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rustix::fs::{Mode, OFlags};
use serde_json::{Map, Value, json};

use crate::audit::{self, Audit};
use crate::guard::{After, Guard, Limits};
use crate::identity::{self, Subject};
use crate::manifest::{
    AppliedBy, EffectClass, MAX_V0_CLASS, Protocol, Registry, ResourceKind, class_name,
};
use crate::net::{self, Net, Scope, Verdict};
use crate::plan::{self, Plan};
use crate::policy::{Decision, Policy};
use crate::rpc;
use crate::sandbox::{self, Failure};
use crate::schema;
use crate::snapshot::{self, Place, Store};

/// Most connections served at once.
const MAX_CONNECTIONS: usize = 64;

/// How `capd` finds a caller's home folder, for named locations.
#[derive(Debug, Clone)]
pub enum Homes {
    /// From `/etc/passwd`.
    Passwd,
    /// The same folder for everyone (tests and development).
    Fixed(PathBuf),
}

#[derive(Debug, Clone)]
pub struct Config {
    pub socket: PathBuf,
    pub manifests: PathBuf,
    pub policy: PathBuf,
    pub state: PathBuf,
    pub homes: Homes,
    /// Where each agent task's socket goes (ADR-0011), one folder per task.
    pub tasks: PathBuf,
    /// The user's SSH agent, for providers with an `ssh_agent` resource.
    pub ssh_agent: Option<PathBuf>,
    /// How long a consequential call waits for the user before it's refused
    /// with the request's number.
    pub confirm_wait: Duration,
}

pub struct Broker {
    registry: Registry,
    policy: Policy,
    audit: Mutex<Audit>,
    homes: Homes,
    own_uid: u32,
    tasks_dir: PathBuf,
    ssh_agent: Option<PathBuf>,
    confirm_wait: Duration,
    tasks: Mutex<BTreeMap<String, Task>>,
    net: Net,
    snapshots: Store,
}

/// What an agent's task does that counts against its action limit.
const ACTIONS: &[&str] = &[
    "capabilities.call",
    "os.permission.request",
    "os.command.suggest",
    "plan.submit",
    "plan.run",
];

/// A running agent task.
struct Task {
    agent: String,
    /// The project it works on, as the launcher said.
    project: String,
    /// The user who started it; only they may connect to its socket.
    uid: u32,
    /// The launcher's process, for the audit log.
    pid: i32,
    listener: Arc<OwnedFd>,
    dir: PathBuf,
    /// Its limits, how far it has got, and whether it's paused or stopped.
    guard: Guard,
    /// Started by `wx do`: it acts only through plans, for its user.
    plan_only: bool,
    /// The plans it submitted, by id.
    plans: BTreeMap<String, Plan>,
}

/// Which socket a connection came in on, which decides who the caller is.
#[derive(Clone)]
enum Origin {
    Main,
    Task { agent: String, task: String },
}

pub struct Server {
    listener: OwnedFd,
    broker: Arc<Broker>,
    active: Arc<AtomicUsize>,
}

impl Server {
    /// Loads everything and binds the socket. Fails closed: no sandbox, no broker.
    pub fn bind(config: &Config) -> Result<Server, String> {
        if !Path::new(sandbox::BWRAP).exists() {
            return Err(format!(
                "{} is missing; capd won't run providers unsandboxed",
                sandbox::BWRAP
            ));
        }
        let policy = Policy::load(&config.policy)?;
        let registry = Registry::load(&config.manifests, &config.state.join("providers"))?;
        let audit = Audit::open(&config.state.join("audit"))?;
        let net = Net::open(config.state.join("net.json"), now())?;
        let snapshots = Store::open(config.state.join("snapshots"), now())?;

        if let Some(dir) = config.socket.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        if let Ok(meta) = std::fs::symlink_metadata(&config.socket)
            && meta.file_type().is_socket()
        {
            let _ = std::fs::remove_file(&config.socket);
        }
        let listener = wx_ipc::listen(&config.socket)
            .map_err(|e| format!("{}: {e}", config.socket.display()))?;
        std::fs::set_permissions(&config.socket, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("{}: {e}", config.socket.display()))?;
        std::fs::create_dir_all(&config.tasks)
            .and_then(|()| {
                std::fs::set_permissions(&config.tasks, std::fs::Permissions::from_mode(0o700))
            })
            .map_err(|e| format!("{}: {e}", config.tasks.display()))?;

        let broker = Broker {
            registry,
            policy,
            audit: Mutex::new(audit),
            homes: config.homes.clone(),
            own_uid: rustix::process::getuid().as_raw(),
            tasks_dir: config.tasks.clone(),
            ssh_agent: config.ssh_agent.clone(),
            confirm_wait: config.confirm_wait,
            tasks: Mutex::new(BTreeMap::new()),
            net,
            snapshots,
        };
        Ok(Server {
            listener,
            broker: Arc::new(broker),
            active: Arc::new(AtomicUsize::new(0)),
        })
    }

    /// Manifests that were refused, with reasons.
    pub fn refused(&self) -> &[String] {
        &self.broker.registry.refused
    }

    /// Capabilities that loaded.
    pub fn loaded(&self) -> impl Iterator<Item = &str> {
        self.broker.registry.capabilities.keys().map(String::as_str)
    }

    /// Serves until the process ends.
    pub fn run(self) {
        loop {
            let Ok(conn) = wx_ipc::accept(&self.listener) else {
                continue;
            };
            if self.active.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
                self.active.fetch_sub(1, Ordering::SeqCst);
                continue; // dropping the connection closes it
            }
            let broker = Arc::clone(&self.broker);
            let active = Arc::clone(&self.active);
            std::thread::spawn(move || {
                broker.serve(conn, Origin::Main);
                active.fetch_sub(1, Ordering::SeqCst);
            });
        }
    }
}

/// A new task ID: 128 random bits as hex, so one task can't guess another's.
fn new_task_id() -> std::io::Result<String> {
    let mut bytes = [0u8; 16];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The error for a capability that doesn't exist or that the caller can't see.
/// Both look the same, so calls can't be used to discover what's installed.
fn decision(verdict: Verdict) -> Value {
    match verdict {
        Verdict::Allow(_) => json!({ "decision": "allow" }),
        Verdict::Deny => json!({ "decision": "deny" }),
        Verdict::Pending(id) => json!({ "decision": "pending", "id": id }),
    }
}

/// A short text parameter, at most `max` bytes, without control characters.
fn text_param(params: &Value, key: &str, max: usize) -> Result<String, rpc::Error> {
    let text = params.get(key).and_then(Value::as_str).unwrap_or("");
    if text.len() > max || text.chars().any(char::is_control) {
        return Err(rpc::Error::new(
            rpc::INVALID_PARAMS,
            format!("{key}: at most {max} bytes, one line"),
        ));
    }
    Ok(text.to_owned())
}

fn not_permitted(capability: &str) -> rpc::Error {
    rpc::Error::new(
        rpc::NOT_PERMITTED,
        format!("{capability} isn't available to you"),
    )
}

impl Broker {
    fn serve(self: &Arc<Self>, conn: OwnedFd, origin: Origin) {
        let Ok(peer) = wx_ipc::peer(&conn) else {
            return;
        };
        let who = match &origin {
            Origin::Main => Subject::user(peer.pid, peer.uid),
            Origin::Task { agent, task } => {
                if self.task_owner(task) != Some(peer.uid) {
                    return;
                }
                Subject::agent(agent, task, peer.pid, peer.uid)
            }
        };
        // Tasks started on this connection end when it closes.
        let mut started = Vec::new();
        self.serve_messages(&conn, &who, &mut started);
        for task in started {
            self.end_task(&task);
        }
    }

    fn serve_messages(self: &Arc<Self>, conn: &OwnedFd, who: &Subject, started: &mut Vec<String>) {
        loop {
            let message = match wx_ipc::recv(conn) {
                Ok(Some(m)) => m,
                Ok(None) => return,
                Err(_) => {
                    let reply = rpc::error_reply(
                        &Value::Null,
                        rpc::Error::new(rpc::INVALID_REQUEST, "message too large"),
                    );
                    if wx_ipc::send(conn, reply.as_bytes(), &[]).is_err() {
                        return;
                    }
                    continue;
                }
            };
            // An agent's connection stops working when its task ends.
            if who.is_agent() && self.task_owner(&who.task).is_none() {
                return;
            }
            let reply = self.handle(who, &message.bytes, message.handles, started);
            if wx_ipc::send(conn, reply.as_bytes(), &[]).is_err() {
                return;
            }
        }
    }

    /// Handles one request and returns the serialized reply.
    fn handle(
        self: &Arc<Self>,
        who: &Subject,
        bytes: &[u8],
        handles: Vec<OwnedFd>,
        started: &mut Vec<String>,
    ) -> String {
        let request = match rpc::Request::parse(bytes) {
            Ok(r) => r,
            Err((id, err)) => return rpc::error_reply(&id, err),
        };
        if who.is_agent()
            && ACTIONS.contains(&request.method.as_str())
            && let Err(e) = self.admit(who)
        {
            return rpc::error_reply(&request.id, e);
        }
        let result = match request.method.as_str() {
            "capd.hello" => {
                Ok(json!({ "capd": crate::VERSION, "subject": who.id, "task": who.task }))
            }
            "capabilities.list" => Ok(self.list(who)),
            "capabilities.call" => self.call(who, &request.params, handles),
            "audit.tail" => self.audit_tail(who, &request.params),
            "audit.verify" => self.audit_verify(who),
            "audit.timeline" => self.owner_only(who, "audit.timeline").and_then(|()| {
                let audit = self.audit.lock().unwrap_or_else(|p| p.into_inner());
                let home = self.home(who.uid).ok();
                let params = &request.params;
                crate::timeline::answer(audit.dir(), params, &self.registry, home.as_deref())
            }),
            "agent.start" => self.start_task(who, &request.params).map(|(task, value)| {
                started.push(task);
                value
            }),
            "net.decide" => self.net_decide(who, &request.params),
            "net.requests" => self.may_read_audit(who).map(|()| self.net.requests()),
            "net.allow" => self.net_answer(who, &request.params, true),
            "net.deny" => self.net_answer(who, &request.params, false),
            "net.set" => self.net_set(who, &request.params),
            "net.permissions" => self.may_read_audit(who).map(|()| {
                let agent = request.params.get("agent").and_then(Value::as_str);
                self.net.permissions(agent)
            }),
            "net.revoke" => self.net_revoke(who, &request.params),
            "os.permission.request" => self.permission_request(who, &request.params),
            "os.command.suggest" => self.command_suggest(who, &request.params),
            "task.status" => self.task_status(who, &request.params),
            "task.charge" => self.task_charge(who, &request.params),
            "plan.submit" => self.plan_submit(who, &request.params),
            "plan.run" => self.plan_run(who, &request.params),
            "undo.list" => self
                .owner_only(who, "undo.list")
                .map(|()| self.snapshots.list()),
            "undo.restore" => self.undo_restore(who, &request.params),
            other => Err(rpc::Error::new(
                rpc::METHOD_NOT_FOUND,
                format!("no method {other}"),
            )),
        };
        match result {
            Ok(value) => rpc::result_reply(&request.id, value),
            Err(err) => rpc::error_reply(&request.id, err),
        }
    }

    /// `agent.start`: a new task for an agent, with its own socket. Only
    /// answered for users: no sandbox contains the main socket, and an agent
    /// on its task socket is refused, so agents can't start agents.
    fn start_task(
        self: &Arc<Self>,
        who: &Subject,
        params: &Value,
    ) -> Result<(String, Value), rpc::Error> {
        if who.is_agent() {
            return Err(rpc::Error::new(
                rpc::NOT_PERMITTED,
                "agents can't start agents",
            ));
        }
        let agent = params.get("agent").and_then(Value::as_str).unwrap_or("");
        if !identity::valid_agent_name(agent) {
            return Err(rpc::Error::new(
                rpc::INVALID_PARAMS,
                "agent must be 1 to 32 lowercase letters, digits and -, starting with a letter",
            ));
        }
        let plan_only = match params.get("plan_only") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(b)) => *b,
            Some(_) => {
                return Err(rpc::Error::new(
                    rpc::INVALID_PARAMS,
                    "plan_only is true or false",
                ));
            }
        };
        let limits = Limits::parse(params.get("limits"))
            .map_err(|e| rpc::Error::new(rpc::INVALID_PARAMS, e))?;
        let internal = |e: std::io::Error| {
            rpc::Error::new(rpc::INTERNAL, format!("can't start the task: {e}"))
        };
        let task = new_task_id().map_err(internal)?;
        let dir = self.tasks_dir.join(&task);
        std::fs::create_dir(&dir).map_err(internal)?;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).map_err(internal)?;
        let socket = dir.join("capd.sock");
        let listener = wx_ipc::listen(&socket).map_err(internal)?;
        std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600))
            .map_err(internal)?;
        let listener = Arc::new(listener);
        self.tasks.lock().unwrap_or_else(|p| p.into_inner()).insert(
            task.clone(),
            Task {
                agent: agent.to_owned(),
                project: params
                    .get("project")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                uid: who.uid,
                pid: who.pid,
                listener: Arc::clone(&listener),
                dir,
                guard: Guard::new(limits),
                plan_only,
                plans: BTreeMap::new(),
            },
        );
        let broker = Arc::clone(self);
        let origin = Origin::Task {
            agent: agent.to_owned(),
            task: task.clone(),
        };
        std::thread::spawn(move || {
            // Ends when the task ends: shutting the listener down wakes accept.
            while let Ok(conn) = wx_ipc::accept(&*listener) {
                let broker = Arc::clone(&broker);
                let origin = origin.clone();
                std::thread::spawn(move || broker.serve(conn, origin));
            }
        });
        let input = json!({ "agent": agent, "task": task, "project": params.get("project"),
                            "plan_only": plan_only,
                            "limits": { "actions": limits.actions, "seconds": limits.seconds,
                                        "repeats": limits.repeats, "tokens": limits.tokens,
                                        "spend_microusd": limits.spend_microusd } });
        self.log(Record::new(who, "agent.start", &input).finish("ok", None));
        let value = json!({ "task": task, "socket": socket.display().to_string() });
        Ok((task, value))
    }

    /// `net.decide`: asked by the launcher's egress filter, outside the
    /// sandbox, for a host the task wants to reach. Only the user who started
    /// the task may ask; agents can't decide for themselves.
    fn net_decide(&self, who: &Subject, params: &Value) -> Result<Value, rpc::Error> {
        if who.is_agent() {
            return Err(not_permitted("net.decide"));
        }
        let task = params.get("task").and_then(Value::as_str).unwrap_or("");
        let host = params
            .get("host")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        if !net::valid_host(&host) {
            return Err(rpc::Error::new(rpc::INVALID_PARAMS, "not a host name"));
        }
        let (agent, project) = {
            let tasks = self.tasks.lock().unwrap_or_else(|p| p.into_inner());
            match tasks.get(task) {
                Some(t) if t.uid == who.uid => (t.agent.clone(), t.project.clone()),
                _ => return Err(not_permitted("net.decide")),
            }
        };
        let wait = params
            .get("wait_ms")
            .and_then(Value::as_u64)
            .unwrap_or(10_000);
        let verdict = self.net.decide(
            "net",
            &agent,
            &project,
            task,
            &host,
            Value::Null,
            now(),
            Duration::from_millis(wait),
        );
        Ok(decision(verdict))
    }

    fn applied_by(&self, capability: &str) -> AppliedBy {
        self.registry
            .capabilities
            .get(capability)
            .map_or(AppliedBy::Capd, |c| c.manifest.applied_by)
    }

    /// The agent and project of an agent caller's task.
    fn agent_task(&self, who: &Subject) -> Option<(String, String)> {
        if !who.is_agent() {
            return None;
        }
        let tasks = self.tasks.lock().unwrap_or_else(|p| p.into_inner());
        tasks
            .get(&who.task)
            .map(|t| (t.agent.clone(), t.project.clone()))
    }

    /// `os.permission.request`: an agent asks the user, in words, for a host
    /// (`kind` net) or a consequential capability (`kind` call) ahead of
    /// needing it. The answer is the same rule the filter and `call` check,
    /// and only the user can give it.
    fn permission_request(&self, who: &Subject, params: &Value) -> Result<Value, rpc::Error> {
        let (agent, project) = self
            .agent_task(who)
            .ok_or_else(|| not_permitted("os.permission.request"))?;
        let kind = params.get("kind").and_then(Value::as_str).unwrap_or("");
        let target = params
            .get("target")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        let ok = match kind {
            "net" => net::valid_host(&target),
            "call" => self.registry.capabilities.get(&target).is_some_and(|c| {
                c.manifest.confirmation == "always" && c.manifest.applied_by == AppliedBy::Capd
            }),
            _ => false,
        };
        if !ok {
            return Err(rpc::Error::new(
                rpc::INVALID_PARAMS,
                "kind is net (target a host) or call (target a capability that needs approval)",
            ));
        }
        let reason = text_param(params, "reason", 500)?;
        let detail = json!({ "reason": reason });
        self.ask_user(who, kind, &agent, &project, &target, detail, params)
    }

    /// `os.command.suggest`: an agent suggests a command for the user to run
    /// themself. Nothing runs; the answer only says whether the user took it.
    fn command_suggest(&self, who: &Subject, params: &Value) -> Result<Value, rpc::Error> {
        let (agent, project) = self
            .agent_task(who)
            .ok_or_else(|| not_permitted("os.command.suggest"))?;
        let command = text_param(params, "command", 2000)?;
        if command.is_empty() {
            return Err(rpc::Error::new(rpc::INVALID_PARAMS, "command is missing"));
        }
        let reason = text_param(params, "reason", 500)?;
        let detail = json!({ "reason": reason });
        self.ask_user(who, "suggest", &agent, &project, &command, detail, params)
    }

    #[allow(clippy::too_many_arguments)]
    fn ask_user(
        &self,
        who: &Subject,
        kind: &str,
        agent: &str,
        project: &str,
        target: &str,
        detail: Value,
        params: &Value,
    ) -> Result<Value, rpc::Error> {
        let wait = params
            .get("wait_ms")
            .and_then(Value::as_u64)
            .unwrap_or(10_000);
        let input = json!({ "kind": kind, "target": target, "detail": detail });
        let verdict = self.net.decide(
            kind,
            agent,
            project,
            &who.task,
            target,
            detail,
            now(),
            Duration::from_millis(wait),
        );
        let reply = decision(verdict);
        let method = if kind == "suggest" {
            "os.command.suggest"
        } else {
            "os.permission.request"
        };
        let outcome = reply["decision"].as_str().unwrap_or("").to_owned();
        self.log(Record::new(who, method, &input).finish(&outcome, None));
        Ok(reply)
    }

    /// `net.allow` / `net.deny`: the owner answers request `id`, for
    /// `scope` (`once`, `task`, `project` (the default) or `always`).
    fn net_answer(
        &self,
        who: &Subject,
        params: &Value,
        allowed: bool,
    ) -> Result<Value, rpc::Error> {
        let method = if allowed { "net.allow" } else { "net.deny" };
        self.owner_only(who, method)?;
        let id = params
            .get("id")
            .and_then(Value::as_u64)
            .ok_or_else(|| rpc::Error::new(rpc::INVALID_PARAMS, "id is missing"))?;
        let scope = params
            .get("scope")
            .and_then(Value::as_str)
            .unwrap_or("project");
        let scope = Scope::parse(scope).ok_or_else(|| {
            rpc::Error::new(
                rpc::INVALID_PARAMS,
                "scope must be once, task, project or always",
            )
        })?;
        // A system change the user applied: once only, and allowed only with
        // what their run produced. Nothing else takes a result.
        let user_applied = self.net.pending(id).is_some_and(|(kind, host)| {
            kind == "call" && self.applied_by(&host) == AppliedBy::User
        });
        let paused_task = self
            .net
            .pending(id)
            .filter(|(kind, _)| kind == "pause")
            .and_then(|_| self.net.task_of(id));
        let result = params.get("result").cloned();
        let (scope, result) = match (user_applied, allowed, result) {
            (true, true, Some(r @ Value::Object(_))) => (Scope::Once, Some(r)),
            (true, true, _) => {
                return Err(rpc::Error::new(
                    rpc::INVALID_PARAMS,
                    "a system change is allowed with its result, by `wx allow`",
                ));
            }
            (true, false, _) => (Scope::Once, None),
            (false, _, Some(_)) => {
                return Err(rpc::Error::new(
                    rpc::INVALID_PARAMS,
                    "only system changes take a result",
                ));
            }
            (false, _, None) => (scope, None),
        };
        let (kind, agent, project, host) = self
            .net
            .answer(id, allowed, scope, now(), result)
            .map_err(|e| rpc::Error::new(rpc::INVALID_PARAMS, e))?;
        let input = json!({ "kind": kind, "agent": agent, "project": project, "host": host,
                            "scope": format!("{scope:?}").to_lowercase() });
        self.log(Record::new(who, method, &input).finish("ok", None));
        if let Some(task) = paused_task {
            self.net.forget(id);
            self.answer_pause(who, &task, allowed);
        }
        Ok(json!({ "kind": kind, "agent": agent, "project": project, "host": host }))
    }

    /// `net.set`: the owner allows or denies a host ahead of any request.
    fn net_set(&self, who: &Subject, params: &Value) -> Result<Value, rpc::Error> {
        self.owner_only(who, "net.set")?;
        let (kind, agent, host, project) = self.agent_host(params)?;
        let allowed = params
            .get("allowed")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        self.net
            .set(
                &kind,
                &agent,
                project.as_deref().unwrap_or(""),
                &host,
                allowed,
                now(),
            )
            .map_err(|e| rpc::Error::new(rpc::INTERNAL, e))?;
        let input = json!({ "kind": kind, "agent": agent, "project": project, "host": host,
                            "allowed": allowed });
        self.log(Record::new(who, "net.set", &input).finish("ok", None));
        Ok(json!({ "agent": agent, "host": host }))
    }

    /// `net.revoke`: the owner forgets remembered answers.
    fn net_revoke(&self, who: &Subject, params: &Value) -> Result<Value, rpc::Error> {
        self.owner_only(who, "net.revoke")?;
        let (kind, agent, host, project) = self.agent_host(params)?;
        let gone = self
            .net
            .revoke(&kind, &agent, &host, project.as_deref())
            .map_err(|e| rpc::Error::new(rpc::INTERNAL, e))?;
        let input = json!({ "kind": kind, "agent": agent, "project": project, "host": host });
        self.log(Record::new(who, "net.revoke", &input).finish("ok", None));
        Ok(json!({ "revoked": gone }))
    }

    /// (kind, agent, host, project): `host` is a capability for kind `call`.
    #[allow(clippy::type_complexity)]
    fn agent_host(
        &self,
        params: &Value,
    ) -> Result<(String, String, String, Option<String>), rpc::Error> {
        let kind = params.get("kind").and_then(Value::as_str).unwrap_or("net");
        let agent = params.get("agent").and_then(Value::as_str).unwrap_or("");
        let host = params
            .get("host")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        let host_ok = match kind {
            "net" => net::valid_host(&host),
            // System changes are never remembered: the user applies each one.
            "call" => {
                self.registry.capabilities.contains_key(&host)
                    && self.applied_by(&host) == AppliedBy::Capd
            }
            _ => false,
        };
        if !identity::valid_agent_name(agent) || !host_ok {
            return Err(rpc::Error::new(
                rpc::INVALID_PARAMS,
                "bad kind, agent or host",
            ));
        }
        let project = params
            .get("project")
            .and_then(Value::as_str)
            .map(str::to_owned);
        Ok((kind.to_owned(), agent.to_owned(), host, project))
    }

    fn owner_only(&self, who: &Subject, method: &str) -> Result<(), rpc::Error> {
        self.may_read_audit(who).map_err(|_| {
            rpc::Error::new(
                rpc::NOT_PERMITTED,
                format!("only the owner can use {method}"),
            )
        })
    }

    /// The user who started `task`, if it's still running.
    fn task_owner(&self, task: &str) -> Option<u32> {
        let tasks = self.tasks.lock().unwrap_or_else(|p| p.into_inner());
        tasks.get(task).map(|t| t.uid)
    }

    /// Ends a task: its socket goes, and its agent's connections stop working.
    fn end_task(&self, task: &str) {
        let removed = self
            .tasks
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(task);
        let Some(t) = removed else { return };
        self.net.end_task(task);
        let _ = rustix::net::shutdown(&*t.listener, rustix::net::Shutdown::Both);
        let _ = std::fs::remove_dir_all(&t.dir);
        let who = Subject::user(t.pid, t.uid);
        let input = json!({ "agent": t.agent, "task": task });
        self.log(Record::new(&who, "agent.end", &input).finish("ok", None));
    }

    fn list(&self, who: &Subject) -> Value {
        let now = now();
        // A plan-only task sees what its plans may use: its user's tools.
        let user;
        let who = if self.plan_only(who) {
            user = Subject::user(who.pid, who.uid);
            &user
        } else {
            who
        };
        let caps: Vec<Value> = self
            .registry
            .capabilities
            .values()
            .filter(|c| self.policy.may_discover(who, &c.manifest.id, now))
            .map(|c| {
                let m = &c.manifest;
                json!({
                    "id": m.id, "version": m.version, "name": m.name,
                    "description": m.description, "effect_class": class_name(m.effect_class),
                    "input_schema": m.input_schema, "output_schema": m.output_schema,
                })
            })
            .collect();
        json!({ "capabilities": caps })
    }

    fn call(
        &self,
        who: &Subject,
        params: &Value,
        handles: Vec<OwnedFd>,
    ) -> Result<Value, rpc::Error> {
        let capability = params
            .get("capability")
            .and_then(Value::as_str)
            .unwrap_or("");
        let input = params.get("input").cloned().unwrap_or(Value::Null);
        let extra = params
            .as_object()
            .is_some_and(|p| p.keys().any(|k| k != "capability" && k != "input"));
        if capability.is_empty() || extra {
            return Err(rpc::Error::new(
                rpc::INVALID_PARAMS,
                "params are {capability, input}",
            ));
        }

        let mut record = Record::new(who, capability, &input);
        if self.plan_only(who) {
            let e = rpc::Error::new(
                rpc::NOT_PERMITTED,
                "this task acts only through plans (plan.submit, then plan.run)",
            );
            self.log(record.finish("denied", Some(e.message.clone())));
            return Err(e);
        }
        let result = self.call_inner(who, capability, &input, handles, &mut record);
        let (outcome, reason) = match &result {
            Ok(_) => ("ok", None),
            Err(e) => (record.outcome, Some(e.message.clone())),
        };
        self.log(record.finish(outcome, reason));
        if !who.is_agent() {
            return result;
        }
        // A call refused only because it waits for the user isn't a failure:
        // the agent is told to make it again.
        let failure = match &result {
            Err(e) if e.data.as_ref().is_some_and(|d| d.get("request").is_some()) => None,
            Err(e) => Some(e.message.as_str()),
            Ok(_) => None,
        };
        let waiting = result.is_err() && failure.is_none();
        if waiting {
            return result;
        }
        match self.track(who, capability, &input, failure) {
            Some(paused) => Err(paused),
            None => result,
        }
    }

    /// Counts one action of an agent's task, or refuses it: the task is
    /// paused, stopped, or just ran out of actions or time.
    fn admit(&self, who: &Subject) -> Result<(), rpc::Error> {
        let mut tasks = self.tasks.lock().unwrap_or_else(|p| p.into_inner());
        let Some(t) = tasks.get_mut(&who.task) else {
            return Err(rpc::Error::new(rpc::NOT_PERMITTED, "this task has ended"));
        };
        let refusal = match t.guard.admit() {
            Ok(()) => return Ok(()),
            Err(r) => r,
        };
        let (agent, pid, uid) = (t.agent.clone(), t.pid, t.uid);
        drop(tasks);
        if refusal.newly_stopped {
            self.log_stopped(&agent, &who.task, pid, uid, &refusal.message);
        }
        Err(rpc::Error::with_data(
            rpc::NOT_PERMITTED,
            refusal.message,
            refusal.data,
        ))
    }

    fn log_stopped(&self, agent: &str, task: &str, pid: i32, uid: u32, reason: &str) {
        let who = Subject::agent(agent, task, pid, uid);
        let input = json!({ "agent": agent, "task": task });
        self.log(Record::new(&who, "task.stopped", &input).finish("ok", Some(reason.to_owned())));
    }

    /// Loop detection: records how an agent's call went. When the same
    /// failing call has been repeated too often, pauses the task, asks the
    /// user, and returns the refusal the agent gets instead.
    fn track(
        &self,
        who: &Subject,
        capability: &str,
        input: &Value,
        failure: Option<&str>,
    ) -> Option<rpc::Error> {
        let mut tasks = self.tasks.lock().unwrap_or_else(|p| p.into_inner());
        let t = tasks.get_mut(&who.task)?;
        let After::Paused { .. } = t.guard.outcome(capability, input, failure) else {
            return None;
        };
        let reason = t.guard.pause_reason().unwrap_or("").to_owned();
        let verdict = self.net.decide(
            "pause",
            &t.agent,
            &t.project,
            &who.task,
            capability,
            json!({ "reason": reason }),
            now(),
            Duration::ZERO,
        );
        if let Verdict::Pending(id) = verdict {
            t.guard.set_request(id);
        }
        let refusal = t.guard.admit().err()?;
        let agent = t.agent.clone();
        drop(tasks);
        let entry = json!({ "agent": agent, "task": who.task, "capability": capability });
        self.log(Record::new(who, "task.paused", &entry).finish("ok", Some(reason)));
        Some(rpc::Error::with_data(
            rpc::NOT_PERMITTED,
            refusal.message,
            refusal.data,
        ))
    }

    /// The user answered a paused task: resume it, or stop it.
    fn answer_pause(&self, who: &Subject, task: &str, resume: bool) {
        let mut tasks = self.tasks.lock().unwrap_or_else(|p| p.into_inner());
        let Some(t) = tasks.get_mut(task) else { return };
        let input = json!({ "agent": t.agent, "task": task });
        if resume {
            t.guard.resume();
            drop(tasks);
            self.log(Record::new(who, "task.resumed", &input).finish("ok", None));
        } else {
            let reason = "the user stopped it while it was paused";
            t.guard.stop(reason);
            let (agent, pid, uid) = (t.agent.clone(), t.pid, t.uid);
            drop(tasks);
            self.log_stopped(&agent, task, pid, uid, reason);
        }
    }

    /// `task.status`: for the launcher's watcher and `wx`. Owner only.
    fn task_status(&self, who: &Subject, params: &Value) -> Result<Value, rpc::Error> {
        self.owner_only(who, "task.status")?;
        let task = params.get("task").and_then(Value::as_str).unwrap_or("");
        let mut tasks = self.tasks.lock().unwrap_or_else(|p| p.into_inner());
        let t = tasks
            .get_mut(task)
            .filter(|t| t.uid == who.uid)
            .ok_or_else(|| rpc::Error::new(rpc::INVALID_PARAMS, "no such task is running"))?;
        let newly = t.guard.check_time();
        let mut status = t.guard.status();
        status["agent"] = t.agent.clone().into();
        let (agent, pid, uid) = (t.agent.clone(), t.pid, t.uid);
        drop(tasks);
        if newly {
            let reason = status["reason"].as_str().unwrap_or("").to_owned();
            self.log_stopped(&agent, task, pid, uid, &reason);
        }
        Ok(status)
    }

    /// `task.charge {task, tokens, spend_microusd}`: the model service's
    /// totals for a task. Owner only: the model service runs as the user,
    /// and no sandbox has the main socket. Stops the task past its token or
    /// spend limit; answers with its status, so the service can refuse a
    /// task that's stopped for any reason.
    fn task_charge(&self, who: &Subject, params: &Value) -> Result<Value, rpc::Error> {
        self.owner_only(who, "task.charge")?;
        let task = params.get("task").and_then(Value::as_str).unwrap_or("");
        let number = |key: &str| {
            params.get(key).and_then(Value::as_u64).ok_or_else(|| {
                rpc::Error::new(rpc::INVALID_PARAMS, format!("{key} must be a whole number"))
            })
        };
        let (tokens, spend) = (number("tokens")?, number("spend_microusd")?);
        let mut tasks = self.tasks.lock().unwrap_or_else(|p| p.into_inner());
        let t = tasks
            .get_mut(task)
            .filter(|t| t.uid == who.uid)
            .ok_or_else(|| rpc::Error::new(rpc::INVALID_PARAMS, "no such task is running"))?;
        let newly = t.guard.charge(tokens, spend) | t.guard.check_time();
        let mut status = t.guard.status();
        status["agent"] = t.agent.clone().into();
        let (agent, pid, uid) = (t.agent.clone(), t.pid, t.uid);
        drop(tasks);
        if newly {
            let reason = status["reason"].as_str().unwrap_or("").to_owned();
            self.log_stopped(&agent, task, pid, uid, &reason);
        }
        Ok(status)
    }

    /// `undo.restore`: puts back what a call deleted or overwrote. Owner only.
    fn undo_restore(&self, who: &Subject, params: &Value) -> Result<Value, rpc::Error> {
        self.owner_only(who, "undo.restore")?;
        let id = params.get("id").and_then(Value::as_str).unwrap_or("");
        let invalid = |e: String| rpc::Error::new(rpc::INVALID_PARAMS, e);
        let record = self.snapshots.record(id).map_err(invalid)?;
        let location = record["location"].as_str().unwrap_or("");
        if !location.starts_with("~/") || location.contains("..") {
            return Err(invalid("the snapshot's record is damaged".into()));
        }
        let failed = |e: String| rpc::Error::new(rpc::PROVIDER_FAILED, e);
        let dir = self.open_location(who, location).map_err(failed)?;
        let folder = snapshot::open_folder(&dir, record["folder"].as_str()).map_err(failed)?;
        let about = json!({ "capability": "undo.restore", "by": who.id, "undoing": id });
        let (path, kept) = self
            .snapshots
            .restore(id, &folder, about, now())
            .map_err(failed)?;
        let input = json!({ "id": id, "path": path, "kept": kept });
        self.log(Record::new(who, "undo.restore", &input).finish("ok", None));
        Ok(json!({ "path": path, "kept": kept }))
    }

    /// Whether the caller is a plan-only task (`wx do`'s orchestrator).
    fn plan_only(&self, who: &Subject) -> bool {
        if !who.is_agent() {
            return false;
        }
        let tasks = self.tasks.lock().unwrap_or_else(|p| p.into_inner());
        tasks.get(&who.task).is_some_and(|t| t.plan_only)
    }

    fn plans_here(&self, who: &Subject, method: &str) -> Result<(), rpc::Error> {
        if self.plan_only(who) {
            Ok(())
        } else {
            Err(rpc::Error::new(
                rpc::NOT_PERMITTED,
                format!("{method} is only for tasks `wx do` started"),
            ))
        }
    }

    /// `plan.submit {steps}`: checks a plan and keeps it with the task. Each
    /// step must be a capability the task's user may use, with an input its
    /// schema accepts; references must point back to strings.
    fn plan_submit(&self, who: &Subject, params: &Value) -> Result<Value, rpc::Error> {
        self.plans_here(who, "plan.submit")?;
        let invalid = |e: String| rpc::Error::new(rpc::INVALID_PARAMS, e);
        let steps = plan::parse(params).map_err(invalid)?;
        let user = Subject::user(who.pid, who.uid);
        let now = now();
        let mut outputs: Vec<&Value> = Vec::new();
        let mut class = EffectClass::Read;
        let mut confirm = false;
        for (n, s) in steps.iter().enumerate() {
            let cap = self
                .registry
                .capabilities
                .get(&s.capability)
                .filter(|_| self.policy.may_discover(&user, &s.capability, now))
                .ok_or_else(|| not_permitted(&s.capability))?;
            let m = &cap.manifest;
            if m.applied_by == AppliedBy::User {
                return Err(invalid(format!(
                    "step {n}: {} is a system change the user applies; it can't be in a plan",
                    s.capability
                )));
            }
            if m.resources.iter().any(|r| r.kind == ResourceKind::File) {
                return Err(invalid(format!(
                    "step {n}: {} takes file handles, which plans can't pass",
                    s.capability
                )));
            }
            let checked = plan::check_references(&s.input, n, &outputs).map_err(invalid)?;
            schema::validate(&m.input_schema, &checked)
                .map_err(|e| invalid(format!("step {n}: {e}")))?;
            outputs.push(&m.output_schema);
            class = class.max(m.effect_class);
            confirm |= m.confirmation == "always";
        }
        let needs_approval = class > MAX_V0_CLASS || confirm;
        let id = plan::id(&steps);
        let shown: Vec<Value> = steps
            .iter()
            .map(|s| json!({ "capability": s.capability, "input": s.input }))
            .collect();
        {
            let mut tasks = self.tasks.lock().unwrap_or_else(|p| p.into_inner());
            let t = tasks
                .get_mut(&who.task)
                .ok_or_else(|| rpc::Error::new(rpc::NOT_PERMITTED, "this task has ended"))?;
            if !t.plans.contains_key(&id) {
                if t.plans.len() >= plan::MAX_PLANS {
                    return Err(invalid(format!(
                        "a task keeps at most {} plans",
                        plan::MAX_PLANS
                    )));
                }
                t.plans.insert(
                    id.clone(),
                    Plan {
                        steps,
                        class,
                        needs_approval,
                        ran: false,
                    },
                );
            }
        }
        let entry = json!({ "plan": id, "steps": shown, "effect_class": class_name(class) });
        self.log(Record::new(who, "plan.submit", &entry).finish("ok", None));
        Ok(
            json!({ "plan": id, "steps": shown.len(), "effect_class": class_name(class),
                   "needs_approval": needs_approval }),
        )
    }

    /// `plan.run {plan}`: runs a plan this task submitted, once, after the
    /// user's approval when it needs one. Steps run in order as calls by the
    /// task's user; the first failure stops the plan.
    fn plan_run(&self, who: &Subject, params: &Value) -> Result<Value, rpc::Error> {
        self.plans_here(who, "plan.run")?;
        let invalid = |e: &str| rpc::Error::new(rpc::INVALID_PARAMS, e.to_owned());
        if params
            .as_object()
            .is_some_and(|p| p.keys().any(|k| k != "plan" && k != "wait_ms"))
        {
            return Err(invalid("params are {plan, wait_ms}"));
        }
        let id = params.get("plan").and_then(Value::as_str).unwrap_or("");
        let (agent, project) = self
            .agent_task(who)
            .ok_or_else(|| rpc::Error::new(rpc::NOT_PERMITTED, "this task has ended"))?;
        let stored = {
            let tasks = self.tasks.lock().unwrap_or_else(|p| p.into_inner());
            tasks.get(&who.task).and_then(|t| t.plans.get(id)).cloned()
        };
        let p = stored.ok_or_else(|| invalid("this task has no such plan"))?;
        if p.ran {
            return Err(invalid("this plan already ran; a plan runs once"));
        }
        let entry = json!({ "plan": id });
        if p.needs_approval {
            let steps: Vec<Value> = p
                .steps
                .iter()
                .map(|s| json!({ "capability": s.capability, "input": s.input }))
                .collect();
            let wait = params
                .get("wait_ms")
                .and_then(Value::as_u64)
                .map_or(self.confirm_wait, Duration::from_millis)
                .min(self.confirm_wait);
            let detail = json!({ "steps": steps, "effect_class": class_name(p.class) });
            let verdict =
                self.net
                    .decide("plan", &agent, &project, &who.task, id, detail, now(), wait);
            match verdict {
                Verdict::Allow(_) => {}
                Verdict::Deny => {
                    let reason = "the user said no to this plan";
                    self.log(
                        Record::new(who, "plan.run", &entry).finish("denied", Some(reason.into())),
                    );
                    return Err(rpc::Error::new(rpc::NOT_PERMITTED, reason));
                }
                Verdict::Pending(n) => {
                    self.log(Record::new(who, "plan.run", &entry).finish("pending", None));
                    return Err(rpc::Error::with_data(
                        rpc::NOT_PERMITTED,
                        format!(
                            "this plan needs the user's approval; they can run `wx allow {n}`, then run it again"
                        ),
                        json!({ "request": n }),
                    ));
                }
            }
        }
        // Claim the run, so the plan can't run twice even at the same time.
        {
            let mut tasks = self.tasks.lock().unwrap_or_else(|p| p.into_inner());
            let stored = tasks
                .get_mut(&who.task)
                .and_then(|t| t.plans.get_mut(id))
                .ok_or_else(|| invalid("this task has no such plan"))?;
            if stored.ran {
                return Err(invalid("this plan already ran; a plan runs once"));
            }
            stored.ran = true;
        }
        self.log(Record::new(who, "plan.run", &entry).finish("ok", None));

        let user = Subject::user(who.pid, who.uid);
        let mut outputs = Vec::new();
        let mut results = Vec::new();
        for (n, s) in p.steps.iter().enumerate() {
            let input = match plan::fill(&s.input, &outputs) {
                Ok(i) => i,
                Err(e) => {
                    results.push(json!({ "capability": s.capability, "ok": false, "error": e }));
                    break;
                }
            };
            let mut record = Record::new(who, &s.capability, &input);
            record.entry.insert("plan".into(), id.into());
            record.entry.insert("step".into(), n.into());
            // The user's approval of the whole plan stands in for each step's.
            let result = self.call_inner(&user, &s.capability, &input, Vec::new(), &mut record);
            match result {
                Ok(r) => {
                    self.log(record.finish("ok", None));
                    outputs.push(r["output"].clone());
                    results.push(json!({ "capability": s.capability, "ok": true,
                                         "output": r["output"], "provenance": r["provenance"] }));
                }
                Err(e) => {
                    let outcome = record.outcome;
                    self.log(record.finish(outcome, Some(e.message.clone())));
                    results.push(
                        json!({ "capability": s.capability, "ok": false, "error": e.message }),
                    );
                    break;
                }
            }
        }
        Ok(
            json!({ "plan": id, "completed": outputs.len(), "of": p.steps.len(),
                   "results": results }),
        )
    }

    fn call_inner(
        &self,
        who: &Subject,
        capability: &str,
        input: &Value,
        handles: Vec<OwnedFd>,
        record: &mut Record,
    ) -> Result<Value, rpc::Error> {
        let now = now();
        record.outcome = "denied";
        let cap = self
            .registry
            .capabilities
            .get(capability)
            .filter(|_| self.policy.may_discover(who, capability, now))
            .ok_or_else(|| not_permitted(capability))?;
        let m = &cap.manifest;

        record.outcome = "invalid";
        schema::validate(&m.input_schema, input)
            .map_err(|e| rpc::Error::new(rpc::INVALID_PARAMS, e))?;

        record.outcome = "denied";
        if let Decision::Deny(reason) = self.policy.decide(who, capability, input, now) {
            return Err(rpc::Error::new(rpc::NOT_PERMITTED, reason));
        }
        let applied = match m.confirmation.as_str() {
            "always" => self.confirm(who, capability, input, m.applied_by)?,
            _ => None,
        };
        if m.applied_by == AppliedBy::User {
            // The user ran the change themself; its result is the output.
            record.outcome = "failed";
            let output = applied.ok_or_else(|| {
                rpc::Error::new(
                    rpc::NOT_PERMITTED,
                    format!("{capability} is applied by the user, through `wx allow`, for agents"),
                )
            })?;
            schema::validate(&m.output_schema, &output).map_err(|e| {
                rpc::Error::new(
                    rpc::PROVIDER_FAILED,
                    format!("the change's result was rejected: {e}"),
                )
            })?;
            let provenance = json!({
                "capability": m.id, "version": m.version,
                "provider_sha256": m.provider.sha256, "requested_by": who.id,
                "applied_by": "user", "output_trust": m.output_trust,
            });
            return Ok(json!({ "output": output, "provenance": provenance }));
        }

        // Gather exactly the handles the manifest declares, and nothing else.
        record.outcome = "invalid";
        let mut granted = BTreeMap::new();
        let mut undo: Option<String> = None;
        let mut handles: Vec<Option<OwnedFd>> = handles.into_iter().map(Some).collect();
        for r in &m.resources {
            record.outcome = "invalid";
            if matches!(r.kind, ResourceKind::System | ResourceKind::SshAgent) {
                continue; // no handle: the sandbox gets them bound in instead
            }
            let value = input
                .pointer(&r.from_input)
                .expect("required by the schema");
            let fd = match r.kind {
                ResourceKind::System | ResourceKind::SshAgent => unreachable!("skipped above"),
                ResourceKind::File => {
                    let n = schema::handle_ref(value).expect("checked by the schema");
                    let fd = handles.get_mut(n).and_then(Option::take).ok_or_else(|| {
                        rpc::Error::new(
                            rpc::INVALID_PARAMS,
                            format!("{}: no handle {n} was sent", r.from_input),
                        )
                    })?;
                    check_readable(&fd).map_err(|e| {
                        rpc::Error::new(rpc::INVALID_PARAMS, format!("{}: {e}", r.from_input))
                    })?;
                    fd
                }
                ResourceKind::Directory => {
                    let name = value.as_str().expect("checked by the schema");
                    let location = &r.locations[name];
                    record.outcome = "failed";
                    let fd = self.open_location(who, location).map_err(|e| {
                        rpc::Error::new(rpc::PROVIDER_FAILED, format!("{name}: {e}"))
                    })?;
                    // Outside the project, keep a copy of what the call may
                    // destroy; no copy, no call.
                    if let Some(target) = &r.destroys
                        && location.starts_with("~/")
                    {
                        let place = Place {
                            location: location.clone(),
                            folder: input
                                .get("folder")
                                .and_then(Value::as_str)
                                .map(str::to_owned),
                            name: input
                                .pointer(target)
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_owned(),
                        };
                        let about = json!({ "capability": capability, "by": who.id,
                                            "task": who.task });
                        let folder = snapshot::open_folder(&fd, place.folder.as_deref())
                            .map_err(|e| rpc::Error::new(rpc::PROVIDER_FAILED, e))?;
                        undo = self
                            .snapshots
                            .take(&folder, &place, about, now)
                            .map_err(|e| rpc::Error::new(rpc::PROVIDER_FAILED, e))?;
                    }
                    fd
                }
            };
            granted.insert(r.from_input.clone(), fd);
        }
        if handles.iter().any(Option::is_some) {
            return Err(rpc::Error::new(
                rpc::INVALID_PARAMS,
                "handles were sent that the input doesn't use",
            ));
        }

        record.outcome = "failed";
        let timeout = Duration::from_millis(m.limits.timeout_ms);
        let ssh = match m.needs_ssh() {
            false => None,
            true => Some(self.ssh_access(who).map_err(|e| {
                record.outcome = "failed";
                rpc::Error::new(rpc::PROVIDER_FAILED, e)
            })?),
        };
        let extras = sandbox::Extras {
            system: m.needs_system(),
            ssh,
        };
        let output = match m.protocol {
            Protocol::Mcp => {
                sandbox::run_mcp(&cap.exec, &m.args, &m.mcp_tool, input, &extras, timeout)
            }
            Protocol::Wx => sandbox::run(&cap.exec, input, granted, &extras, timeout),
        }
        .map_err(|f| match f {
            Failure::Provider { code, message } => {
                rpc::Error::with_data(rpc::PROVIDER_FAILED, message, json!({ "code": code }))
            }
            Failure::Timeout => rpc::Error::new(
                rpc::PROVIDER_FAILED,
                format!("timed out after {} ms", m.limits.timeout_ms),
            ),
            Failure::BadReply(e) | Failure::Sandbox(e) => rpc::Error::new(rpc::PROVIDER_FAILED, e),
        });
        let checked = output.and_then(|output| {
            schema::validate(&m.output_schema, &output)
                .map(|()| output)
                .map_err(|e| {
                    rpc::Error::new(
                        rpc::PROVIDER_FAILED,
                        format!("the provider's output was rejected: {e}"),
                    )
                })
        });
        let mut output = match checked {
            Ok(o) => o,
            Err(e) => {
                // The provider may still have done its work; the copy stays
                // unless the file is plainly untouched.
                if let Some(id) = &undo {
                    self.keep_or_discard(id);
                }
                return Err(e);
            }
        };
        if let Some(id) = undo {
            output["undo"] = id.clone().into();
            record.entry.insert("undo".into(), id.into());
        }

        let provenance = json!({
            "capability": m.id, "version": m.version,
            "provider_sha256": m.provider.sha256, "requested_by": who.id,
            "output_trust": m.output_trust,
        });
        Ok(json!({ "output": output, "provenance": provenance }))
    }

    /// A consequential call from an agent waits for the user's answer, as a
    /// `call` request they see in `wx requests`. Users calling themselves
    /// have already decided.
    /// Returns the result when the user carried the call out themself.
    fn confirm(
        &self,
        who: &Subject,
        capability: &str,
        input: &Value,
        applied_by: AppliedBy,
    ) -> Result<Option<Value>, rpc::Error> {
        if !who.is_agent() {
            return Ok(None);
        }
        let (agent, project) = self
            .agent_task(who)
            .ok_or_else(|| not_permitted(capability))?;
        let verdict = self.net.decide(
            "call",
            &agent,
            &project,
            &who.task,
            capability,
            match applied_by {
                AppliedBy::User => json!({ "input": input, "applied_by": "user" }),
                AppliedBy::Capd => json!({ "input": input }),
            },
            now(),
            self.confirm_wait,
        );
        match verdict {
            Verdict::Allow(result) => Ok(result),
            Verdict::Deny => Err(rpc::Error::new(
                rpc::NOT_PERMITTED,
                format!("the user said no to {capability}"),
            )),
            Verdict::Pending(id) => Err(rpc::Error::with_data(
                rpc::NOT_PERMITTED,
                format!(
                    "{capability} needs the user's approval; they can run `wx allow {id}`, then call again"
                ),
                json!({ "request": id }),
            )),
        }
    }

    /// After a failed destructive call: drops the snapshot only when the
    /// file is still there, byte for byte, so a copy is never lost.
    fn keep_or_discard(&self, id: &str) {
        let Ok(record) = self.snapshots.record(id) else {
            return;
        };
        let (Some(location), Some(name)) = (record["location"].as_str(), record["name"].as_str())
        else {
            return;
        };
        let Ok(home) = self.home(rustix::process::getuid().as_raw()) else {
            return;
        };
        let mut path = home.join(location.trim_start_matches("~/"));
        if let Some(f) = record["folder"].as_str() {
            path = path.join(f);
        }
        let now = std::fs::read(path.join(name)).ok();
        let then = std::fs::read(self.snapshots.dir().join(id).join("data")).ok();
        if now.is_some() && now == then {
            self.snapshots.discard(id);
        }
    }

    fn home(&self, uid: u32) -> Result<PathBuf, String> {
        match &self.homes {
            Homes::Fixed(dir) => Ok(dir.clone()),
            Homes::Passwd => {
                let passwd = std::fs::read_to_string("/etc/passwd").map_err(|e| e.to_string())?;
                passwd
                    .lines()
                    .map(|l| l.split(':').collect::<Vec<_>>())
                    .find(|f| f.len() >= 6 && f[2] == uid.to_string())
                    .map(|f| PathBuf::from(f[5]))
                    .ok_or_else(|| "no home folder".into())
            }
        }
    }

    /// Opens a named location: `~/…`, or the agent task's project. Writing
    /// happens through the directory handle (`mkdirat` and friends), so it's
    /// opened read-only either way.
    fn open_location(&self, who: &Subject, location: &str) -> Result<OwnedFd, String> {
        let (dir, shown) = match location.strip_prefix("~/") {
            Some(rel) => (self.home(who.uid)?.join(rel), location.to_owned()),
            None => {
                let project = self
                    .agent_task(who)
                    .map(|(_, project)| project)
                    .filter(|p| p.starts_with('/'))
                    .ok_or("only an agent's task has a project")?;
                (PathBuf::from(&project), project)
            }
        };
        let flags = OFlags::DIRECTORY | OFlags::RDONLY | OFlags::CLOEXEC;
        rustix::fs::open(&dir, flags, Mode::empty()).map_err(|e| match e {
            rustix::io::Errno::NOENT => format!("the folder {shown} doesn't exist"),
            e => format!("can't open {shown}: {e}"),
        })
    }

    /// What a provider with an `ssh_agent` resource gets: capd's own SSH
    /// agent and the user's `known_hosts`.
    fn ssh_access(&self, who: &Subject) -> Result<sandbox::Ssh, String> {
        let agent = self
            .ssh_agent
            .clone()
            .filter(|p| p.exists())
            .ok_or("no SSH agent is running for Wixzel OS (SSH_AUTH_SOCK)")?;
        let known_hosts = self.home(who.uid)?.join(".ssh/known_hosts");
        if !known_hosts.is_file() {
            return Err("~/.ssh/known_hosts doesn't exist; connect once with ssh first".into());
        }
        Ok(sandbox::Ssh { agent, known_hosts })
    }

    fn may_read_audit(&self, who: &Subject) -> Result<(), rpc::Error> {
        if who.id == format!("uid/{}", self.own_uid) {
            Ok(())
        } else {
            Err(rpc::Error::new(
                rpc::NOT_PERMITTED,
                "only the owner can read the audit log",
            ))
        }
    }

    fn audit_tail(&self, who: &Subject, params: &Value) -> Result<Value, rpc::Error> {
        self.may_read_audit(who)?;
        let limit = params
            .get("limit")
            .and_then(Value::as_u64)
            .unwrap_or(50)
            .min(1000) as usize;
        let audit = self.audit.lock().unwrap_or_else(|p| p.into_inner());
        let entries = audit
            .tail(limit)
            .map_err(|e| rpc::Error::new(rpc::INTERNAL, e))?;
        Ok(json!({ "entries": entries }))
    }

    fn audit_verify(&self, who: &Subject) -> Result<Value, rpc::Error> {
        self.may_read_audit(who)?;
        let audit = self.audit.lock().unwrap_or_else(|p| p.into_inner());
        Ok(match audit::verify(audit.dir()) {
            Ok(v) => json!({ "ok": true, "entries": v.entries }),
            Err(e) => json!({ "ok": false, "error": e }),
        })
    }

    fn log(&self, entry: Map<String, Value>) {
        let mut audit = self.audit.lock().unwrap_or_else(|p| p.into_inner());
        if let Err(e) = audit.append(entry) {
            eprintln!("capd: can't write the audit log: {e}");
        }
    }
}

/// A `file:read` handle must be open for reading, not just a path reference.
fn check_readable(fd: &OwnedFd) -> Result<(), String> {
    let flags = rustix::fs::fcntl_getfl(fd).map_err(|e| e.to_string())?;
    if flags.contains(OFlags::PATH) || flags.contains(OFlags::WRONLY) {
        return Err("the handle isn't open for reading".into());
    }
    Ok(())
}

/// One audit entry, filled in as a call goes through each check.
struct Record {
    entry: Map<String, Value>,
    outcome: &'static str,
}

impl Record {
    fn new(who: &Subject, capability: &str, input: &Value) -> Record {
        let entry = json!({
            "ts": now(), "pid": who.pid, "uid": who.uid, "subject": who.id,
            "task": who.task, "capability": capability, "input": input,
        });
        Record {
            entry: entry.as_object().cloned().unwrap_or_default(),
            outcome: "denied",
        }
    }

    fn finish(mut self, outcome: &str, reason: Option<String>) -> Map<String, Value> {
        self.entry.insert("outcome".into(), outcome.into());
        if let Some(r) = reason {
            self.entry.insert("reason".into(), r.into());
        }
        self.entry
    }
}
