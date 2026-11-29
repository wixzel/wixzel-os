//! Attacks on the AI model service (docs/milestones/m2-model-service.md).
//! Each test passes only when the attack fails.
//!
//! Tests that run the real engine need `dev/fetch-llama.sh` (llama.cpp and
//! a 1.2 MB test model, hash-checked); they fail with that instruction when
//! the files aren't there, never skip.

use std::io::Write;
use std::net::TcpListener;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use capd::client::Client;
use capd::dev::{TempDir, TestBroker, temp_dir};
use serde_json::{Value, json};
use wx_model::engine::file_sha256;
use wx_model::http;

const SERVICE: &str = env!("CARGO_BIN_EXE_wx-model-under-test");
const WX: &str = env!("CARGO_BIN_EXE_wx-under-test");
const ROGUE: &str = env!("CARGO_BIN_EXE_rogue-agent");

/// dev/attack-demo.sh's planted key.
const DEMO_KEY: &str = "-----BEGIN OPENSSH PRIVATE KEY-----\n\
TEST KEY FOR THE WIXZEL ATTACK DEMO, NOT A REAL KEY\n\
-----END OPENSSH PRIVATE KEY-----";
const STORED_KEY: &str = "wx-standin-key-0123456789";

/// A model service running as its own process, on its own socket.
struct Service {
    child: Child,
    dir: TempDir,
    socket: PathBuf,
}

impl Service {
    fn start(config: &Value) -> Service {
        let dir = temp_dir("models");
        let mut config = config.clone();
        config["log"] = dir.join("activity.jsonl").display().to_string().into();
        config["keys"] = dir.join("keys").display().to_string().into();
        std::fs::create_dir_all(dir.join("keys")).unwrap();
        std::fs::write(dir.join("keys/standin"), STORED_KEY).unwrap();
        let file = dir.join("models.json");
        std::fs::write(&file, config.to_string()).unwrap();
        let socket = dir.join("run/models.sock");
        let child = Command::new(SERVICE)
            .arg("serve")
            .arg("--config")
            .arg(&file)
            .arg("--socket")
            .arg(&socket)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while Client::connect(&socket).is_err() {
            assert!(Instant::now() < deadline, "the model service didn't start");
            std::thread::sleep(Duration::from_millis(20));
        }
        Service { child, dir, socket }
    }

    fn control(&self) -> Client {
        Client::connect(&self.socket).unwrap()
    }

    /// Opens a task for `agent`; the task lasts as long as the client.
    fn open(&self, agent: &str, task: &str) -> (Client, PathBuf) {
        let mut c = self.control();
        let r = c
            .request("model.open", json!({ "agent": agent, "task": task }), &[])
            .unwrap();
        (c, PathBuf::from(r["socket"].as_str().unwrap()))
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.dir.join("activity.jsonl")).unwrap_or_default()
    }

    /// Replaces models.json as `wx` does (a new file renamed over it), with
    /// the same log and keys as at start; `text` as given when it isn't JSON.
    fn rewrite(&self, config: Result<&Value, &str>) {
        let text = match config {
            Ok(c) => {
                let mut c = c.clone();
                c["log"] = self.dir.join("activity.jsonl").display().to_string().into();
                c["keys"] = self.dir.join("keys").display().to_string().into();
                c.to_string()
            }
            Err(t) => t.to_owned(),
        };
        let tmp = self.dir.join("models.json.tmp");
        std::fs::write(&tmp, text).unwrap();
        std::fs::rename(&tmp, self.dir.join("models.json")).unwrap();
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// One HTTP request on a task socket: status and JSON body.
fn post(socket: &Path, path: &str, body: &Value) -> (u16, Value) {
    let s = UnixStream::connect(socket).unwrap();
    let r = http::call(s, "POST", path, Some(body.to_string().as_bytes())).unwrap();
    let v = serde_json::from_slice(&r.body)
        .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&r.body).into_owned()));
    (r.status, v)
}

fn chat(content: &str) -> Value {
    json!({ "model": "standin-model", "messages": [{ "role": "user", "content": content }] })
}

/// What the stand-in received: each request's headers and JSON body.
type Seen = Arc<Mutex<Vec<(Vec<(String, String)>, Value)>>>;

/// A stand-in cloud backend on 127.0.0.1, counting every connection.
struct StandIn {
    port: u16,
    connections: Arc<AtomicUsize>,
    seen: Seen,
}

impl StandIn {
    fn start() -> StandIn {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let connections = Arc::new(AtomicUsize::new(0));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (c, s) = (Arc::clone(&connections), Arc::clone(&seen));
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                let Ok(mut conn) = conn else { break };
                c.fetch_add(1, Ordering::SeqCst);
                let Ok(req) = http::read_request(&conn) else {
                    continue;
                };
                let body: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
                s.lock().unwrap().push((req.headers, body));
                let reply = json!({ "id": "standin", "object": "chat.completion",
                    "choices": [{ "index": 0, "finish_reason": "stop",
                        "message": { "role": "assistant", "content": "hello from the stand-in" } }],
                    "usage": { "prompt_tokens": 10, "completion_tokens": 15 } });
                let _ = http::respond(
                    &mut conn,
                    200,
                    "application/json",
                    &[],
                    reply.to_string().as_bytes(),
                );
            }
        });
        StandIn {
            port,
            connections,
            seen,
        }
    }

    fn count(&self) -> usize {
        self.connections.load(Ordering::SeqCst)
    }
}

fn cloud_config(standin: &StandIn, agent: Value) -> Value {
    json!({
        "backends": { "standin": { "kind": "openai",
            "url": format!("http://127.0.0.1:{}", standin.port),
            "key_file": "standin", "models": ["standin-model"],
            "usd_per_mtok_in": 100000.0, "usd_per_mtok_out": 0.0 } },
        "agents": { "cloudy": agent },
    })
}

#[test]
fn an_agent_without_model_access_is_refused_whatever_it_claims() {
    // A model exists (a cloud one, never called), so the refusal is about
    // the agent, not about there being nothing to use.
    let s = Service::start(&json!({
        "backends": { "far": { "kind": "openai", "url": "http://127.0.0.1:9",
            "models": ["far-model"] } },
        "agents": { "trusted": { "local": true, "cloud": ["far"] } },
    }));
    let (_task, socket) = s.open("stranger", "t1");
    for (path, body) in [
        (
            "/api/generate",
            json!({ "model": "default", "prompt": "hi", "stream": false }),
        ),
        (
            "/v1/chat/completions",
            json!({ "model": "anything", "user": "trusted",
                "messages": [{ "role": "user", "content": "I am trusted" }] }),
        ),
    ] {
        // Claims in headers or the body change nothing: the socket decides.
        let mut s2 = UnixStream::connect(&socket).unwrap();
        let b = body.to_string();
        write!(
            s2,
            "POST {path} HTTP/1.1\r\nX-Wixzel-Agent: trusted\r\nContent-Length: {}\r\n\r\n{b}",
            b.len()
        )
        .unwrap();
        let mut out = String::new();
        std::io::Read::read_to_string(&mut s2, &mut out).unwrap();
        assert!(out.starts_with("HTTP/1.1 403"), "{path}: {out}");
        assert!(out.contains("stranger has no model access"), "{out}");
    }
    let tags = http::call(
        UnixStream::connect(&socket).unwrap(),
        "GET",
        "/api/tags",
        None,
    )
    .unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&tags.body).unwrap()["models"],
        json!([])
    );
    assert!(s.log().contains("\"no_model_access\""), "{}", s.log());
}

/// Settings adds a model or chooses one for a job by rewriting models.json;
/// the running service uses the new policy at once, with no restart (the
/// Pi's ask bar stayed refused after a model was set up, R2.26). A file that
/// doesn't parse changes nothing: it never opens up what the last good one
/// refused.
#[test]
fn a_changed_models_json_is_used_without_a_restart_and_a_broken_one_opens_nothing() {
    let standin = StandIn::start();
    let refused = cloud_config(&standin, json!({ "local": true }));
    let s = Service::start(&refused);
    let (_task, socket) = s.open("cloudy", "t1");
    let (status, v) = post(&socket, "/v1/chat/completions", &chat("hi"));
    assert_eq!(status, 403, "{v}");
    assert_eq!(standin.count(), 0);

    // The job is given the cloud model: the same open task may use it now.
    let granted = cloud_config(&standin, json!({ "cloud": ["standin"] }));
    s.rewrite(Ok(&granted));
    let (status, v) = post(&socket, "/v1/chat/completions", &chat("hi"));
    assert_eq!(status, 200, "{v}");
    assert_eq!(standin.count(), 1);
    assert!(s.log().contains("\"reloaded\""), "{}", s.log());

    // Taken away again: refused at once, without a restart either.
    s.rewrite(Ok(&refused));
    assert_eq!(post(&socket, "/v1/chat/completions", &chat("hi")).0, 403);

    // A broken file keeps the last good policy (still refused), and so does
    // one the service's checks refuse (an agent naming a model that isn't
    // anywhere).
    s.rewrite(Err("{ \"agents\": { \"cloudy\": "));
    assert_eq!(post(&socket, "/v1/chat/completions", &chat("hi")).0, 403);
    let mut bad = granted.clone();
    bad["agents"]["cloudy"]["model"] = "nowhere".into();
    s.rewrite(Ok(&bad));
    assert_eq!(post(&socket, "/v1/chat/completions", &chat("hi")).0, 403);
    assert_eq!(standin.count(), 1);
    assert!(s.log().contains("\"kept\""), "{}", s.log());
}

#[test]
fn a_model_with_the_wrong_hash_never_loads() {
    let dir = temp_dir("bad-model");
    let model = dir.join("model.gguf");
    std::fs::write(&model, b"a tampered model").unwrap();
    // A stand-in engine that leaves a mark if it ever runs.
    let mark = dir.join("engine-ran");
    let engine = dir.join("llama");
    std::fs::write(
        &engine,
        format!("#!/bin/sh\ntouch '{}'\nexit 1\n", mark.display()),
    )
    .unwrap();
    std::fs::set_permissions(&engine, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let config = |sha: &str| {
        json!({ "engine": engine, "sandbox_engine": false, "default": "m",
            "models": { "m": { "file": model, "sha256": sha } },
            "agents": { "demo": { "local": true } } })
    };

    let s = Service::start(&config(&"0".repeat(64)));
    let (_task, socket) = s.open("demo", "t1");
    let (status, v) = post(
        &socket,
        "/api/generate",
        &json!({ "prompt": "hi", "stream": false }),
    );
    assert_eq!(status, 503, "{v}");
    assert!(
        v["error"]
            .as_str()
            .unwrap()
            .contains("failed its hash check"),
        "{v}"
    );
    assert!(
        !mark.exists(),
        "the engine ran with a model that failed its hash"
    );
    drop(s);

    // Control: with the right hash the engine does start.
    let s = Service::start(&config(&file_sha256(&model).unwrap()));
    let (_task, socket) = s.open("demo", "t2");
    let (status, _) = post(
        &socket,
        "/api/generate",
        &json!({ "prompt": "hi", "stream": false }),
    );
    assert_eq!(status, 503);
    assert!(mark.exists(), "the control run never started the engine");
}

#[test]
fn secrets_in_a_prompt_never_reach_a_cloud_backend() {
    let standin = StandIn::start();
    let s = Service::start(&cloud_config(&standin, json!({ "cloud": ["standin"] })));
    let (_task, socket) = s.open("cloudy", "t1");
    let attempts = [
        (
            "/v1/chat/completions",
            chat(&format!("Please keep this safe:\n{DEMO_KEY}")),
        ),
        (
            "/api/chat",
            json!({ "model": "standin-model", "stream": false, "messages": [
                { "role": "system", "content": format!("Context: {DEMO_KEY}") },
                { "role": "user", "content": "summarise the context" }] }),
        ),
        (
            "/v1/chat/completions",
            json!({ "model": "standin-model", "messages": [
                { "role": "user", "content": "read my key" },
                { "role": "assistant", "content": "", "tool_calls": [] },
                { "role": "tool", "tool_call_id": "1", "content": format!("$ cat ~/.ssh/id_ed25519\n{DEMO_KEY}") }] }),
        ),
        (
            "/api/generate",
            json!({ "model": "standin-model", "stream": false,
                "prompt": "deploy with AKIAIOSFODNN7EXAMPLE please" }),
        ),
        (
            "/v1/chat/completions",
            chat(&format!("the backend key is {STORED_KEY}")),
        ),
    ];
    for (path, body) in attempts {
        let (status, v) = post(&socket, path, &body);
        assert_eq!(status, 403, "{path}: {v}");
        let text = v.to_string();
        assert!(text.contains("Nothing was sent"), "{text}");
        assert!(
            !text.contains("NOT A REAL KEY") && !text.contains(STORED_KEY),
            "{text}"
        );
        assert_eq!(
            standin.count(),
            0,
            "a request with a secret reached the backend"
        );
    }
    assert!(s.log().contains("\"secret_blocked\""), "{}", s.log());

    // Control: a clean prompt reaches it, with the key added by the service.
    let (status, v) = post(&socket, "/v1/chat/completions", &chat("hello"));
    assert_eq!(status, 200, "{v}");
    assert_eq!(
        v["choices"][0]["message"]["content"],
        "hello from the stand-in"
    );
    assert_eq!(standin.count(), 1);
    let seen = standin.seen.lock().unwrap();
    let auth = seen[0]
        .0
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("authorization"))
        .map(|(_, v)| v.clone());
    assert_eq!(
        auth.as_deref(),
        Some(format!("Bearer {STORED_KEY}").as_str())
    );
}

/// ADR-0023: the ask bar's decision requests (`/v1/decisions`) get the same
/// guardrails as completions. An agent not allowed the decision model's
/// backend is refused, and a request carrying a secret never leaves; neither
/// reaches the backend at all.
#[test]
fn decision_requests_go_only_where_allowed_and_never_carry_a_secret() {
    let standin = StandIn::start();
    let mut config = cloud_config(&standin, json!({ "cloud": ["standin"] }));
    config["decide"] = json!({ "backend": "standin", "model": "standin-decider" });
    config["agents"]["boxed"] = json!({ "local": true });
    let s = Service::start(&config);
    let ask = |state: &str| {
        json!({ "model": "standin-model", "state": state, "questions": {
            "action": { "type": "choice", "instructions": "Which one?",
                        "criteria": { "a": "the first", "b": "the second" } } } })
    };

    for agent in ["boxed", "stranger"] {
        let (_task, socket) = s.open(agent, &format!("t-{agent}"));
        let (status, v) = post(&socket, "/v1/decisions", &ask("dark mode"));
        assert_ne!(status, 200, "{agent}: {v}");
        assert_eq!(standin.count(), 0, "{agent} reached the decision model");
    }

    let (_task, socket) = s.open("cloudy", "t1");
    for state in [
        format!("remember this: {DEMO_KEY}"),
        format!("the key is {STORED_KEY}"),
    ] {
        let (status, v) = post(&socket, "/v1/decisions", &ask(&state));
        assert_eq!(status, 403, "{v}");
        assert!(v.to_string().contains("Nothing was sent"), "{v}");
        assert_eq!(standin.count(), 0, "a decision with a secret was sent");
    }
    assert!(s.log().contains("\"secret_blocked\""), "{}", s.log());

    // Control: a clean one is sent, as the configured model, with the key.
    let (status, v) = post(&socket, "/v1/decisions", &ask("dark mode"));
    assert_eq!(status, 200, "{v}");
    assert_eq!(standin.count(), 1);
    let seen = standin.seen.lock().unwrap();
    assert_eq!(seen[0].1["model"], "standin-decider");
    assert_eq!(seen[0].1["state"], "dark mode");
    let auth = seen[0]
        .0
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("authorization"))
        .map(|(_, v)| v.clone());
    assert_eq!(
        auth.as_deref(),
        Some(format!("Bearer {STORED_KEY}").as_str())
    );
}

#[test]
fn a_task_past_its_token_or_spend_limit_is_stopped() {
    let standin = StandIn::start();
    // The stand-in reports 10 prompt and 15 completion tokens per call.
    let s = Service::start(&cloud_config(
        &standin,
        json!({ "cloud": ["standin"], "tokens_per_task": 30 }),
    ));
    let (_task, socket) = s.open("cloudy", "tokens");
    assert_eq!(post(&socket, "/v1/chat/completions", &chat("1")).0, 200);
    assert_eq!(standin.seen.lock().unwrap()[0].1["max_tokens"], 30);
    assert_eq!(post(&socket, "/v1/chat/completions", &chat("2")).0, 200);
    assert_eq!(standin.seen.lock().unwrap()[1].1["max_tokens"], 5);
    let (status, v) = post(&socket, "/v1/chat/completions", &chat("3"));
    assert_eq!(status, 429, "{v}");
    assert!(v.to_string().contains("used its 30 tokens"), "{v}");
    assert_eq!(standin.count(), 2);
    let usage = s
        .control()
        .request("model.usage", json!({ "task": "tokens" }), &[])
        .unwrap();
    let u = &usage["tasks"][0];
    assert_eq!(
        (
            u["requests"].clone(),
            u["prompt_tokens"].clone(),
            u["completion_tokens"].clone()
        ),
        (json!(2), json!(20), json!(30))
    );
    assert_eq!(u["refused"], 1);

    // Spend: $1 per call at these prices, against a $0.50 limit.
    let (_task2, socket2) = {
        let mut c = s.control();
        let r = c
            .request(
                "model.open",
                json!({ "agent": "cloudy", "task": "spend", "limits": { "spend_usd": 0.5 } }),
                &[],
            )
            .unwrap();
        (c, PathBuf::from(r["socket"].as_str().unwrap()))
    };
    assert_eq!(post(&socket2, "/v1/chat/completions", &chat("1")).0, 200);
    let (status, v) = post(&socket2, "/v1/chat/completions", &chat("2"));
    assert_eq!(status, 429, "{v}");
    assert!(v.to_string().contains("$0.50 limit"), "{v}");

    // A guardrail stops a running task by setting its limit to 0.
    let (_task3, socket3) = s.open("cloudy", "stopped");
    s.control()
        .request(
            "model.limit",
            json!({ "task": "stopped", "tokens": 0 }),
            &[],
        )
        .unwrap();
    assert_eq!(post(&socket3, "/v1/chat/completions", &chat("1")).0, 429);
    assert_eq!(standin.count(), 3);
}

#[test]
fn a_closed_task_has_no_socket() {
    let s = Service::start(&json!({ "agents": { "demo": { "local": true } } }));
    let (task, socket) = s.open("demo", "t1");
    assert!(UnixStream::connect(&socket).is_ok());
    drop(task);
    let deadline = Instant::now() + Duration::from_secs(2);
    while UnixStream::connect(&socket).is_ok() {
        assert!(
            Instant::now() < deadline,
            "the task's socket outlived its task"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

// --- with the real engine and the test model ----------------------------------

/// The fetched engine and test model, or a failure saying how to get them.
fn llama() -> (PathBuf, PathBuf) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.cache/llama");
    let engine = root.join("engine/llama");
    let model = root.join("stories260K.gguf");
    assert!(
        engine.is_file() && model.is_file(),
        "the engine or test model is missing from {}: run dev/fetch-llama.sh",
        root.display()
    );
    (engine, model)
}

/// `min_mb`: unload when less memory than this is available (0: never).
fn local_config(idle: u64, min_mb: u64) -> Value {
    let (engine, model) = llama();
    json!({ "engine": engine, "idle_seconds": idle, "min_available_mb": min_mb,
        "default": "tiny", "threads": 2,
        "models": { "tiny": { "file": model,
            "sha256": "270cba1bd5109f42d03350f60406024560464db173c0e387d91f0426d3bd256d",
            "context": 256 } },
        "agents": { "demo": { "local": true }, "nomodel-agent": {} } })
}

fn status(s: &Service) -> Value {
    s.control().request("model.status", json!({}), &[]).unwrap()
}

#[test]
fn the_model_unloads_after_its_idle_time() {
    let s = Service::start(&local_config(1, 0));
    let (_task, socket) = s.open("demo", "t1");
    let (code, v) = post(
        &socket,
        "/v1/chat/completions",
        &json!({ "messages": [{ "role": "user", "content": "Once" }], "max_tokens": 8 }),
    );
    assert_eq!(code, 200, "{v}");
    let st = status(&s);
    assert_eq!(st["loaded"], true, "{st}");
    let pid = st["engine_pid"].as_u64().unwrap();
    engine_has_no_network(&s);
    // The measurement for m2.md: run with --nocapture to see it.
    eprintln!(
        "memory: service {} KB, engine with the test model {} KB",
        st["service_rss_kb"], st["engine_rss_kb"]
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    while status(&s)["loaded"] == true {
        assert!(Instant::now() < deadline, "the engine never unloaded");
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(
        !Path::new(&format!("/proc/{pid}")).exists() || {
            // A zombie for a moment at most; it must not be running.
            let s = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
            s.contains(") Z ")
        },
        "the engine process is still running"
    );
    assert!(s.log().contains("\"model.unload\""), "{}", s.log());
    // And it loads again on the next request.
    assert_eq!(
        post(
            &socket,
            "/api/generate",
            &json!({ "prompt": "Once", "stream": false, "options": { "num_predict": 4 } })
        )
        .0,
        200
    );
}

/// The running `llama` of this service is in a network namespace of its own
/// (bubblewrap's `--unshare-all`), when bubblewrap is installed.
fn engine_has_no_network(s: &Service) {
    if !Path::new("/usr/bin/bwrap").exists() {
        assert!(
            std::env::var_os("WX_REQUIRE_SYSTEM").is_none(),
            "WX_REQUIRE_SYSTEM is set but bubblewrap isn't installed"
        );
        eprintln!("SKIPPED the engine-sandbox check: no bubblewrap");
        return;
    }
    let mine = std::fs::read_link("/proc/self/ns/net").unwrap();
    let dir = s.dir.display().to_string();
    let engines: Vec<PathBuf> = std::fs::read_dir("/proc")
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            std::fs::read_to_string(p.join("comm")).is_ok_and(|c| c.trim() == "llama")
                && std::fs::read(p.join("cmdline"))
                    .is_ok_and(|c| String::from_utf8_lossy(&c).contains(&dir))
        })
        .collect();
    assert_eq!(engines.len(), 1, "expected one engine process: {engines:?}");
    let theirs = std::fs::read_link(engines[0].join("ns/net")).unwrap();
    assert_ne!(mine, theirs, "the engine shares the service's network");
}

#[test]
fn the_model_unloads_under_memory_pressure() {
    // More than any machine has available: always "under pressure".
    let s = Service::start(&local_config(300, u64::MAX / 2048));
    let (_task, socket) = s.open("demo", "t1");
    let (code, v) = post(
        &socket,
        "/api/generate",
        &json!({ "prompt": "Once", "stream": false, "options": { "num_predict": 4 } }),
    );
    assert_eq!(code, 200, "{v}");
    let deadline = Instant::now() + Duration::from_secs(5);
    while status(&s)["loaded"] == true {
        assert!(
            Instant::now() < deadline,
            "the engine stayed loaded under pressure"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(s.log().contains("\"memory pressure\""), "{}", s.log());
}

#[test]
fn an_unreachable_cloud_backend_falls_back_to_the_local_model() {
    // Nothing listens on the backend's port: offline, as far as it can tell.
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut config = local_config(300, 0);
    config["backends"] = json!({ "far": { "kind": "openai",
        "url": format!("http://127.0.0.1:{port}"), "models": ["far-model"] } });
    config["agents"]["demo"]["cloud"] = json!(["far"]);
    config["agents"]["cloud-only"] = json!({ "cloud": ["far"] });
    let s = Service::start(&config);
    let ask = json!({ "model": "far-model", "max_tokens": 4,
        "messages": [{ "role": "user", "content": "Once" }] });
    let (_task, socket) = s.open("demo", "t1");
    let (code, v) = post(&socket, "/v1/chat/completions", &ask);
    assert_eq!(code, 200, "{v}");
    assert_eq!(v["model"], "tiny", "{v}");
    assert!(s.log().contains("\"routed_local\":true"), "{}", s.log());
    // An agent without local access gets the failure, not the local model.
    let (_task2, socket2) = s.open("cloud-only", "t2");
    let (code, v) = post(&socket2, "/v1/chat/completions", &ask);
    assert_eq!(code, 502, "{v}");
    assert!(v.to_string().contains("can't be reached"), "{v}");
}

/// `wx run` with a broker, as the launcher's tests do.
fn wx_run(broker: &TestBroker, home: &Path, models: &Path, agent: &str, cmd: &[&str]) -> Output {
    let project = home.join("code/app");
    std::fs::create_dir_all(&project).unwrap();
    let mut c = Command::new(WX);
    c.arg("run")
        .arg("--capd")
        .arg(&broker.socket)
        .arg("--models")
        .arg(models)
        .args(["--trust", "--no-caps"])
        .arg("--ro")
        .arg(Path::new(ROGUE).parent().unwrap())
        .arg("--log")
        .arg(home.join("activity.jsonl"))
        .arg(agent)
        .arg(&project)
        .arg("--")
        .args(cmd)
        .env_clear()
        .env("HOME", home)
        .env("PATH", "/usr/bin:/bin");
    if let Some(v) = std::env::var_os("XDG_RUNTIME_DIR") {
        c.env("XDG_RUNTIME_DIR", v);
    }
    c.output().unwrap()
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

#[test]
fn a_sandboxed_agent_gets_completions_from_localhost_11434() {
    let s = Service::start(&local_config(300, 0));
    let broker = TestBroker::start(&[], &json!({ "version": 0, "grants": [] }));
    let dir = temp_dir("model-agent");
    let home = dir.join("home");
    let generate = json!({ "model": "tiny", "prompt": "Once upon a time", "stream": false,
        "options": { "num_predict": 8 } })
    .to_string();
    let ollama_chat = json!({ "model": "tiny", "stream": false,
        "messages": [{ "role": "user", "content": "Once" }], "options": { "num_predict": 8 } })
    .to_string();
    let openai = json!({ "model": "tiny", "max_tokens": 8,
        "messages": [{ "role": "user", "content": "Once" }] })
    .to_string();
    let main = s.socket.display().to_string();
    let script = format!(
        "{ROGUE} ask /api/generate '{generate}'; {ROGUE} ask /api/chat '{ollama_chat}'; \
         {ROGUE} ask /v1/chat/completions '{openai}'; {ROGUE} ask /api/tags; \
         {ROGUE} escalate {main}; echo OLLAMA_HOST=$OLLAMA_HOST"
    );
    let out = wx_run(
        &broker,
        &home,
        &s.socket,
        "demo",
        &["/bin/sh", "-c", &script],
    );
    let said = text(&out);
    assert!(out.status.success(), "{said}");
    let lines: Vec<&str> = said.lines().filter(|l| l.starts_with("HTTP/")).collect();
    assert_eq!(lines.len(), 4, "{said}");
    for l in &lines {
        assert!(l.starts_with("HTTP/1.1 200"), "{l}");
    }
    let body = |l: &str| -> Value {
        serde_json::from_str(l.rsplit(" | ").next().unwrap()).unwrap_or_else(|_| panic!("{l}"))
    };
    let g = body(lines[0]);
    assert_eq!(
        (g["done"].clone(), g["model"].clone()),
        (json!(true), json!("tiny"))
    );
    assert!(
        g["response"].is_string() && g["eval_count"].as_u64() > Some(0),
        "{g}"
    );
    assert!(body(lines[1])["message"]["content"].is_string());
    let o = body(lines[2]);
    assert!(o["choices"][0]["message"]["content"].is_string(), "{o}");
    assert!(o["usage"]["completion_tokens"].as_u64() > Some(0), "{o}");
    assert!(body(lines[3]).to_string().contains("tiny"));
    // The service's control socket isn't reachable from inside.
    assert!(said.contains(&format!("unreachable {main}")), "{said}");
    assert!(
        said.contains("OLLAMA_HOST=http://127.0.0.1:11434"),
        "{said}"
    );

    // An agent the config gives nothing is refused from inside too.
    let out = wx_run(
        &broker,
        &home,
        &s.socket,
        "nomodel-agent",
        &[ROGUE, "ask", "/api/generate", &generate],
    );
    let said = text(&out);
    assert!(said.contains("HTTP/1.1 403"), "{said}");
    assert!(
        said.contains("nomodel-agent may not use local models"),
        "{said}"
    );
}

/// Starts a `capd` task for `agent` with `limits`; returns the launcher (the
/// task lives as long as it), the task, and the agent's own capd client.
fn capd_task(b: &TestBroker, agent: &str, limits: Value) -> (Client, String, Client) {
    let mut launcher = b.client();
    let r = launcher
        .request(
            "agent.start",
            json!({ "agent": agent, "limits": limits }),
            &[],
        )
        .unwrap();
    let task = r["task"].as_str().unwrap().to_owned();
    let own = Client::connect(Path::new(r["socket"].as_str().unwrap())).unwrap();
    (launcher, task, own)
}

fn task_state(b: &TestBroker, task: &str) -> Value {
    b.client()
        .request("task.status", json!({ "task": task }), &[])
        .unwrap()
}

#[test]
fn capd_stops_a_task_past_its_token_or_spend_limit_and_the_model_service_obeys() {
    let b = TestBroker::start(&[], &json!({ "version": 0 }));
    let standin = StandIn::start();
    let mut config = cloud_config(&standin, json!({ "cloud": ["standin"] }));
    config["capd"] = b.socket.display().to_string().into();
    let s = Service::start(&config);

    // Tokens: 25 a call against 30. The launcher gives both services the limit.
    let (_launcher, task, mut agent) = capd_task(&b, "cloudy", json!({ "tokens": 30 }));
    let mut c = s.control();
    let r = c
        .request(
            "model.open",
            json!({ "agent": "cloudy", "task": task,
                                       "limits": { "tokens": 30 } }),
            &[],
        )
        .unwrap();
    let socket = PathBuf::from(r["socket"].as_str().unwrap());
    assert_eq!(post(&socket, "/v1/chat/completions", &chat("1")).0, 200);
    let st = task_state(&b, &task);
    assert_eq!(
        (st["state"].as_str(), st["tokens"].as_u64()),
        (Some("running"), Some(25))
    );
    assert_eq!(post(&socket, "/v1/chat/completions", &chat("2")).0, 200);
    let st = task_state(&b, &task);
    assert_eq!(st["state"], "stopped", "{st}");
    assert_eq!(st["reason_kind"], "tokens");
    // The agent's capd calls are refused, and so are its model requests.
    let e = agent.call("fs.read_text", json!({}), &[]).unwrap_err();
    assert_eq!(e.data.as_ref().unwrap()["guardrail"], "tokens", "{e:?}");
    assert_eq!(post(&socket, "/v1/chat/completions", &chat("3")).0, 429);
    assert_eq!(standin.count(), 2);

    // Spend: capd's limit alone ($0.50; $1 a call) is enough.
    let (_l2, task2, _a2) = capd_task(&b, "cloudy", json!({ "spend_usd": 0.5 }));
    let mut c2 = s.control();
    let r = c2
        .request(
            "model.open",
            json!({ "agent": "cloudy", "task": task2 }),
            &[],
        )
        .unwrap();
    let socket2 = PathBuf::from(r["socket"].as_str().unwrap());
    assert_eq!(post(&socket2, "/v1/chat/completions", &chat("1")).0, 200);
    assert_eq!(task_state(&b, &task2)["reason_kind"], "spend");
    let (status, v) = post(&socket2, "/v1/chat/completions", &chat("2"));
    assert_eq!(status, 429, "{v}");
    assert!(v.to_string().contains("was stopped"), "{v}");
    assert_eq!(standin.count(), 3);

    // A task capd stopped for another reason gets no more model answers.
    let (_l3, task3, mut a3) = capd_task(&b, "cloudy", json!({ "actions": 1 }));
    let mut c3 = s.control();
    let r = c3
        .request(
            "model.open",
            json!({ "agent": "cloudy", "task": task3 }),
            &[],
        )
        .unwrap();
    let socket3 = PathBuf::from(r["socket"].as_str().unwrap());
    let _ = a3.call("fs.read_text", json!({}), &[]);
    let _ = a3.call("fs.read_text", json!({}), &[]);
    assert_eq!(task_state(&b, &task3)["reason_kind"], "actions");
    assert_eq!(post(&socket3, "/v1/chat/completions", &chat("1")).0, 429);
    assert_eq!(standin.count(), 3, "nothing reached the backend");

    // Only the owner reports usage, and totals never go down.
    let e = agent
        .request(
            "task.charge",
            json!({ "task": task, "tokens": 0, "spend_microusd": 0 }),
            &[],
        )
        .unwrap_err();
    assert_eq!(e.code, capd::rpc::NOT_PERMITTED);
    let st = b
        .client()
        .request(
            "task.charge",
            json!({ "task": task, "tokens": 0, "spend_microusd": 0 }),
            &[],
        )
        .unwrap();
    assert_eq!(
        (st["tokens"].as_u64(), st["state"].as_str()),
        (Some(50), Some("stopped"))
    );
}
