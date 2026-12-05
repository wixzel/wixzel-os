//! The activity timeline (docs/milestones/m3-timeline.md): the audit log told
//! as a story, by `capd`, only when its hash chain holds, and only to the
//! owner. A scripted day is checked against a golden file; a tampered log
//! must be reported, never narrated; an agent must not read the story.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use capd::client::Client;
use capd::dev::{Options, TestBroker, my_subject, pin};
use capd::rpc;
use serde_json::{Value, json};

const PROBE: &str = env!("CARGO_BIN_EXE_probe");
const WX: &str = env!("CARGO_BIN_EXE_wx-under-test");
const FS_LIST: &str = env!("CARGO_BIN_EXE_fs-list-under-test");
const FS_REPLACE: &str = env!("CARGO_BIN_EXE_fs-replace-under-test");
const FS_DELETE: &str = env!("CARGO_BIN_EXE_fs-delete-under-test");

/// A shipped manifest, pinned to the attack suite's build of its provider.
fn shipped(name: &str, exec: &str) -> Value {
    let file = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../providers/manifests")
        .join(name);
    let m: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    pin(&m, Path::new(exec))
}

/// `probe.send`: a consequential capability, so every agent call waits for
/// the user.
fn send() -> Value {
    let m = json!({
        "id": "probe.send", "version": "0.1.0", "name": "Send a test message",
        "description": "Attack-suite probe that needs approval",
        "provider": { "exec": PROBE, "sha256": "0".repeat(64) },
        "input_schema": { "type": "object",
            "properties": { "mode": { "type": "string", "enum": ["handles"] } },
            "required": ["mode"] },
        "output_schema": { "type": "object",
            "properties": { "report": { "type": "array", "items": { "type": "string" } } },
            "required": ["report"] },
        "effect_class": "consequential", "confirmation": "always",
        "limits": { "timeout_ms": 2000, "memory_mb": 32 }
    });
    pin(&m, Path::new(PROBE))
}

/// fs.delete is installed, granted to no one and not askable (as a third-party
/// tool is), so calling it is refused outright.
fn broker() -> TestBroker {
    let mut delete = shipped("fs.delete.json", FS_DELETE);
    delete["agent_request"] = false.into();
    let b = TestBroker::start_with(
        &[
            shipped("fs.list_directory.json", FS_LIST),
            shipped("fs.replace_text_file.json", FS_REPLACE),
            delete,
            send(),
        ],
        &json!({ "version": 0, "grants": [
            { "subject": "agent/claude", "capability": "fs.list_directory" },
            { "subject": "agent/claude", "capability": "fs.replace_text_file" },
            { "subject": "agent/claude", "capability": "probe.send" },
            { "subject": my_subject(), "capability": "fs.list_directory" },
            { "subject": my_subject(), "capability": "fs.replace_text_file" }
        ] }),
        Options {
            confirm_wait: Duration::from_millis(300),
            ..Options::default()
        },
    );
    assert!(b.refused.is_empty(), "{:?}", b.refused);
    let docs = b.home.join("Documents");
    for folder in ["a", "b", "c"] {
        std::fs::create_dir_all(docs.join(folder)).unwrap();
    }
    std::fs::write(docs.join("notes.txt"), "old notes").unwrap();
    std::fs::write(docs.join("plan.txt"), "old plan").unwrap();
    b
}

/// Starts a task the way `wx run` (or `wx do`, with `plan_only`) does.
fn start(b: &TestBroker, agent: &str, project: &str, plan_only: bool) -> (Client, String, Client) {
    let mut launcher = b.client();
    let r = launcher
        .request(
            "agent.start",
            json!({ "agent": agent, "project": project, "plan_only": plan_only }),
            &[],
        )
        .unwrap_or_else(|e| panic!("agent.start: {e:?}"));
    let task = r["task"].as_str().unwrap().to_owned();
    let socket = Client::connect(Path::new(r["socket"].as_str().unwrap())).unwrap();
    (launcher, task, socket)
}

/// Lets `capd` log a task's end after its launcher hangs up.
fn settle() {
    std::thread::sleep(Duration::from_millis(150));
}

fn timeline(b: &TestBroker, params: Value) -> Value {
    b.client()
        .request("audit.timeline", params, &[])
        .unwrap_or_else(|e| panic!("audit.timeline: {e:?}"))
}

/// The scripted day: what each test below tells.
struct Day {
    tasks: Vec<String>,
    request: u64,
}

fn scripted_day(b: &TestBroker) -> Day {
    // 1. `wx do`: the orchestrator plans a listing and a rewrite; capd runs it.
    let work = b.home.join(".local/share/wixzel/orchestrator");
    let (launcher, plan_task, mut orch) =
        start(b, "orchestrator", &work.display().to_string(), true);
    let steps = json!([
        { "capability": "fs.list_directory", "input": { "location": "documents" } },
        { "capability": "fs.replace_text_file",
          "input": { "location": "documents", "name": "plan.txt", "text": "new plan" } }
    ]);
    let plan = orch
        .request("plan.submit", json!({ "steps": steps }), &[])
        .unwrap();
    assert_eq!(plan["needs_approval"], false, "{plan}");
    let ran = orch
        .request("plan.run", json!({ "plan": plan["plan"] }), &[])
        .unwrap();
    assert_eq!(ran["completed"], 2, "{ran}");
    drop(orch);
    drop(launcher);
    settle();

    // 2. Claude works on a project: three listings, a write, a refusal, and
    //    a consequential call that waits, is approved once, and runs.
    let project = b.home.join("code/app");
    let (launcher, agent_task, mut claude) =
        start(b, "claude", &project.display().to_string(), false);
    for folder in ["a", "b", "c"] {
        claude
            .call(
                "fs.list_directory",
                json!({ "location": "documents", "folder": folder }),
                &[],
            )
            .unwrap();
    }
    claude
        .call(
            "fs.replace_text_file",
            json!({ "location": "documents", "name": "notes.txt", "text": "new notes" }),
            &[],
        )
        .unwrap();
    let e = claude
        .call(
            "fs.delete",
            json!({ "location": "documents", "name": "notes.txt" }),
            &[],
        )
        .unwrap_err();
    assert_eq!(e.code, rpc::NOT_PERMITTED);
    let e = claude
        .call("probe.send", json!({ "mode": "handles" }), &[])
        .unwrap_err();
    let request = e.data.as_ref().unwrap()["request"].as_u64().unwrap();
    b.client()
        .request("net.allow", json!({ "id": request, "scope": "once" }), &[])
        .unwrap();
    claude
        .call("probe.send", json!({ "mode": "handles" }), &[])
        .expect("runs once the user allowed it");
    drop(claude);
    drop(launcher);
    settle();

    Day {
        tasks: vec![plan_task, agent_task],
        request,
    }
}

/// The story without times, with the ids that change each run replaced.
fn normalized(v: &Value, day: &Day) -> String {
    let mut text = wx::timeline_text(v, false);
    for (n, task) in day.tasks.iter().enumerate() {
        text = text.replace(&task[..8], &format!("TASK{}", n + 1));
    }
    let undos: Vec<String> = v["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|t| t["items"].as_array().unwrap().iter())
        .filter_map(|i| i["undo"].as_str().map(str::to_owned))
        .collect();
    for (n, id) in undos.iter().enumerate() {
        text = text.replace(id, &format!("UNDO{}", n + 1));
    }
    text.replace(&format!("request {}", day.request), "request N")
}

#[test]
fn a_scripted_day_reads_as_the_golden_story() {
    let b = broker();
    let day = scripted_day(&b);
    let v = timeline(&b, json!({}));
    assert_eq!(v["tampered"], false, "{v}");

    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/timeline-day.txt");
    let got = normalized(&v, &day);
    let want = std::fs::read_to_string(&golden).unwrap();
    assert_eq!(
        got,
        want,
        "the story changed; if on purpose, update {}",
        golden.display()
    );

    // The JSON the UI gets: tasks in order, refusals and approvals marked.
    let tasks = v["tasks"].as_array().unwrap();
    assert_eq!(tasks.len(), 2);
    assert_eq!(tasks[0]["plan_only"], true);
    assert_eq!(tasks[1]["agent"], "claude");
    assert_eq!(tasks[1]["project"], "~/code/app");
    assert_eq!(tasks[1]["state"], "ended");
    let items = tasks[1]["items"].as_array().unwrap();
    assert_eq!(items[0]["count"], 3, "three listings fold into one line");
    assert!(items.iter().any(|i| i["kind"] == "blocked"));
    assert!(items.iter().any(|i| i["approved"] == true));
    for i in items {
        let seq = i["seq"].as_array().unwrap();
        assert!(seq[0].as_u64() <= seq[1].as_u64(), "{i}");
    }
}

#[test]
fn refusals_and_approvals_are_never_folded() {
    let b = broker();
    let (_launcher, _task, mut claude) = start(&b, "claude", "/p", false);
    for _ in 0..3 {
        let _ = claude.call(
            "fs.delete",
            json!({ "location": "documents", "name": "notes.txt" }),
            &[],
        );
    }
    let v = timeline(&b, json!({}));
    let items = v["tasks"][0]["items"].as_array().unwrap();
    let blocked = items.iter().filter(|i| i["kind"] == "blocked").count();
    assert_eq!(blocked, 3, "{v}");
    assert!(items.iter().all(|i| i["count"] == 1), "{v}");
}

#[test]
fn filters_pick_the_agent_the_task_and_the_day() {
    let b = broker();
    let day = scripted_day(&b);

    let v = timeline(&b, json!({ "agent": "claude" }));
    let tasks = v["tasks"].as_array().unwrap();
    assert_eq!(tasks.len(), 1, "{v}");
    assert_eq!(tasks[0]["task"], day.tasks[1]);

    let v = timeline(&b, json!({ "task": day.tasks[0] }));
    let tasks = v["tasks"].as_array().unwrap();
    assert_eq!(tasks.len(), 1, "{v}");
    assert_eq!(tasks[0]["plan_only"], true);

    let v = timeline(&b, json!({ "day": "2001-01-01" }));
    assert_eq!(v["tasks"].as_array().unwrap().len(), 0, "{v}");

    for bad in [
        json!({ "day": "2026-13-40" }),
        json!({ "day": "yesterday" }),
        json!({ "agent": "../x" }),
        json!({ "task": "not-a-task" }),
        json!({ "limit": 5 }),
    ] {
        let e = b
            .client()
            .request("audit.timeline", bad.clone(), &[])
            .unwrap_err();
        assert_eq!(e.code, rpc::INVALID_PARAMS, "{bad}");
    }
}

/// Rewrites line `n` (1-based) of the audit log with `change`.
fn tamper(b: &TestBroker, n: usize, change: impl Fn(&mut Value)) {
    let path = b.audit_dir().join("audit.jsonl");
    let text = std::fs::read_to_string(&path).unwrap();
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let mut entry: Value = serde_json::from_str(&lines[n - 1]).unwrap();
    change(&mut entry);
    lines[n - 1] = entry.to_string();
    std::fs::write(&path, lines.join("\n") + "\n").unwrap();
}

#[test]
fn a_changed_entry_is_reported_not_narrated() {
    let b = broker();
    scripted_day(&b);
    // Hide the refusal: make it look like the delete went through.
    let path = b.audit_dir().join("audit.jsonl");
    let text = std::fs::read_to_string(&path).unwrap();
    let n = text
        .lines()
        .position(|l| l.contains("\"fs.delete\""))
        .unwrap()
        + 1;
    tamper(&b, n, |e| e["outcome"] = json!("ok"));

    let v = timeline(&b, json!({}));
    assert_eq!(v["tampered"], true, "{v}");
    assert_eq!(v["at"], n as u64, "{v}");
    assert!(v.get("tasks").is_none(), "no story from a broken log: {v}");
    assert!(!v.to_string().contains("notes.txt"), "{v}");

    // And `wx timeline` says so plainly, and fails.
    let out = Command::new(WX)
        .args(["timeline", "--task", &"0".repeat(32)])
        .env("WX_CAPD", &b.socket)
        .output()
        .unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("tampered"), "{err}");
    assert!(err.contains(&format!("entry {n}")), "{err}");
}

#[test]
fn entries_cut_from_the_end_are_reported() {
    let b = broker();
    scripted_day(&b);
    let path = b.audit_dir().join("audit.jsonl");
    let text = std::fs::read_to_string(&path).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    let kept = lines.len() - 3;
    std::fs::write(&path, lines[..kept].join("\n") + "\n").unwrap();

    let v = timeline(&b, json!({}));
    assert_eq!(v["tampered"], true, "{v}");
    assert_eq!(v["at"], (kept + 1) as u64, "{v}");
    assert!(v.get("tasks").is_none(), "{v}");
}

#[test]
fn an_agent_cant_read_the_timeline() {
    let b = broker();
    let (_launcher, task, mut claude) = start(&b, "claude", "/p", false);
    for params in [
        json!({}),
        json!({ "task": task }),
        json!({ "agent": "claude" }),
    ] {
        let e = claude
            .request("audit.timeline", params.clone(), &[])
            .unwrap_err();
        assert_eq!(e.code, rpc::NOT_PERMITTED, "{params}");
    }
}

#[test]
fn wx_timeline_prints_the_story_and_the_json() {
    let b = broker();
    let day = scripted_day(&b);
    let run = |args: &[&str]| {
        let out = Command::new(WX)
            .arg("timeline")
            .args(args)
            .env("WX_CAPD", &b.socket)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    };
    let text = run(&[]);
    assert!(
        text.contains("Claude listed 3 folders in ~/Documents"),
        "{text}"
    );
    assert!(text.contains("(UTC)"), "{text}");

    let json: Value = serde_json::from_str(&run(&["--json", "--agent", "claude"])).unwrap();
    assert_eq!(json["tasks"][0]["task"], day.tasks[1]);

    let text = run(&["--day", "2001-01-01"]);
    assert!(text.contains("nothing"), "{text}");
}

/// Sites reached (m3-timeline.md §10): the launcher tells capd each host a
/// task first reached. An agent can't write its own history with it, it
/// gives no access, and only plain host names, once each, are logged.
#[test]
fn sites_reached_are_told_once_each_and_give_no_access() {
    let b = broker();
    let (mut launcher, task, mut claude) = start(&b, "claude", "/tmp/app", false);
    let reach = |c: &mut Client, host: &str| {
        c.request("net.reached", json!({ "task": task, "host": host }), &[])
    };

    // The agent, on its task socket, is refused, and nothing is logged.
    for host in ["crates.io", "made-up.example"] {
        let e = reach(&mut claude, host).unwrap_err();
        assert_eq!(e.code, rpc::NOT_PERMITTED, "{host}");
    }
    // A task that isn't running (or isn't this user's) is refused too.
    let e = launcher
        .request(
            "net.reached",
            json!({ "task": "0".repeat(32), "host": "crates.io" }),
            &[],
        )
        .unwrap_err();
    assert_eq!(e.code, rpc::NOT_PERMITTED);
    // Only a host name: no path, query, port, user or spaces.
    for bad in [
        "crates.io/api/v1",
        "crates.io?token=secret",
        "crates.io:443",
        "me@crates.io",
        "a b",
        "",
    ] {
        let e = reach(&mut launcher, bad).unwrap_err();
        assert_eq!(e.code, rpc::INVALID_PARAMS, "{bad:?}");
    }

    assert_eq!(reach(&mut launcher, "crates.io").unwrap()["recorded"], true);
    assert_eq!(
        reach(&mut launcher, "Crates.IO").unwrap()["recorded"],
        false
    );
    assert_eq!(
        reach(&mut launcher, "github.com").unwrap()["recorded"],
        true
    );
    assert_eq!(
        reach(&mut launcher, "crates.io").unwrap()["recorded"],
        false
    );

    // No access: a host told as reached still has to be allowed.
    let d = launcher
        .request(
            "net.decide",
            json!({ "task": task, "host": "github.com", "wait_ms": 50 }),
            &[],
        )
        .unwrap();
    assert_eq!(d["decision"], "pending", "{d}");
    let perms = b
        .client()
        .request("net.permissions", json!({}), &[])
        .unwrap();
    assert!(!perms.to_string().contains("github.com"), "{perms}");

    // At most MAX_REACHED hosts a task are logged.
    for i in 0..(capd::server::MAX_REACHED + 10) {
        let _ = reach(&mut launcher, &format!("h{i}.example"));
    }

    let v = timeline(&b, json!({ "task": task }));
    let items = v["tasks"][0]["items"].as_array().unwrap();
    let reached: Vec<&Value> = items.iter().filter(|i| i["kind"] == "reached").collect();
    assert_eq!(reached.len(), 1, "{v:#}");
    let hosts = reached[0]["hosts"].as_array().unwrap();
    assert_eq!(hosts.len(), capd::server::MAX_REACHED, "{v:#}");
    assert_eq!(hosts[0], "crates.io");
    assert_eq!(hosts[1], "github.com");
    assert!(
        reached[0]["text"]
            .as_str()
            .unwrap()
            .starts_with("Claude reached crates.io, github.com, h0.example and "),
        "{v:#}"
    );
    assert!(!v.to_string().contains("made-up.example"), "{v:#}");

    // Once the task ends, nothing more can be told about it.
    drop(claude);
    drop(launcher);
    settle();
    let e = b
        .client()
        .request(
            "net.reached",
            json!({ "task": task, "host": "late.example" }),
            &[],
        )
        .unwrap_err();
    assert_eq!(e.code, rpc::NOT_PERMITTED);
}
