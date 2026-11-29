//! The Wixzel guide in each agent (docs/milestones/m4-agents.md, Part 2
//! item 4): what os-mcp offers, how to ask for more, and where the
//! project's facts are. A profile's `guide` says where the agent reads it:
//!
//! - `{"kind": "skill", "file": ".claude/skills/wixzel/SKILL.md"}`: a skill
//!   file of Wixzel's own, written whole, with the frontmatter skills need;
//! - `{"kind": "section", "file": ".codex/AGENTS.md"}`: the agent's own
//!   instructions file, with Wixzel's part between markers, replaced each
//!   time and everything else kept.
//!
//! Written by `wx run` into the agent's home layer, never the real home.

use std::path::Path;

use serde_json::Value;

use crate::{Result, home_path, layer_text, no_links_below, write_in_layer};

pub const TEXT: &str = include_str!("../guide/wixzel.md");
const BEGIN: &str = "<!-- wixzel: written by Wixzel at every start; edits here are replaced -->";
const END: &str = "<!-- /wixzel -->";

#[derive(Debug, Clone, PartialEq)]
pub enum Guide {
    Skill(String),
    Section(String),
}

impl Guide {
    pub fn parse(v: &Value) -> Result<Option<Guide>> {
        if v.is_null() {
            return Ok(None);
        }
        let file = home_path(
            "guide.file",
            v["file"].as_str().ok_or("guide.file is missing")?,
        )?;
        Ok(Some(match v["kind"].as_str() {
            Some("skill") => Guide::Skill(file),
            Some("section") => Guide::Section(file),
            k => return Err(format!("guide.kind {k:?} isn't skill or section")),
        }))
    }
}

/// The skill file: frontmatter, then the guide.
pub fn skill_text() -> String {
    format!(
        "---\nname: wixzel\ndescription: How to work on Wixzel OS: its MCP tools for settings, apps, \
         files and notifications, asking the user for access, and what's known about this \
         project. Use it at the start of a task and whenever you'd touch the system.\n---\n\n{TEXT}"
    )
}

/// `text` with Wixzel's section put in, or replaced where it already is.
pub fn with_section(text: &str) -> String {
    let block = format!("{BEGIN}\n{}\n{END}\n", TEXT.trim_end());
    if let (Some(a), Some(b)) = (text.find(BEGIN), text.find(END))
        && a < b
    {
        let after = &text[b + END.len()..];
        let after = after.strip_prefix('\n').unwrap_or(after);
        return format!("{}{block}{after}", &text[..a]);
    }
    if text.trim().is_empty() {
        return block;
    }
    let sep = if text.ends_with("\n\n") {
        ""
    } else if text.ends_with('\n') {
        "\n"
    } else {
        "\n\n"
    };
    format!("{text}{sep}{block}")
}

/// Writes the guide into the agent's home layer `upper`.
pub fn apply(home: &Path, upper: &Path, g: &Guide) -> Result<()> {
    let (Guide::Skill(file) | Guide::Section(file)) = g;
    no_links_below(upper, file)?;
    let (file, text) = match g {
        Guide::Skill(f) => (f, skill_text()),
        Guide::Section(f) => (
            f,
            with_section(&layer_text(home, upper, f).unwrap_or_default()),
        ),
    };
    if layer_text(home, upper, file).as_deref() == Some(text.as_str()) && upper.join(file).is_file()
    {
        return Ok(());
    }
    write_in_layer(upper, file, &text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn guides_parse_and_stay_inside_the_home() {
        assert_eq!(
            Guide::parse(&json!({"kind": "section", "file": ".codex/AGENTS.md"})).unwrap(),
            Some(Guide::Section(".codex/AGENTS.md".into()))
        );
        assert_eq!(Guide::parse(&Value::Null).unwrap(), None);
        for bad in [
            json!({"kind": "section", "file": "../AGENTS.md"}),
            json!({"kind": "section", "file": "/etc/motd"}),
            json!({"kind": "prompt", "file": "x.md"}),
            json!({"kind": "skill"}),
        ] {
            assert!(Guide::parse(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_section_is_added_once_and_the_users_text_stays() {
        let mine = "# My rules\n\nUse tabs.\n";
        let once = with_section(mine);
        assert!(once.starts_with(mine));
        assert!(once.contains("os_permission_request"));
        assert_eq!(
            with_section(&once),
            once,
            "replaced in place, not added twice"
        );
        let more = format!("{once}\nAnd spaces in YAML.\n");
        let again = with_section(&more);
        assert!(again.ends_with("\nAnd spaces in YAML.\n"), "{again}");
        assert_eq!(again.matches(BEGIN).count(), 1);
        assert!(with_section("").starts_with(BEGIN));
    }

    #[test]
    fn the_guide_goes_into_the_layer_only() {
        let d = capd::dev::temp_dir("agent-guide");
        let (home, upper) = (d.join("home"), d.join("layer"));
        std::fs::create_dir_all(home.join(".codex")).unwrap();
        std::fs::write(home.join(".codex/AGENTS.md"), "Mine.\n").unwrap();
        apply(&home, &upper, &Guide::Section(".codex/AGENTS.md".into())).unwrap();
        let got = std::fs::read_to_string(upper.join(".codex/AGENTS.md")).unwrap();
        assert!(got.starts_with("Mine.\n") && got.contains(END), "{got}");
        assert_eq!(
            std::fs::read_to_string(home.join(".codex/AGENTS.md")).unwrap(),
            "Mine.\n"
        );
        let skill = Guide::Skill(".claude/skills/wixzel/SKILL.md".into());
        apply(&home, &upper, &skill).unwrap();
        let s = std::fs::read_to_string(upper.join(".claude/skills/wixzel/SKILL.md")).unwrap();
        assert!(s.starts_with("---\nname: wixzel\n"), "{s}");
        // A link the agent left in its layer isn't followed.
        std::fs::remove_file(upper.join(".claude/skills/wixzel/SKILL.md")).unwrap();
        let victim = home.join("victim.md");
        std::fs::write(&victim, "x").unwrap();
        std::os::unix::fs::symlink(&victim, upper.join(".claude/skills/wixzel/SKILL.md")).unwrap();
        assert!(apply(&home, &upper, &skill).is_err());
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "x");
    }
}
