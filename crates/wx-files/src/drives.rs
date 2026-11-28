//! Devices: the Pi's own storage and removable drives.
//!
//! A drive shows once it's mounted where desktops mount them,
//! `/run/media/$USER/NAME` (udisks2) or `/media/…`, read from
//! `/proc/self/mountinfo`. `wx-files --automount` (a user service) mounts a
//! drive when it's plugged in, and Eject unmounts and powers it off, both
//! through udisks2 (`udisksctl`), which lets the user at the seat do this
//! without a password. Without udisks2, Eject falls back to `umount`, which
//! only works for drives the user may unmount.

use std::path::{Path, PathBuf};

/// A mounted drive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Drive {
    /// What the sidebar calls it: the mount folder's name (udisks names it
    /// after the drive's label).
    pub name: String,
    pub mount: PathBuf,
    /// The block device, e.g. /dev/sda1.
    pub source: String,
}

/// Removable drives in a mountinfo text, in mount order.
pub fn removable(mountinfo: &str) -> Vec<Drive> {
    let mut out = Vec::new();
    for line in mountinfo.lines() {
        // id parent maj:min root mount opts [optional…] - fstype source super
        let (pre, post) = match line.split_once(" - ") {
            Some(x) => x,
            None => continue,
        };
        let f: Vec<&str> = pre.split(' ').collect();
        let g: Vec<&str> = post.split(' ').collect();
        if f.len() < 5 || g.len() < 2 {
            continue;
        }
        let mount = PathBuf::from(unescape(f[4]));
        let source = unescape(g[1]);
        let under = mount.starts_with("/run/media") || mount.starts_with("/media");
        if !under || !source.starts_with("/dev/") || mount.components().count() < 3 {
            continue;
        }
        let name = mount
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        out.retain(|d: &Drive| d.mount != mount);
        out.push(Drive {
            name,
            mount,
            source,
        });
    }
    out
}

/// mountinfo writes space, tab, newline and backslash as \040 and so on.
fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\'
            && b.len() >= i + 4
            && let Some(v) = std::str::from_utf8(&b[i + 1..i + 4])
                .ok()
                .and_then(|o| u8::from_str_radix(o, 8).ok())
        {
            out.push(v);
            i += 4;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The drives mounted now.
pub fn mounted() -> Vec<Drive> {
    removable(&std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default())
}

/// Free and total bytes on the filesystem holding `p`.
pub fn space(p: &Path) -> Option<(u64, u64)> {
    let s = rustix::fs::statvfs(p).ok()?;
    let f = s.f_frsize;
    Some((s.f_bavail * f, s.f_blocks * f))
}

/// The drive `p` is on, if it's one of `drives`.
pub fn drive_of<'a>(p: &Path, drives: &'a [Drive]) -> Option<&'a Drive> {
    drives
        .iter()
        .filter(|d| p.starts_with(&d.mount))
        .max_by_key(|d| d.mount.components().count())
}

fn found(cmd: &str) -> bool {
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).any(|d| d.join(cmd).is_file()))
        .unwrap_or(false)
}

/// Unmount the drive and, where udisks2 is there, power it off so it can be
/// pulled out. Blocks until done (a second or so); run it off the UI thread.
pub fn eject(d: &Drive) -> Result<(), String> {
    let run = |cmd: &str, args: &[&str]| -> Result<(), String> {
        let out = std::process::Command::new(cmd)
            .args(args)
            .output()
            .map_err(|e| e.to_string())?;
        if out.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
        }
    };
    if found("udisksctl") {
        run(
            "udisksctl",
            &["unmount", "--no-user-interaction", "-b", &d.source],
        )?;
        // The whole disk powers off; a drive that can't (an SD card reader)
        // is still safe to pull once unmounted.
        let _ = run(
            "udisksctl",
            &["power-off", "--no-user-interaction", "-b", &d.source],
        );
        Ok(())
    } else {
        run("umount", &[&d.mount.to_string_lossy()])
    }
}

/// udisks2 is installed (it mounts drives as they're plugged in).
pub fn has_udisks() -> bool {
    found("udisksctl")
}

/// What [`to_mount`] reads from lsblk, in this order.
pub const LSBLK_COLUMNS: &str = "PATH,PKNAME,HOTPLUG,FSTYPE,MOUNTPOINT,RM,TRAN";

/// The plugged-in filesystems that aren't mounted yet, from
/// `lsblk -rnpo` with [`LSBLK_COLUMNS`] (raw: one device a
/// line, fields split by single spaces, an empty field left empty). Swap
/// and encrypted volumes are skipped: one isn't for files, the other needs
/// a passphrase first. So is every partition of a disk the system runs
/// from: an SD card can count as hot-plugged, and its spare boot partition
/// mustn't turn up as a drive.
pub fn to_mount(lsblk: &str) -> Vec<String> {
    let rows: Vec<Vec<&str>> = lsblk.lines().map(|l| l.split(' ').collect()).collect();
    // Removable: hot-pluggable, marked removable, or on USB. HOTPLUG alone
    // isn't enough: on the Pi 5 a USB stick reads HOTPLUG 0 and the SD card
    // the system runs from reads 1 (2026-11-28). A partition's own row may
    // leave TRAN empty, so its disk's row counts too (checked by the caller).
    let is_removable = |f: &[&str]| {
        f.get(2) == Some(&"1") || f.get(5) == Some(&"1") || f.get(6) == Some(&"usb")
    };
    let system = |m: &str| {
        m == "/"
            || m == "[SWAP]"
            || ["/boot", "/usr", "/var", "/etc", "/home"]
                .iter()
                .any(|s| m == *s || m.starts_with(&format!("{s}/")))
    };
    let system_disks: std::collections::HashSet<&str> = rows
        .iter()
        .filter(|f| f.get(4).is_some_and(|m| system(m)))
        .flat_map(|f| [f[0], f.get(1).copied().unwrap_or("")])
        .filter(|d| !d.is_empty())
        .collect();
    rows.iter()
        .filter_map(|f| {
            let (path, disk, fstype, mountpoint) = (
                f.first()?,
                f.get(1)?,
                f.get(3)?,
                f.get(4).unwrap_or(&""),
            );
            if system_disks.contains(path) || system_disks.contains(disk) {
                return None;
            }
            let wanted = (is_removable(f.as_slice())
                || rows.iter().any(|d| d[0] == *disk && is_removable(d.as_slice())))
                && !fstype.is_empty()
                && !matches!(*fstype, "swap" | "crypto_LUKS" | "BitLocker")
                && mountpoint.is_empty()
                && path.starts_with("/dev/");
            wanted.then(|| path.to_string())
        })
        .collect()
}

/// Mounts drives as they're plugged in, until killed. Cheap while nothing
/// changes: one read of `/proc/partitions` every 2 s, and `lsblk` only when
/// that changes. Each device is mounted once per plugging-in, so a drive
/// the user ejected (but didn't pull out) isn't mounted again.
pub fn automount() -> ! {
    if !found("udisksctl") {
        eprintln!("wx-files: no udisksctl, so drives aren't mounted when plugged in");
    }
    let mut last = String::new();
    let mut seen: std::collections::HashSet<String> = Default::default();
    loop {
        let now = std::fs::read_to_string("/proc/partitions").unwrap_or_default();
        if now != last {
            last = now;
            let out = std::process::Command::new("lsblk")
                .args(["-rnpo", LSBLK_COLUMNS])
                .output();
            if let Ok(out) = out {
                let text = String::from_utf8_lossy(&out.stdout);
                let present: std::collections::HashSet<String> = text
                    .lines()
                    .filter_map(|l| l.split(' ').next().map(str::to_string))
                    .collect();
                seen.retain(|p| present.contains(p));
                for dev in to_mount(&text) {
                    if seen.insert(dev.clone()) {
                        let r = std::process::Command::new("udisksctl")
                            .args(["mount", "--no-user-interaction", "-b", &dev])
                            .output();
                        if let Ok(r) = r
                            && !r.status.success()
                        {
                            eprintln!(
                                "wx-files: couldn't mount {dev}: {}",
                                String::from_utf8_lossy(&r.stderr).trim()
                            );
                        }
                    }
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
}
