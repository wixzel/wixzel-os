//! "Open in <agent>" on a folder (docs/milestones/m4-agents.md, M2): the
//! default agent's name, from `wx agent list --json`, and the command that
//! opens it in a folder. `wx agent start` with no agent named opens the
//! default one, or the picker when there's none, so the command is the same
//! either way; only the label changes.

use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::Value;

/// The menu item's id.
pub const MENU_ID: &str = "agent";
/// The key that opens the default agent anywhere, shown as the item's hint.
pub const SHORTCUT: &str = "Super A";

/// The default agent's title in `wx agent list --json`'s output
/// (`[{id, title, …, default}]`), or None when no agent is the default or
/// the output can't be read.
pub fn default_title(json: &str) -> Option<String> {
    let list: Value = serde_json::from_str(json).ok()?;
    list.as_array()?
        .iter()
        .find(|a| a.get("default").and_then(Value::as_bool) == Some(true))
        .and_then(|a| a.get("title").and_then(Value::as_str))
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
}

/// The menu item's label: "Open in Claude Code", or "Open in an agent"
/// when there's no default (wx then shows the picker).
pub fn open_label(title: Option<&str>) -> String {
    match title {
        Some(t) if !t.trim().is_empty() => format!("Open in {}", t.trim()),
        _ => "Open in an agent".to_owned(),
    }
}

/// The command that opens the default agent in `dir`.
pub fn start_command(dir: &Path) -> Vec<String> {
    vec![
        "wx".into(),
        "agent".into(),
        "start".into(),
        "--in".into(),
        dir.to_string_lossy().into_owned(),
    ]
}

/// Asks `wx agent list --json` for the default agent's title. It blocks
/// while wx runs, so call it off the UI thread.
pub fn load_default_title() -> Option<String> {
    let out = Command::new("wx")
        .args(["agent", "list", "--json"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    default_title(&String::from_utf8_lossy(&out.stdout))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_agent_names_the_item() {
        let json = r#"[
            {"id": "codex", "title": "Codex", "maker": "OpenAI", "default": false},
            {"id": "claude-code", "title": "Claude Code", "maker": "Anthropic", "default": true}
        ]"#;
        let title = default_title(json);
        assert_eq!(title.as_deref(), Some("Claude Code"));
        assert_eq!(open_label(title.as_deref()), "Open in Claude Code");
    }

    #[test]
    fn no_default_is_open_in_an_agent() {
        let none = r#"[{"id": "codex", "title": "Codex", "default": false}]"#;
        for json in [none, "[]", "", "not json", r#"{"default": true}"#] {
            assert_eq!(default_title(json), None, "{json}");
        }
        // A default with no usable title is no name.
        assert_eq!(
            default_title(r#"[{"id": "x", "title": "  ", "default": true}]"#),
            None
        );
        assert_eq!(
            default_title(r#"[{"id": "x", "default": "true", "title": "X"}]"#),
            None
        );
        assert_eq!(open_label(None), "Open in an agent");
        assert_eq!(open_label(Some(" ")), "Open in an agent");
    }

    #[test]
    fn the_command_starts_the_default_agent_in_the_folder() {
        assert_eq!(
            start_command(Path::new("/home/alex/Projects/invoices")),
            [
                "wx",
                "agent",
                "start",
                "--in",
                "/home/alex/Projects/invoices"
            ]
        );
        // A name that looks like an option stays one argument after --in.
        assert_eq!(start_command(Path::new("/tmp/-rf"))[4], "/tmp/-rf");
    }
}
