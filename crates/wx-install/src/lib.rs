//! wx-install: installing Wixzel OS from the live USB stick (ADR-0027,
//! "Steps 2–4"). `wx-welcome-helper disks` and `wx-welcome-helper install`
//! (root, through sudoers on the stick only) hand their JSON to [`helper`].
//!
//!   disks   < {}  → {"disks": [{id, model, size, windows, beside, free}], "tpm": bool}
//!   install < {"disk": "/dev/disk/by-id/…", "mode": "whole"|"beside",
//!              "encrypt": bool, "passphrase": "…" (only without a TPM)}
//!           → one JSON line per step ({"step", "steps", "says", "progress"}),
//!             then {"installed": true, "target": …}
//!
//! Both refuse to run unless this is the live session (its marker, which
//! an installed system doesn't have). `install` takes those four keys and
//! nothing else, so the image (on the stick) and the one followed for
//! updates (on GHCR) can't be chosen from outside.

pub mod disks;
pub mod plan;

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{Value, json};

use crate::disks::{Disk, LSBLK_ARGS, plain_id};
use crate::plan::{Ids, Input, KEY_FILE, Lock, MAPPER, MNT, Mode, Op, Step};

pub type Result<T> = std::result::Result<T, String>;

/// Only the live layer has it (image/live/Containerfile).
pub const LIVE_MARKER: &str = "usr/lib/wixzel/live-session";
pub const BY_ID: &str = "/dev/disk/by-id/";
/// One install at a time.
pub const LOCK: &str = "run/wixzel-install.lock";
/// Everything the install's programs printed, for when it fails.
pub const LOG: &str = "run/wixzel-install.log";

/// Where it works: `/` for real, or a test folder whose `probe/lsblk.json`
/// stands in for lsblk, `sys/class/tpm` for the TPM, `dev/disk/by-id` for
/// the links; commands are written to its `commands.log` instead of run.
pub struct Env {
    pub root: PathBuf,
}

impl Env {
    pub fn real(&self) -> bool {
        self.root == Path::new("/")
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.root.join(rel.trim_start_matches('/'))
    }

    pub fn live(&self) -> bool {
        self.path(LIVE_MARKER).is_file()
    }

    fn lsblk(&self) -> Result<Value> {
        let text = if self.real() {
            let out = Command::new("lsblk")
                .args(LSBLK_ARGS)
                .env_clear()
                .env("PATH", "/usr/bin:/usr/sbin")
                .env("LANG", "C")
                .stdin(Stdio::null())
                .output()
                .map_err(|e| format!("lsblk: {e}"))?;
            if !out.status.success() {
                return Err("Couldn't list this computer's disks.".into());
            }
            String::from_utf8_lossy(&out.stdout).into_owned()
        } else {
            std::fs::read_to_string(self.path("probe/lsblk.json")).map_err(|e| e.to_string())?
        };
        serde_json::from_str(&text).map_err(|e| format!("lsblk: {e}"))
    }

    pub fn tpm(&self) -> bool {
        std::fs::read_to_string(self.path("sys/class/tpm/tpm0/tpm_version_major"))
            .is_ok_and(|v| v.trim() == "2")
    }

    /// Where a by-id link leads: `/dev/NAME`.
    fn resolve(&self, id: &str) -> Option<String> {
        if self.real() {
            let p = std::fs::canonicalize(id).ok()?;
            return p.to_str().map(str::to_owned);
        }
        let target = std::fs::read_link(self.path(id)).ok()?;
        let name = target.file_name()?.to_str()?;
        Some(format!("/dev/{name}"))
    }

    fn uuid(&self, n: u8) -> String {
        if self.real()
            && let Ok(u) = std::fs::read_to_string("/proc/sys/kernel/random/uuid")
        {
            return u.trim().to_owned();
        }
        format!("{n:08x}-0000-4000-8000-{n:012x}")
    }

    fn one_time_key(&self) -> Result<String> {
        if !self.real() {
            return Ok("0".repeat(64));
        }
        let mut b = [0u8; 32];
        let mut f = std::fs::File::open("/dev/urandom").map_err(|e| e.to_string())?;
        std::io::Read::read_exact(&mut f, &mut b).map_err(|e| e.to_string())?;
        Ok(b.iter().map(|x| format!("{x:02x}")).collect())
    }

    fn log(&self, line: &str) {
        let name = if self.real() { LOG } else { "commands.log" };
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(self.path(name))
        {
            let _ = writeln!(f, "{line}");
        }
    }

    /// Runs one op. Secrets go on stdin and are never logged.
    fn exec(&self, op: &Op, secrets: &Secrets) -> Result<()> {
        match op {
            Op::Write { path, text } => {
                self.log(&format!("write {path}"));
                if self.real() {
                    if let Some(dir) = Path::new(path).parent() {
                        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
                    }
                    std::fs::write(path, text).map_err(|e| format!("{path}: {e}"))?;
                }
                Ok(())
            }
            Op::WriteKey => {
                self.log(&format!("write {KEY_FILE}"));
                if self.real() {
                    let mut f = std::fs::OpenOptions::new()
                        .create(true)
                        .write(true)
                        .truncate(true)
                        .mode(0o600)
                        .open(KEY_FILE)
                        .map_err(|e| format!("{KEY_FILE}: {e}"))?;
                    f.write_all(secrets.key.as_bytes())
                        .map_err(|e| e.to_string())?;
                }
                Ok(())
            }
            Op::Run {
                program,
                args,
                input,
            } => {
                let (stdin, shown): (Option<&[u8]>, &str) = match input {
                    Input::None => (None, ""),
                    Input::Text(t) => (Some(t.as_bytes()), " < table"),
                    Input::Passphrase => (Some(secrets.passphrase.as_bytes()), " < <secret>"),
                    Input::Key => (Some(secrets.key.as_bytes()), " < <secret>"),
                };
                self.log(&format!("{program} {}{shown}", args.join(" ")));
                if !self.real() {
                    return Ok(());
                }
                let mut child = Command::new(program)
                    .args(args)
                    .env_clear()
                    .env("PATH", "/usr/bin:/usr/sbin")
                    .env("LANG", "C")
                    .stdin(if stdin.is_some() {
                        Stdio::piped()
                    } else {
                        Stdio::null()
                    })
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .map_err(|e| format!("{program}: {e}"))?;
                if let (Some(bytes), Some(mut pipe)) = (stdin, child.stdin.take()) {
                    pipe.write_all(bytes)
                        .map_err(|e| format!("{program}: {e}"))?;
                }
                let out = child
                    .wait_with_output()
                    .map_err(|e| format!("{program}: {e}"))?;
                let text = format!(
                    "{}{}",
                    String::from_utf8_lossy(&out.stdout),
                    String::from_utf8_lossy(&out.stderr)
                );
                self.log(text.trim_end());
                if !out.status.success() {
                    let err = String::from_utf8_lossy(&out.stderr);
                    let last: String = err
                        .lines()
                        .rev()
                        .find(|l| !l.trim().is_empty())
                        .unwrap_or("")
                        .chars()
                        .take(300)
                        .collect();
                    return Err(format!("{program} failed: {last}"));
                }
                Ok(())
            }
        }
    }
}

struct Secrets {
    passphrase: String,
    key: String,
}

/// A passphrase to unlock the disk at start: what the user types, as is.
pub fn check_passphrase(p: &str) -> Result<()> {
    if p.chars().count() < 8 {
        return Err("Use at least 8 characters.".into());
    }
    if p.len() > 512 {
        return Err("That passphrase is too long.".into());
    }
    if p.chars().any(char::is_control) {
        return Err("The passphrase can't have tabs or line breaks.".into());
    }
    Ok(())
}

/// What `install` was asked to do, checked.
pub struct Choice {
    pub disk: Disk,
    pub mode: Mode,
    pub lock: Lock,
    passphrase: String,
}

const KEYS: [&str; 4] = ["disk", "mode", "encrypt", "passphrase"];

/// Checks `install`'s input against the disks this computer has.
pub fn choose(env: &Env, input: &Value) -> Result<Choice> {
    let obj = input.as_object().ok_or("Expected the install's choices.")?;
    if let Some(k) = obj.keys().find(|k| !KEYS.contains(&k.as_str())) {
        return Err(format!("{k:?} isn't something the install takes."));
    }
    let id = obj
        .get("disk")
        .and_then(Value::as_str)
        .ok_or("Pick a disk.")?;
    let name = id
        .strip_prefix(BY_ID)
        .filter(|n| plain_id(n))
        .ok_or("The disk must be named by its /dev/disk/by-id name.")?;
    let id = format!("{BY_ID}{name}");
    let disk = disks::disks(&env.lsblk()?)
        .into_iter()
        .find(|d| d.id == id)
        .ok_or("Wixzel OS can't go on that disk.")?;
    if env.resolve(&id).as_deref() != Some(disk.path.as_str()) {
        return Err("That disk's name doesn't lead to it.".into());
    }
    let mode = match obj.get("mode").and_then(Value::as_str) {
        Some("whole") => Mode::Whole,
        Some("beside") => Mode::Beside,
        _ => return Err("Pick how to use the disk.".into()),
    };
    if mode == Mode::Beside && !disk.beside() {
        return Err("There isn't room beside Windows on this disk.".into());
    }
    let encrypt = match obj.get("encrypt") {
        Some(Value::Bool(b)) => *b,
        _ => return Err("Say whether to lock the disk.".into()),
    };
    let passphrase = match obj.get("passphrase") {
        None | Some(Value::Null) => None,
        Some(Value::String(p)) => Some(p.clone()),
        Some(_) => return Err("The passphrase must be text.".into()),
    };
    let lock = match (encrypt, env.tpm(), passphrase.as_deref()) {
        (false, _, None | Some("")) => Lock::Off,
        (false, _, Some(_)) => return Err("A passphrase is only for a locked disk.".into()),
        (true, true, None | Some("")) => Lock::Tpm,
        (true, true, Some(_)) => {
            return Err("This computer unlocks the disk with its security chip.".into());
        }
        (true, false, None | Some("")) => return Err("Choose a passphrase.".into()),
        (true, false, Some(p)) => {
            check_passphrase(p)?;
            Lock::Passphrase
        }
    };
    Ok(Choice {
        disk,
        mode,
        lock,
        passphrase: passphrase.unwrap_or_default(),
    })
}

/// Runs one helper action; progress lines go to `out` as they happen.
pub fn helper(env: &Env, action: &str, input: &Value, out: &mut dyn Write) -> Result<Value> {
    if !env.live() {
        return Err("Wixzel OS can only be installed from its USB stick.".into());
    }
    match action {
        "disks" => {
            if input.as_object().is_none_or(|o| !o.is_empty()) {
                return Err("disks takes no choices.".into());
            }
            let list: Vec<Value> = disks::disks(&env.lsblk()?)
                .iter()
                .map(Disk::to_json)
                .collect();
            Ok(json!({ "disks": list, "tpm": env.tpm() }))
        }
        "install" => install(env, &choose(env, input)?, out),
        other => Err(format!("{other:?} isn't an install step.")),
    }
}

fn install(env: &Env, choice: &Choice, out: &mut dyn Write) -> Result<Value> {
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .mode(0o600)
        .open(env.path(LOCK))
        .map_err(|e| e.to_string())?;
    rustix::fs::flock(&lock, rustix::fs::FlockOperation::NonBlockingLockExclusive)
        .map_err(|_| "Wixzel OS is already being installed.")?;
    let ids = Ids {
        esp: env.uuid(1),
        boot: env.uuid(2),
        root: env.uuid(3),
        luks: env.uuid(4),
    };
    let steps = plan::plan(&choice.disk, choice.mode, choice.lock, &ids)?;
    let secrets = Secrets {
        passphrase: choice.passphrase.clone(),
        key: env.one_time_key()?,
    };
    if env.real() {
        std::fs::create_dir_all("/run/wixzel-install").map_err(|e| e.to_string())?;
    }
    env.log(&format!(
        "install onto {} ({}), {:?}, {:?}",
        choice.disk.id, choice.disk.path, choice.mode, choice.lock
    ));
    let total: u32 = steps.iter().map(|s| s.weight).sum();
    let mut done = 0u32;
    for (i, step) in steps.iter().enumerate() {
        let _ = writeln!(
            out,
            "{}",
            json!({
                "step": i + 1,
                "steps": steps.len(),
                "says": step.says,
                "progress": f64::from(done) / f64::from(total.max(1)),
            })
        );
        let _ = out.flush();
        if let Err(e) = run_step(env, step, &secrets) {
            clean_up(env, choice.lock);
            return Err(format!("Installing stopped: {e}"));
        }
        done += step.weight;
    }
    Ok(json!({ "installed": true, "target": plan::target() }))
}

fn run_step(env: &Env, step: &Step, secrets: &Secrets) -> Result<()> {
    step.ops.iter().try_for_each(|op| env.exec(op, secrets))
}

/// After a failure: unmount, lock, and drop the one-time key, if they're there.
fn clean_up(env: &Env, lock: Lock) {
    let secrets = Secrets {
        passphrase: String::new(),
        key: String::new(),
    };
    let mut ops = vec![
        Op::Run {
            program: "umount",
            args: vec![crate::plan::HOST_TMP.into()],
            input: Input::None,
        },
        Op::Run {
            program: "umount",
            args: vec!["--recursive".into(), MNT.into()],
            input: Input::None,
        },
    ];
    if lock != Lock::Off {
        ops.push(Op::Run {
            program: "cryptsetup",
            args: vec!["close".into(), MAPPER.into()],
            input: Input::None,
        });
    }
    ops.push(Op::Run {
        program: "rm",
        args: vec!["-f".into(), KEY_FILE.into()],
        input: Input::None,
    });
    for op in &ops {
        let _ = env.exec(op, &secrets);
    }
}

/// A test machine: a folder with lsblk's answer, by-id links and the live
/// marker, for this crate's tests and the attack suite.
pub mod testing {
    use super::*;

    pub fn computer(label: &str, lsblk: &Value, links: &[(&str, &str)], tpm: bool) -> Env {
        let root = std::env::temp_dir().join(format!("wx-install-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("probe")).unwrap();
        std::fs::create_dir_all(root.join("dev/disk/by-id")).unwrap();
        std::fs::create_dir_all(root.join("usr/lib/wixzel")).unwrap();
        std::fs::create_dir_all(root.join("run")).unwrap();
        std::fs::write(root.join(LIVE_MARKER), "").unwrap();
        std::fs::write(root.join("probe/lsblk.json"), lsblk.to_string()).unwrap();
        for (id, dev) in links {
            std::os::unix::fs::symlink(
                format!("../../{dev}"),
                root.join("dev/disk/by-id").join(id),
            )
            .unwrap();
        }
        if tpm {
            std::fs::create_dir_all(root.join("sys/class/tpm/tpm0")).unwrap();
            std::fs::write(root.join("sys/class/tpm/tpm0/tpm_version_major"), "2\n").unwrap();
        }
        Env { root }
    }

    /// What ran, one line each.
    pub fn ran(env: &Env) -> String {
        std::fs::read_to_string(env.root.join("commands.log")).unwrap_or_default()
    }

    pub const GB: u64 = 1_000_000_000;

    /// An empty VM disk, `virtio-NAMEserial` by id.
    pub fn blank(name: &str, size: u64) -> Value {
        json!({
            "name": name, "path": format!("/dev/{name}"), "type": "disk", "size": size,
            "rm": false, "ro": false, "model": null, "id-link": format!("virtio-{name}serial"),
            "pttype": null, "mountpoints": [null]
        })
    }

    /// A laptop's disk with Windows on it (EFI, reserved, C:, recovery),
    /// `free_gib` left free after C:.
    pub fn windows_disk(free_gib: u64) -> Value {
        let size: u64 = 256 * GB;
        let sectors = |b: u64| b / 512;
        let esp_start = disks::MIB;
        let msr_start = esp_start + 260 * disks::MIB;
        let c_start = msr_start + 16 * disks::MIB;
        let recovery_size = 600 * disks::MIB;
        let recovery_start = (size / disks::MIB - 1) * disks::MIB - recovery_size;
        let c_size = recovery_start - c_start - free_gib * 1024 * disks::MIB;
        json!({
            "name": "nvme0n1", "path": "/dev/nvme0n1", "type": "disk", "size": size,
            "rm": false, "ro": false, "model": "Samsung SSD 970 EVO Plus 250GB   ",
            "id-link": "nvme-Samsung_SSD_970_EVO_Plus_250GB_S4EUNX0N123456",
            "pttype": "gpt", "mountpoints": [null],
            "children": [
                { "name": "nvme0n1p1", "path": "/dev/nvme0n1p1", "type": "part", "size": 260 * disks::MIB,
                  "start": sectors(esp_start), "parttype": disks::ESP_TYPE, "fstype": "vfat",
                  "partuuid": "0a1b2c3d-0000-4000-8000-000000000001", "uuid": "1A2B-3C4D",
                  "id-link": "nvme-Samsung_SSD_970_EVO_Plus_250GB_S4EUNX0N123456-part1",
                  "mountpoints": [null] },
                { "name": "nvme0n1p2", "path": "/dev/nvme0n1p2", "type": "part", "size": 16 * disks::MIB,
                  "start": sectors(msr_start), "parttype": disks::MS_RESERVED, "mountpoints": [null] },
                { "name": "nvme0n1p3", "path": "/dev/nvme0n1p3", "type": "part", "size": c_size,
                  "start": sectors(c_start), "parttype": disks::MS_BASIC_DATA, "fstype": "ntfs",
                  "label": "Windows", "mountpoints": [null] },
                { "name": "nvme0n1p4", "path": "/dev/nvme0n1p4", "type": "part", "size": recovery_size,
                  "start": sectors(recovery_start), "parttype": "de94bba4-06d1-4d40-a16a-bfd50179d6ac",
                  "fstype": "ntfs", "mountpoints": [null] }
            ]
        })
    }

    pub fn machine(devs: Vec<Value>) -> Value {
        json!({ "blockdevices": devs })
    }

    /// The stick the live session runs from (removable, label WIXZEL-OS).
    pub fn stick(removable: bool) -> Value {
        json!({
            "name": "sda", "path": "/dev/sda", "type": "disk", "size": 64 * GB, "rm": removable,
            "ro": false, "model": "Flash Drive", "id-link": "usb-Generic_Flash_Drive_0123-0:0",
            "pttype": "dos", "mountpoints": [null],
            "children": [
                { "name": "sda1", "path": "/dev/sda1", "type": "part", "size": 3 * GB, "start": 0,
                  "fstype": "iso9660", "label": disks::STICK_LABEL,
                  "id-link": "usb-Generic_Flash_Drive_0123-0:0-part1",
                  "mountpoints": [disks::STICK_MOUNT] }
            ]
        })
    }
}

#[cfg(test)]
mod tests {
    use super::testing::*;
    use super::*;

    fn vm(label: &str, tpm: bool) -> Env {
        computer(
            label,
            &json!({ "blockdevices": [stick(true), blank("vda", 64 * GB)] }),
            &[
                ("virtio-vdaserial", "vda"),
                ("usb-Generic_Flash_Drive_0123-0:0", "sda"),
            ],
            tpm,
        )
    }

    fn go(env: &Env, input: Value) -> Result<(Value, String)> {
        let mut out = Vec::new();
        let r = helper(env, "install", &input, &mut out)?;
        Ok((r, String::from_utf8(out).unwrap()))
    }

    #[test]
    fn disks_lists_the_vm_disk_and_the_tpm() {
        let env = vm("disks", true);
        let r = helper(&env, "disks", &json!({}), &mut Vec::new()).unwrap();
        assert_eq!(r["tpm"], true);
        let list = r["disks"].as_array().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0]["id"], "/dev/disk/by-id/virtio-vdaserial");
        assert_eq!(list[0]["beside"], false);
        assert!(helper(&env, "disks", &json!({ "all": true }), &mut Vec::new()).is_err());
    }

    #[test]
    fn whole_disk_install_runs_bootc_and_reports_each_step() {
        let env = vm("whole", false);
        let (r, progress) = go(
            &env,
            json!({ "disk": "/dev/disk/by-id/virtio-vdaserial", "mode": "whole", "encrypt": false }),
        )
        .unwrap();
        assert_eq!(r["installed"], true);
        assert_eq!(r["target"], plan::target());
        let first: Value = serde_json::from_str(progress.lines().next().unwrap()).unwrap();
        assert_eq!(first["says"], "Preparing the disk");
        assert_eq!(first["progress"], 0.0);
        let log = ran(&env);
        assert!(
            log.contains(&format!(
                "bootc install to-filesystem --source-imgref {} --target-imgref {} {}",
                plan::SOURCE,
                plan::target(),
                plan::MNT
            )),
            "{log}"
        );
    }

    #[test]
    fn a_passphrase_goes_on_stdin_and_is_never_written_down() {
        let env = vm("passphrase", false);
        let secret = "correct horse battery";
        go(
            &env,
            json!({ "disk": "/dev/disk/by-id/virtio-vdaserial", "mode": "whole", "encrypt": true, "passphrase": secret }),
        )
        .unwrap();
        let log = ran(&env);
        assert!(log.contains("cryptsetup luksFormat"), "{log}");
        assert!(log.contains("< <secret>"));
        assert!(!log.contains(secret));
    }

    #[test]
    fn the_lock_follows_the_tpm() {
        let disk = "/dev/disk/by-id/virtio-vdaserial";
        let with = vm("lock-tpm", true);
        go(
            &with,
            json!({ "disk": disk, "mode": "whole", "encrypt": true }),
        )
        .unwrap();
        assert!(ran(&with).contains("systemd-cryptenroll --wipe-slot=all --tpm2-device=auto"));
        // With a TPM, no passphrase; without one, a passphrase is needed.
        let e = go(
            &vm("lock-tpm2", true),
            json!({ "disk": disk, "mode": "whole", "encrypt": true, "passphrase": "abcdefgh" }),
        )
        .unwrap_err();
        assert!(e.contains("security chip"), "{e}");
        let without = vm("lock-none", false);
        for bad in [
            json!(null),
            json!(""),
            json!("short"),
            json!("tab\there!"),
            json!(7),
        ] {
            let mut input = json!({ "disk": disk, "mode": "whole", "encrypt": true });
            if !bad.is_null() {
                input["passphrase"] = bad.clone();
            }
            assert!(go(&without, input).is_err(), "{bad}");
        }
        assert!(
            go(
                &without,
                json!({ "disk": disk, "mode": "whole", "encrypt": false, "passphrase": "abcdefghij" })
            )
            .is_err()
        );
        assert_eq!(ran(&without), "", "nothing ran");
    }

    #[test]
    fn nothing_but_the_live_session_installs() {
        let env = vm("installed", false);
        std::fs::remove_file(env.root.join(LIVE_MARKER)).unwrap();
        for action in ["disks", "install"] {
            let e = helper(
                &env,
                action,
                &json!({ "disk": "/dev/disk/by-id/virtio-vdaserial", "mode": "whole", "encrypt": false }),
                &mut Vec::new(),
            )
            .unwrap_err();
            assert!(e.contains("USB stick"), "{e}");
        }
        assert_eq!(ran(&env), "");
    }

    #[test]
    fn one_install_at_a_time() {
        let env = vm("one-at-a-time", false);
        let held = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(env.root.join(LOCK))
            .unwrap();
        rustix::fs::flock(&held, rustix::fs::FlockOperation::LockExclusive).unwrap();
        let e = go(
            &env,
            json!({ "disk": "/dev/disk/by-id/virtio-vdaserial", "mode": "whole", "encrypt": false }),
        )
        .unwrap_err();
        assert!(e.contains("already"), "{e}");
        assert_eq!(ran(&env), "");
    }
}
