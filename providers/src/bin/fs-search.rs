//! Provider for `fs.search`: files and folders whose name contains some text,
//! anywhere inside a location. It never follows symlinks, and stops at fixed
//! limits so a huge folder can't make it run away. `summary` has the matches
//! as plain lines, for a plan's later step.

use std::os::fd::OwnedFd;

use rustix::fs::{AtFlags, Dir};
use serde_json::{Value, json};
use wx_provider::{OUTPUT_BUDGET, SUMMARY_MAX, kind, open_folder, serve, summary};

const MAX_DEPTH: usize = 5;
const MAX_MATCHES: usize = 200;
const MAX_SCANNED: usize = 20_000;

struct Search {
    query: String,
    matches: Vec<Value>,
    used: usize,
    scanned: usize,
    truncated: bool,
}

impl Search {
    fn walk(&mut self, dir: &OwnedFd, prefix: &str, depth: usize) {
        let Ok(entries) = Dir::read_from(dir) else {
            return;
        };
        let mut folders = Vec::new();
        for entry in entries.flatten() {
            if self.truncated {
                return;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if name == "." || name == ".." {
                continue;
            }
            self.scanned += 1;
            if self.scanned > MAX_SCANNED {
                self.truncated = true;
                return;
            }
            let kind = rustix::fs::statat(dir, entry.file_name(), AtFlags::SYMLINK_NOFOLLOW)
                .map_or("other", |st| kind(st.st_mode));
            let path = format!("{prefix}{name}");
            if name.to_lowercase().contains(&self.query) {
                let item = json!({ "path": path, "kind": kind });
                self.used += item.to_string().len() + 1;
                if self.matches.len() == MAX_MATCHES || self.used > OUTPUT_BUDGET - SUMMARY_MAX {
                    self.truncated = true;
                    return;
                }
                self.matches.push(item);
            }
            if kind == "directory" && depth < MAX_DEPTH {
                folders.push((name, path));
            }
        }
        for (name, path) in folders {
            // open_folder refuses symlinks, so the walk can't leave the location.
            if let Ok(sub) = open_folder(dir, &name) {
                self.walk(&sub, &format!("{path}/"), depth + 1);
            }
        }
    }
}

fn main() -> std::process::ExitCode {
    serve(|mut request| {
        let query = request.str("/query")?.to_lowercase();
        let root = request.folder()?;
        let mut search = Search {
            query,
            matches: Vec::new(),
            used: 0,
            scanned: 0,
            truncated: false,
        };
        search.walk(&root, "", 1);
        let lines: Vec<String> = search
            .matches
            .iter()
            .map(|m| {
                let path = m["path"].as_str().unwrap_or("");
                if m["kind"] == "directory" {
                    format!("{path}/")
                } else {
                    path.to_owned()
                }
            })
            .collect();
        let text = summary(&lines, search.truncated, "Nothing matched.");
        Ok(json!({ "matches": search.matches, "truncated": search.truncated, "summary": text }))
    })
}
