//! What the install runs, as a list of steps worked out before anything
//! runs (ADR-0027, "Steps 2–4"). Pure: tests read the plan. Every program
//! and argument is fixed or comes from the checked disk; the passphrase and
//! the TPM's one-time key are only markers here, given on stdin when run.

use crate::disks::{Disk, ESP_TYPE};

/// The image on the stick: the only one the install takes.
pub const SOURCE: &str = "containers-storage:localhost/wixzel-os:ci";
/// Where the plan mounts the new system while installing.
pub const MNT: &str = "/run/wixzel-install/root";
/// The TPM's one-time key, while enrolling (tmpfs, root only).
pub const KEY_FILE: &str = "/run/wixzel-install/key";
/// The unlocked system part.
pub const MAPPER: &str = "wixzel-root";
/// bootc unpacks each layer of the image into the host's /var/tmp, which on
/// the stick is in RAM and too small for the largest one. While it runs,
/// /var/tmp is this folder on the new root filesystem: bootc's check that
/// the root is empty skips lost+found, and the folder goes afterwards.
pub const SCRATCH: &str = "/run/wixzel-install/root/lost+found/wixzel-tmp";
pub const HOST_TMP: &str = "/var/tmp";
pub const BOOT_MIB: u64 = 1024;
pub const ESP_MIB: u64 = 512;
pub const LINUX_DATA: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";

/// The image the installed system follows for updates.
pub fn target() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "ghcr.io/wixzel/wixzel-os:dev-arm64-generic",
        _ => "ghcr.io/wixzel/wixzel-os:dev-x86-64",
    }
}

/// The discoverable-partitions type of this architecture's root.
pub fn root_type() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "b921b045-1df0-41c3-af44-4c6f280d3fae",
        _ => "4f68bce3-e8cd-4db1-96e7-fbcaf984b709",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Whole,
    Beside,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lock {
    Off,
    Tpm,
    Passphrase,
}

/// What a step feeds a program on stdin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    None,
    /// Text the plan wrote (a partition table), never the user's.
    Text(String),
    /// The passphrase typed on Lock the disk.
    Passphrase,
    /// The one-time key a TPM enrolment starts from.
    Key,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Op {
    Run {
        program: &'static str,
        args: Vec<String>,
        input: Input,
    },
    /// A file the plan wrote, root's, whole.
    Write { path: String, text: String },
    /// The one-time key, to [`KEY_FILE`], 0600.
    WriteKey,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    /// What the progress page says while it runs.
    pub says: &'static str,
    /// Its share of the bar.
    pub weight: u32,
    pub ops: Vec<Op>,
}

/// Random ids the plan gives what it makes, chosen before it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ids {
    pub esp: String,
    pub boot: String,
    pub root: String,
    pub luks: String,
}

fn run(program: &'static str, args: &[&str]) -> Op {
    Op::Run {
        program,
        args: args.iter().map(|a| (*a).to_owned()).collect(),
        input: Input::None,
    }
}

fn run_in(program: &'static str, args: &[&str], input: Input) -> Op {
    Op::Run {
        program,
        args: args.iter().map(|a| (*a).to_owned()).collect(),
        input,
    }
}

fn by_partuuid(u: &str) -> String {
    format!("/dev/disk/by-partuuid/{u}")
}

/// The steps that install onto `disk`. `disk` is one [`crate::disks::disks`]
/// listed, and `mode` one it offers.
pub fn plan(disk: &Disk, mode: Mode, lock: Lock, ids: &Ids) -> Result<Vec<Step>, String> {
    if mode == Mode::Beside && !disk.beside() {
        return Err("There isn't room beside Windows on this disk.".into());
    }
    let mut steps = Vec::new();
    let esp = match mode {
        Mode::Whole => {
            let table = format!(
                "label: gpt\n\
                 size={ESP_MIB}MiB, type={ESP_TYPE}, uuid={}, name=\"EFI-SYSTEM\"\n\
                 size={BOOT_MIB}MiB, type={LINUX_DATA}, uuid={}, name=\"boot\"\n\
                 type={}, uuid={}, name=\"root\"\n",
                ids.esp,
                ids.boot,
                root_type(),
                ids.root
            );
            steps.push(Step {
                says: "Preparing the disk",
                weight: 3,
                ops: vec![
                    run("wipefs", &["--all", &disk.path]),
                    run_in(
                        "sfdisk",
                        &[
                            "--wipe",
                            "always",
                            "--wipe-partitions",
                            "always",
                            &disk.path,
                        ],
                        Input::Text(table),
                    ),
                    run("udevadm", &["settle", "--timeout=30"]),
                    run(
                        "mkfs.fat",
                        &["-F", "32", "-n", "EFI-SYSTEM", &by_partuuid(&ids.esp)],
                    ),
                ],
            });
            ids.esp.clone()
        }
        Mode::Beside => {
            let free = disk.free.ok_or("no free space")?;
            let esp = disk.esp.as_ref().ok_or("no EFI partition")?;
            let root_start = free.start_mib + BOOT_MIB;
            let root_size = free.size_mib - BOOT_MIB;
            let table = format!(
                "start={}MiB, size={BOOT_MIB}MiB, type={LINUX_DATA}, uuid={}, name=\"Wixzel OS boot\"\n\
                 start={root_start}MiB, size={root_size}MiB, type={}, uuid={}, name=\"Wixzel OS\"\n",
                free.start_mib,
                ids.boot,
                root_type(),
                ids.root
            );
            steps.push(Step {
                says: "Making room for Wixzel OS",
                weight: 3,
                ops: vec![
                    run_in("sfdisk", &["--append", &disk.path], Input::Text(table)),
                    run("udevadm", &["settle", "--timeout=30"]),
                ],
            });
            esp.partuuid.clone()
        }
    };
    let root_part = by_partuuid(&ids.root);
    let mapped = format!("/dev/mapper/{MAPPER}");
    let mut prepare = vec![run(
        "mkfs.ext4",
        &["-q", "-F", "-L", "boot", &by_partuuid(&ids.boot)],
    )];
    let root_dev = if lock == Lock::Off {
        root_part.clone()
    } else {
        let secret = if lock == Lock::Tpm {
            Input::Key
        } else {
            Input::Passphrase
        };
        prepare.push(run_in(
            "cryptsetup",
            &[
                "luksFormat",
                "--batch-mode",
                "--type",
                "luks2",
                "--uuid",
                &ids.luks,
                "--key-file=-",
                &root_part,
            ],
            secret.clone(),
        ));
        prepare.push(run_in(
            "cryptsetup",
            &["open", "--key-file=-", &root_part, MAPPER],
            secret,
        ));
        if lock == Lock::Tpm {
            // As bootc's tpm2-luks: the one-time key is replaced by the TPM.
            prepare.push(Op::WriteKey);
            prepare.push(run(
                "systemd-cryptenroll",
                &[
                    "--wipe-slot=all",
                    "--tpm2-device=auto",
                    &format!("--unlock-key-file={KEY_FILE}"),
                    &root_part,
                ],
            ));
            prepare.push(run("rm", &["-f", KEY_FILE]));
        }
        mapped
    };
    prepare.push(run("mkfs.xfs", &["-q", "-f", "-L", "root", &root_dev]));
    let boot = format!("{MNT}/boot");
    let efi = format!("{MNT}/boot/efi");
    prepare.extend([
        run("mkdir", &["-p", MNT]),
        run("mount", &[&root_dev, MNT]),
        run("mkdir", &["-p", &boot]),
        run("mount", &[&by_partuuid(&ids.boot), &boot]),
        run("mkdir", &["-p", &efi]),
        run("mount", &[&by_partuuid(&esp), &efi]),
        run("mkdir", &["-p", SCRATCH]),
        run("mount", &["--bind", SCRATCH, HOST_TMP]),
    ]);
    steps.push(Step {
        says: if lock == Lock::Off {
            "Preparing the disk"
        } else {
            "Locking the disk"
        },
        weight: 7,
        ops: prepare,
    });

    let mut install: Vec<String> = [
        "install",
        "to-filesystem",
        "--source-imgref",
        SOURCE,
        "--target-imgref",
        target(),
    ]
    .iter()
    .map(|a| (*a).to_owned())
    .collect();
    if lock != Lock::Off {
        install.push("--karg".into());
        install.push(format!("luks.uuid={}", ids.luks));
    }
    if lock == Lock::Tpm {
        install.push("--karg".into());
        install.push("luks.options=tpm2-device=auto,headless=true".into());
    }
    install.push(MNT.into());
    steps.push(Step {
        says: "Copying Wixzel OS to the disk",
        weight: 85,
        ops: vec![Op::Run {
            program: "bootc",
            args: install,
            input: Input::None,
        }],
    });

    // bootc leaves the root read-only when it's done.
    let mut finish = vec![
        run("umount", &[HOST_TMP]),
        run("mount", &["-o", "remount,rw", MNT]),
        run("rm", &["-rf", &format!("{MNT}/lost+found")]),
    ];
    if mode == Mode::Beside {
        let fs_uuid = &disk.esp.as_ref().ok_or("no EFI partition")?.fs_uuid;
        finish.push(run("mount", &["-o", "remount,rw", &boot]));
        finish.push(Op::Write {
            path: format!("{MNT}/boot/grub2/custom.cfg"),
            text: windows_entry(fs_uuid),
        });
    }
    finish.push(run("umount", &["--recursive", MNT]));
    if lock != Lock::Off {
        finish.push(run("cryptsetup", &["close", MAPPER]));
    }
    steps.push(Step {
        says: "Finishing",
        weight: 5,
        ops: finish,
    });
    Ok(steps)
}

/// GRUB's "Windows" entry, and a menu that waits for a choice
/// (bootupd's static config sources /boot/grub2/custom.cfg).
pub fn windows_entry(esp_fs_uuid: &str) -> String {
    format!(
        "# Wixzel OS was installed beside Windows (wx-install).\n\
         set timeout_style=menu\n\
         set timeout=5\n\
         menuentry 'Windows' --class windows {{\n\
         \tinsmod part_gpt\n\
         \tinsmod fat\n\
         \tsearch --no-floppy --fs-uuid --set=root {esp_fs_uuid}\n\
         \tchainloader /EFI/Microsoft/Boot/bootmgfw.efi\n\
         }}\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disks::disks;
    use crate::disks::tests::{GB, blank, machine, windows_disk};

    fn ids() -> Ids {
        Ids {
            esp: "11111111-1111-4111-8111-111111111111".into(),
            boot: "22222222-2222-4222-8222-222222222222".into(),
            root: "33333333-3333-4333-8333-333333333333".into(),
            luks: "44444444-4444-4444-8444-444444444444".into(),
        }
    }

    fn lines(steps: &[Step]) -> Vec<String> {
        steps
            .iter()
            .flat_map(|s| &s.ops)
            .map(|op| match op {
                Op::Run {
                    program,
                    args,
                    input,
                } => {
                    let mut l = format!("{program} {}", args.join(" "));
                    match input {
                        Input::None => {}
                        Input::Text(_) => l.push_str(" < table"),
                        Input::Passphrase => l.push_str(" < passphrase"),
                        Input::Key => l.push_str(" < key"),
                    }
                    l
                }
                Op::Write { path, .. } => format!("write {path}"),
                Op::WriteKey => "write key".into(),
            })
            .collect()
    }

    fn vm() -> Disk {
        disks(&machine(vec![blank("vda", 64 * GB)])).remove(0)
    }

    #[test]
    fn whole_disk_makes_its_own_parts_then_bootc_to_filesystem_from_the_stick() {
        for lock in [Lock::Off, Lock::Tpm, Lock::Passphrase] {
            let l = lines(&plan(&vm(), Mode::Whole, lock, &ids()).unwrap());
            assert_eq!(l[0], "wipefs --all /dev/vda", "{lock:?}");
            assert!(!l.iter().any(|x| x.contains("to-disk")), "{l:?}");
            let bootc = l.iter().position(|x| x.starts_with("bootc ")).unwrap();
            assert!(l[bootc].starts_with(&format!(
                "bootc install to-filesystem --source-imgref {SOURCE} --target-imgref {}",
                target()
            )));
        }
    }

    #[test]
    fn bootc_unpacks_on_the_new_disk_not_in_the_sticks_ram() {
        let beside = disks(&machine(vec![windows_disk(120)])).remove(0);
        for (d, mode) in [(vm(), Mode::Whole), (beside, Mode::Beside)] {
            let l = lines(&plan(&d, mode, Lock::Off, &ids()).unwrap());
            let at = |s: &str| {
                l.iter()
                    .position(|x| x == s)
                    .unwrap_or_else(|| panic!("{s} not in {l:?}"))
            };
            let bind = at(&format!("mount --bind {SCRATCH} {HOST_TMP}"));
            let bootc = l.iter().position(|x| x.starts_with("bootc ")).unwrap();
            assert!(at(&format!("mount /dev/disk/by-partuuid/{} {MNT}", ids().root)) < bind);
            assert!(bind < bootc);
            assert!(SCRATCH.starts_with(&format!("{MNT}/lost+found/")));
            // Afterwards: /var/tmp is the stick's again, and the folder goes.
            let un = at(&format!("umount {HOST_TMP}"));
            let rm = at(&format!("rm -rf {MNT}/lost+found"));
            assert!(bootc < un && un < rm && rm < at(&format!("umount --recursive {MNT}")));
        }
    }

    #[test]
    fn the_target_follows_this_architecture_on_ghcr() {
        assert!(target().starts_with("ghcr.io/wixzel/wixzel-os:dev-"));
        #[cfg(target_arch = "x86_64")]
        assert_eq!(target(), "ghcr.io/wixzel/wixzel-os:dev-x86-64");
        #[cfg(target_arch = "aarch64")]
        assert_eq!(target(), "ghcr.io/wixzel/wixzel-os:dev-arm64-generic");
    }

    #[test]
    fn whole_disk_with_a_passphrase_partitions_and_locks_it() {
        let steps = plan(&vm(), Mode::Whole, Lock::Passphrase, &ids()).unwrap();
        let l = lines(&steps);
        let i = ids();
        let want = [
            "wipefs --all /dev/vda".to_owned(),
            "sfdisk --wipe always --wipe-partitions always /dev/vda < table".into(),
            "udevadm settle --timeout=30".into(),
            format!(
                "mkfs.fat -F 32 -n EFI-SYSTEM /dev/disk/by-partuuid/{}",
                i.esp
            ),
            format!("mkfs.ext4 -q -F -L boot /dev/disk/by-partuuid/{}", i.boot),
            format!(
                "cryptsetup luksFormat --batch-mode --type luks2 --uuid {} --key-file=- /dev/disk/by-partuuid/{} < passphrase",
                i.luks, i.root
            ),
            format!(
                "cryptsetup open --key-file=- /dev/disk/by-partuuid/{} wixzel-root < passphrase",
                i.root
            ),
            "mkfs.xfs -q -f -L root /dev/mapper/wixzel-root".into(),
            format!("mkdir -p {MNT}"),
            format!("mount /dev/mapper/wixzel-root {MNT}"),
            format!("mkdir -p {MNT}/boot"),
            format!("mount /dev/disk/by-partuuid/{} {MNT}/boot", i.boot),
            format!("mkdir -p {MNT}/boot/efi"),
            format!("mount /dev/disk/by-partuuid/{} {MNT}/boot/efi", i.esp),
            format!("mkdir -p {SCRATCH}"),
            format!("mount --bind {SCRATCH} {HOST_TMP}"),
            format!(
                "bootc install to-filesystem --source-imgref {SOURCE} --target-imgref {} --karg luks.uuid={} {MNT}",
                target(),
                i.luks
            ),
            format!("umount {HOST_TMP}"),
            format!("mount -o remount,rw {MNT}"),
            format!("rm -rf {MNT}/lost+found"),
            format!("umount --recursive {MNT}"),
            "cryptsetup close wixzel-root".into(),
        ];
        assert_eq!(l, want);
        let Op::Run {
            input: Input::Text(table),
            ..
        } = &steps[0].ops[1]
        else {
            panic!()
        };
        assert!(table.starts_with("label: gpt\n"), "{table}");
        assert!(table.contains(&format!("uuid={}, name=\"root\"", i.root)));
        assert!(table.contains(root_type()));
        // Weights add up to the whole bar.
        assert_eq!(steps.iter().map(|s| s.weight).sum::<u32>(), 100);
    }

    #[test]
    fn beside_windows_adds_two_partitions_in_the_free_space_and_moves_nothing() {
        let d = disks(&machine(vec![windows_disk(120)])).remove(0);
        let free = d.free.unwrap();
        let steps = plan(&d, Mode::Beside, Lock::Off, &ids()).unwrap();
        let l = lines(&steps);
        let i = ids();
        assert_eq!(l[0], "sfdisk --append /dev/nvme0n1 < table");
        // Nothing wipes, formats or resizes what's already there.
        for line in &l {
            assert!(!line.starts_with("wipefs"), "{line}");
            assert!(!line.contains("ntfs") && !line.contains("resize"), "{line}");
            if line.starts_with("mkfs") {
                assert!(
                    line.contains(&i.boot) || line.contains(&i.root),
                    "formats only what it made: {line}"
                );
            }
        }
        assert!(l.contains(&format!(
            "mount /dev/disk/by-partuuid/0a1b2c3d-0000-4000-8000-000000000001 {MNT}/boot/efi"
        )));
        assert!(l.contains(&format!("write {MNT}/boot/grub2/custom.cfg")));
        let Op::Run {
            input: Input::Text(table),
            ..
        } = &steps[0].ops[0]
        else {
            panic!()
        };
        let starts: Vec<u64> = table
            .lines()
            .map(|l| l["start=".len()..l.find("MiB").unwrap()].parse().unwrap())
            .collect();
        assert_eq!(starts, [free.start_mib, free.start_mib + BOOT_MIB]);
        assert!(table.contains(&format!("size={}MiB", free.size_mib - BOOT_MIB)));
        let finish = &steps.last().unwrap().ops;
        let w = finish
            .iter()
            .position(|o| matches!(o, Op::Write { .. }))
            .unwrap();
        // bootc leaves /boot read-only.
        assert!(
            matches!(&finish[w - 1], Op::Run { program: "mount", args, .. } if args.join(" ") == format!("-o remount,rw {MNT}/boot"))
        );
        let Op::Write { text, .. } = &finish[w] else {
            panic!()
        };
        assert!(text.contains("search --no-floppy --fs-uuid --set=root 1A2B-3C4D"));
        assert!(text.contains("chainloader /EFI/Microsoft/Boot/bootmgfw.efi"));
    }

    #[test]
    fn beside_windows_with_the_tpm_enrols_it_and_drops_the_one_time_key() {
        let d = disks(&machine(vec![windows_disk(120)])).remove(0);
        let l = lines(&plan(&d, Mode::Beside, Lock::Tpm, &ids()).unwrap());
        let at = |p: &str| l.iter().position(|x| x.starts_with(p)).unwrap();
        assert!(l[at("cryptsetup luksFormat")].ends_with("< key"));
        assert!(l[at("cryptsetup open")].ends_with("< key"));
        assert!(at("write key") < at("systemd-cryptenroll"));
        assert!(at("systemd-cryptenroll") < at(&format!("rm -f {KEY_FILE}")));
        assert!(at(&format!("rm -f {KEY_FILE}")) < at("bootc"));
        assert!(l[at("bootc")].contains(
            "--karg luks.uuid=44444444-4444-4444-8444-444444444444 --karg luks.options=tpm2-device=auto,headless=true"
        ));
    }

    #[test]
    fn beside_is_refused_where_it_isnt_offered() {
        assert!(plan(&vm(), Mode::Beside, Lock::Off, &ids()).is_err());
        let small = disks(&machine(vec![windows_disk(20)])).remove(0);
        assert!(plan(&small, Mode::Beside, Lock::Off, &ids()).is_err());
    }
}
