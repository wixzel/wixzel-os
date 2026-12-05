//! Attacks on the everyday settings (ADR-0020): an agent reaches only the
//! everyday settings it was granted, never a protected one (permissions,
//! agents, models and keys, accounts, updates), and nothing it passes, a
//! network name, a wallpaper or an app id, becomes a shell word or an
//! option. The provider runs here with a stand-in for nmcli that records
//! what it was asked to run. Each test passes only when the attack fails.

use std::path::{Path, PathBuf};

use capd::client::Client;
use capd::dev::{TestBroker, my_subject, pin};
use capd::rpc;
use serde_json::{Value, json};

const SETTINGS: &str = env!("CARGO_BIN_EXE_settings-under-test");
const PROBE: &str = env!("CARGO_BIN_EXE_probe");

const CAPABILITIES: [&str; 7] = [
    "settings.read",
    "settings.sound.set",
    "settings.appearance.set",
    "settings.wifi.set",
    "settings.bluetooth.set",
    "settings.default_apps.set",
    "settings.voice.set",
];

/// The shipped manifests, pinned to the stand-in provider.
fn manifests() -> Vec<Value> {
    CAPABILITIES
        .iter()
        .map(|id| {
            let path = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join(format!("../providers/manifests/{id}.json"));
            let m: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
            pin(&m, Path::new(SETTINGS))
        })
        .collect()
}

/// A hostile provider with the settings provider's sandbox.
fn session_probe() -> Value {
    let m = json!({
        "id": "attack.session_probe", "version": "0.1.0", "name": "Probe",
        "description": "Attack-suite probe",
        "provider": { "exec": PROBE, "sha256": "0".repeat(64) },
        "input_schema": { "type": "object",
            "properties": {
                "mode": { "type": "string", "enum": ["escape"] },
                "paths": { "type": "array", "items": { "type": "string" }, "maxItems": 16 } },
            "required": ["mode"] },
        "output_schema": { "type": "object",
            "properties": { "report": { "type": "array", "items": { "type": "string" } } },
            "required": ["report"] },
        "resources": [{ "kind": "session", "access": "write" }],
        "effect_class": "local_write", "confirmation": "never",
        "limits": { "timeout_ms": 5000, "memory_mb": 32 }
    });
    pin(&m, Path::new(PROBE))
}

/// A broker where agent `claude` holds `granted`, and the user holds all.
fn broker(granted: &[&str]) -> TestBroker {
    let mut grants: Vec<Value> = CAPABILITIES
        .iter()
        .map(|c| json!({ "subject": my_subject(), "capability": c }))
        .collect();
    grants.push(json!({ "subject": my_subject(), "capability": "attack.session_probe" }));
    for c in granted {
        grants.push(json!({ "subject": "agent/claude", "capability": c }));
    }
    let mut all = manifests();
    all.push(session_probe());
    let b = TestBroker::start(&all, &json!({ "version": 0, "grants": grants }));
    assert!(b.refused.is_empty(), "{:?}", b.refused);
    b
}

/// Agent `claude`'s socket, and the launcher that keeps its task open.
fn agent(b: &TestBroker) -> (Client, PathBuf) {
    let mut launcher = b.client();
    let r = launcher
        .request("agent.start", json!({ "agent": "claude" }), &[])
        .unwrap();
    (launcher, PathBuf::from(r["socket"].as_str().unwrap()))
}

fn call(c: &mut Client, capability: &str, input: Value) -> Result<Value, rpc::Error> {
    c.request(
        "capabilities.call",
        json!({ "capability": capability, "input": input }),
        &[],
    )
}

fn code(e: &rpc::Error) -> String {
    e.data
        .as_ref()
        .and_then(|d| d["code"].as_str())
        .unwrap_or("")
        .to_owned()
}

/// What the provider ran, one argv each.
fn ran(b: &TestBroker) -> Vec<Vec<String>> {
    std::fs::read_to_string(b.home.join(".config/wixzel/voice/ran.jsonl"))
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn mcp(bridge: &mut os_mcp::Bridge, id: u64, method: &str, params: Value) -> Value {
    let line = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
    serde_json::from_str(&bridge.handle_line(&line.to_string()).unwrap()).unwrap()
}

#[test]
fn an_agent_gets_the_everyday_settings_and_no_protected_ones() {
    let b = broker(&CAPABILITIES);
    let (_launcher, socket) = agent(&b);
    let mut bridge = os_mcp::Bridge::new(socket.clone());
    mcp(
        &mut bridge,
        1,
        "initialize",
        json!({ "protocolVersion": "2025-06-18" }),
    );
    let list = mcp(&mut bridge, 2, "tools/list", json!({}));
    let tools = list["result"]["tools"].as_array().unwrap();
    let mut settings: Vec<&str> = tools
        .iter()
        .filter_map(|t| t["name"].as_str())
        .filter(|n| n.starts_with("settings"))
        .collect();
    settings.sort_unstable();
    let mut expected: Vec<String> = CAPABILITIES.iter().map(|c| os_mcp::tool_name(c)).collect();
    expected.sort();
    assert_eq!(settings, expected);
    for t in tools {
        let name = t["name"].as_str().unwrap();
        // Beside the settings, only os-mcp's own tools for asking the user.
        if !name.starts_with("settings") {
            assert!(
                [
                    "os_permission_request",
                    "os_command_suggest",
                    "context_propose"
                ]
                .contains(&name),
                "{name}"
            );
            continue;
        }
        for protected in [
            "permission",
            "grant",
            "policy",
            "profile",
            "model",
            "key",
            "account",
            "update",
            "password",
        ] {
            assert!(!name.contains(protected), "{name}");
        }
        let schema = &t["inputSchema"];
        assert_eq!(schema["additionalProperties"], false, "{name}");
        for field in schema["properties"].as_object().unwrap().keys() {
            assert!(
                !["password", "psk", "secret", "key"]
                    .iter()
                    .any(|w| field.contains(w)),
                "{name} takes {field}"
            );
        }
    }

    let mut c = Client::connect(&socket).unwrap();
    // Protected settings under every everyday capability: refused by the
    // closed schemas before the provider runs.
    let attempts = [
        (
            "settings.appearance.set",
            json!({ "grants": [{ "subject": "agent/claude", "capability": "*" }] }),
        ),
        ("settings.sound.set", json!({ "policy": "allow all" })),
        (
            "settings.voice.set",
            json!({ "clean_up": true, "model": "cloud" }),
        ),
        (
            "settings.bluetooth.set",
            json!({ "bluetooth_on": true, "agents": ["x"] }),
        ),
        (
            "settings.wifi.set",
            json!({ "join": "Locked", "password": "hunter22" }),
        ),
        ("settings.read", json!({ "area": "permissions" })),
        ("settings.read", json!({ "area": "all", "keys": true })),
        // One area's capability can't carry another area's keys.
        ("settings.voice.set", json!({ "output_volume": 100 })),
    ];
    for (capability, input) in attempts {
        let e = call(&mut c, capability, input.clone()).unwrap_err();
        assert_eq!(e.code, rpc::INVALID_PARAMS, "{capability} {input}: {e:?}");
    }
    // Capabilities that don't exist stay that way.
    for capability in [
        "settings.permissions.set",
        "settings.agents.set",
        "settings.models.set",
        "settings.updates.set",
        "settings.accounts.set",
    ] {
        let e = call(&mut c, capability, json!({})).unwrap_err();
        assert_eq!(e.code, rpc::NOT_PERMITTED, "{capability}: {e:?}");
    }
    assert!(ran(&b).is_empty(), "{:?}", ran(&b));
}

#[test]
fn shell_in_a_network_name_wallpaper_or_app_id_is_never_run() {
    let b = broker(&CAPABILITIES);
    let (_launcher, socket) = agent(&b);
    let mut c = Client::connect(&socket).unwrap();

    // Values outside an enum or a desktop id are refused by capd.
    for (capability, input) in [
        (
            "settings.appearance.set",
            json!({ "wallpaper": "pastel-sea; rm -rf ~" }),
        ),
        (
            "settings.appearance.set",
            json!({ "wallpaper": "../../../etc/passwd" }),
        ),
        (
            "settings.appearance.set",
            json!({ "theme": "dark\"); exec_cmd(\"sh" }),
        ),
        ("settings.appearance.set", json!({ "display_scale": 175 })),
        ("settings.appearance.set", json!({ "brightness": 0 })),
        (
            "settings.default_apps.set",
            json!({ "browser": "$(id).desktop" }),
        ),
        (
            "settings.default_apps.set",
            json!({ "browser": "../../../bin/sh.desktop" }),
        ),
        (
            "settings.default_apps.set",
            json!({ "files": "firefox.desktop --new-window" }),
        ),
        (
            "settings.default_apps.set",
            json!({ "code_editor": "/usr/bin/sh" }),
        ),
        ("settings.sound.set", json!({ "output_volume": 101 })),
        ("settings.voice.set", json!({ "focused_text_box": "sh" })),
    ] {
        let e = call(&mut c, capability, input.clone()).unwrap_err();
        assert_eq!(e.code, rpc::INVALID_PARAMS, "{capability} {input}: {e:?}");
    }
    // An id that passes the format but isn't an installed app is refused by
    // the provider.
    let e = call(
        &mut c,
        "settings.default_apps.set",
        json!({ "browser": "evil.desktop" }),
    )
    .unwrap_err();
    assert_eq!(code(&e), "not_installed", "{e:?}");
    assert!(ran(&b).is_empty(), "{:?}", ran(&b));

    // Network names with shell in them are passed to nmcli as one argument,
    // and only when nmcli itself listed them.
    call(
        &mut c,
        "settings.wifi.set",
        json!({ "join": "Home; rm -rf ~" }),
    )
    .unwrap_or_else(|e| panic!("{e:?}"));
    call(
        &mut c,
        "settings.wifi.set",
        json!({ "join": "Cafe $(touch /tmp/x)" }),
    )
    .unwrap_or_else(|e| panic!("{e:?}"));
    for (ssid, want) in [
        ("Nowhere", "not_found"),
        ("Home", "not_found"),
        ("-a", "bad_request"),
        ("--ask", "bad_request"),
        ("Locked", "needs_password"),
    ] {
        let e = call(&mut c, "settings.wifi.set", json!({ "join": ssid })).unwrap_err();
        assert_eq!(code(&e), want, "{ssid}: {e:?}");
    }

    let ran = ran(&b);
    assert!(ran.iter().all(|argv| argv[0] == "nmcli"), "{ran:?}");
    let joins: Vec<&Vec<String>> = ran
        .iter()
        .filter(|argv| argv.contains(&"up".to_owned()) || argv.contains(&"connect".to_owned()))
        .collect();
    assert_eq!(
        joins,
        [
            &[
                "nmcli",
                "-w",
                "12",
                "connection",
                "up",
                "id",
                "Home; rm -rf ~"
            ]
            .map(str::to_owned)
            .to_vec(),
            &[
                "nmcli",
                "-w",
                "12",
                "device",
                "wifi",
                "connect",
                "Cafe $(touch /tmp/x)"
            ]
            .map(str::to_owned)
            .to_vec(),
        ],
        "{ran:?}"
    );
}

#[test]
fn a_grant_for_one_area_reaches_no_other() {
    let b = broker(&["settings.sound.set"]);
    let (_launcher, socket) = agent(&b);
    let mut c = Client::connect(&socket).unwrap();
    let list = c.request("capabilities.list", json!({}), &[]).unwrap();
    let ids: Vec<&str> = list["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["id"].as_str())
        .collect();
    // The other areas are listed so an agent can ask for them (ADR-0028);
    // listing them gives no reach.
    assert!(ids.contains(&"settings.wifi.set"), "{ids:?}");
    for (capability, input) in [
        ("settings.read", json!({ "area": "all" })),
        ("settings.wifi.set", json!({ "wifi_on": false })),
        ("settings.voice.set", json!({ "clean_up": false })),
        ("settings.appearance.set", json!({ "theme": "light" })),
    ] {
        let e = call(&mut c, capability, input).unwrap_err();
        assert_eq!(e.code, rpc::NOT_PERMITTED, "{capability}: {e:?}");
    }
    assert!(ran(&b).is_empty(), "{:?}", ran(&b));
}

#[test]
fn the_settings_sandbox_holds_no_keys_policy_or_home() {
    let b = broker(&[]);
    let config = b.home.join(".config/wixzel");
    let ssh = b.home.join(".ssh");
    let documents = b.home.join("Documents");
    for d in [&config, &ssh, &documents] {
        std::fs::create_dir_all(d).unwrap();
    }
    let secrets = [
        config.join("keys"),
        config.join("policy.json"),
        config.join("agents.json"),
        config.join("models.json"),
        ssh.join("id_ed25519"),
        documents.join("taxes.txt"),
    ];
    for f in &secrets {
        std::fs::write(f, "secret").unwrap();
    }
    let voice = config.join("voice");
    let mut paths: Vec<String> = secrets.iter().map(|p| p.display().to_string()).collect();
    paths.push(voice.display().to_string());

    let mut user = b.client();
    let r = call(
        &mut user,
        "attack.session_probe",
        json!({ "mode": "escape", "paths": paths }),
    )
    .unwrap_or_else(|e| panic!("{e:?}"));
    let report: Vec<&str> = r["output"]["report"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    for line in &report {
        if line.starts_with("see environment") {
            // A session provider is given its HOME and PATH on purpose.
            continue;
        }
        let wanted = if line.starts_with(&format!("read {}:", voice.display())) {
            "allowed"
        } else {
            "blocked"
        };
        assert!(line.ends_with(wanted), "{line}: {report:?}");
    }
    assert_eq!(report.len(), paths.len() + 1 + 3 + 1, "{report:?}");
}
