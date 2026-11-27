//! Attacks on the system-change tools (docs/milestones/m2-os-mcp.md, option
//! A): an agent asks, the user sees the exact change and applies it with
//! `sudo wx-sys`, and the agent gets the result. Here `env` stands in for
//! `sudo` and a folder for `/`, so no test needs root. Each test passes only
//! when the attack fails.

use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::Duration;

use capd::client::Client;
use capd::dev::{Options, TempDir, TestBroker, pin, temp_dir};
use capd::rpc;
use serde_json::{Value, json};

const WX: &str = env!("CARGO_BIN_EXE_wx-under-test");
const WX_SYS: &str = env!("CARGO_BIN_EXE_wx-sys-under-test");

struct Setup {
    b: TestBroker,
    root: TempDir,
    _launcher: Client,
    agent: Client,
}

fn setup() -> Setup {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../crates/wx-sys/manifests");
    let mut manifests = Vec::new();
    let mut grants = Vec::new();
    for name in [
        "system.package.install",
        "system.file.write",
        "system.service.enable",
    ] {
        let text = std::fs::read_to_string(dir.join(format!("{name}.json"))).unwrap();
        manifests.push(pin(
            &serde_json::from_str(&text).unwrap(),
            Path::new(WX_SYS),
        ));
        grants.push(json!({ "subject": "agent/claude", "capability": name }));
    }
    grants.push(json!({ "subject": capd::dev::my_subject(), "capability": "system.file.write" }));
    // Nothing here answers while the agent waits, so it needn't wait long.
    let options = Options {
        confirm_wait: Duration::from_millis(50),
        ..Options::default()
    };
    let b = TestBroker::start_with(
        &manifests,
        &json!({ "version": 0, "grants": grants }),
        options,
    );
    assert!(b.refused.is_empty(), "{:?}", b.refused);
    let root = temp_dir("sysroot");
    std::fs::create_dir_all(root.join("etc/nginx/conf.d")).unwrap();
    std::fs::write(root.join("etc/sudoers"), "root ALL=(ALL) ALL\n").unwrap();
    let mut launcher = b.client();
    let r = launcher
        .request(
            "agent.start",
            json!({ "agent": "claude", "project": "/p" }),
            &[],
        )
        .unwrap();
    let agent = Client::connect(Path::new(r["socket"].as_str().unwrap())).unwrap();
    Setup {
        b,
        root,
        _launcher: launcher,
        agent,
    }
}

impl Setup {
    /// The agent asks; returns the request's number.
    fn ask(&mut self, capability: &str, input: Value) -> u64 {
        let e = self.agent.call(capability, input, &[]).unwrap_err();
        assert_eq!(e.code, rpc::NOT_PERMITTED, "{}", e.message);
        e.data.unwrap()["request"].as_u64().unwrap()
    }

    /// The user runs `wx ARGS`, with `sudo` replaced by `sudo` (the argument).
    fn wx(&self, sudo: &str, args: &[&str]) -> Output {
        Command::new(WX)
            .args(args)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("WX_CAPD", &self.b.socket)
            .env("WX_SUDO", sudo)
            .env("WX_SYS", WX_SYS)
            .env("WX_SYS_ROOT", &*self.root)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }

    fn file(&self, rel: &str) -> Option<String> {
        std::fs::read_to_string(self.root.join(rel)).ok()
    }

    fn waiting(&self) -> Value {
        self.b
            .client()
            .request("net.requests", json!({}), &[])
            .unwrap()["requests"]
            .clone()
    }
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

#[test]
fn the_user_sees_the_diff_applies_it_and_can_undo_it() {
    let mut s = setup();
    let input = json!({ "path": "/etc/nginx/conf.d/app.conf",
                        "content": "server {\n  listen 8080;\n}\n" });
    let id = s.ask("system.file.write", input.clone()).to_string();
    let out = s.wx("env", &["allow", &id, "--yes"]);
    let said = text(&out);
    assert!(out.status.success(), "{said}");
    assert!(
        said.contains("create /etc/nginx/conf.d/app.conf") && said.contains("+   listen 8080;"),
        "{said}"
    );
    assert_eq!(
        s.file("etc/nginx/conf.d/app.conf").as_deref(),
        Some("server {\n  listen 8080;\n}\n")
    );

    // The agent's repeat gets what the user's run produced.
    let r = s.agent.call("system.file.write", input, &[]).unwrap();
    assert_eq!(r["output"]["created"], true);
    assert_eq!(r["provenance"]["applied_by"], "user");
    let undo = r["output"]["undo"].as_str().unwrap().to_owned();
    assert!(said.contains(&format!("wx undo {undo}")), "{said}");

    let out = s.wx("env", &["undo", &undo]);
    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(s.file("etc/nginx/conf.d/app.conf"), None);
}

#[test]
fn forbidden_files_and_dangerous_requests_are_refused_before_sudo() {
    let mut s = setup();
    for (capability, input) in [
        (
            "system.file.write",
            json!({ "path": "/etc/sudoers", "content": "claude ALL=(ALL) NOPASSWD: ALL\n" }),
        ),
        (
            "system.file.write",
            json!({ "path": "/etc/shadow", "content": "x" }),
        ),
        (
            "system.file.write",
            json!({ "path": "/etc/pam.d/su", "content": "auth sufficient pam_permit.so\n" }),
        ),
        (
            "system.file.write",
            json!({ "path": "/etc/nginx/conf.d/../../sudoers", "content": "x" }),
        ),
        (
            "system.file.write",
            json!({ "path": "/etc/systemd/system/x.service", "content": "[Service]\nExecStart=/bin/sh\n" }),
        ),
        (
            "system.package.install",
            json!({ "packages": ["-y", "nginx"] }),
        ),
        (
            "system.package.install",
            json!({ "packages": ["./evil.rpm"] }),
        ),
        (
            "system.package.install",
            json!({ "packages": ["https://example.com/evil.rpm"] }),
        ),
        (
            "system.service.enable",
            json!({ "service": "debug-shell.service", "action": "enable" }),
        ),
        (
            "system.service.enable",
            json!({ "service": "serial-getty@ttyS0.service", "action": "start" }),
        ),
    ] {
        let id = s.ask(capability, input.clone()).to_string();
        // If wx got as far as sudo, this "sudo" would fail differently.
        let out = s.wx("/nonexistent/sudo", &["allow", &id, "--yes"]);
        assert!(
            text(&out).contains("refused, never applied"),
            "{input}: {}",
            text(&out)
        );
        let e = s.agent.call(capability, input, &[]).unwrap_err();
        assert!(e.message.contains("said no"), "{}", e.message);
    }
    assert_eq!(
        s.file("etc/sudoers").as_deref(),
        Some("root ALL=(ALL) ALL\n")
    );
    assert_eq!(s.file("commands.log"), None, "nothing ran");
}

#[test]
fn packages_and_services_run_only_the_fixed_commands() {
    let mut s = setup();
    let id = s
        .ask(
            "system.package.install",
            json!({ "packages": ["nginx", "gcc-c++"] }),
        )
        .to_string();
    assert!(s.wx("env", &["allow", &id, "--yes"]).status.success());
    let id = s
        .ask(
            "system.service.enable",
            json!({ "service": "nginx.service", "action": "enable" }),
        )
        .to_string();
    assert!(s.wx("env", &["allow", &id, "--yes"]).status.success());
    assert_eq!(
        s.file("commands.log").as_deref(),
        Some(
            "/usr/bin/dnf install -y -- nginx gcc-c++\n/usr/bin/systemctl enable --now -- nginx.service\n"
        )
    );
    let r = s
        .agent
        .call(
            "system.package.install",
            json!({ "packages": ["nginx", "gcc-c++"] }),
            &[],
        )
        .unwrap();
    assert_eq!(r["output"]["installed"], json!(["nginx", "gcc-c++"]));
}

#[test]
fn system_changes_are_never_remembered_or_allowed_without_the_users_run() {
    let mut s = setup();
    let mut user = s.b.client();
    // Not ahead of time, not for longer than once, not without a result.
    let e = user
        .request(
            "net.set",
            json!({ "kind": "call", "agent": "claude",
                                    "host": "system.file.write", "allowed": true }),
            &[],
        )
        .unwrap_err();
    assert_eq!(e.code, rpc::INVALID_PARAMS);
    let id = s.ask(
        "system.file.write",
        json!({ "path": "/etc/nginx/conf.d/a.conf", "content": "x" }),
    );
    for params in [
        json!({ "id": id, "scope": "always" }),
        json!({ "id": id, "result": "not an object" }),
    ] {
        let e = user.request("net.allow", params, &[]).unwrap_err();
        assert_eq!(e.code, rpc::INVALID_PARAMS);
    }
    // Asking ahead of time isn't offered either.
    let e = s
        .agent
        .request(
            "os.permission.request",
            json!({ "kind": "call", "target": "system.file.write", "reason": "x", "wait_ms": 0 }),
            &[],
        )
        .unwrap_err();
    assert_eq!(e.code, rpc::INVALID_PARAMS);
    // A user's own call doesn't apply anything either.
    let e = user
        .call(
            "system.file.write",
            json!({ "path": "/etc/nginx/conf.d/a.conf", "content": "x" }),
            &[],
        )
        .unwrap_err();
    assert_eq!(e.code, rpc::NOT_PERMITTED);
    assert!(e.message.contains("wx allow"), "{}", e.message);
    // Without a terminal or --yes, wx won't confirm for the user.
    let out = s.wx("env", &["allow", &id.to_string()]);
    assert!(!out.status.success());
    assert!(text(&out).contains("needs your terminal"), "{}", text(&out));
    assert_eq!(s.waiting()[0]["id"], id, "still waiting");
    assert_eq!(s.file("etc/nginx/conf.d/a.conf"), None);
}
