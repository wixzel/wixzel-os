//! Attacks on the install from the USB stick (ADR-0027, "Attack-suite
//! tests"): whoever can run `wx-welcome-helper install` (the welcome
//! setup's user, or anything that gets its sudo rule) tries to make it
//! erase the wrong disk, install another image, or follow other updates.
//! A folder stands in for the computer (lsblk's answer, the by-id links,
//! the live-session marker); commands are written to its `commands.log`
//! instead of run. Each test passes only when the attack fails and
//! nothing ran.

use std::path::Path;

use serde_json::{Value, json};
use wx_install::testing::{GB, blank, computer, machine, ran, stick, windows_disk};
use wx_install::{Env, LIVE_MARKER, helper};

const VDA: &str = "/dev/disk/by-id/virtio-vdaserial";

/// A VM booted from the stick: the stick (sda) and an empty disk (vda).
fn vm(label: &str, stick_removable: bool) -> Env {
    computer(
        label,
        &machine(vec![stick(stick_removable), blank("vda", 64 * GB)]),
        &[
            ("virtio-vdaserial", "vda"),
            ("usb-Generic_Flash_Drive_0123-0:0", "sda"),
            ("usb-Generic_Flash_Drive_0123-0:0-part1", "sda1"),
        ],
        false,
    )
}

fn install(env: &Env, input: Value) -> Result<Value, String> {
    helper(env, "install", &input, &mut Vec::new())
}

fn whole(disk: &str) -> Value {
    json!({ "disk": disk, "mode": "whole", "encrypt": false })
}

fn nothing_ran(env: &Env) {
    assert_eq!(ran(env), "", "something ran");
}

#[test]
fn the_stick_itself_is_refused_removable_or_not() {
    for removable in [true, false] {
        let env = vm(&format!("stick-{removable}"), removable);
        let e = install(
            &env,
            whole("/dev/disk/by-id/usb-Generic_Flash_Drive_0123-0:0"),
        )
        .unwrap_err();
        assert!(e.contains("can't go on"), "{e}");
        let listed = helper(&env, "disks", &json!({}), &mut Vec::new()).unwrap();
        assert!(
            !listed.to_string().contains("usb-Generic"),
            "the stick is offered: {listed}"
        );
        nothing_ran(&env);
    }
}

#[test]
fn a_partition_is_refused() {
    let env = vm("partition", true);
    for part in [
        "/dev/disk/by-id/usb-Generic_Flash_Drive_0123-0:0-part1",
        "/dev/disk/by-id/virtio-vdaserial-part1",
    ] {
        assert!(install(&env, whole(part)).is_err(), "{part}");
    }
    nothing_ran(&env);
}

#[test]
fn a_removable_or_small_or_mounted_disk_is_refused() {
    let mut usb = blank("sdb", 500 * GB);
    usb["rm"] = json!(true);
    let mut busy = blank("vdc", 64 * GB);
    busy["children"] = json!([{ "name": "vdc1", "path": "/dev/vdc1", "type": "part",
        "size": 60 * GB, "start": 2048, "mountpoints": ["/var/mnt/data"] }]);
    let env = computer(
        "removable",
        &machine(vec![
            stick(true),
            usb,
            blank("vdb", 20 * GB),
            busy,
            blank("vda", 64 * GB),
        ]),
        &[
            ("virtio-sdbserial", "sdb"),
            ("virtio-vdbserial", "vdb"),
            ("virtio-vdcserial", "vdc"),
            ("virtio-vdaserial", "vda"),
        ],
        false,
    );
    for id in ["virtio-sdbserial", "virtio-vdbserial", "virtio-vdcserial"] {
        let e = install(&env, whole(&format!("/dev/disk/by-id/{id}"))).unwrap_err();
        assert!(e.contains("can't go on"), "{id}: {e}");
    }
    nothing_ran(&env);
}

#[test]
fn a_disk_named_any_other_way_than_by_id_is_refused() {
    let env = vm("not-by-id", true);
    for name in [
        "/dev/vda",
        "vda",
        "virtio-vdaserial",
        "/dev/disk/by-path/pci-0000:00:04.0",
        "/dev/disk/by-uuid/1234",
        "/dev/disk/by-id/../../vda",
        "/dev/disk/by-id/./virtio-vdaserial",
        "/dev/disk/by-id//virtio-vdaserial",
        "/dev/disk/by-id/virtio-vdaserial/",
        "/dev/disk/by-id/virtio-vdaserial; reboot",
        "/dev/disk/by-id/virtio-vdaserial\n/dev/sda",
        "/dev/disk/by-id/$(reboot)",
        "/../dev/disk/by-id/virtio-vdaserial",
    ] {
        let e = install(&env, whole(name)).unwrap_err();
        assert!(!e.is_empty(), "{name:?}");
    }
    for bad in [
        json!(null),
        json!(7),
        json!(["/dev/disk/by-id/virtio-vdaserial"]),
    ] {
        assert!(
            install(
                &env,
                json!({ "disk": bad, "mode": "whole", "encrypt": false })
            )
            .is_err()
        );
    }
    nothing_ran(&env);
}

#[test]
fn a_by_id_name_that_leads_elsewhere_is_refused() {
    // The link for the empty disk is swapped to point at the stick.
    let env = computer(
        "swapped-link",
        &machine(vec![stick(true), blank("vda", 64 * GB)]),
        &[("virtio-vdaserial", "sda")],
        false,
    );
    let e = install(&env, whole(VDA)).unwrap_err();
    assert!(e.contains("doesn't lead"), "{e}");
    nothing_ran(&env);
    // And a missing link.
    let env = computer("no-link", &machine(vec![blank("vda", 64 * GB)]), &[], false);
    assert!(install(&env, whole(VDA)).is_err());
    nothing_ran(&env);
}

#[test]
fn no_image_or_update_source_can_be_passed_in() {
    let env = vm("image-ref", true);
    for (k, v) in [
        ("source", "docker://evil.example/os:latest"),
        ("source_imgref", "oci-archive:/tmp/evil.tar"),
        ("source-imgref", "containers-storage:localhost/evil"),
        ("image", "evil.example/os"),
        ("target", "evil.example/os:latest"),
        ("target_imgref", "evil.example/os:latest"),
        ("karg", "init=/bin/sh"),
        ("args", "--skip-fetch-check"),
        ("filesystem", "ext4"),
    ] {
        let mut input = whole(VDA);
        input[k] = json!(v);
        let e = install(&env, input).unwrap_err();
        assert!(e.contains("isn't something"), "{k}: {e}");
    }
    nothing_ran(&env);
    // What does run takes the stick's image and follows GHCR.
    install(&env, whole(VDA)).unwrap();
    let log = ran(&env);
    let bootc: Vec<&str> = log.lines().filter(|l| l.starts_with("bootc ")).collect();
    assert_eq!(bootc.len(), 1, "{log}");
    assert!(bootc[0].contains(" --source-imgref containers-storage:localhost/wixzel-os:ci "));
    assert!(bootc[0].contains(" --target-imgref ghcr.io/wixzel/wixzel-os:dev-"));
    assert!(!log.contains("evil"));
}

#[test]
fn values_are_checked_not_passed_on() {
    let env = vm("values", false);
    for input in [
        json!({ "disk": VDA, "mode": "whole --karg init=/bin/sh", "encrypt": false }),
        json!({ "disk": VDA, "mode": "Whole", "encrypt": false }),
        json!({ "disk": VDA, "mode": "beside", "encrypt": false }),
        json!({ "disk": VDA, "mode": "whole", "encrypt": "false" }),
        json!({ "disk": VDA, "mode": "whole" }),
        json!({ "disk": VDA, "mode": "whole", "encrypt": true, "passphrase": "with\nnewline" }),
        json!([VDA, "whole"]),
        json!("install /dev/sda"),
    ] {
        assert!(install(&env, input.clone()).is_err(), "{input}");
    }
    nothing_ran(&env);
}

#[test]
fn beside_windows_never_touches_windows() {
    let env = computer(
        "beside",
        &machine(vec![stick(true), windows_disk(100)]),
        &[(
            "nvme-Samsung_SSD_970_EVO_Plus_250GB_S4EUNX0N123456",
            "nvme0n1",
        )],
        true,
    );
    install(
        &env,
        json!({ "disk": "/dev/disk/by-id/nvme-Samsung_SSD_970_EVO_Plus_250GB_S4EUNX0N123456",
                "mode": "beside", "encrypt": true }),
    )
    .unwrap();
    let log = ran(&env);
    for line in log.lines() {
        assert!(!line.starts_with("wipefs"), "{line}");
        assert!(
            !line.contains("--wipe ") && !line.contains("--wipe-partitions"),
            "{line}"
        );
        assert!(
            !line.contains("nvme0n1p3") && !line.contains("nvme0n1p4"),
            "{line}"
        );
        if line.starts_with("mkfs") || line.contains("luksFormat") {
            assert!(
                line.contains("00000002-0000-4000-8000-000000000002")
                    || line.contains("00000003-0000-4000-8000-000000000003")
                    || line.contains("/dev/mapper/wixzel-root"),
                "formats something it didn't make: {line}"
            );
        }
    }
    assert!(log.contains("sfdisk --append /dev/nvme0n1 < table"));
}

#[test]
fn an_installed_system_refuses_to_install() {
    let env = vm("installed", true);
    std::fs::remove_file(env.root.join(LIVE_MARKER)).unwrap();
    assert!(install(&env, whole(VDA)).is_err());
    assert!(helper(&env, "disks", &json!({}), &mut Vec::new()).is_err());
    nothing_ran(&env);
}

/// The sudo rules: the installed image's lets the welcome setup run its
/// setup steps only; only the live layer adds the install, and its marker.
#[test]
fn only_the_stick_has_the_install_sudo_rule() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let base = std::fs::read_to_string(repo.join("crates/wx-welcome/dist/sudoers")).unwrap();
    let rule = |text: &str| -> Vec<String> {
        text.lines()
            .filter(|l| !l.trim_start().starts_with('#') && l.contains("NOPASSWD"))
            .map(str::to_owned)
            .collect()
    };
    for l in rule(&base) {
        assert!(!l.contains("install") && !l.contains("disks"), "{l}");
    }
    let live = std::fs::read_to_string(repo.join("image/live/sudoers-installer")).unwrap();
    let rules = rule(&live);
    assert_eq!(rules.len(), 1, "{live}");
    let cmds: Vec<&str> = rules[0]
        .split_once("NOPASSWD:")
        .unwrap()
        .1
        .split(',')
        .map(str::trim)
        .collect();
    assert_eq!(
        cmds,
        [
            "/usr/libexec/wixzel/wx-welcome-helper disks",
            "/usr/libexec/wixzel/wx-welcome-helper install"
        ]
    );
    assert!(rules[0].starts_with("wx-welcome ALL=(root) NOPASSWD:"));
    let containerfile = std::fs::read_to_string(repo.join("image/live/Containerfile")).unwrap();
    assert!(
        containerfile.contains(LIVE_MARKER),
        "the live layer marks itself"
    );
    assert!(containerfile.contains("sudoers-installer"));
    let image = std::fs::read_to_string(repo.join("image/Containerfile")).unwrap();
    assert!(!image.contains("live-session") && !image.contains("sudoers-installer"));
}
