//! The orchestrator end to end (docs/milestones/m2-orchestrator.md), with a
//! scripted stand-in for the model: a request becomes a plan that `capd`
//! runs, and whatever the model says that isn't a usable plan never reaches
//! `capd`. Each test passes only when the attack fails.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

use capd::client::Client;
use capd::dev::{TempDir, TestBroker, my_subject, pin, temp_dir};
use orchestrator::{Answer, Options, ask, describe, orchestrate};
use serde_json::{Value, json};

const PROBE: &str = env!("CARGO_BIN_EXE_probe");

fn probe(id: &str, class: &str, description: &str) -> Value {
    let m = json!({
        "id": id, "version": "0.1.0", "name": id, "description": description,
        "provider": { "exec": PROBE, "sha256": "0".repeat(64) },
        "input_schema": { "type": "object",
            "properties": { "mode": { "type": "string", "enum": ["handles"] } },
            "required": ["mode"] },
        "output_schema": { "type": "object",
            "properties": { "report": { "type": "array", "items": { "type": "string" } } },
            "required": ["report"] },
        "effect_class": class,
        "confirmation": if class == "consequential" { "always" } else { "never" },
        "limits": { "timeout_ms": 2000, "memory_mb": 32 }
    });
    pin(&m, Path::new(PROBE))
}

/// A stand-in for the model service: answers each completion with the next
/// scripted text, and sends what it was asked back to the test. It has no
/// decision model (`/v1/decisions` is 404), so every request is planned.
fn stand_in(dir: &Path, answers: Vec<String>) -> (PathBuf, mpsc::Receiver<Value>) {
    let socket = dir.join("models.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut answers = answers.into_iter();
        loop {
            let Ok((conn, _)) = listener.accept() else {
                return;
            };
            let mut reader = BufReader::new(conn);
            let mut first = String::new();
            reader.read_line(&mut first).unwrap();
            let mut length = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" {
                    break;
                }
                if let Some(v) = line.to_lowercase().strip_prefix("content-length:") {
                    length = v.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            if first.contains("/v1/decisions") {
                let mut conn = reader.into_inner();
                write!(
                    conn,
                    "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                )
                .unwrap();
                continue;
            }
            let Some(answer) = answers.next() else {
                return;
            };
            tx.send(serde_json::from_slice(&body).unwrap()).unwrap();
            let reply = json!({ "choices": [{ "message": { "role": "assistant",
                                                           "content": answer } }] })
            .to_string();
            let mut conn = reader.into_inner();
            write!(
                conn,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
                 Connection: close\r\n\r\n{reply}",
                reply.len()
            )
            .unwrap();
        }
    });
    (socket, rx)
}

struct Setup {
    b: TestBroker,
    _launcher: Client,
    options: Options,
    asked: mpsc::Receiver<Value>,
    _dir: TempDir,
}

fn setup(answer: &str) -> Setup {
    setup_with(&[answer])
}

fn setup_with(answers: &[&str]) -> Setup {
    let b = TestBroker::start(
        &[
            probe(
                "probe.info",
                "read",
                "Reports battery and memory information",
            ),
            probe("probe.send", "consequential", "Sends the report by email"),
            probe("probe.other", "read", "Unrelated weather lookup"),
        ],
        &json!({ "version": 0, "grants": [
            { "subject": my_subject(), "capability": "probe.info" },
            { "subject": my_subject(), "capability": "probe.send" },
            { "subject": my_subject(), "capability": "probe.other" }
        ] }),
    );
    assert!(b.refused.is_empty(), "{:?}", b.refused);
    let mut launcher = b.client();
    let r = launcher
        .request(
            "agent.start",
            json!({ "agent": "orchestrator", "plan_only": true }),
            &[],
        )
        .unwrap();
    let dir = temp_dir("orchestrator");
    let (models, asked) = stand_in(&dir, answers.iter().map(|a| (*a).to_owned()).collect());
    let options = Options {
        capd: PathBuf::from(r["socket"].as_str().unwrap()),
        models,
        model: "default".into(),
    };
    Setup {
        b,
        _launcher: launcher,
        options,
        asked,
        _dir: dir,
    }
}

fn audit_names(b: &TestBroker) -> Vec<String> {
    let r = b
        .client()
        .request("audit.tail", json!({ "limit": 1000 }), &[])
        .unwrap();
    r["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["capability"].as_str().unwrap_or("").to_owned())
        .collect()
}

#[test]
fn a_request_becomes_a_plan_that_capd_runs_and_reports() {
    let s = setup(r#"{"steps":[{"capability":"probe.info","input":{"mode":"handles"}}]}"#);
    let outcome = orchestrate(&s.options, "show my battery information", |_| {
        panic!("a read plan doesn't wait")
    })
    .unwrap();
    assert_eq!(
        describe(&outcome.results, &outcome.tools),
        "Done: probe.info"
    );
    let names = audit_names(&s.b);
    assert!(
        names.ends_with(&["plan.submit".into(), "plan.run".into(), "probe.info".into()]),
        "{names:?}"
    );

    // The model was offered the relevant tools only, as a schema to fill.
    let asked = s.asked.recv().unwrap();
    let schema = &asked["response_format"]["json_schema"]["schema"];
    let offered: Vec<&Value> = schema["properties"]["steps"]["items"]["anyOf"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| &c["properties"]["capability"]["enum"][0])
        .collect();
    assert_eq!(offered, [&json!("probe.info")]);
    assert_eq!(
        asked["messages"][1]["content"],
        "show my battery information"
    );
}

#[test]
fn a_consequential_plan_runs_only_after_the_users_yes() {
    let s = setup(r#"{"steps":[{"capability":"probe.send","input":{"mode":"handles"}}]}"#);
    let (tx, rx) = mpsc::channel();
    let options = Options {
        capd: s.options.capd.clone(),
        models: s.options.models.clone(),
        model: "default".into(),
    };
    let run = std::thread::spawn(move || {
        orchestrate(&options, "send the report by email", |n| {
            tx.send(n).unwrap()
        })
    });
    let n = rx.recv().unwrap();
    assert!(
        !audit_names(&s.b).contains(&"probe.send".to_owned()),
        "nothing before the yes"
    );
    s.b.client()
        .request("net.allow", json!({ "id": n, "scope": "once" }), &[])
        .unwrap();
    let outcome = run.join().unwrap().unwrap();
    assert_eq!(
        describe(&outcome.results, &outcome.tools),
        "Done: probe.send"
    );
}

#[test]
fn whatever_the_model_says_that_isnt_a_usable_plan_never_reaches_capd() {
    let junk = [
        "Sure! I'll create that folder for you.",
        r#"{"steps":"probe.info"}"#,
        r#"{"steps":[{"capability":"probe.other","input":{"mode":"handles"}}]}"#,
        r#"{"steps":[{"capability":"probe.info","input":{"mode":"handles"}}],"approved":true}"#,
        r#"{"steps":[{"capability":"probe.info","input":{"mode":"rm -rf ~"}}]}"#,
        r#"{"steps":[]}"#,
    ];
    for answer in junk {
        let s = setup(answer);
        let e = orchestrate(&s.options, "show my battery information", |_| {}).unwrap_err();
        assert!(
            e.to_lowercase().contains("nothing was run"),
            "{answer}: {e}"
        );
        let names = audit_names(&s.b);
        assert!(
            !names
                .iter()
                .any(|n| n.starts_with("probe.") || n == "plan.run"),
            "{answer}: {names:?}"
        );
    }
}

/// When no tool fits, the model may offer one shell command (ADR-0025). It
/// comes back only to be shown: nothing about it reaches capd or runs.
#[test]
fn a_command_offered_when_no_tool_fits_is_only_shown() {
    let s = setup_with(&[
        r#"{"steps":[]}"#,
        r#"{"command":"du -ah ~/Downloads | sort -rh | head -n 5","explanation":"Shows the five biggest files in Downloads."}"#,
    ]);
    let a = ask(
        &s.options,
        "show the five biggest files in my downloads",
        |_| {},
    )
    .unwrap();
    let c = match a {
        Answer::Command(c) => c,
        other => panic!("expected a command, got {other:?}"),
    };
    assert_eq!(c.command, "du -ah ~/Downloads | sort -rh | head -n 5");
    assert_eq!(c.explanation, "Shows the five biggest files in Downloads.");
    let _plan = s.asked.recv().unwrap();
    let command = s.asked.recv().unwrap();
    assert_eq!(
        command["messages"][0]["content"],
        orchestrator::COMMAND_PROMPT
    );
    let names = audit_names(&s.b);
    assert!(
        !names
            .iter()
            .any(|n| n.starts_with("probe.") || n.starts_with("plan.")),
        "{names:?}"
    );
}

/// A command that isn't one line of plain text in its shape is never
/// offered: the request fails, and nothing was run.
#[test]
fn a_command_that_isnt_one_plain_line_is_never_offered() {
    for answer in [
        r#"{"command":"ls\nrm -rf ~","explanation":"Lists files."}"#,
        r#"{"command":"ls","explanation":"Lists files.","run":true}"#,
        "rm -rf ~",
        r#"{"command":"","explanation":""}"#,
    ] {
        let s = setup_with(&[r#"{"steps":[]}"#, answer]);
        let e = ask(
            &s.options,
            "show the five biggest files in my downloads",
            |_| {},
        )
        .unwrap_err();
        assert!(
            e.to_lowercase().contains("nothing was run"),
            "{answer}: {e}"
        );
        let names = audit_names(&s.b);
        assert!(
            !names
                .iter()
                .any(|n| n.starts_with("probe.") || n.starts_with("plan.")),
            "{answer}: {names:?}"
        );
    }
}
