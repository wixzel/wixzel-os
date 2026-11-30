//! Shared by the provider tests: every shipped manifest, pinned to the
//! provider binaries cargo just built.

use std::path::Path;

use capd::dev::{TestBroker, pin};
use serde_json::{Value, json};

fn exe(name: &str) -> &'static str {
    match name {
        "fs-metadata" => env!("CARGO_BIN_EXE_fs-metadata"),
        "fs-create-directory" => env!("CARGO_BIN_EXE_fs-create-directory"),
        "fs-list-directory" => env!("CARGO_BIN_EXE_fs-list-directory"),
        "fs-search" => env!("CARGO_BIN_EXE_fs-search"),
        "fs-read-text" => env!("CARGO_BIN_EXE_fs-read-text"),
        "fs-create-text-file" => env!("CARGO_BIN_EXE_fs-create-text-file"),
        "fs-rename" => env!("CARGO_BIN_EXE_fs-rename"),
        "fs-copy-into" => env!("CARGO_BIN_EXE_fs-copy-into"),
        "os-system-info" => env!("CARGO_BIN_EXE_os-system-info"),
        "git-push" => env!("CARGO_BIN_EXE_git-push"),
        "fs-delete" => env!("CARGO_BIN_EXE_fs-delete"),
        "fs-trash" => env!("CARGO_BIN_EXE_fs-trash"),
        "fs-replace-text-file" => env!("CARGO_BIN_EXE_fs-replace-text-file"),
        "reader-extract" => env!("CARGO_BIN_EXE_reader-extract"),
        "settings" => env!("CARGO_BIN_EXE_settings"),
        other => panic!("no provider binary {other}"),
    }
}

/// Every manifest in providers/manifests, pinned.
pub fn manifests() -> Vec<Value> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("manifests");
    let mut paths: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    paths.sort();
    paths
        .iter()
        .map(|p| {
            let template: Value =
                serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
            let exec = template["provider"]["exec"].as_str().unwrap().to_owned();
            pin(&template, Path::new(exe(&exec)))
        })
        .collect()
}

/// A broker with every shipped capability and these grants. The stand-in home
/// has Desktop, Documents and Downloads.
pub fn broker(grants: Value) -> TestBroker {
    let b = TestBroker::start(&manifests(), &json!({ "version": 0, "grants": grants }));
    assert!(b.refused.is_empty(), "refused: {:?}", b.refused);
    for folder in ["Desktop", "Documents", "Downloads"] {
        std::fs::create_dir_all(b.home.join(folder)).unwrap();
    }
    b
}

/// Grants for these capabilities to this test process, without constraints.
pub fn grants(capabilities: &[&str]) -> Value {
    capabilities
        .iter()
        .map(|c| json!({ "subject": capd::dev::my_subject(), "capability": c }))
        .collect()
}
