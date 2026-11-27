//! End to end: a client calls the shipped manifests through a real `capd`,
//! which runs the real providers in bubblewrap.

use std::fs::File;
use std::os::fd::AsFd;
use std::path::Path;

use capd::dev::{TestBroker, my_subject, pin};
use capd::rpc;
use serde_json::{Value, json};

fn template(name: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("manifests")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn manifests() -> Vec<Value> {
    vec![
        pin(
            &template("os.fs.metadata.read.json"),
            Path::new(env!("CARGO_BIN_EXE_fs-metadata")),
        ),
        pin(
            &template("fs.create_directory.json"),
            Path::new(env!("CARGO_BIN_EXE_fs-create-directory")),
        ),
    ]
}

fn broker(grants: Value) -> TestBroker {
    let b = TestBroker::start(&manifests(), &json!({ "version": 0, "grants": grants }));
    assert!(b.refused.is_empty(), "refused: {:?}", b.refused);
    b
}

fn both_granted() -> TestBroker {
    broker(json!([
        { "subject": my_subject(), "capability": "os.fs.metadata.read" },
        { "subject": my_subject(), "capability": "fs.create_directory" }
    ]))
}

#[test]
fn hello_reports_the_callers_identity() {
    let b = both_granted();
    let hello = b.client().request("capd.hello", json!({}), &[]).unwrap();
    assert_eq!(hello["subject"], my_subject());
}

#[test]
fn reads_metadata_through_a_handle() {
    let b = both_granted();
    let path = b.dir.join("hello.txt");
    std::fs::write(&path, "hello wixzel").unwrap();
    let file = File::open(&path).unwrap();

    let result = b
        .client()
        .call(
            "os.fs.metadata.read",
            json!({ "file": { "$handle": 0 } }),
            &[file.as_fd()],
        )
        .unwrap();
    assert_eq!(result["output"]["kind"], "file");
    assert_eq!(result["output"]["size"], 12);
    assert_eq!(result["provenance"]["capability"], "os.fs.metadata.read");
    assert_eq!(result["provenance"]["requested_by"], my_subject());
}

#[test]
fn creates_a_folder_on_the_desktop() {
    let b = both_granted();
    std::fs::create_dir_all(b.home.join("Desktop")).unwrap();
    let input = json!({ "location": "desktop", "name": "Aqeel" });

    let result = b
        .client()
        .call("fs.create_directory", input.clone(), &[])
        .unwrap();
    assert_eq!(result["output"], input);
    assert!(b.home.join("Desktop/Aqeel").is_dir());

    // Never replaces what's there.
    let err = b
        .client()
        .call("fs.create_directory", input, &[])
        .unwrap_err();
    assert_eq!(err.code, rpc::PROVIDER_FAILED);
    assert_eq!(err.data, Some(json!({ "code": "exists" })));
}

#[test]
fn missing_location_folder_is_a_clear_error() {
    let b = both_granted();
    let err = b
        .client()
        .call(
            "fs.create_directory",
            json!({ "location": "documents", "name": "x" }),
            &[],
        )
        .unwrap_err();
    assert!(err.message.contains("doesn't exist"), "{err}");
}

#[test]
fn constraints_limit_where_folders_go() {
    let b = broker(json!([
        { "subject": my_subject(), "capability": "fs.create_directory",
          "constraints": { "/location": ["desktop"] } }
    ]));
    std::fs::create_dir_all(b.home.join("Documents")).unwrap();
    let err = b
        .client()
        .call(
            "fs.create_directory",
            json!({ "location": "documents", "name": "x" }),
            &[],
        )
        .unwrap_err();
    assert_eq!(err.code, rpc::NOT_PERMITTED);
    assert!(
        err.message.contains("/location must be one of: desktop"),
        "{err}"
    );
    assert!(!b.home.join("Documents/x").exists());
}

#[test]
fn list_shows_only_granted_capabilities() {
    let b = broker(json!([{ "subject": my_subject(), "capability": "os.fs.metadata.read" }]));
    let list = b
        .client()
        .request("capabilities.list", json!({}), &[])
        .unwrap();
    let ids: Vec<&str> = list["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["os.fs.metadata.read"]);
}

#[test]
fn every_call_is_audited_and_the_log_verifies() {
    let b = both_granted();
    std::fs::create_dir_all(b.home.join("Desktop")).unwrap();
    let mut c = b.client();
    c.call(
        "fs.create_directory",
        json!({ "location": "desktop", "name": "one" }),
        &[],
    )
    .unwrap();
    c.call(
        "fs.create_directory",
        json!({ "location": "desktop", "name": "../escape" }),
        &[],
    )
    .unwrap_err();
    c.call("no.such.capability", json!({}), &[]).unwrap_err();

    let tail = c
        .request("audit.tail", json!({ "limit": 10 }), &[])
        .unwrap();
    let outcomes: Vec<&str> = tail["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["outcome"].as_str().unwrap())
        .collect();
    assert_eq!(outcomes, ["ok", "invalid", "denied"]);

    let verified = c.request("audit.verify", json!({}), &[]).unwrap();
    assert_eq!(verified, json!({ "ok": true, "entries": 3 }));
}
