//! Devices: the Pi's own storage and removable drives.
//!
//! A drive shows once it's mounted where desktops mount them,
//! `/run/media/$USER/NAME` (udisks2) or `/media/…`, read from
//! `/proc/self/mountinfo`. Mounting a drive when it's plugged in and
//! ejecting it are udisks2's job (`udisksctl`); without it, Eject falls back
//! to `umount`, which only works for drives the user may unmount.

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
