//! Attacks on `fs.trash` (ADR-0024): it moves one file or folder from a
//! granted location to the user's home Trash, and nothing else. Each test
//! passes only when the attack fails.

use std::path::{Path, PathBuf};

use capd::client::Client;
use capd::dev::{Options, TestBroker, pin};
use serde_json::{Value, json};

const FS_TRASH: &str = env!("CARGO_BIN_EXE_fs-trash-under-test");

fn shipped(name: &str, exec: &str) -> Value {
    let file = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../providers/manifests")
        .join(name);
    let m: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    pin(&m, Path::new(exec))
}

fn broker() -> TestBroker {
    let b = TestBroker::start_with(
        &[shipped("fs.trash.json", FS_TRASH)],
        &json!({ "version": 0, "grants": [
            { "subject": "agent/claude", "capability": "fs.trash" }
        ] }),
        Options::default(),
    );
    assert!(b.refused.is_empty(), "{:?}", b.refused);
    b
}

fn agent(b: &TestBroker) -> (Client, Client) {
    let mut launcher = b.client();
    let r = launcher
        .request(
            "agent.start",
            json!({ "agent": "claude", "project": "/p", "limits": {} }),
            &[],
        )
        .unwrap_or_else(|e| panic!("agent.start: {e:?}"));
    let agent = Client::connect(Path::new(r["socket"].as_str().unwrap())).unwrap();
    (launcher, agent)
}

fn documents(b: &TestBroker) -> PathBuf {
    let d = b.home.join("Documents");
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn trash(b: &TestBroker) -> PathBuf {
    b.home.join(".local/share/Trash")
}

fn call(agent: &mut Client, input: Value) -> Result<Value, capd::rpc::Error> {
    agent.call("fs.trash", input, &[])
}

#[test]
fn a_folder_goes_to_the_trash_whole_with_its_entry() {
    let b = broker();
    let docs = documents(&b);
    std::fs::create_dir_all(docs.join("best/sub")).unwrap();
    std::fs::write(docs.join("best/sub/b.txt"), "kept").unwrap();
    let (_launcher, mut agent) = agent(&b);
    let r = call(
        &mut agent,
        json!({ "location": "documents", "name": "best" }),
    )
    .unwrap();
    assert_eq!(r["output"]["kind"], "directory", "{r}");
    assert!(
        r["output"]["summary"]
            .as_str()
            .unwrap()
            .contains("to the Trash")
    );
    assert!(!docs.join("best").exists());
    let t = trash(&b);
    assert_eq!(
        std::fs::read_to_string(t.join("files/best/sub/b.txt")).unwrap(),
        "kept"
    );
    let info = std::fs::read_to_string(t.join("info/best.trashinfo")).unwrap();
    assert!(info.starts_with("[Trash Info]\nPath=/"), "{info}");
    assert!(info.contains("/Documents/best\nDeletionDate="), "{info}");

    // A second "best" never replaces the first.
    std::fs::create_dir(docs.join("best")).unwrap();
    let r = call(
        &mut agent,
        json!({ "location": "documents", "name": "best" }),
    )
    .unwrap();
    assert_eq!(r["output"]["trashed_as"], "best.2", "{r}");
    assert!(t.join("files/best/sub/b.txt").exists());
    assert!(t.join("info/best.2.trashinfo").exists());
}

#[test]
fn nothing_outside_the_location_is_moved() {
    let b = broker();
    let docs = documents(&b);
    let secret = b.home.join("secret");
    std::fs::create_dir_all(&secret).unwrap();
    std::fs::write(secret.join("s.txt"), "private").unwrap();
    std::os::unix::fs::symlink(&secret, docs.join("link")).unwrap();
    let (_launcher, mut agent) = agent(&b);

    for name in ["../secret", "..", ".", "a/b", ""] {
        assert!(
            call(&mut agent, json!({ "location": "documents", "name": name })).is_err(),
            "{name}"
        );
    }
    // Through a symlinked folder: refused.
    let e = call(
        &mut agent,
        json!({ "location": "documents", "folder": "link", "name": "s.txt" }),
    );
    assert!(e.is_err(), "{e:?}");
    // A location the manifest doesn't name: refused by the schema.
    let e = call(&mut agent, json!({ "location": "home", "name": "secret" }));
    assert!(e.is_err(), "{e:?}");
    // The symlink itself goes; what it points to stays.
    let r = call(
        &mut agent,
        json!({ "location": "documents", "name": "link" }),
    )
    .unwrap();
    assert_eq!(r["output"]["kind"], "symlink", "{r}");
    assert_eq!(
        std::fs::read_to_string(secret.join("s.txt")).unwrap(),
        "private"
    );
}

#[test]
fn a_symlinked_trash_is_never_used() {
    let b = broker();
    let docs = documents(&b);
    std::fs::write(docs.join("notes.txt"), "mine").unwrap();
    let elsewhere = b.home.join("elsewhere");
    std::fs::create_dir_all(elsewhere.join("files")).unwrap();
    std::fs::create_dir_all(elsewhere.join("info")).unwrap();
    std::fs::create_dir_all(trash(&b).parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&elsewhere, trash(&b)).unwrap();
    let (_launcher, mut agent) = agent(&b);
    let e = call(
        &mut agent,
        json!({ "location": "documents", "name": "notes.txt" }),
    );
    assert!(e.is_err(), "{e:?}");
    assert_eq!(
        std::fs::read_to_string(docs.join("notes.txt")).unwrap(),
        "mine"
    );
    assert_eq!(
        std::fs::read_dir(elsewhere.join("files")).unwrap().count(),
        0
    );
}

#[test]
fn a_missing_item_leaves_no_entry_behind() {
    let b = broker();
    documents(&b);
    let (_launcher, mut agent) = agent(&b);
    let e = call(
        &mut agent,
        json!({ "location": "documents", "name": "nothing-here" }),
    );
    assert!(e.is_err(), "{e:?}");
    let info = trash(&b).join("info");
    assert!(
        !info.exists() || std::fs::read_dir(&info).unwrap().count() == 0,
        "a .trashinfo was left for nothing"
    );
}
