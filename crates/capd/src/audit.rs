//! Append-only, hash-chained audit log (architecture §4.2).
//!
//! Each line is a JSON object holding `prev`, the previous entry's hash, and
//! `hash`, the SHA-256 of the line's JSON without `hash`. `audit.head` records
//! the last entry, so removing lines from the end is detected too.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::sha256_hex;

pub const LOG: &str = "audit.jsonl";
pub const HEAD: &str = "audit.head";
const GENESIS: &str = "0000000000000000000000000000000000000000000000000000000000000000";

pub struct Audit {
    dir: PathBuf,
    file: File,
    seq: u64,
    prev: String,
}

impl Audit {
    /// Opens the log in `dir`, refusing one that fails verification.
    pub fn open(dir: &Path) -> Result<Audit, String> {
        fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("{}: {e}", dir.display()))?;
        let state = verify(dir).map_err(|e| {
            format!(
                "audit log in {} failed verification: {e}. Move it aside to start a new one",
                dir.display()
            )
        })?;
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(dir.join(LOG))
            .map_err(|e| format!("{}: {e}", dir.display()))?;
        Ok(Audit {
            dir: dir.to_path_buf(),
            file,
            seq: state.entries,
            prev: state.head,
        })
    }

    /// Appends one entry. `seq`, `prev` and `hash` are filled in here.
    pub fn append(&mut self, mut entry: Map<String, Value>) -> std::io::Result<()> {
        let seq = self.seq + 1;
        entry.insert("seq".into(), seq.into());
        entry.insert("prev".into(), self.prev.clone().into());
        let hash = sha256_hex(Value::Object(entry.clone()).to_string().as_bytes());
        entry.insert("hash".into(), hash.clone().into());
        let mut line = Value::Object(entry).to_string();
        line.push('\n');
        self.file.write_all(line.as_bytes())?;

        let tmp = self.dir.join(format!("{HEAD}.tmp"));
        fs::write(&tmp, format!("{seq} {hash}\n"))?;
        fs::rename(&tmp, self.dir.join(HEAD))?;
        self.seq = seq;
        self.prev = hash;
        Ok(())
    }

    /// The last `limit` entries.
    pub fn tail(&self, limit: usize) -> Result<Vec<Value>, String> {
        let text = fs::read_to_string(self.dir.join(LOG)).map_err(|e| e.to_string())?;
        let lines: Vec<&str> = text.lines().collect();
        let start = lines.len().saturating_sub(limit);
        lines[start..]
            .iter()
            .map(|l| serde_json::from_str(l).map_err(|e| e.to_string()))
            .collect()
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

/// A verified log: how many entries, and the last hash.
#[derive(Debug, PartialEq, Eq)]
pub struct Verified {
    pub entries: u64,
    pub head: String,
}

/// Checks every link in the chain, and the chain's end against the head file.
pub fn verify(dir: &Path) -> Result<Verified, String> {
    let text = match fs::read_to_string(dir.join(LOG)) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.to_string()),
    };
    let mut prev = GENESIS.to_owned();
    let mut seq = 0u64;
    for (i, line) in text.lines().enumerate() {
        let n = i + 1;
        let mut entry: Map<String, Value> =
            serde_json::from_str(line).map_err(|_| format!("line {n} isn't valid JSON"))?;
        let hash = entry
            .remove("hash")
            .and_then(|h| h.as_str().map(str::to_owned))
            .ok_or_else(|| format!("line {n} has no hash"))?;
        if sha256_hex(Value::Object(entry.clone()).to_string().as_bytes()) != hash {
            return Err(format!("line {n} was changed"));
        }
        if entry.get("prev").and_then(Value::as_str) != Some(prev.as_str()) {
            return Err(format!(
                "the chain breaks before line {n}: an entry is missing"
            ));
        }
        if entry.get("seq").and_then(Value::as_u64) != Some(seq + 1) {
            return Err(format!("line {n} is out of sequence"));
        }
        seq += 1;
        prev = hash;
    }

    match fs::read_to_string(dir.join(HEAD)) {
        Ok(head) => {
            let expected = format!("{seq} {prev}");
            if head.trim() != expected {
                return Err(format!(
                    "the log ends at entry {seq} but the head records {}: entries were removed",
                    head.split_whitespace().next().unwrap_or("?")
                ));
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && seq == 0 => {}
        Err(_) => return Err("the head file is missing".into()),
    }
    Ok(Verified {
        entries: seq,
        head: prev,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn entry(n: u64) -> Map<String, Value> {
        json!({ "ts": n, "capability": "x", "outcome": "ok" })
            .as_object()
            .unwrap()
            .clone()
    }

    fn log_with(n: u64) -> crate::dev::TempDir {
        let dir = crate::dev::temp_dir("audit");
        let mut audit = Audit::open(&dir).unwrap();
        for i in 0..n {
            audit.append(entry(i)).unwrap();
        }
        dir
    }

    #[test]
    fn intact_log_verifies_and_reopens() {
        let dir = log_with(3);
        assert_eq!(verify(&dir).unwrap().entries, 3);
        let mut audit = Audit::open(&dir).unwrap();
        audit.append(entry(9)).unwrap();
        assert_eq!(verify(&dir).unwrap().entries, 4);
    }

    #[test]
    fn empty_log_verifies() {
        let dir = crate::dev::temp_dir("audit-empty");
        assert_eq!(verify(&dir).unwrap().entries, 0);
    }
}
