//! The broker: one JSON-RPC 2.0 request per packet, one thread per connection.

use std::collections::BTreeMap;
use std::io::Read;
use std::os::fd::OwnedFd;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rustix::fs::{Mode, OFlags};
use serde_json::{Map, Value, json};

use crate::audit::{self, Audit};
use crate::context;
use crate::guard::{After, Guard, Limits};
use crate::identity::{self, Subject};
use crate::manifest::{
    AppliedBy, EffectClass, MAX_V0_CLASS, Manifest, Protocol, Registry, Resource, ResourceKind,
    TRASH_DIR, TRASH_HANDLE, Trust, class_name,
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
/// Most hosts a task's log tells as reached (`net.reached`); more aren't
/// logged, so a launcher can't fill the log (m3-timeline.md §10).
pub const MAX_REACHED: usize = 64;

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
    /// The context store's key (ADR-0013), in a protected location.
    pub context_key: PathBuf,
    /// The model service's control socket, for providers with a `model`
    /// resource (the quarantined reader).
    pub models: Option<PathBuf>,
    /// The session's `$XDG_RUNTIME_DIR`, for providers with a `session`
    /// resource (the everyday settings, ADR-0020).
    pub runtime: Option<PathBuf>,
}

/// Model tasks opened so far, for unique task names.
static MODEL_TASKS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Each grant's last use, by (subject, capability), and when that was saved.
type Usage = (BTreeMap<(String, String), u64>, u64);

pub struct Broker {
    registry: Registry,
    policy: Policy,
    audit: Mutex<Audit>,
    homes: Homes,
    own_uid: u32,
    tasks_dir: PathBuf,
    ssh_agent: Option<PathBuf>,
    models: Option<PathBuf>,
    runtime: Option<PathBuf>,
    confirm_wait: Duration,
    tasks: Mutex<BTreeMap<String, Task>>,
    net: Net,
    snapshots: Store,
    context: context::Store,
    /// Where the policy file is: `trusted` projects are listed from here.
    settings_dir: PathBuf,
    state_dir: PathBuf,
    /// When each grant was last used, by (subject, capability), and when
    /// that was last saved.
    usage: Mutex<Usage>,
}

/// What an agent's task does that counts against its action limit.
const ACTIONS: &[&str] = &[
    "capabilities.call",
    "os.permission.request",
    "os.command.suggest",
    "plan.submit",
    "plan.run",
    "context.propose",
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
    /// What the user asked for, as `wx do` passed it: sink values found
    /// in it count as the user's (m3-provenance.md).
    request: String,
    /// What first gave this task untrusted content, if anything has.
    tainted: Option<String>,
    /// The hosts its egress filter said it reached, each logged once.
    reached: std::collections::BTreeSet<String>,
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
        let (context, context_warning) =
            context::Store::open(config.state.join("context"), &config.context_key, now())?;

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
            models: config.models.clone(),
            runtime: config.runtime.clone(),
            confirm_wait: config.confirm_wait,
            tasks: Mutex::new(BTreeMap::new()),
            net,
            snapshots,
            context,
            settings_dir: config
                .policy
                .parent()
                .map_or_else(|| PathBuf::from("."), Path::to_path_buf),
            state_dir: config.state.clone(),
            usage: Mutex::new((load_usage(&config.state.join("usage.json")), 0)),
        };
        broker
            .policy
            .set_revoked(load_revoked(&config.state.join("revoked.json")));
        if let Some(w) = context_warning {
            eprintln!("capd: {w}");
            let me = Subject::user(std::process::id() as i32, broker.own_uid);
            broker.log(Record::new(&me, "context.open", &json!({})).finish("failed", Some(w)));
        }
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
            "net.reached" => self.net_reached(who, &request.params),
            "net.requests" => self.may_read_audit(who).map(|()| self.requests()),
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
            "context.add" | "context.update" | "context.delete" | "context.restore"
            | "context.all" | "context.wall" | "context.walls" => {
                self.context_user(who, &request.method, &request.params)
            }
            "context.list" | "context.read" | "context.propose" => {
                self.context_agent(who, &request.method, &request.params)
            }
            "permissions.list" => self.permissions_list(who, &request.params),
            "permissions.expired" => self.permissions_expired(who),
            "permissions.revoke" | "permissions.restore" => {
                self.permissions_change(who, &request.method, &request.params)
            }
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
        let request = match params.get("request") {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(s)) if s.len() <= 4000 => s.clone(),
            Some(_) => {
                return Err(rpc::Error::new(
                    rpc::INVALID_PARAMS,
                    "request is the user's words, at most 4000 bytes",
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
                request: request.clone(),
                tainted: None,
                reached: std::collections::BTreeSet::new(),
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
                            "request": (!request.is_empty()).then_some(&request),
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

    /// `net.reached`: the launcher's egress filter says the task reached
    /// HOST (its connection is open). Logged once per host per task, at
    /// most `MAX_REACHED` hosts, as the host name alone. Like `net.decide`,
    /// only the user who started the task may tell, and it only writes the
    /// log: no answer or rule changes (m3-timeline.md §10).
    fn net_reached(&self, who: &Subject, params: &Value) -> Result<Value, rpc::Error> {
        if who.is_agent() {
            return Err(not_permitted("net.reached"));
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
        let agent = {
            let mut tasks = self.tasks.lock().unwrap_or_else(|p| p.into_inner());
            match tasks.get_mut(task) {
                Some(t) if t.uid == who.uid => {
                    if t.reached.contains(&host) || t.reached.len() >= MAX_REACHED {
                        return Ok(json!({ "recorded": false }));
                    }
                    t.reached.insert(host.clone());
                    t.agent.clone()
                }
                _ => return Err(not_permitted("net.reached")),
            }
        };
        let input = json!({ "task": task, "agent": agent, "host": host });
        self.log(Record::new(who, "net.reached", &input).finish("ok", None));
        Ok(json!({ "recorded": true }))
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
        let reason = text_param(params, "reason", 500)?;
        // Secrets are never offered in a prompt (m3-permissions.md): refused
        // outright, so a manipulated agent can't put them in front of the user.
        let secret = if kind == "context" && SENSITIVE_CATEGORIES.contains(&target.as_str()) {
            Some(format!(
                "the {target} category can only be granted deliberately, in the policy or Settings, never through a prompt"
            ))
        } else if names_protected(&target) || names_protected(&reason) {
            Some(
                "protected locations (keys, tokens, browser profiles) are never offered in a prompt"
                    .to_owned(),
            )
        } else {
            None
        };
        if let Some(why) = secret {
            let input = json!({ "kind": kind, "target": target });
            self.log(
                Record::new(who, "os.permission.request", &input)
                    .finish("denied", Some(why.clone())),
            );
            return Err(rpc::Error::new(rpc::NOT_PERMITTED, why));
        }
        let ok = match kind {
            "net" => net::valid_host(&target),
            "call" => self.registry.capabilities.get(&target).is_some_and(|c| {
                c.manifest.confirmation == "always" && c.manifest.applied_by == AppliedBy::Capd
            }),
            "context" => context::CATEGORIES.contains(&target.as_str()),
            "tool" => self.askable_target(&target),
            _ => false,
        };
        if !ok {
            return Err(rpc::Error::new(
                rpc::INVALID_PARAMS,
                "kind is net (target a host), call (target a capability that needs approval), \
                 context (target a category) or tool (target a tool you may ask for, \
                 with @folder where it works in folders)",
            ));
        }
        let mut detail = json!({ "reason": reason });
        if let Some(by) = self.tainted_by(who) {
            detail["tainted_by"] = by.into();
        }
        // A tool's answer is spent by the call, so asking ahead never waits:
        // an answer to "once" would be used up here.
        if kind == "tool" {
            let params = json!({ "wait_ms": 0 });
            return self.ask_user(who, kind, &agent, &project, &target, detail, &params);
        }
        self.ask_user(who, kind, &agent, &project, &target, detail, params)
    }

    /// Whether `target` is `CAPABILITY` or `CAPABILITY@FOLDER` for a tool
    /// that agents may ask for, and that doesn't ask at every call anyway.
    fn askable_target(&self, target: &str) -> bool {
        let (id, folder) = match target.split_once('@') {
            Some((id, folder)) => (id, Some(folder)),
            None => (target, None),
        };
        let Some(m) = self.registry.capabilities.get(id).map(|c| &c.manifest) else {
            return false;
        };
        let mut folders = m.resources.iter().filter(|r| named_folder(r));
        let folder_ok = match (folders.next(), folder) {
            (None, None) => true,
            (Some(r), Some(f)) => r.locations.contains_key(f),
            _ => false,
        };
        m.agent_request && m.confirmation == "never" && folder_ok
    }

    /// Whether `who` is a sandboxed agent that may ask for `m` (ADR-0028).
    fn may_ask(&self, who: &Subject, m: &Manifest) -> bool {
        m.agent_request && self.agent_task(who).is_some()
    }

    /// An askable tool the policy doesn't grant: the user's remembered
    /// answer for this tool and folder, or a request for one.
    fn tool_permission(
        &self,
        who: &Subject,
        m: &Manifest,
        input: &Value,
    ) -> Result<(), rpc::Error> {
        let (agent, project) = self.agent_task(who).ok_or_else(|| not_permitted(&m.id))?;
        let target = tool_target(m, input);
        let verdict = self.net.decide(
            "tool",
            &agent,
            &project,
            &who.task,
            &target,
            json!({ "input": input }),
            now(),
            self.confirm_wait,
        );
        match verdict {
            Verdict::Allow(_) => Ok(()),
            Verdict::Deny => Err(rpc::Error::new(
                rpc::NOT_PERMITTED,
                format!("the user said no to {target}"),
            )),
            Verdict::Pending(id) => Err(rpc::Error::with_data(
                rpc::NOT_PERMITTED,
                format!(
                    "{target} needs the user's permission; they can run `wx allow {id}` in their own terminal, \
                     then call again"
                ),
                json!({ "request": id }),
            )),
        }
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
        let mut detail = json!({ "reason": reason });
        if let Some(by) = self.tainted_by(who) {
            detail["tainted_by"] = by.into();
        }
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
        let destroys = self.net.pending(id).is_some_and(|(kind, target)| {
            let id = target.split('@').next().unwrap_or("");
            kind == "tool"
                && self.registry.capabilities.get(id).is_some_and(|c| {
                    c.manifest
                        .resources
                        .iter()
                        .any(|r| r.destroys.is_some() || r.kind == ResourceKind::Trash)
                })
        });
        if destroys && allowed && scope == Scope::Always {
            return Err(rpc::Error::new(
                rpc::INVALID_PARAMS,
                "a tool that changes or removes files can be allowed for a project at most",
            ));
        }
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

    /// What's waiting for the user, a tool named as its manifest names it.
    fn requests(&self) -> Value {
        let mut list = self.net.requests();
        for q in list["requests"].as_array_mut().into_iter().flatten() {
            if q["kind"] != "tool" {
                continue;
            }
            let target = q["host"].as_str().unwrap_or("");
            let id = target.split_once('@').map_or(target, |(id, _)| id);
            if let Some(c) = self.registry.capabilities.get(id) {
                q["name"] = c.manifest.name.clone().into();
            }
        }
        list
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
            .filter(|c| {
                self.policy.may_discover(who, &c.manifest.id, now) || self.may_ask(who, &c.manifest)
            })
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
        if let Ok(r) = &result
            && r["provenance"]["output_trust"] == "untrusted"
        {
            self.taint(who, &format!("{capability}'s output"));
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
        let agent = who.id.strip_prefix("agent/").unwrap_or("");
        let request = {
            let tasks = self.tasks.lock().unwrap_or_else(|p| p.into_inner());
            tasks
                .get(&who.task)
                .map(|t| t.request.clone())
                .unwrap_or_default()
        };
        let granted = |category: &str| self.context_granted(who, category, now);
        // A context reference must be one this task's agent may read, and
        // name a string.
        let check_context = |id: &str, path: &str| -> Result<(), String> {
            let item = self
                .context
                .peek(agent, id, &granted, now)
                .map_err(|_| format!("no such context item: {id}"))?;
            if item.value.pointer(path).is_some_and(Value::is_string) {
                Ok(())
            } else {
                Err(format!("context item {id} has no string at {path}"))
            }
        };
        let trust_of = |id: &str| {
            self.context
                .peek(agent, id, &granted, now)
                .map_or_else(|_| "unknown".to_owned(), |i| i.trust)
        };
        let mut outputs: Vec<Value> = Vec::new();
        let mut untrusted: Vec<bool> = Vec::new();
        let mut names: Vec<&str> = Vec::new();
        let mut flags: Vec<Value> = Vec::new();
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
            let checked = plan::check_step(s, n, &outputs, &m.input_schema, &check_context)
                .map_err(invalid)?;
            schema::validate(&m.input_schema, &checked)
                .map_err(|e| invalid(format!("step {n}: {e}")))?;
            flags.extend(plan::sink_flags(
                n, s, &m.sinks, &request, &untrusted, &names, &trust_of,
            ));
            untrusted.push(plan::output_untrusted(
                s,
                m.output_trust == Trust::Untrusted,
                &untrusted,
                &trust_of,
            ));
            outputs.push(plan::output_schema(s, &m.output_schema));
            names.push(&m.id);
            class = class.max(m.effect_class);
            confirm |= m.confirmation == "always";
        }
        let needs_approval = class > MAX_V0_CLASS || confirm || !flags.is_empty();
        let id = plan::id(&steps);
        let shown: Vec<Value> = steps.iter().map(plan::shown).collect();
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
                        flags: flags.clone(),
                    },
                );
            }
        }
        let entry = json!({ "plan": id, "steps": shown, "effect_class": class_name(class),
                            "flags": flags });
        self.log(Record::new(who, "plan.submit", &entry).finish("ok", None));
        Ok(
            json!({ "plan": id, "steps": shown.len(), "effect_class": class_name(class),
                   "needs_approval": needs_approval, "flags": flags }),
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
            let steps: Vec<Value> = p.steps.iter().map(plan::shown).collect();
            let wait = params
                .get("wait_ms")
                .and_then(Value::as_u64)
                .map_or(self.confirm_wait, Duration::from_millis)
                .min(self.confirm_wait);
            let detail = json!({ "steps": steps, "effect_class": class_name(p.class),
                                 "flags": p.flags });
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
        let reader = who.id.strip_prefix("agent/").unwrap_or("").to_owned();
        let id_of_plan = id.to_owned();
        // A context reference is read again, as the task's agent, when the
        // step runs: an item deleted or hidden since submit fails the step.
        let read_context = |id: &str, path: &str| -> Result<Value, String> {
            let now = now();
            let granted = |category: &str| self.context_granted(who, category, now);
            let item = self
                .context
                .read(reader.as_str(), id, &granted, now)
                .map_err(|_| format!("context item {id} is gone or no longer readable"))?;
            self.log(
                Record::new(
                    who,
                    "context.read",
                    &json!({ "id": id, "plan": id_of_plan }),
                )
                .finish("ok", None),
            );
            item["value"]
                .pointer(path)
                .filter(|v| v.is_string())
                .cloned()
                .ok_or_else(|| format!("context item {id} has no string at {path}"))
        };
        // One call: the step's input filled in (with `item` for a repeated
        // step), checked and run as the user. The user's approval of the
        // whole plan stands in for each call's confirmation.
        let call_once = |n: usize,
                         s: &plan::Step,
                         outputs: &[Value],
                         item: Option<(usize, &Value)>|
         -> Result<Value, String> {
            let input = plan::fill(&s.input, outputs, item.map(|i| i.1), &read_context)?;
            let mut record = Record::new(who, &s.capability, &input);
            record.entry.insert("plan".into(), id.into());
            record.entry.insert("step".into(), n.into());
            if let Some((k, _)) = item {
                record.entry.insert("repeat".into(), k.into());
            }
            match self.call_inner(&user, &s.capability, &input, Vec::new(), &mut record) {
                Ok(r) => {
                    self.log(record.finish("ok", None));
                    Ok(r)
                }
                Err(e) => {
                    let outcome = record.outcome;
                    self.log(record.finish(outcome, Some(e.message.clone())));
                    Err(e.message)
                }
            }
        };
        let mut outputs = Vec::new();
        let mut results = Vec::new();
        let mut calls = 0;
        for (n, s) in p.steps.iter().enumerate() {
            let failed = |e: String| json!({ "capability": s.capability, "ok": false, "error": e });
            let Some(f) = &s.for_each else {
                calls += 1;
                match call_once(n, s, &outputs, None) {
                    Ok(r) => {
                        outputs.push(r["output"].clone());
                        results.push(json!({ "capability": s.capability, "ok": true,
                                             "output": r["output"], "provenance": r["provenance"] }));
                        continue;
                    }
                    Err(e) => {
                        results.push(failed(e));
                        break;
                    }
                }
            };
            // A repeated step: checked as a whole before any of it runs.
            let items = match plan::each_items(f, &outputs) {
                Ok(items) if calls + items.len() > plan::MAX_CALLS => Err(format!(
                    "it would repeat {} times after {calls} calls, and a plan makes at most {} calls; none of it ran",
                    items.len(),
                    plan::MAX_CALLS
                )),
                other => other,
            };
            let items = match items {
                Ok(items) => items,
                Err(e) => {
                    results.push(failed(e));
                    break;
                }
            };
            let mut outs = Vec::new();
            let mut provenance = Vec::new();
            let mut error = None;
            for (k, item) in items.iter().enumerate() {
                calls += 1;
                match call_once(n, s, &outputs, Some((k, item))) {
                    Ok(r) => {
                        outs.push(r["output"].clone());
                        provenance.push(r["provenance"].clone());
                    }
                    Err(e) => {
                        error = Some(format!("repetition {} of {}: {e}", k + 1, items.len()));
                        break;
                    }
                }
            }
            if let Some(e) = error {
                let mut r = failed(e);
                r["repeats"] = outs.len().into();
                results.push(r);
                break;
            }
            let output = json!({ "items": outs });
            results.push(
                json!({ "capability": s.capability, "ok": true, "repeats": items.len(),
                                 "output": output, "provenance": provenance }),
            );
            outputs.push(output);
        }
        // The reply must fit in one message; later steps had the outputs.
        let size: usize = results.iter().map(|r| r.to_string().len()).sum();
        let dropped = size > plan::REPLY_BUDGET;
        if dropped {
            for r in &mut results {
                if let Some(o) = r.as_object_mut() {
                    o.remove("output");
                    o.remove("provenance");
                }
            }
        }
        let mut reply = json!({ "plan": id, "completed": outputs.len(), "of": p.steps.len(),
                                "results": results });
        if dropped {
            reply["outputs_dropped"] = true.into();
        }
        Ok(reply)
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
            .filter(|c| {
                self.policy.may_discover(who, capability, now) || self.may_ask(who, &c.manifest)
            })
            .ok_or_else(|| not_permitted(capability))?;
        let m = &cap.manifest;

        record.outcome = "invalid";
        schema::validate(&m.input_schema, input)
            .map_err(|e| rpc::Error::new(rpc::INVALID_PARAMS, e))?;

        record.outcome = "denied";
        // A grant in the policy decides, limits and all. Without one, an
        // askable tool goes to the user: here, or at its own confirmation
        // for a tool that asks at every call.
        if self.policy.may_discover(who, capability, now) {
            if let Decision::Deny(reason) = self.policy.decide(who, capability, input, now) {
                return Err(rpc::Error::new(rpc::NOT_PERMITTED, reason));
            }
            self.used_grant(&who.id, capability, now);
        } else if m.confirmation != "always" {
            self.tool_permission(who, m, input)?;
        }
        // A sink request the user answered stands in for the confirmation
        // (it's stricter: never remembered), so a call isn't asked about twice.
        let asked = who.is_agent()
            && !m.sinks.is_empty()
            && self.check_sinks(who, capability, &m.sinks, input)?;
        let applied = match m.confirmation.as_str() {
            "always" if !(asked && m.applied_by == AppliedBy::Capd) => {
                self.confirm(who, capability, input, m.applied_by)?
            }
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
        // Each directory handle's real path, for a provider that must write
        // it down (a trash entry's Path=, ADR-0024); never opened by it.
        let mut paths = BTreeMap::new();
        let mut undo: Option<String> = None;
        let mut handles: Vec<Option<OwnedFd>> = handles.into_iter().map(Some).collect();
        for r in &m.resources {
            record.outcome = "invalid";
            if matches!(
                r.kind,
                ResourceKind::System
                    | ResourceKind::SshAgent
                    | ResourceKind::Model
                    | ResourceKind::Session
            ) {
                continue; // no handle: the sandbox gets them bound in instead
            }
            if r.kind == ResourceKind::Trash {
                record.outcome = "failed";
                let home = self
                    .home(who.uid)
                    .map_err(|e| rpc::Error::new(rpc::PROVIDER_FAILED, e))?;
                let (fd, path) =
                    open_trash(&home).map_err(|e| rpc::Error::new(rpc::PROVIDER_FAILED, e))?;
                paths.insert(TRASH_HANDLE.to_owned(), path);
                granted.insert(TRASH_HANDLE.to_owned(), fd);
                continue;
            }
            let value = input
                .pointer(&r.from_input)
                .expect("required by the schema");
            let fd = match r.kind {
                ResourceKind::System
                | ResourceKind::SshAgent
                | ResourceKind::Model
                | ResourceKind::Session
                | ResourceKind::Trash => {
                    unreachable!("skipped above")
                }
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
                    if let Ok(p) = self.location_path(who, location) {
                        paths.insert(r.from_input.clone(), p);
                    }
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
        // The model task lasts as long as this connection: until the call's
        // done.
        let (_model_task, model) = match m.needs_model() {
            false => (None, None),
            true => {
                let (c, socket) = self.open_model_task().map_err(|e| {
                    record.outcome = "failed";
                    rpc::Error::new(rpc::PROVIDER_FAILED, e)
                })?;
                (Some(c), Some(socket))
            }
        };
        let session = match m.needs_session() {
            None => None,
            Some(access) => {
                let home = self.home(who.uid).map_err(|e| {
                    record.outcome = "failed";
                    rpc::Error::new(rpc::PROVIDER_FAILED, e)
                })?;
                let s = sandbox::Session {
                    home,
                    runtime: self.runtime.clone(),
                    write: access == crate::manifest::Access::Write,
                };
                sandbox::prepare_session(&s);
                Some(s)
            }
        };
        let extras = sandbox::Extras {
            system: m.needs_system(),
            ssh,
            model,
            session,
            paths,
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

    /// Marks an agent's task as having seen untrusted content, once, for
    /// the rest of the task (m3-provenance.md).
    fn taint(&self, who: &Subject, by: &str) {
        let newly = {
            let mut tasks = self.tasks.lock().unwrap_or_else(|p| p.into_inner());
            match tasks.get_mut(&who.task) {
                Some(t) if t.tainted.is_none() => {
                    t.tainted = Some(by.to_owned());
                    true
                }
                _ => false,
            }
        };
        if newly {
            let input = json!({ "task": who.task, "by": by });
            self.log(Record::new(who, "task.tainted", &input).finish("ok", None));
        }
    }

    fn tainted_by(&self, who: &Subject) -> Option<String> {
        let tasks = self.tasks.lock().unwrap_or_else(|p| p.into_inner());
        tasks.get(&who.task).and_then(|t| t.tainted.clone())
    }

    /// A tainted task's call with sink values waits for the user, every
    /// time: the values may have come from the untrusted content.
    fn check_sinks(
        &self,
        who: &Subject,
        capability: &str,
        sinks: &[String],
        input: &Value,
    ) -> Result<bool, rpc::Error> {
        let Some(by) = self.tainted_by(who) else {
            return Ok(false);
        };
        let values: Map<String, Value> = sinks
            .iter()
            .filter_map(|s| input.pointer(s).map(|v| (s.clone(), v.clone())))
            .filter(|(_, v)| match v {
                Value::Null => false,
                Value::String(s) => !s.is_empty(),
                Value::Array(a) => !a.is_empty(),
                _ => true,
            })
            .collect();
        if values.is_empty() {
            return Ok(false);
        }
        let (agent, project) = self
            .agent_task(who)
            .ok_or_else(|| not_permitted(capability))?;
        // The request is for these exact values, so an answer can't be
        // spent on a different recipient.
        let subject = format!(
            "{capability}@{}",
            &crate::sha256_hex(Value::Object(values.clone()).to_string().as_bytes())[..16]
        );
        let detail = json!({ "capability": capability, "sinks": values, "input": input,
                             "tainted_by": by,
                             "why": format!("this task has read untrusted content ({by}), which may have chosen these values") });
        match self.net.decide(
            "sink",
            &agent,
            &project,
            &who.task,
            &subject,
            detail,
            now(),
            self.confirm_wait,
        ) {
            Verdict::Allow(_) => Ok(true),
            Verdict::Deny => Err(rpc::Error::new(
                rpc::NOT_PERMITTED,
                format!("the user said no to {capability} with these values"),
            )),
            Verdict::Pending(id) => Err(rpc::Error::with_data(
                rpc::NOT_PERMITTED,
                format!(
                    "{capability} with these values needs the user's approval, because this task \
                     has read untrusted content; they can run `wx allow {id}` in their own terminal, then call again"
                ),
                json!({ "request": id }),
            )),
        }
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
                    "{capability} needs the user's approval; they can run `wx allow {id}` in their own terminal, then call again"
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
    /// A location's real path: under the caller's home, or the project.
    fn location_path(&self, who: &Subject, location: &str) -> Result<String, String> {
        match location.strip_prefix("~/") {
            Some(rel) => Ok(self.home(who.uid)?.join(rel).display().to_string()),
            None => self
                .agent_task(who)
                .map(|(_, project)| project)
                .filter(|p| p.starts_with('/'))
                .ok_or_else(|| "only an agent's task has a project".into()),
        }
    }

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

    /// Opens a task on the model service for one call of a provider with a
    /// `model` resource. The task is closed when the returned client is
    /// dropped.
    fn open_model_task(&self) -> Result<(crate::client::Client, PathBuf), String> {
        let control = self
            .models
            .as_ref()
            .ok_or("no model service is set up for capd (capd --models)")?;
        let mut c = crate::client::Client::connect(control).map_err(|e| {
            format!(
                "the model service isn't running at {} ({e})",
                control.display()
            )
        })?;
        let n = MODEL_TASKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let task = format!("reader-{}-{n}", std::process::id());
        let r = c
            .request(
                "model.open",
                json!({ "agent": "reader", "task": task }),
                &[],
            )
            .map_err(|e| format!("the model service refused: {}", e.message))?;
        let socket = r["socket"]
            .as_str()
            .ok_or("the model service gave no task socket")?;
        Ok((c, PathBuf::from(socket)))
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

    /// The user's context methods (main socket only).
    fn context_user(
        &self,
        who: &Subject,
        method: &str,
        params: &Value,
    ) -> Result<Value, rpc::Error> {
        let record = Record::new(who, method, &json!({}));
        if who.is_agent() {
            let e = rpc::Error::new(rpc::NOT_PERMITTED, format!("{method} is for the user only"));
            self.log(record.finish("denied", Some(e.message.clone())));
            return Err(e);
        }
        self.owner_only(who, method)?;
        let now = now();
        let id_of = |p: &Value| p.get("id").and_then(Value::as_str).unwrap_or("").to_owned();
        let result = match method {
            "context.add" => self.context.add(params, now).map(|(id, category)| {
                (
                    json!({ "id": id }),
                    json!({ "id": id, "category": category }),
                )
            }),
            "context.update" => self.context.update(params, now).map(|category| {
                (
                    json!({}),
                    json!({ "id": id_of(params), "category": category }),
                )
            }),
            "context.delete" => self.context.delete(&id_of(params), now).map(|category| {
                (
                    json!({}),
                    json!({ "id": id_of(params), "category": category }),
                )
            }),
            // Settings' Undo after a Delete: the item as it was.
            "context.restore" => self.context.restore(&id_of(params), now).map(|category| {
                (
                    json!({}),
                    json!({ "id": id_of(params), "category": category }),
                )
            }),
            "context.wall" => self.context.wall(params, now).map(|()| {
                let logged = json!({ "reader": params.get("reader"), "source": params.get("source"),
                    "walled": params.get("walled") });
                (json!({}), logged)
            }),
            "context.walls" => Ok((json!({ "walls": self.context.wall_list() }), json!({}))),
            _ => {
                let category = params.get("category").and_then(Value::as_str);
                self.context
                    .all(category, now)
                    .map(|items| (json!({ "items": items }), json!({ "category": category })))
            }
        };
        self.context_reply(record, result)
    }

    /// An agent's context methods (its task socket).
    fn context_agent(
        &self,
        who: &Subject,
        method: &str,
        params: &Value,
    ) -> Result<Value, rpc::Error> {
        let record = Record::new(who, method, &json!({}));
        let Some(agent) = who.id.strip_prefix("agent/") else {
            let e = rpc::Error::new(
                rpc::NOT_PERMITTED,
                format!("{method} is for agents; the user has context.all"),
            );
            self.log(record.finish("denied", Some(e.message.clone())));
            return Err(e);
        };
        let now = now();
        let granted = |category: &str| self.context_granted(who, category, now);
        // The task's project, as the launcher gave it: project facts are
        // shared there (ADR-0015).
        let project = self
            .agent_task(who)
            .map(|(_, p)| p)
            .filter(|p| !p.is_empty());
        let reader = context::Reader {
            agent,
            project: project.as_deref(),
        };
        let result = match method {
            "context.list" => {
                let category = params.get("category").and_then(Value::as_str);
                self.context
                    .list(reader, category, &granted, now)
                    .map(|items| {
                        if context::Store::any_untrusted(&items) {
                            self.taint(who, "untrusted context items");
                        }
                        let ids: Vec<&Value> = items.iter().map(|i| &i["id"]).collect();
                        let logged = json!({ "category": category, "ids": ids });
                        (json!({ "items": items }), logged)
                    })
            }
            "context.read" => {
                let id = params.get("id").and_then(Value::as_str).unwrap_or("");
                self.context.read(reader, id, &granted, now).map(|item| {
                    if item["trust"] == "untrusted_content" {
                        self.taint(who, &format!("context item {id}"));
                    }
                    (json!({ "item": item }), json!({ "id": id }))
                })
            }
            _ => self
                .context
                .propose(
                    reader,
                    params,
                    &granted,
                    self.tainted_by(who).is_some(),
                    now,
                )
                .map(|(id, category)| {
                    (
                        json!({ "id": id }),
                        json!({ "id": id, "category": category }),
                    )
                }),
        };
        self.context_reply(record, result)
    }

    /// Logs a context call (ids and categories, never values) and replies.
    fn context_reply(
        &self,
        record: Record,
        result: Result<(Value, Value), context::Error>,
    ) -> Result<Value, rpc::Error> {
        match result {
            Ok((reply, logged)) => {
                let mut r = record;
                r.entry.insert("input".into(), logged);
                self.log(r.finish("ok", None));
                Ok(reply)
            }
            Err(e) => {
                let e = match e {
                    context::Error::Invalid(m) => rpc::Error::new(rpc::INVALID_PARAMS, m),
                    context::Error::NotFound => {
                        rpc::Error::new(rpc::NOT_FOUND, "no such context item")
                    }
                    context::Error::Full => rpc::Error::new(
                        rpc::NOT_PERMITTED,
                        format!(
                            "the context store holds at most {} items",
                            context::MAX_ITEMS
                        ),
                    ),
                    context::Error::Internal(m) => rpc::Error::new(rpc::INTERNAL, m),
                };
                self.log(record.finish("denied", Some(e.message.clone())));
                Err(e)
            }
        }
    }

    /// Records that a grant decided something, saving at most once a minute.
    fn used_grant(&self, subject: &str, capability: &str, now: u64) {
        let mut usage = self.usage.lock().unwrap_or_else(|p| p.into_inner());
        usage
            .0
            .insert((subject.to_owned(), capability.to_owned()), now);
        if now.saturating_sub(usage.1) >= 60 {
            usage.1 = now;
            let grants: Vec<Value> = usage
                .0
                .iter()
                .map(|((s, c), t)| json!({ "subject": s, "capability": c, "used": t }))
                .collect();
            if let Err(e) = write_json(
                &self.state_dir.join("usage.json"),
                &json!({ "grants": grants }),
            ) {
                eprintln!("capd: {e}");
            }
        }
    }

    /// Whether `who` may read a context category: a policy grant, or the
    /// user's answer to the agent's request for it.
    fn context_granted(&self, who: &Subject, category: &str, now: u64) -> bool {
        let pseudo = context::grant_for(category);
        if self.policy.may_discover(who, &pseudo, now) {
            self.used_grant(&who.id, &pseudo, now);
            return true;
        }
        let Some((agent, project)) = self.agent_task(who) else {
            return false;
        };
        self.net
            .lookup("context", &agent, &project, &who.task, category, now)
            == Some(true)
    }

    /// `permissions.list {by, agent?, resource?}`: every permission, from
    /// the policy, remembered answers and trusted projects.
    fn permissions_list(&self, who: &Subject, params: &Value) -> Result<Value, rpc::Error> {
        self.owner_only(who, "permissions.list")?;
        let now = now();
        let by = params.get("by").and_then(Value::as_str).unwrap_or("agent");
        if !matches!(by, "agent" | "resource") {
            return Err(rpc::Error::new(
                rpc::INVALID_PARAMS,
                "by is agent or resource",
            ));
        }
        let agent = params.get("agent").and_then(Value::as_str);
        let resource = params.get("resource").and_then(Value::as_str);
        let mut list = Vec::new();
        {
            let usage = self.usage.lock().unwrap_or_else(|p| p.into_inner());
            for g in &self.policy.grants {
                if self.policy.is_revoked(&g.subject, &g.capability) {
                    continue;
                }
                let name = g.subject.strip_prefix("agent/").unwrap_or(&g.subject);
                list.push(json!({
                    "kind": "grant", "agent": name, "target": g.capability,
                    "where": if g.task == "*" { Value::Null } else { json!(format!("task {}", g.task)) },
                    "allowed": true, "source": "policy", "granted": null,
                    "last_used": usage.0.get(&(g.subject.clone(), g.capability.clone())),
                    "expires": g.expires_unix,
                }));
            }
        }
        for r in self.net.rules(now) {
            let project = r["project"].as_str().unwrap_or("");
            list.push(json!({
                "kind": r["kind"], "agent": r["agent"], "target": r["host"],
                "where": if project.is_empty() { Value::Null } else { json!(project) },
                "allowed": r["allowed"], "source": "answer", "granted": null,
                "last_used": r["used"], "expires": r["expires"],
            }));
        }
        let trusted =
            std::fs::read_to_string(self.settings_dir.join("trusted")).unwrap_or_default();
        for line in trusted.lines() {
            if let Some((a, path)) = line.split_once('\t') {
                list.push(json!({
                    "kind": "project", "agent": a, "target": path, "where": path,
                    "allowed": true, "source": "settings", "granted": null,
                    "last_used": null, "expires": null,
                }));
            }
        }
        list.retain(|e| {
            agent.is_none_or(|a| e["agent"] == a) && resource.is_none_or(|r| e["target"] == r)
        });
        let key = |e: &Value, k: &str| e[k].as_str().unwrap_or("").to_owned();
        list.sort_by_key(|e| match by {
            "resource" => (key(e, "target"), key(e, "agent")),
            _ => (key(e, "agent"), key(e, "target")),
        });
        Ok(json!({ "by": by, "permissions": list }))
    }

    fn permissions_expired(&self, who: &Subject) -> Result<Value, rpc::Error> {
        self.owner_only(who, "permissions.expired")?;
        let list: Vec<Value> = self
            .net
            .expired(now())
            .iter()
            .map(|r| {
                json!({ "kind": r["kind"], "agent": r["agent"], "target": r["host"],
                        "where": r["project"], "allowed": r["allowed"],
                        "last_used": r["used"], "expired": r["expired"] })
            })
            .collect();
        Ok(json!({ "permissions": list }))
    }

    /// `permissions.revoke` and `permissions.restore {kind, agent, target, where?}`.
    fn permissions_change(
        &self,
        who: &Subject,
        method: &str,
        params: &Value,
    ) -> Result<Value, rpc::Error> {
        self.owner_only(who, method)?;
        let s = |k: &str| params.get(k).and_then(Value::as_str).unwrap_or("");
        let (kind, agent, target) = (s("kind"), s("agent"), s("target"));
        let place = params.get("where").and_then(Value::as_str);
        if !identity::valid_agent_name(agent) || target.is_empty() {
            return Err(rpc::Error::new(
                rpc::INVALID_PARAMS,
                "params are {kind, agent, target, where?}",
            ));
        }
        let internal = |e: String| rpc::Error::new(rpc::INTERNAL, e);
        let n = match (method, kind) {
            ("permissions.revoke", "grant") => {
                let n = self.policy.revoke(&format!("agent/{agent}"), target);
                let list: Vec<Value> = self
                    .policy
                    .revoked()
                    .iter()
                    .map(|(s, c)| json!({ "subject": s, "capability": c }))
                    .collect();
                write_json(
                    &self.state_dir.join("revoked.json"),
                    &json!({ "revoked": list }),
                )
                .map_err(internal)?;
                n
            }
            ("permissions.revoke", "net" | "call" | "context" | "ask" | "tool") => self
                .net
                .revoke(kind, agent, target, place)
                .map_err(internal)?,
            ("permissions.restore", "net" | "call" | "context" | "ask" | "tool") => self
                .net
                .restore(kind, agent, target, place, now())
                .map_err(internal)?,
            _ => {
                return Err(rpc::Error::new(
                    rpc::INVALID_PARAMS,
                    "kind is grant (revoke only), net, call, context or tool; projects change with `wx untrust`",
                ));
            }
        };
        let input = json!({ "kind": kind, "agent": agent, "target": target, "where": place });
        self.log(Record::new(who, method, &input).finish("ok", None));
        Ok(json!({ "changed": n }))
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

/// Context categories no prompt may offer: granted only deliberately
/// (m3-permissions.md).
const SENSITIVE_CATEGORIES: &[&str] = &["finance", "health", "identity", "credentials"];

/// Whether `text` names a protected location (`~/.ssh`, `.aws`, …), which
/// no prompt may offer.
fn names_protected(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    wx_sandbox::protected::LOCATIONS.iter().any(|l| {
        let p = l.path.to_ascii_lowercase();
        // As a word: `.ssh` in "~/.ssh/id_rsa" or "read .ssh", not in "my.sshd".
        text.match_indices(&p).any(|(at, _)| {
            let before = text[..at].chars().next_back();
            let after = text[at + p.len()..].chars().next();
            !before.is_some_and(|c| c.is_ascii_alphanumeric())
                && !after.is_some_and(|c| c.is_ascii_alphanumeric())
        })
    })
}

/// A directory resource whose folder the input names, such as `documents`.
fn named_folder(r: &Resource) -> bool {
    r.kind == ResourceKind::Directory && !r.from_input.is_empty() && !r.locations.is_empty()
}

/// What a tool permission is for: the tool, and the folder a call names.
fn tool_target(m: &Manifest, input: &Value) -> String {
    let mut target = m.id.clone();
    for r in m.resources.iter().filter(|r| named_folder(r)) {
        if let Some(folder) = input.pointer(&r.from_input).and_then(Value::as_str) {
            target.push('@');
            target.push_str(folder);
        }
    }
    target
}

fn load_usage(file: &Path) -> BTreeMap<(String, String), u64> {
    let v: Value = std::fs::read_to_string(file)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null);
    v["grants"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|g| {
            Some((
                (
                    g["subject"].as_str()?.to_owned(),
                    g["capability"].as_str()?.to_owned(),
                ),
                g["used"].as_u64()?,
            ))
        })
        .collect()
}

fn load_revoked(file: &Path) -> Vec<(String, String)> {
    let v: Value = std::fs::read_to_string(file)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null);
    v["revoked"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|g| {
            Some((
                g["subject"].as_str()?.to_owned(),
                g["capability"].as_str()?.to_owned(),
            ))
        })
        .collect()
}

/// Writes `value` to `file` through a temporary file, so it's never half
/// written.
fn write_json(file: &Path, value: &Value) -> Result<(), String> {
    let tmp = file.with_extension("tmp");
    std::fs::write(&tmp, value.to_string())
        .and_then(|()| std::fs::rename(&tmp, file))
        .map_err(|e| format!("can't save {}: {e}", file.display()))
}

/// A `file:read` handle must be open for reading, not just a path reference.
/// The user's home Trash, made (0700, with its `files` and `info`) when
/// it's missing, opened without following a symlink: its handle and path
/// (ADR-0024).
fn open_trash(home: &Path) -> Result<(OwnedFd, String), String> {
    let dir = home.join(TRASH_DIR);
    let shown = format!("~/{TRASH_DIR}");
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("can't make {shown}: {e}"))?;
    }
    match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(format!("can't make {shown}: {e}")),
    }
    let flags = OFlags::DIRECTORY | OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let fd = rustix::fs::open(&dir, flags, Mode::empty())
        .map_err(|e| format!("can't open {shown} (it must be a folder, not a symlink): {e}"))?;
    for sub in ["files", "info"] {
        match rustix::fs::mkdirat(&fd, sub, Mode::from_raw_mode(0o700)) {
            Ok(()) | Err(rustix::io::Errno::EXIST) => {}
            Err(e) => return Err(format!("can't make {shown}/{sub}: {e}")),
        }
    }
    Ok((fd, dir.display().to_string()))
}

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
