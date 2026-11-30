//! System updates for the Pi while its image is package-based (ADR-0026,
//! option A). An update bundle is a folder: `manifest.json`, its Ed25519
//! signature `manifest.json.sig` (hex), and the RPMs the manifest lists by
//! name, NEVRA, size and SHA-256. Where the folder came from doesn't
//! matter (GitHub, a USB stick, Downloads): nothing is installed unless the
//! signature verifies against a key shipped in the image, and every file
//! is hashed as it's copied into a root-only folder, which is the copy
//! `dnf5` installs.
//!
//! - `wx-sys update stage DIR`: checks DIR's bundle, copies it to
//!   `/var/lib/wixzel/update/staged` and records a `dnf5 --offline`
//!   transaction, run on the next restart.
//! - `wx-sys update back`: the same for the bundle kept from before the
//!   last update (a downgrade).
//! - `wx-sys update restart`: restarts into the recorded transaction.
//! - `wx-sys update settle`: at boot, keeps the bundle that got installed.
//! - `wx-sys update status`: what's installed, staged and kept.

use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use rustix::fs::{Mode, OFlags};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{Result, command};

/// The device's own facts, shipped in the image's packages.
pub const INFO: &str = "usr/share/wixzel/update";
/// Bundles: `staged` (to install on restart), `installed`, `previous`.
pub const STATE: &str = "var/lib/wixzel/update";
/// A local choice of channel, over the image's.
const CHANNEL_OVERRIDE: &str = "etc/wixzel/update-channel";

pub const MAX_FILES: usize = 16;
pub const MAX_FILE_SIZE: u64 = 2 << 30;
pub const MAX_MANIFEST: u64 = 64 * 1024;

/// One file of a bundle.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub name: String,
    pub nevra: String,
    pub size: u64,
    pub sha256: String,
}

/// A bundle's manifest, checked.
#[derive(Debug, Clone, PartialEq)]
pub struct Manifest {
    pub target: String,
    pub channel: String,
    pub build: u64,
    pub version: String,
    pub commit: String,
    pub built: String,
    pub notes: String,
    pub files: Vec<Entry>,
}

/// What this device is and trusts.
#[derive(Debug, Clone)]
pub struct Device {
    pub target: String,
    pub channel: String,
    /// The build installed now (0 when unknown: a local build).
    pub build: u64,
    pub keys: Vec<[u8; 32]>,
}

/// A target or channel name: lower-case letters, digits and dashes.
fn is_word(s: &str) -> bool {
    (1..=40).contains(&s.len())
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// A bundle's file name: one plain `*.rpm` name, never a path.
pub fn is_file_name(name: &str) -> bool {
    (5..=200).contains(&name.len())
        && name.ends_with(".rpm")
        && !name.starts_with('.')
        && !name.starts_with('-')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-' | '~' | '^'))
}

fn is_nevra(s: &str) -> bool {
    (3..=200).contains(&s.len())
        && !s.starts_with('-')
        && s.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-' | '~' | '^' | ':')
        })
}

fn is_sha256(s: &str) -> bool {
    s.len() == 64 && s.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'))
}

/// Text shown to the user: no control characters, at most `max` chars.
fn plain(s: &str, max: usize) -> String {
    s.chars()
        .filter(|c| !c.is_control() || *c == '\n')
        .take(max)
        .collect()
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn unhex(s: &str) -> Option<Vec<u8>> {
    let s = s.trim();
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

/// A public key file: 32 bytes as hex.
pub fn parse_key(text: &str) -> Result<[u8; 32]> {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with('#'))
        .unwrap_or("");
    unhex(line)
        .and_then(|b| <[u8; 32]>::try_from(b).ok())
        .ok_or_else(|| "a key is 64 hex digits (an Ed25519 public key)".into())
}

/// Checks a manifest's shape (not its signature).
pub fn parse_manifest(bytes: &[u8]) -> Result<Manifest> {
    let v: Value = serde_json::from_slice(bytes).map_err(|e| format!("manifest: {e}"))?;
    if v["format"] != 1 {
        return Err("manifest: unknown format".into());
    }
    let s = |k: &str| v[k].as_str().unwrap_or("").to_owned();
    let (target, channel) = (s("target"), s("channel"));
    if !is_word(&target) || !is_word(&channel) {
        return Err("manifest: bad target or channel".into());
    }
    let build = v["build"].as_u64().ok_or("manifest: no build number")?;
    let list = v["files"].as_array().ok_or("manifest: no files")?;
    if list.is_empty() || list.len() > MAX_FILES {
        return Err(format!("manifest: 1–{MAX_FILES} files"));
    }
    let mut files: Vec<Entry> = Vec::new();
    for f in list {
        let e = Entry {
            name: f["name"].as_str().unwrap_or("").to_owned(),
            nevra: f["nevra"].as_str().unwrap_or("").to_owned(),
            size: f["size"].as_u64().unwrap_or(u64::MAX),
            sha256: f["sha256"].as_str().unwrap_or("").to_owned(),
        };
        if !is_file_name(&e.name) {
            return Err(format!(
                "manifest: {:?} isn't a plain .rpm name",
                plain(&e.name, 80)
            ));
        }
        if !is_nevra(&e.nevra) || !is_sha256(&e.sha256) || e.size > MAX_FILE_SIZE {
            return Err(format!("manifest: {}: bad NEVRA, size or SHA-256", e.name));
        }
        if files.iter().any(|x| x.name == e.name) {
            return Err(format!("manifest: {} is listed twice", e.name));
        }
        files.push(e);
    }
    Ok(Manifest {
        target,
        channel,
        build,
        version: plain(&s("version"), 100),
        commit: plain(&s("commit"), 100),
        built: plain(&s("built"), 100),
        notes: plain(&s("notes"), 4000),
        files,
    })
}

/// The signature (hex, 64 bytes) over the manifest's exact bytes, by any of
/// `keys`.
pub fn verify_signature(manifest: &[u8], sig_hex: &[u8], keys: &[[u8; 32]]) -> Result<()> {
    let sig = std::str::from_utf8(sig_hex)
        .ok()
        .and_then(unhex)
        .filter(|s| s.len() == 64)
        .ok_or("the signature isn't 128 hex digits")?;
    if keys.is_empty() {
        return Err("this system has no update keys, so it can't trust any update".into());
    }
    let ok = keys.iter().any(|k| {
        ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, k)
            .verify(manifest, &sig)
            .is_ok()
    });
    if ok {
        Ok(())
    } else {
        Err("the signature doesn't match any update key: refused".into())
    }
}

fn read_trim(path: &Path) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

/// This device: its target, channel, installed build and keys.
pub fn read_device(root: &Path) -> Result<Device> {
    let info = root.join(INFO);
    let target = read_trim(&info.join("target"))
        .filter(|t| is_word(t))
        .ok_or("this system has no update target (it updates another way, or not yet)")?;
    let channel = read_trim(&root.join(CHANNEL_OVERRIDE))
        .or_else(|| read_trim(&info.join("channel")))
        .filter(|c| is_word(c))
        .unwrap_or_else(|| "dev".into());
    let build = read_trim(&info.join("build"))
        .and_then(|b| b.parse().ok())
        .unwrap_or(0);
    let mut keys = Vec::new();
    if let Ok(dir) = std::fs::read_dir(info.join("keys")) {
        let mut names: Vec<_> = dir.flatten().map(|e| e.path()).collect();
        names.sort();
        for p in names {
            if p.extension().is_some_and(|x| x == "pub") {
                let text = std::fs::read_to_string(&p).map_err(|e| e.to_string())?;
                keys.push(parse_key(&text).map_err(|e| format!("{}: {e}", p.display()))?);
            }
        }
    }
    Ok(Device {
        target,
        channel,
        build,
        keys,
    })
}

/// Checks a signed manifest against this device.
pub fn check(manifest: &[u8], sig: &[u8], dev: &Device) -> Result<Manifest> {
    verify_signature(manifest, sig, &dev.keys)?;
    let m = parse_manifest(manifest)?;
    if m.target != dev.target {
        return Err(format!(
            "this update is for {}, and this system is {}",
            m.target, dev.target
        ));
    }
    if m.channel != dev.channel {
        return Err(format!(
            "this update is from the {} channel, and this system follows {}",
            m.channel, dev.channel
        ));
    }
    Ok(m)
}

/// Opens `dir` (absolute or relative to the working folder).
fn open_dir(dir: &Path) -> Result<std::os::fd::OwnedFd> {
    rustix::fs::open(
        dir,
        OFlags::DIRECTORY | OFlags::RDONLY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|e| format!("{}: {e}", dir.display()))
}

/// Opens one regular file in `dir`, never through a symlink.
fn open_file(dir: &std::os::fd::OwnedFd, name: &str) -> Result<std::fs::File> {
    let fd = rustix::fs::openat(
        dir,
        name,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK,
        Mode::empty(),
    )
    .map_err(|e| format!("{name}: {e} (symlinks aren't followed)"))?;
    let st = rustix::fs::fstat(&fd).map_err(|e| format!("{name}: {e}"))?;
    if rustix::fs::FileType::from_raw_mode(st.st_mode) != rustix::fs::FileType::RegularFile {
        return Err(format!("{name} isn't a plain file"));
    }
    Ok(std::fs::File::from(fd))
}

fn read_small(dir: &std::os::fd::OwnedFd, name: &str) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    open_file(dir, name)?
        .take(MAX_MANIFEST + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("{name}: {e}"))?;
    if bytes.len() as u64 > MAX_MANIFEST {
        return Err(format!("{name} is too big"));
    }
    Ok(bytes)
}

/// Copies `e` from `src` to `dst`, hashing what's written; the copy is
/// refused (and removed) unless its size and hash are the manifest's.
fn copy_checked(
    src: &std::os::fd::OwnedFd,
    dst: &Path,
    e: &Entry,
    progress: &mut Progress,
) -> Result<()> {
    let mut from = open_file(src, &e.name)?.take(e.size + 1);
    let path = dst.join(&e.name);
    let mut to = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|err| format!("{}: {err}", path.display()))?;
    let mut hash = Sha256::new();
    let mut size = 0u64;
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = from
            .read(&mut buf)
            .map_err(|err| format!("{}: {err}", e.name))?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
        to.write_all(&buf[..n])
            .map_err(|err| format!("{}: {err}", path.display()))?;
        size += n as u64;
        progress.add(n as u64);
    }
    to.sync_all().map_err(|err| err.to_string())?;
    if size != e.size || hex(&hash.finalize()) != e.sha256 {
        let _ = std::fs::remove_file(&path);
        return Err(format!(
            "{} doesn't match the signed manifest (size or SHA-256): refused",
            e.name
        ));
    }
    Ok(())
}

/// What a running check or install is doing, for Settings › Updates: the
/// file `progress` in its state folder holds `FRACTION\tTEXT` (FRACTION
/// is -1 while the share done is unknown). Best effort: a failed write
/// changes nothing, and the file goes when this is dropped.
pub struct Progress {
    path: PathBuf,
    label: String,
    total: u64,
    done: u64,
    shown: i64,
}

impl Progress {
    pub fn new(dir: &Path) -> Progress {
        Progress {
            path: dir.join("progress"),
            label: String::new(),
            total: 0,
            done: 0,
            shown: -1,
        }
    }

    /// A step whose share done isn't known.
    pub fn step(&mut self, text: &str) {
        self.total = 0;
        self.write(-1.0, text);
    }

    /// A step of `total` bytes; `add` counts them.
    pub fn bytes(&mut self, label: &str, total: u64) {
        self.label = label.to_owned();
        self.total = total.max(1);
        self.done = 0;
        self.shown = -1;
        self.add(0);
    }

    pub fn add(&mut self, n: u64) {
        if self.total == 0 {
            return;
        }
        self.done += n;
        let pct = (self.done.min(self.total) * 100 / self.total) as i64;
        if pct == self.shown {
            return;
        }
        self.shown = pct;
        const MB: u64 = 1 << 20;
        let text = format!(
            "{} ({} of {} MB)",
            self.label,
            self.done / MB,
            self.total.div_ceil(MB)
        );
        self.write(pct as f64 / 100.0, &text);
    }

    fn write(&self, fraction: f64, text: &str) {
        let tmp = self.path.with_extension("new");
        if std::fs::write(&tmp, format!("{fraction}\t{text}\n")).is_ok() {
            let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644));
            let _ = std::fs::rename(&tmp, &self.path);
        }
    }
}

impl Drop for Progress {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Copies the bundle's files, checked, and its signed manifest into `new`.
fn fill(
    src: &std::os::fd::OwnedFd,
    new: &Path,
    m: &Manifest,
    manifest: &[u8],
    sig: &[u8],
    progress: &mut Progress,
) -> Result<()> {
    let total = m.files.iter().map(|f| f.size).sum();
    progress.bytes("Checking and copying the update", total);
    for e in &m.files {
        copy_checked(src, new, e, progress)?;
    }
    std::fs::write(new.join("manifest.json"), manifest).map_err(|e| e.to_string())?;
    std::fs::write(new.join("manifest.json.sig"), sig).map_err(|e| e.to_string())
}

/// A bundle folder kept by us (`installed`, `previous`): its manifest, as
/// written after it was checked.
fn kept(root: &Path, which: &str) -> Option<Manifest> {
    let bytes = std::fs::read(root.join(STATE).join(which).join("manifest.json")).ok()?;
    parse_manifest(&bytes).ok()
}

fn state_dir(root: &Path) -> Result<std::path::PathBuf> {
    let dir = root.join(STATE);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    // Readable, so `wx update status` needn't be root; written only by root.
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755))
        .map_err(|e| e.to_string())?;
    Ok(dir)
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Direction {
    Forward,
    Back,
}

/// Checks the bundle in `src` and stages it for the next restart.
pub fn stage(src: &Path, root: &Path, direction: Direction) -> Result<Value> {
    let dev = read_device(root)?;
    let mut progress = Progress::new(&state_dir(root)?);
    progress.step("Checking the update's signature…");
    let src_fd = open_dir(src)?;
    let manifest = read_small(&src_fd, "manifest.json")?;
    let sig = read_small(&src_fd, "manifest.json.sig")?;
    let m = check(&manifest, &sig, &dev)?;
    match direction {
        Direction::Forward if m.build <= dev.build => {
            return Err(format!(
                "build {} isn't newer than this system's {}: refused",
                m.build, dev.build
            ));
        }
        Direction::Back if m.build == dev.build => {
            return Err(format!("build {} is the one installed", m.build));
        }
        _ => {}
    }
    let state = state_dir(root)?;
    let new = state.join("staged.new");
    let _ = std::fs::remove_dir_all(&new);
    std::fs::create_dir(&new).map_err(|e| format!("{}: {e}", new.display()))?;
    std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755))
        .map_err(|e| e.to_string())?;
    if let Err(e) = fill(&src_fd, &new, &m, &manifest, &sig, &mut progress) {
        let _ = std::fs::remove_dir_all(&new);
        return Err(e);
    }
    // Only what changed goes to dnf: an unchanged package would be
    // "already installed" (forward) or "can't downgrade" (back).
    let installed: Vec<String> = kept(root, "installed")
        .map(|k| k.files.into_iter().map(|f| f.nevra).collect())
        .unwrap_or_default();
    let changed: Vec<&Entry> = m
        .files
        .iter()
        .filter(|f| !installed.contains(&f.nevra))
        .collect();
    if changed.is_empty() {
        let _ = std::fs::remove_dir_all(&new);
        return Err("nothing in this update differs from what's installed".into());
    }
    let staged = state.join("staged");
    let _ = std::fs::remove_dir_all(&staged);
    std::fs::rename(&new, &staged).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(state.join("last-error"));
    let paths: Vec<String> = changed
        .iter()
        .map(|f| format!("/{STATE}/staged/{}", f.name))
        .collect();
    let verb = if direction == Direction::Back {
        "downgrade"
    } else {
        "install"
    };
    progress
        .step("Preparing the install. This takes a few minutes: dnf reads Fedora's package lists…");
    let mut args = vec![verb, "-y", "--offline", "--"];
    args.extend(paths.iter().map(String::as_str));
    if let Err(e) = command(root, "/usr/bin/dnf5", &args) {
        let _ = std::fs::remove_dir_all(&staged);
        return Err(e);
    }
    Ok(json!({
        "staged": m.build,
        "version": m.version,
        "notes": m.notes,
        "packages": changed.iter().map(|f| f.nevra.clone()).collect::<Vec<_>>(),
        "restart": "needed: the update installs while the system restarts",
    }))
}

/// Stages the kept bundle from before the last update.
pub fn back(root: &Path) -> Result<Value> {
    let previous = root.join(STATE).join("previous");
    if !previous.join("manifest.json").exists() {
        return Err("there's no earlier version kept to go back to".into());
    }
    stage(&previous, root, Direction::Back)
}

/// Restarts into the staged update.
pub fn restart(root: &Path) -> Result<Value> {
    if !root.join(STATE).join("staged/manifest.json").exists() {
        return Err("no update is staged".into());
    }
    command(root, "/usr/bin/dnf5", &["offline", "reboot", "-y"])?;
    Ok(json!({ "restarting": true }))
}

/// At boot: if the staged build is now installed, keep it as `installed`
/// and the one before as `previous`; if its install didn't happen, say so.
pub fn settle(root: &Path) -> Result<Value> {
    let state = root.join(STATE);
    let Some(m) = kept(root, "staged") else {
        return Ok(json!({ "state": "idle" }));
    };
    let dev = read_device(root)?;
    if dev.build == m.build {
        let (installed, previous) = (state.join("installed"), state.join("previous"));
        if installed.exists() {
            let _ = std::fs::remove_dir_all(&previous);
            std::fs::rename(&installed, &previous).map_err(|e| e.to_string())?;
        }
        std::fs::rename(state.join("staged"), &installed).map_err(|e| e.to_string())?;
        return Ok(json!({ "state": "installed", "build": m.build, "version": m.version }));
    }
    // dnf's offline transaction is still waiting for its restart.
    if root.join("system-update").symlink_metadata().is_ok() {
        return Ok(json!({ "state": "waiting", "build": m.build }));
    }
    let msg = format!(
        "build {} didn't install (this system is still build {}); see `journalctl -b -1 -u dnf5-offline-transaction`",
        m.build, dev.build
    );
    let _ = std::fs::write(state.join("last-error"), &msg);
    let _ = std::fs::remove_dir_all(state.join("staged"));
    Ok(json!({ "state": "failed", "error": msg }))
}

fn summary(m: Option<&Manifest>) -> Value {
    match m {
        Some(m) => {
            json!({ "build": m.build, "version": m.version, "built": m.built, "notes": m.notes })
        }
        None => Value::Null,
    }
}

/// What's installed, staged and kept.
pub fn status(root: &Path) -> Result<Value> {
    let dev = read_device(root)?;
    Ok(json!({
        "target": dev.target,
        "channel": dev.channel,
        "build": dev.build,
        "keys": dev.keys.len(),
        "installed": summary(kept(root, "installed").as_ref()),
        "staged": summary(kept(root, "staged").as_ref()),
        "previous": summary(kept(root, "previous").as_ref()),
        "last_error": read_trim(&root.join(STATE).join("last-error")),
    }))
}

/// `wx-sys update ...`.
pub fn cli(args: &[String], root: &Path) -> Result<Value> {
    match args {
        [cmd, dir] if cmd == "stage" => stage(Path::new(dir), root, Direction::Forward),
        [cmd] if cmd == "back" => back(root),
        [cmd] if cmd == "restart" => restart(root),
        [cmd] if cmd == "settle" => settle(root),
        [cmd] if cmd == "status" => status(root),
        _ => Err("usage: wx-sys update stage DIR | back | restart | settle | status".into()),
    }
}

/// Making signed bundles, for tests (attack-suite too). Holds no key of
/// ours: each test makes its own.
#[doc(hidden)]
pub mod testing {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    pub struct Key(Ed25519KeyPair);

    impl Key {
        pub fn new() -> Key {
            let doc =
                Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()).expect("key");
            Key(Ed25519KeyPair::from_pkcs8(doc.as_ref()).expect("key"))
        }
        pub fn public_hex(&self) -> String {
            hex(self.0.public_key().as_ref())
        }
        pub fn sign_hex(&self, bytes: &[u8]) -> String {
            hex(self.0.sign(bytes).as_ref())
        }
    }

    impl Default for Key {
        fn default() -> Self {
            Key::new()
        }
    }

    /// A device root: target `arm64-rpi5`, channel `dev`, build `build`,
    /// trusting `key`.
    pub fn device(root: &Path, key: &Key, build: u64) {
        let info = root.join(INFO);
        std::fs::create_dir_all(info.join("keys")).unwrap();
        std::fs::write(info.join("target"), "arm64-rpi5\n").unwrap();
        std::fs::write(info.join("channel"), "dev\n").unwrap();
        std::fs::write(info.join("build"), format!("{build}\n")).unwrap();
        std::fs::write(info.join("keys/test.pub"), key.public_hex() + "\n").unwrap();
    }

    /// The manifest for `files` (name, content), not yet signed.
    pub fn manifest(target: &str, build: u64, files: &[(&str, &[u8])]) -> Vec<u8> {
        let list: Vec<Value> = files
            .iter()
            .map(|(name, content)| {
                let pkg = name.trim_end_matches(".rpm");
                json!({
                    "name": name,
                    "nevra": format!("{pkg}-{build}"),
                    "size": content.len(),
                    "sha256": hex(&Sha256::digest(content)),
                })
            })
            .collect();
        json!({
            "format": 1, "target": target, "channel": "dev", "build": build,
            "version": "0.0.1", "commit": "test", "built": "2026-11-30.0000",
            "notes": "test", "files": list,
        })
        .to_string()
        .into_bytes()
    }

    /// Writes a signed bundle of `files` into `dir`.
    pub fn bundle(dir: &Path, key: &Key, build: u64, files: &[(&str, &[u8])]) {
        std::fs::create_dir_all(dir).unwrap();
        for (name, content) in files {
            std::fs::write(dir.join(name), content).unwrap();
        }
        let m = manifest("arm64-rpi5", build, files);
        std::fs::write(dir.join("manifest.json.sig"), key.sign_hex(&m)).unwrap();
        std::fs::write(dir.join("manifest.json"), m).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::testing::*;
    use super::*;

    #[test]
    fn progress_says_how_far_and_goes_when_done() {
        let dir = temp("progress");
        let file = dir.join("progress");
        {
            let mut p = Progress::new(&dir);
            p.step("Checking the update's signature…");
            assert_eq!(
                std::fs::read_to_string(&file).unwrap(),
                "-1\tChecking the update's signature…\n"
            );
            p.bytes("Downloading build 133", 4 << 20);
            p.add(1 << 20);
            assert_eq!(
                std::fs::read_to_string(&file).unwrap(),
                "0.25\tDownloading build 133 (1 of 4 MB)\n"
            );
        }
        assert!(!file.exists());
    }

    fn temp(label: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("wx-update-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    const A: &[u8] = b"wixzel-os rpm bytes";
    const B: &[u8] = b"wx-hyprland rpm bytes";

    #[test]
    fn names_and_keys() {
        for bad in [
            "../x.rpm", "a/b.rpm", ".x.rpm", "-x.rpm", "x.txt", "x .rpm", "",
        ] {
            assert!(!is_file_name(bad), "{bad}");
        }
        assert!(is_file_name("wixzel-os-0.0.1-12.fc44.aarch64.rpm"));
        assert!(parse_key("00").is_err());
        let k = Key::new();
        assert_eq!(hex(&parse_key(&k.public_hex()).unwrap()), k.public_hex());
        assert_eq!(unhex("0aff").unwrap(), vec![10, 255]);
        assert!(unhex("0g").is_none());
    }

    #[test]
    fn a_good_update_is_staged_then_settled() {
        let (root, src) = (temp("good-root"), temp("good-src"));
        let key = Key::new();
        device(&root, &key, 10);
        bundle(
            &src,
            &key,
            11,
            &[("wixzel-os.rpm", A), ("wx-hyprland.rpm", B)],
        );
        let r = stage(&src, &root, Direction::Forward).unwrap();
        assert_eq!(r["staged"], 11);
        let log = std::fs::read_to_string(root.join("commands.log")).unwrap();
        assert!(
            log.contains(
                "/usr/bin/dnf5 install -y --offline -- /var/lib/wixzel/update/staged/wixzel-os.rpm"
            ),
            "{log}"
        );
        assert_eq!(
            std::fs::read(root.join(STATE).join("staged/wixzel-os.rpm")).unwrap(),
            A
        );
        // Before the restart: still waiting for it (dnf's link).
        std::os::unix::fs::symlink("var/cache", root.join("system-update")).unwrap();
        assert_eq!(settle(&root).unwrap()["state"], "waiting");
        std::fs::remove_file(root.join("system-update")).unwrap();
        // After it: the packages now say 11.
        std::fs::write(root.join(INFO).join("build"), "11\n").unwrap();
        assert_eq!(settle(&root).unwrap()["state"], "installed");
        assert_eq!(status(&root).unwrap()["installed"]["build"], 11);

        // The next update installs only what changed, and keeps 11 to go back to.
        let src2 = temp("good-src2");
        let files: &[(&str, &[u8])] = &[("wixzel-os.rpm", b"new"), ("wx-hyprland.rpm", B)];
        bundle(&src2, &key, 12, files);
        // Same NEVRA for wx-hyprland: make it equal to the installed one.
        let mut m: Value = serde_json::from_slice(&manifest("arm64-rpi5", 12, files)).unwrap();
        m["files"][1]["nevra"] = json!("wx-hyprland-11");
        let bytes = m.to_string().into_bytes();
        std::fs::write(src2.join("manifest.json.sig"), key.sign_hex(&bytes)).unwrap();
        std::fs::write(src2.join("manifest.json"), &bytes).unwrap();
        std::fs::remove_file(root.join("commands.log")).unwrap();
        stage(&src2, &root, Direction::Forward).unwrap();
        let log = std::fs::read_to_string(root.join("commands.log")).unwrap();
        assert!(
            log.contains("staged/wixzel-os.rpm") && !log.contains("wx-hyprland"),
            "{log}"
        );
        std::fs::write(root.join(INFO).join("build"), "12\n").unwrap();
        settle(&root).unwrap();
        assert_eq!(status(&root).unwrap()["previous"]["build"], 11);

        // Back: a downgrade to 11, from the kept copy.
        std::fs::remove_file(root.join("commands.log")).unwrap();
        back(&root).unwrap();
        let log = std::fs::read_to_string(root.join("commands.log")).unwrap();
        assert!(
            log.contains("/usr/bin/dnf5 downgrade -y --offline --"),
            "{log}"
        );
        restart(&root).unwrap();
        assert!(
            std::fs::read_to_string(root.join("commands.log"))
                .unwrap()
                .contains("offline reboot")
        );
    }

    #[test]
    fn an_install_that_didnt_happen_is_reported() {
        let (root, src) = (temp("fail-root"), temp("fail-src"));
        let key = Key::new();
        device(&root, &key, 3);
        bundle(&src, &key, 4, &[("wixzel-os.rpm", A)]);
        stage(&src, &root, Direction::Forward).unwrap();
        let r = settle(&root).unwrap();
        assert_eq!(r["state"], "failed");
        assert!(!root.join(STATE).join("staged").exists());
        assert!(status(&root).unwrap()["last_error"].is_string());
    }

    #[test]
    fn devices_without_a_target_or_keys_refuse() {
        let (root, src) = (temp("nokey-root"), temp("nokey-src"));
        let key = Key::new();
        bundle(&src, &key, 4, &[("wixzel-os.rpm", A)]);
        assert!(stage(&src, &root, Direction::Forward).is_err(), "no target");
        device(&root, &key, 3);
        std::fs::remove_file(root.join(INFO).join("keys/test.pub")).unwrap();
        let e = stage(&src, &root, Direction::Forward).unwrap_err();
        assert!(e.contains("no update keys"), "{e}");
        assert!(back(&root).is_err(), "nothing kept");
    }
}
