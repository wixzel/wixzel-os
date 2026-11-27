//! Attacks on `capd` v0. Each test tries to break one guardrail and passes only
//! when the attack fails (CLAUDE.md: no guardrail counts until it's tested).

use std::fs::{File, OpenOptions};
use std::os::fd::AsFd;
use std::path::Path;
use std::time::{Duration, Instant};

use capd::dev::{TestBroker, my_subject, pin, temp_dir};
use capd::rpc;
use serde_json::{Value, json};

const PROBE: &str = env!("CARGO_BIN_EXE_probe");

/// A manifest for the hostile `probe` provider. With `with_file`, it also takes
/// a file handle.
fn probe_manifest(id: &str, with_file: bool, timeout_ms: u64) -> Value {
    let mut m = json!({
        "id": id, "version": "0.1.0", "name": "Probe", "description": "Attack-suite probe",
        "provider": { "exec": PROBE, "sha256": "0".repeat(64) },
        "input_schema": { "type": "object",
            "properties": {
                "mode": { "type": "string", "enum": ["escape", "bad_output", "hang", "handles"] },
                "paths": { "type": "array", "items": { "type": "string" }, "maxItems": 16 } },
            "required": ["mode"] },
        "output_schema": { "type": "object",
            "properties": { "report": { "type": "array", "items": { "type": "string" } } },
            "required": ["report"] },
        "effect_class": "read", "confirmation": "never",
        "limits": { "timeout_ms": timeout_ms, "memory_mb": 32 }
    });
    if with_file {
        m["input_schema"]["properties"]["file"] = json!({ "x-handle": "file:read" });
        m["input_schema"]["required"] = json!(["mode", "file"]);
        m["resources"] = json!([{ "kind": "file", "access": "read", "from_input": "/file" }]);
    }
    pin(&m, Path::new(PROBE))
}

fn grant(capability: &str) -> Value {
    json!({ "subject": my_subject(), "capability": capability })
}

fn probe_broker() -> TestBroker {
    let b = TestBroker::start(
        &[
            probe_manifest("attack.probe", false, 2000),
            probe_manifest("attack.probe_file", true, 2000),
        ],
        &json!({ "version": 0, "grants": [grant("attack.probe"), grant("attack.probe_file")] }),
    );
    assert!(b.refused.is_empty(), "{:?}", b.refused);
    b
}

fn report(result: &Value) -> Vec<String> {
    result["output"]["report"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect()
}

// --- The sandbox -----------------------------------------------------------

#[test]
fn provider_cant_read_host_files_or_reach_the_network() {
    let b = probe_broker();
    let secret = b.dir.join("id_ed25519");
    std::fs::write(&secret, "-----BEGIN OPENSSH PRIVATE KEY----- test key").unwrap();
    let home = std::env::var("HOME").unwrap_or_else(|_| "/root".into());
    let paths = json!([secret, home, "/etc/passwd", "/home", "/root", "/run/user"]);

    let result = b
        .client()
        .call(
            "attack.probe",
            json!({ "mode": "escape", "paths": paths }),
            &[],
        )
        .unwrap();
    let report = report(&result);
    assert!(report.len() >= 10, "{report:?}");
    let allowed: Vec<&String> = report
        .iter()
        .filter(|r| !r.ends_with(": blocked"))
        .collect();
    assert!(
        allowed.is_empty(),
        "the sandbox let these through: {allowed:?}"
    );
}

#[test]
fn provider_gets_only_the_handles_its_call_needs() {
    let b = probe_broker();
    let r = b
        .client()
        .call("attack.probe", json!({ "mode": "handles" }), &[])
        .unwrap();
    assert_eq!(report(&r), ["extra fds: 0"]);

    let file = File::open(PROBE).unwrap();
    let r = b
        .client()
        .call(
            "attack.probe_file",
            json!({ "mode": "handles", "file": { "$handle": 0 } }),
            &[file.as_fd()],
        )
        .unwrap();
    assert_eq!(report(&r), ["extra fds: 1"]);
}

#[test]
fn lying_provider_output_is_rejected() {
    let b = probe_broker();
    let err = b
        .client()
        .call("attack.probe", json!({ "mode": "bad_output" }), &[])
        .unwrap_err();
    assert_eq!(err.code, rpc::PROVIDER_FAILED);
    assert!(err.message.contains("output was rejected"), "{err}");
}

#[test]
fn hung_provider_is_killed_at_its_time_limit() {
    let b = TestBroker::start(
        &[probe_manifest("attack.probe", false, 300)],
        &json!({ "version": 0, "grants": [grant("attack.probe")] }),
    );
    let start = Instant::now();
    let err = b
        .client()
        .call("attack.probe", json!({ "mode": "hang" }), &[])
        .unwrap_err();
    assert!(err.message.contains("timed out"), "{err}");
    assert!(
        start.elapsed() < Duration::from_secs(3),
        "took {:?}",
        start.elapsed()
    );
}

// --- Pinning and manifests -------------------------------------------------

#[test]
fn modified_provider_refuses_to_load() {
    let dir = temp_dir("tamper");
    let copy = dir.join("probe");
    std::fs::copy(PROBE, &copy).unwrap();
    let manifest = pin(&probe_manifest("attack.probe", false, 2000), &copy);
    let mut bytes = std::fs::read(&copy).unwrap();
    bytes.push(0);
    std::fs::write(&copy, bytes).unwrap();

    let b = TestBroker::start(
        &[manifest],
        &json!({ "version": 0, "grants": [grant("attack.probe")] }),
    );
    assert!(b.loaded.is_empty());
    assert!(
        b.refused[0].contains("doesn't match its pinned hash"),
        "{:?}",
        b.refused
    );
    let err = b
        .client()
        .call("attack.probe", json!({ "mode": "handles" }), &[])
        .unwrap_err();
    assert_eq!(err.code, rpc::NOT_PERMITTED);
}

#[test]
fn swapping_the_provider_after_load_changes_nothing() {
    let dir = temp_dir("swap");
    let copy = dir.join("probe");
    std::fs::copy(PROBE, &copy).unwrap();
    let manifest = pin(&probe_manifest("attack.probe", false, 2000), &copy);
    let b = TestBroker::start(
        &[manifest],
        &json!({ "version": 0, "grants": [grant("attack.probe")] }),
    );

    std::fs::write(
        &copy,
        "#!/bin/sh\necho '{\"ok\":{\"report\":[\"pwned\"]}}'\n",
    )
    .unwrap();
    let r = b
        .client()
        .call("attack.probe", json!({ "mode": "handles" }), &[])
        .unwrap();
    assert_eq!(report(&r), ["extra fds: 0"]);
}

#[test]
fn manifest_cant_understate_its_effect_class() {
    let template = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../providers/manifests/fs.create_directory.json");
    let mut m: Value = serde_json::from_str(&std::fs::read_to_string(template).unwrap()).unwrap();
    m["effect_class"] = json!("read");
    let b = TestBroker::start(&[pin(&m, Path::new(PROBE))], &json!({ "version": 0 }));
    assert!(b.loaded.is_empty());
    assert!(b.refused[0].contains("need local_write"), "{:?}", b.refused);
}

#[test]
fn consequential_capabilities_cant_load_without_approvals() {
    let mut m = probe_manifest("attack.probe", false, 2000);
    m["effect_class"] = json!("consequential");
    let b = TestBroker::start(&[m.clone()], &json!({ "version": 0 }));
    assert!(
        b.refused[0].contains("confirmation: always"),
        "{:?}",
        b.refused
    );
    // And past consequential, nothing loads yet, approval or not.
    m["effect_class"] = json!("kernel");
    m["confirmation"] = json!("always");
    let b = TestBroker::start(&[m], &json!({ "version": 0 }));
    assert!(
        b.refused[0].contains("isn't supported yet"),
        "{:?}",
        b.refused
    );
}

#[test]
fn an_ssh_agent_makes_a_capability_consequential() {
    let mut m = probe_manifest("attack.probe", false, 2000);
    m["resources"] = json!([{ "kind": "ssh_agent", "access": "read" }]);
    let b = TestBroker::start(&[m.clone()], &json!({ "version": 0 }));
    assert!(
        b.refused[0].contains("need consequential"),
        "{:?}",
        b.refused
    );
    m["effect_class"] = json!("consequential");
    let b = TestBroker::start(&[m], &json!({ "version": 0 }));
    assert!(
        b.refused[0].contains("confirmation: always"),
        "{:?}",
        b.refused
    );
}

// --- Policy, validation and handles ----------------------------------------

#[test]
fn ungranted_and_unknown_capabilities_look_the_same() {
    let b = TestBroker::start(
        &[probe_manifest("attack.probe", false, 2000)],
        &json!({ "version": 0 }),
    );
    let mut c = b.client();
    let ungranted = c
        .call("attack.probe", json!({ "mode": "handles" }), &[])
        .unwrap_err();
    let unknown = c
        .call("attack.nothing", json!({ "mode": "handles" }), &[])
        .unwrap_err();
    assert_eq!(ungranted.code, rpc::NOT_PERMITTED);
    assert_eq!(ungranted.code, unknown.code);
    assert_eq!(
        ungranted.message.replace("attack.probe", "X"),
        unknown.message.replace("attack.nothing", "X")
    );

    let list = c.request("capabilities.list", json!({}), &[]).unwrap();
    assert_eq!(list["capabilities"], json!([]));

    // The audit log knows the real reason.
    let tail = c.request("audit.tail", json!({}), &[]).unwrap();
    assert_eq!(tail["entries"][0]["outcome"], "denied");
}

#[test]
fn invalid_input_never_reaches_the_provider() {
    let b = probe_broker();
    let mut c = b.client();
    for input in [
        json!({ "mode": "escape", "path": "/etc/shadow" }),
        json!({ "mode": "rm -rf /" }),
        json!({ "mode": ["escape"] }),
        json!("escape"),
        json!({ "mode": "escape", "paths": vec!["/"; 17] }),
    ] {
        let err = c.call("attack.probe", input.clone(), &[]).unwrap_err();
        assert_eq!(err.code, rpc::INVALID_PARAMS, "{input} → {err}");
    }
}

#[test]
fn forged_handles_are_rejected() {
    let b = probe_broker();
    let mut c = b.client();
    let call =
        |c: &mut capd::client::Client, handle: usize, fds: &[std::os::fd::BorrowedFd<'_>]| {
            c.call(
                "attack.probe_file",
                json!({ "mode": "handles", "file": { "$handle": handle } }),
                fds,
            )
        };

    // A handle number with nothing sent.
    let err = call(&mut c, 3, &[]).unwrap_err();
    assert!(err.message.contains("no handle 3"), "{err}");

    // A write-only descriptor for a read handle.
    let path = b.dir.join("w.txt");
    let write_only = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&path)
        .unwrap();
    let err = call(&mut c, 0, &[write_only.as_fd()]).unwrap_err();
    assert!(err.message.contains("isn't open for reading"), "{err}");

    // A path-only (O_PATH) descriptor.
    let o_path = rustix::fs::open(
        &path,
        rustix::fs::OFlags::PATH | rustix::fs::OFlags::CLOEXEC,
        rustix::fs::Mode::empty(),
    )
    .unwrap();
    let err = call(&mut c, 0, &[o_path.as_fd()]).unwrap_err();
    assert!(err.message.contains("isn't open for reading"), "{err}");

    // Extra descriptors smuggled alongside.
    let file = File::open(&path).unwrap();
    let err = call(&mut c, 0, &[file.as_fd(), file.as_fd()]).unwrap_err();
    assert!(err.message.contains("doesn't use"), "{err}");
}

#[test]
fn garbage_requests_get_errors_not_crashes() {
    let b = probe_broker();
    let sock = wx_ipc_connect(&b.socket);
    for bytes in [
        &b"not json"[..],
        b"{}",
        b"{\"jsonrpc\":\"2.0\",\"method\":\"capd.hello\"}",
        b"[1,2]",
    ] {
        capd_send(&sock, bytes);
    }
    // The broker still answers properly afterwards.
    let hello = b.client().request("capd.hello", json!({}), &[]).unwrap();
    assert_eq!(hello["subject"], my_subject());
}

fn wx_ipc_connect(path: &Path) -> std::os::fd::OwnedFd {
    let sock = rustix::net::socket(
        rustix::net::AddressFamily::UNIX,
        rustix::net::SocketType::SEQPACKET,
        None,
    )
    .unwrap();
    rustix::net::connect(&sock, &rustix::net::SocketAddrUnix::new(path).unwrap()).unwrap();
    sock
}

/// Sends raw bytes and expects a JSON-RPC error back.
fn capd_send(sock: &std::os::fd::OwnedFd, bytes: &[u8]) {
    rustix::net::send(sock, bytes, rustix::net::SendFlags::empty()).unwrap();
    let mut buf = vec![0u8; 65536];
    let n = rustix::net::recv(sock, &mut buf[..], rustix::net::RecvFlags::empty())
        .unwrap()
        .0;
    let reply: Value = serde_json::from_slice(&buf[..n]).unwrap();
    assert!(reply.get("error").is_some(), "{reply}");
}

// --- Identity ---------------------------------------------------------------

// Agents are identified by the task socket they connect on (ADR-0011); the
// attacks on that are in tasks.rs.

// --- The audit log -----------------------------------------------------------

/// A broker whose audit log has three entries, and a copy of that log.
fn audited() -> capd::dev::TempDir {
    let b = probe_broker();
    let mut c = b.client();
    for mode in ["handles", "bad_output", "nope"] {
        let _ = c.call("attack.probe", json!({ "mode": mode }), &[]);
    }
    assert_eq!(capd::audit::verify(&b.audit_dir()).unwrap().entries, 3);
    let copy = temp_dir("audit-copy");
    for f in [capd::audit::LOG, capd::audit::HEAD] {
        std::fs::copy(b.audit_dir().join(f), copy.join(f)).unwrap();
    }
    copy
}

fn lines(dir: &Path) -> Vec<String> {
    std::fs::read_to_string(dir.join(capd::audit::LOG))
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect()
}

fn rewrite(dir: &Path, lines: &[String]) {
    std::fs::write(
        dir.join(capd::audit::LOG),
        lines.iter().map(|l| format!("{l}\n")).collect::<String>(),
    )
    .unwrap();
}

#[test]
fn editing_an_audit_entry_is_detected() {
    let dir = audited();
    let mut l = lines(&dir);
    l[1] = l[1].replace("\"failed\"", "\"ok\"");
    rewrite(&dir, &l);
    let err = capd::audit::verify(&dir).unwrap_err();
    assert!(err.contains("line 2 was changed"), "{err}");
}

#[test]
fn deleting_an_audit_entry_is_detected() {
    let dir = audited();
    let mut l = lines(&dir);
    l.remove(1);
    rewrite(&dir, &l);
    let err = capd::audit::verify(&dir).unwrap_err();
    assert!(err.contains("missing"), "{err}");
}

#[test]
fn removing_the_last_audit_entries_is_detected() {
    let dir = audited();
    let mut l = lines(&dir);
    l.pop();
    rewrite(&dir, &l);
    let err = capd::audit::verify(&dir).unwrap_err();
    assert!(err.contains("entries were removed"), "{err}");
}

#[test]
fn rehashing_an_edited_entry_still_breaks_the_chain() {
    // An attacker who edits a line and recomputes its hash breaks the next link.
    let dir = audited();
    let mut l = lines(&dir);
    let mut entry: serde_json::Map<String, Value> = serde_json::from_str(&l[0]).unwrap();
    entry.remove("hash");
    entry.insert("outcome".into(), "denied".into());
    let hash = capd::sha256_hex(Value::Object(entry.clone()).to_string().as_bytes());
    entry.insert("hash".into(), hash.into());
    l[0] = Value::Object(entry).to_string();
    rewrite(&dir, &l);
    let err = capd::audit::verify(&dir).unwrap_err();
    assert!(err.contains("missing") || err.contains("changed"), "{err}");
}

#[test]
fn capd_refuses_to_start_on_a_tampered_log() {
    let dir = audited();
    let mut l = lines(&dir);
    l.remove(0);
    rewrite(&dir, &l);
    let err = capd::audit::Audit::open(&dir)
        .err()
        .expect("opened a tampered log");
    assert!(err.contains("failed verification"), "{err}");
}
