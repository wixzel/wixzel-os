//! Provider for `fs.list_directory`: what's in a location, or in one folder
//! inside it. Entries are listed, never followed. `summary` has them as plain
//! lines, for a plan's later step.

use rustix::fs::{AtFlags, Dir};
use serde_json::{Value, json};
use wx_provider::{OUTPUT_BUDGET, SUMMARY_MAX, failed, kind, serve, size_text, summary};

const MAX_ENTRIES: usize = 500;

fn main() -> std::process::ExitCode {
    serve(|mut request| {
        let dir = request.folder()?;
        let mut entries: Vec<Value> = Vec::new();
        let mut used = 0;
        let mut truncated = false;
        for entry in Dir::read_from(&dir).map_err(failed)? {
            let entry = entry.map_err(failed)?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if name == "." || name == ".." {
                continue;
            }
            let st = rustix::fs::statat(&dir, entry.file_name(), AtFlags::SYMLINK_NOFOLLOW);
            let (kind, size) = st.map_or(("other", 0), |st| (kind(st.st_mode), st.st_size.max(0)));
            let item = json!({ "name": name, "kind": kind, "size": size });
            used += item.to_string().len() + 1;
            if entries.len() == MAX_ENTRIES || used > OUTPUT_BUDGET - SUMMARY_MAX {
                truncated = true;
                break;
            }
            entries.push(item);
        }
        entries.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
        let lines: Vec<String> = entries
            .iter()
            .map(|e| {
                let name = e["name"].as_str().unwrap_or("");
                match e["kind"].as_str() {
                    Some("directory") => format!("{name}/"),
                    Some("file") => {
                        format!("{name} ({})", size_text(e["size"].as_u64().unwrap_or(0)))
                    }
                    _ => name.to_owned(),
                }
            })
            .collect();
        let text = summary(&lines, truncated, "The folder is empty.");
        Ok(json!({ "entries": entries, "truncated": truncated, "summary": text }))
    })
}
