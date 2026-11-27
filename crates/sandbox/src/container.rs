//! The agent's own dev container (docs/milestones/m2-container.md): the
//! system folders as overlays on a user-owned copy of the host's, so `dnf
//! install` inside the sandbox works and lands only in the agent's layer.
//!
//! An overlay straight on the host's `/usr` can't be written: its files
//! belong to the real root, which a user namespace can't map. The copy
//! belongs to the user, who is root inside the namespace. On btrfs the copy
//! is a reflink, so it costs no disk.

use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

/// One agent's container for one project.
#[derive(Clone, Debug)]
pub struct DevContainer {
    /// The user-owned copy of `/usr` and `/etc` (and an empty `/var`).
    pub base: PathBuf,
    /// Holds `usr`, `etc` and `var`, each with `upper` and `work`.
    pub dir: PathBuf,
}

/// The system folders the container overlays.
pub const SYSTEM: [&str; 3] = ["usr", "etc", "var"];

/// Capabilities root has inside the agent's namespace: enough for package
/// managers to own, chmod and chown files. They reach only what the
/// namespace maps, which is the user's own files.
pub const CAPS: [&str; 7] = [
    "CAP_CHOWN",
    "CAP_DAC_OVERRIDE",
    "CAP_FOWNER",
    "CAP_FSETID",
    "CAP_SETUID",
    "CAP_SETGID",
    "CAP_SETFCAP",
];

/// The host's package state, so the base is rebuilt after a system update.
fn host_version() -> String {
    use std::os::unix::fs::MetadataExt;
    match std::fs::metadata("/usr/lib/sysimage/rpm/rpmdb.sqlite") {
        Ok(m) => format!("{:x}-{:x}", m.mtime(), m.size()),
        Err(_) => "unversioned".into(),
    }
}

/// The base for the host as it is now, in `bases`, made if it doesn't exist
/// yet. `label` gives new folders an SELinux type agents can use.
pub fn prepare_base(bases: &Path, label: Option<&str>) -> Result<PathBuf, String> {
    let base = bases.join(host_version());
    if base.join("usr/bin").is_dir() {
        return Ok(base);
    }
    let tmp = bases.join(format!(".new-{}", std::process::id()));
    let fail = |e: io::Error| format!("can't make the dev container base: {e}");
    std::fs::create_dir_all(&tmp).map_err(fail)?;
    if let Some(ty) = label {
        crate::set_label(&tmp, ty).map_err(fail)?;
    }
    eprintln!("wx: copying /usr and /etc for agents' dev containers (once per system update)");
    // Files only root can read (like /etc/shadow) aren't copied; that's fine.
    let _ = Command::new("cp")
        .args(["-a", "--reflink=auto", "/usr", "/etc"])
        .arg(&tmp)
        .stderr(std::process::Stdio::null())
        .status()
        .map_err(fail)?;
    if !tmp.join("usr/bin").is_dir() {
        let _ = remove_tree(&tmp);
        return Err("can't make the dev container base: copying /usr failed".into());
    }
    std::fs::create_dir_all(tmp.join("var")).map_err(fail)?;
    owner_writable(&tmp);
    if let Err(e) = std::fs::rename(&tmp, &base) {
        // Another wx made it at the same time.
        let _ = remove_tree(&tmp);
        if !base.join("usr/bin").is_dir() {
            return Err(fail(e));
        }
    }
    Ok(base)
}

/// Gives the copy's read-only folders (Fedora's `/usr/bin` is 0555) their
/// owner's write bit. Some kernels (CI's) refuse to create a file in an
/// overlay folder copied up from a read-only one, even for root in the
/// namespace. The copy is the user's own, so this opens nothing new.
fn owner_writable(dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let Ok(meta) = dir.symlink_metadata() else {
        return;
    };
    if !meta.is_dir() {
        return;
    }
    let mode = meta.permissions().mode();
    if mode & 0o200 == 0 {
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode | 0o200));
    }
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            owner_writable(&e.path());
        }
    }
}

/// Where `agent`'s container for `project` lives.
pub fn container_dir(layers: &Path, agent: &str, project: &Path) -> PathBuf {
    // FNV-1a: stable across Rust versions, unlike the standard hasher.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in project.as_os_str().as_encoded_bytes() {
        h = (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3);
    }
    layers
        .join("containers")
        .join(agent)
        .join(format!("{h:016x}"))
}

impl DevContainer {
    /// Makes the overlay folders, and notes the project for `wx reset`.
    pub fn prepare(&self, project: &Path, label: Option<&str>) -> Result<(), String> {
        let fail = |e: io::Error| format!("can't make the dev container: {e}");
        std::fs::create_dir_all(&self.dir).map_err(fail)?;
        if let Some(ty) = label {
            crate::set_label(&self.dir, ty).map_err(fail)?;
        }
        for sys in SYSTEM {
            for sub in ["upper", "work"] {
                std::fs::create_dir_all(self.dir.join(sys).join(sub)).map_err(fail)?;
            }
        }
        std::fs::write(self.dir.join("project"), project.display().to_string()).map_err(fail)
    }

    /// bubblewrap's arguments for the system folders.
    pub fn bwrap_args(&self) -> Vec<String> {
        let s = |p: PathBuf| p.display().to_string();
        let mut a = Vec::new();
        for sys in SYSTEM {
            a.extend([
                "--overlay-src".into(),
                s(self.base.join(sys)),
                "--overlay".into(),
                s(self.dir.join(sys).join("upper")),
                s(self.dir.join(sys).join("work")),
                format!("/{sys}"),
            ]);
        }
        a.extend(["--uid".into(), "0".into(), "--gid".into(), "0".into()]);
        for cap in CAPS {
            a.extend(["--cap-add".into(), cap.into()]);
        }
        a
    }
}

/// Deletes a tree whose folders may be read-only (a copy of `/usr` is).
pub fn remove_tree(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fn open_up(p: &Path) {
        let Ok(meta) = p.symlink_metadata() else {
            return;
        };
        if meta.is_dir() {
            let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o700));
            if let Ok(entries) = std::fs::read_dir(p) {
                for e in entries.flatten() {
                    open_up(&e.path());
                }
            }
        }
    }
    open_up(path);
    std::fs::remove_dir_all(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_project_gets_its_own_container() {
        let l = Path::new("/h/.local/share/wixzel");
        let a = container_dir(l, "claude", Path::new("/h/code/a"));
        let b = container_dir(l, "claude", Path::new("/h/code/b"));
        assert_ne!(a, b);
        assert!(a.starts_with(l.join("containers/claude")));
        assert_eq!(a, container_dir(l, "claude", Path::new("/h/code/a")));
    }

    #[test]
    fn the_container_overlays_the_system_and_makes_root() {
        let c = DevContainer {
            base: "/b".into(),
            dir: "/c".into(),
        };
        let a = c.bwrap_args().join(" ");
        assert!(
            a.contains("--overlay-src /b/usr --overlay /c/usr/upper /c/usr/work /usr"),
            "{a}"
        );
        assert!(a.contains("--overlay /c/var/upper /c/var/work /var"), "{a}");
        assert!(a.contains("--uid 0 --gid 0"), "{a}");
        assert!(a.contains("--cap-add CAP_DAC_OVERRIDE"), "{a}");
        assert!(!a.contains("CAP_SYS_ADMIN"), "{a}");
    }
}
