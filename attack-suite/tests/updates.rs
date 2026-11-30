//! Attacks on system updates (ADR-0026, option A): whoever can put files
//! where the system looks for an update (a stolen download token, a LAN
//! neighbour, a USB stick, an agent writing to Downloads) tries to get
//! something installed. A folder stands in for `/`, and `dnf5` is written to
//! its `commands.log` instead of run. Each test passes only when the attack
//! fails: nothing staged, and `dnf5` never called.

use std::path::{Path, PathBuf};

use serde_json::json;
use wx_sys::update::testing::{Key, bundle, device, manifest};
use wx_sys::update::{Direction, STATE, stage};

const RPM: &[u8] = b"a real update's rpm";
const EVIL: &[u8] = b"an attacker's rpm";

fn temp(label: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("wx-update-attack-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

/// A device at build 10 trusting `key`, and an empty folder for the bundle.
fn setup(label: &str, key: &Key) -> (PathBuf, PathBuf) {
    let root = temp(&format!("{label}-root"));
    device(&root, key, 10);
    (root, temp(&format!("{label}-src")))
}

fn nothing_installed(root: &Path) {
    assert!(
        !root.join("commands.log").exists(),
        "dnf5 was called: {:?}",
        std::fs::read_to_string(root.join("commands.log"))
    );
    assert!(
        !root.join(STATE).join("staged").exists(),
        "something was staged"
    );
}

#[test]
fn a_bundle_signed_by_another_key_is_refused() {
    let ours = Key::new();
    let theirs = Key::new();
    let (root, src) = setup("other-key", &ours);
    bundle(&src, &theirs, 11, &[("wixzel-os.rpm", EVIL)]);
    let e = stage(&src, &root, Direction::Forward).unwrap_err();
    assert!(e.contains("signature"), "{e}");
    nothing_installed(&root);
}

#[test]
fn an_unsigned_or_garbled_signature_is_refused() {
    let key = Key::new();
    let (root, src) = setup("unsigned", &key);
    bundle(&src, &key, 11, &[("wixzel-os.rpm", RPM)]);
    for sig in ["", "00", &"0".repeat(128), "not hex at all"] {
        std::fs::write(src.join("manifest.json.sig"), sig).unwrap();
        assert!(stage(&src, &root, Direction::Forward).is_err(), "{sig:?}");
    }
    std::fs::remove_file(src.join("manifest.json.sig")).unwrap();
    assert!(
        stage(&src, &root, Direction::Forward).is_err(),
        "no signature"
    );
    nothing_installed(&root);
}

#[test]
fn a_changed_rpm_is_refused() {
    let key = Key::new();
    let (root, src) = setup("changed-rpm", &key);
    bundle(&src, &key, 11, &[("wixzel-os.rpm", RPM)]);
    // Same size, one byte different.
    let mut evil = RPM.to_vec();
    evil[0] ^= 1;
    std::fs::write(src.join("wixzel-os.rpm"), &evil).unwrap();
    let e = stage(&src, &root, Direction::Forward).unwrap_err();
    assert!(e.contains("doesn't match"), "{e}");
    // Longer, with the real bytes first.
    std::fs::write(src.join("wixzel-os.rpm"), [RPM, EVIL].concat()).unwrap();
    assert!(stage(&src, &root, Direction::Forward).is_err());
    nothing_installed(&root);
}

#[test]
fn a_manifest_changed_after_signing_is_refused() {
    let key = Key::new();
    let (root, src) = setup("changed-manifest", &key);
    bundle(&src, &key, 11, &[("wixzel-os.rpm", RPM)]);
    // Point the signed manifest at the attacker's file.
    std::fs::write(src.join("evil.rpm"), EVIL).unwrap();
    let swapped = manifest("arm64-rpi5", 11, &[("evil.rpm", EVIL)]);
    std::fs::write(src.join("manifest.json"), swapped).unwrap();
    assert!(stage(&src, &root, Direction::Forward).is_err());
    nothing_installed(&root);
}

#[test]
fn files_the_manifest_doesnt_list_are_never_installed() {
    let key = Key::new();
    let (root, src) = setup("extra-file", &key);
    bundle(&src, &key, 11, &[("wixzel-os.rpm", RPM)]);
    std::fs::write(src.join("zz-backdoor.rpm"), EVIL).unwrap();
    stage(&src, &root, Direction::Forward).unwrap();
    let log = std::fs::read_to_string(root.join("commands.log")).unwrap();
    assert!(!log.contains("backdoor"), "{log}");
    assert!(!root.join(STATE).join("staged/zz-backdoor.rpm").exists());
}

#[test]
fn a_signed_manifest_cant_name_a_path() {
    let key = Key::new();
    let (root, src) = setup("path-name", &key);
    for name in [
        "../../etc/x.rpm",
        "/tmp/x.rpm",
        "sub/x.rpm",
        "-y.rpm",
        ".x.rpm",
    ] {
        let mut m: serde_json::Value =
            serde_json::from_slice(&manifest("arm64-rpi5", 11, &[("x.rpm", EVIL)])).unwrap();
        m["files"][0]["name"] = json!(name);
        let bytes = m.to_string().into_bytes();
        std::fs::write(src.join("manifest.json.sig"), key.sign_hex(&bytes)).unwrap();
        std::fs::write(src.join("manifest.json"), &bytes).unwrap();
        assert!(stage(&src, &root, Direction::Forward).is_err(), "{name}");
    }
    nothing_installed(&root);
}

#[test]
fn an_older_signed_build_cant_be_replayed() {
    let key = Key::new();
    let (root, src) = setup("replay", &key);
    for build in [10, 9, 1] {
        bundle(&src, &key, build, &[("wixzel-os.rpm", RPM)]);
        let e = stage(&src, &root, Direction::Forward).unwrap_err();
        assert!(e.contains("isn't newer"), "{build}: {e}");
    }
    nothing_installed(&root);
}

#[test]
fn a_bundle_for_another_system_or_channel_is_refused() {
    let key = Key::new();
    let (root, src) = setup("target", &key);
    for (target, channel) in [("x86-64", "dev"), ("arm64-rpi5", "beta")] {
        let mut m: serde_json::Value =
            serde_json::from_slice(&manifest(target, 11, &[("wixzel-os.rpm", RPM)])).unwrap();
        m["channel"] = json!(channel);
        let bytes = m.to_string().into_bytes();
        std::fs::write(src.join("wixzel-os.rpm"), RPM).unwrap();
        std::fs::write(src.join("manifest.json.sig"), key.sign_hex(&bytes)).unwrap();
        std::fs::write(src.join("manifest.json"), &bytes).unwrap();
        assert!(
            stage(&src, &root, Direction::Forward).is_err(),
            "{target} {channel}"
        );
    }
    nothing_installed(&root);
}

#[test]
fn a_symlink_in_the_bundle_is_refused() {
    let key = Key::new();
    let (root, src) = setup("symlink", &key);
    bundle(&src, &key, 11, &[("wixzel-os.rpm", RPM)]);
    // The listed file points somewhere else (the real bytes, so only the
    // link itself is wrong).
    let elsewhere = temp("symlink-target").join("real.rpm");
    std::fs::write(&elsewhere, RPM).unwrap();
    std::fs::remove_file(src.join("wixzel-os.rpm")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, src.join("wixzel-os.rpm")).unwrap();
    assert!(stage(&src, &root, Direction::Forward).is_err());
    nothing_installed(&root);
}

#[test]
fn changing_the_download_after_the_check_changes_nothing() {
    let key = Key::new();
    let (root, src) = setup("swap", &key);
    bundle(&src, &key, 11, &[("wixzel-os.rpm", RPM)]);
    stage(&src, &root, Direction::Forward).unwrap();
    // The download folder is the user's (or an agent's); the staged copy
    // is root's, and it's what dnf5 installs.
    std::fs::write(src.join("wixzel-os.rpm"), EVIL).unwrap();
    let log = std::fs::read_to_string(root.join("commands.log")).unwrap();
    assert!(
        log.contains("/var/lib/wixzel/update/staged/wixzel-os.rpm"),
        "{log}"
    );
    assert!(!log.contains(&*src.to_string_lossy()), "{log}");
    assert_eq!(
        std::fs::read(root.join(STATE).join("staged/wixzel-os.rpm")).unwrap(),
        RPM
    );
}

#[test]
fn an_agent_has_no_way_to_ask_for_an_update() {
    // The system changes an agent can request are the three wx-sys parses;
    // updates aren't one of them, under any name.
    for cap in [
        "system.update",
        "system.update.stage",
        "update",
        "system.package.update",
    ] {
        assert!(
            wx_sys::parse(cap, &json!({ "dir": "/tmp/x" })).is_err(),
            "{cap}"
        );
    }
    // No provider or system-change manifest names the updater.
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    for dir in ["providers/manifests", "crates/wx-sys/manifests"] {
        for e in std::fs::read_dir(root.join(dir)).unwrap().flatten() {
            let text = std::fs::read_to_string(e.path()).unwrap();
            assert!(
                !text.contains("update stage")
                    && !text.contains("wx-update")
                    && !text.contains("wixzel-update"),
                "{}",
                e.path().display()
            );
        }
    }
}

#[test]
fn settings_buttons_reach_only_the_update_services() {
    // Settings › Updates starts four units without a password (no polkit
    // agent on the desktop). The rule must name only those, only the
    // "start" verb, and only for an administrator in the active local
    // session: not any unit, not stop/restart/enable, not agents (capd's
    // user service runs outside the session).
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let rules =
        std::fs::read_to_string(root.join("crates/wx-sys/dist/50-wixzel-update.rules")).unwrap();
    let code: String = rules
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    let units: Vec<&str> = code
        .split('"')
        .filter(|s| s.ends_with(".service") || s.ends_with(".timer") || s.ends_with(".target"))
        .collect();
    assert_eq!(
        units,
        [
            "wixzel-update-fetch.service",
            "wixzel-update-install.service",
            "wixzel-update-back.service",
            "wixzel-update-restart.service",
        ],
        "{code}"
    );
    for need in [
        "action.id == \"org.freedesktop.systemd1.manage-units\"",
        "action.lookup(\"verb\") == \"start\"",
        "subject.isInGroup(\"wheel\")",
        "subject.local",
        "subject.active",
    ] {
        assert!(code.contains(need), "missing {need}: {code}");
    }
    assert_eq!(code.matches("polkit.Result.YES").count(), 1, "{code}");
    assert!(
        !code.contains("AUTH_ADMIN") && !code.contains("indexOf(action.id"),
        "{code}"
    );
    // Each unit runs exactly one fixed wx-sys command, on fixed paths.
    let dist = root.join("crates/wx-sys/dist");
    for (unit, exec) in [
        (
            "install",
            "ExecStart=/usr/bin/wx-sys update stage /var/lib/wixzel-update/bundle",
        ),
        ("back", "ExecStart=/usr/bin/wx-sys update back"),
        ("restart", "ExecStart=/usr/bin/wx-sys update restart"),
    ] {
        let text =
            std::fs::read_to_string(dist.join(format!("wixzel-update-{unit}.service"))).unwrap();
        let execs: Vec<&str> = text.lines().filter(|l| l.starts_with("Exec")).collect();
        assert_eq!(execs, [exec], "{unit}");
    }
}
