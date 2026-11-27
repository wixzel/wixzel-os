//! The broker: one JSON-RPC 2.0 request per packet, one thread per connection.

use std::collections::BTreeMap;
use std::os::fd::OwnedFd;
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rustix::fs::{Mode, OFlags};
use serde_json::{Map, Value, json};

use crate::audit::{self, Audit};
use crate::identity::{self, Subject};
use crate::manifest::{Registry, ResourceKind, class_name};
use crate::policy::{Decision, Policy};
use crate::rpc;
use crate::sandbox::{self, Failure};
use crate::schema;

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
}

pub struct Broker {
    registry: Registry,
    policy: Policy,
    audit: Mutex<Audit>,
    homes: Homes,
    own_uid: u32,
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

        let broker = Broker {
            registry,
            policy,
            audit: Mutex::new(audit),
            homes: config.homes.clone(),
            own_uid: rustix::process::getuid().as_raw(),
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
                broker.serve(conn);
                active.fetch_sub(1, Ordering::SeqCst);
            });
        }
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The error for a capability that doesn't exist or that the caller can't see.
/// Both look the same, so calls can't be used to discover what's installed.
fn not_permitted(capability: &str) -> rpc::Error {
    rpc::Error::new(
        rpc::NOT_PERMITTED,
        format!("{capability} isn't available to you"),
    )
}

impl Broker {
    fn serve(&self, conn: OwnedFd) {
        let Ok(peer) = wx_ipc::peer(&conn) else {
            return;
        };
        let who = identity::subject_for(peer.pid, peer.uid);
        loop {
            let message = match wx_ipc::recv(&conn) {
                Ok(Some(m)) => m,
                Ok(None) => return,
                Err(_) => {
                    let reply = rpc::error_reply(
                        &Value::Null,
                        rpc::Error::new(rpc::INVALID_REQUEST, "message too large"),
                    );
                    if wx_ipc::send(&conn, reply.as_bytes(), &[]).is_err() {
                        return;
                    }
                    continue;
                }
            };
            let reply = self.handle(&who, &message.bytes, message.handles);
            if wx_ipc::send(&conn, reply.as_bytes(), &[]).is_err() {
                return;
            }
        }
    }

    /// Handles one request and returns the serialized reply.
    pub fn handle(&self, who: &Subject, bytes: &[u8], handles: Vec<OwnedFd>) -> String {
        let request = match rpc::Request::parse(bytes) {
            Ok(r) => r,
            Err((id, err)) => return rpc::error_reply(&id, err),
        };
        let result = match request.method.as_str() {
            "capd.hello" => {
                Ok(json!({ "capd": crate::VERSION, "subject": who.id, "task": who.task }))
            }
            "capabilities.list" => Ok(self.list(who)),
            "capabilities.call" => self.call(who, &request.params, handles),
            "audit.tail" => self.audit_tail(who, &request.params),
            "audit.verify" => self.audit_verify(who),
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

    fn list(&self, who: &Subject) -> Value {
        let now = now();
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
        let result = self.call_inner(who, capability, &input, handles, &mut record);
        let (outcome, reason) = match &result {
            Ok(_) => ("ok", None),
            Err(e) => (record.outcome, Some(e.message.clone())),
        };
        self.log(record.finish(outcome, reason));
        result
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

        // Gather exactly the handles the manifest declares, and nothing else.
        record.outcome = "invalid";
        let mut granted = BTreeMap::new();
        let mut handles: Vec<Option<OwnedFd>> = handles.into_iter().map(Some).collect();
        for r in &m.resources {
            record.outcome = "invalid";
            if r.kind == ResourceKind::System {
                continue; // no handle: the sandbox gets its read-only view instead
            }
            let value = input
                .pointer(&r.from_input)
                .expect("required by the schema");
            let fd = match r.kind {
                ResourceKind::System => unreachable!("skipped above"),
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
                    let rel = r.locations[name]
                        .strip_prefix("~/")
                        .expect("checked at load");
                    record.outcome = "failed";
                    self.open_location(who, rel).map_err(|e| {
                        rpc::Error::new(rpc::PROVIDER_FAILED, format!("{name}: {e}"))
                    })?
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
        let output = sandbox::run(&cap.exec, input, granted, m.needs_system(), timeout).map_err(
            |f| match f {
                Failure::Provider { code, message } => {
                    rpc::Error::with_data(rpc::PROVIDER_FAILED, message, json!({ "code": code }))
                }
                Failure::Timeout => rpc::Error::new(
                    rpc::PROVIDER_FAILED,
                    format!("timed out after {} ms", m.limits.timeout_ms),
                ),
                Failure::BadReply(e) | Failure::Sandbox(e) => {
                    rpc::Error::new(rpc::PROVIDER_FAILED, e)
                }
            },
        )?;
        schema::validate(&m.output_schema, &output).map_err(|e| {
            rpc::Error::new(
                rpc::PROVIDER_FAILED,
                format!("the provider's output was rejected: {e}"),
            )
        })?;

        let provenance = json!({
            "capability": m.id, "version": m.version,
            "provider_sha256": m.provider.sha256, "requested_by": who.id,
            "output_trust": m.output_trust,
        });
        Ok(json!({ "output": output, "provenance": provenance }))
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

    /// Opens a named location. Writing happens through the directory handle
    /// (`mkdirat` and friends), so it's opened read-only either way.
    fn open_location(&self, who: &Subject, rel: &str) -> Result<OwnedFd, String> {
        let dir = self.home(who.uid)?.join(rel);
        let flags = OFlags::DIRECTORY | OFlags::RDONLY | OFlags::CLOEXEC;
        rustix::fs::open(&dir, flags, Mode::empty()).map_err(|e| match e {
            rustix::io::Errno::NOENT => format!("the folder ~/{rel} doesn't exist"),
            e => format!("can't open ~/{rel}: {e}"),
        })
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
