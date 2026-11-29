//! Agents in Wixzel's light or dark (docs/milestones/m4-agents.md, M6).
//!
//! A profile's `theme` says where the agent keeps its theme and the value
//! for each choice:
//! `{"kind": "json", "file": ".gemini/settings.json", "key": ["ui", "theme"],
//!   "light": "Default Light", "dark": "Default"}`, or `"kind": "toml"` with
//! a `key` of one plain key for a top-level TOML setting, or a table and a
//! key (Grok's `["ui", "theme"]`: `theme = …` under `[ui]`). The value is
//! written in the agent's home layer, the copy the agent reads, never the real home: by
//! `wx run` at every start, and by `wx agent theme` (which `wx-shell theme`
//! runs) for every agent with a layer when the choice changes.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::{Result, edit_json_in_layer, home_path, layer_text, no_links_below, write_in_layer};

#[derive(Debug, Clone, PartialEq)]
pub enum Format {
    Json,
    Toml,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ThemeSetting {
    pub format: Format,
    pub file: String,
    pub key: Vec<String>,
    pub light: String,
    pub dark: String,
}

impl ThemeSetting {
    /// Reads a profile's `theme`; `None` when it has none.
    pub fn parse(v: &Value) -> Result<Option<ThemeSetting>> {
        if v.is_null() {
            return Ok(None);
        }
        let format = match v["kind"].as_str() {
            Some("json") => Format::Json,
            Some("toml") => Format::Toml,
            k => return Err(format!("theme.kind {k:?} isn't json or toml")),
        };
        let file = home_path(
            "theme.file",
            v["file"].as_str().ok_or("theme.file is missing")?,
        )?;
        let key: Vec<String> = v["key"]
            .as_array()
            .ok_or("theme.key is missing")?
            .iter()
            .map(|k| {
                k.as_str()
                    .filter(|k| !k.is_empty())
                    .map(str::to_owned)
                    .ok_or("theme.key: not a key")
            })
            .collect::<std::result::Result<_, _>>()?;
        if key.is_empty() {
            return Err("theme.key is empty".into());
        }
        if format == Format::Toml && (key.len() > 2 || !key.iter().all(|k| toml_bare_key(k))) {
            return Err(
                "theme.key: a TOML theme is one plain top-level key, or a table and a key".into(),
            );
        }
        let word = |w: &str| -> Result<String> {
            let s = v[w].as_str().ok_or(format!("theme.{w} is missing"))?;
            if s.is_empty() || s.chars().any(|c| c.is_control() || c == '"' || c == '\\') {
                return Err(format!("theme.{w}: not a plain value"));
            }
            Ok(s.to_owned())
        };
        Ok(Some(ThemeSetting {
            format,
            file,
            key,
            light: word("light")?,
            dark: word("dark")?,
        }))
    }

    fn value(&self, dark: bool) -> &str {
        if dark { &self.dark } else { &self.light }
    }
}

fn toml_bare_key(k: &str) -> bool {
    k.chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// The stored choice in `~/.config/wixzel/theme` (wx-shell's file): dark only
/// when it says so.
pub fn dark_now(home: &Path) -> bool {
    std::fs::read_to_string(home.join(".config/wixzel/theme")).is_ok_and(|t| t.trim() == "dark")
}

/// Writes the agent's theme for `dark` into its home layer `upper`, starting
/// from the layer's copy, else the real home's. A file that isn't plain JSON
/// is left alone (the error says so).
pub fn apply(home: &Path, upper: &Path, t: &ThemeSetting, dark: bool) -> Result<()> {
    let value = t.value(dark);
    match t.format {
        Format::Json => edit_json_in_layer(home, upper, &t.file, |doc| {
            let (last, path) = t.key.split_last().ok_or("theme.key is empty")?;
            let mut at = doc;
            for k in path {
                let Value::Object(map) = at else {
                    return Err(format!("~/{} has something else at {k}", t.file));
                };
                at = map
                    .entry(k.clone())
                    .or_insert_with(|| Value::Object(Default::default()));
            }
            let Value::Object(map) = at else {
                return Err(format!("~/{} has something else at {last}", t.file));
            };
            map.insert(last.clone(), Value::String(value.to_owned()));
            Ok(())
        }),
        Format::Toml => {
            no_links_below(upper, &t.file)?;
            let text = layer_text(home, upper, &t.file).unwrap_or_default();
            let out = match t.key.as_slice() {
                [key] => set_toml_top_key(&text, key, value),
                [table, key] => set_toml_table_key(&text, table, key, value)
                    .map_err(|e| format!("~/{}: {e}", t.file))?,
                _ => return Err("theme.key: too many keys for TOML".into()),
            };
            if out == text {
                return Ok(());
            }
            write_in_layer(upper, &t.file, &out)
        }
    }
}

/// `text` with the top-level `key = "value"` set: an existing line before
/// the first table is replaced, else one is added at the top. Every other
/// line stays.
pub fn set_toml_top_key(text: &str, key: &str, value: &str) -> String {
    let line = format!("{key} = \"{value}\"");
    let mut out: Vec<String> = Vec::new();
    let mut done = false;
    let mut in_table = false;
    for l in text.lines() {
        let t = l.trim_start();
        if t.starts_with('[') {
            in_table = true;
        }
        let is_key = !in_table
            && t.strip_prefix(key)
                .is_some_and(|rest| rest.trim_start().starts_with('='));
        if is_key {
            if !done {
                out.push(line.clone());
                done = true;
            }
        } else {
            out.push(l.to_owned());
        }
    }
    if !done {
        out.insert(0, line);
    }
    let mut s = out.join("\n");
    s.push('\n');
    s
}

/// `text` with `key = "value"` set in `[table]`: an existing line in that
/// table is replaced, else one is added just under its header, else the
/// table is added at the end. Every other line stays. A file that sets the
/// table some other way (`table = {…}` or `table.key = …` at the top, a
/// quoted header, the header twice) is refused rather than given a second
/// copy, which would stop the agent reading its config.
pub fn set_toml_table_key(text: &str, table: &str, key: &str, value: &str) -> Result<String> {
    let line = format!("{key} = \"{value}\"");
    let sets = |t: &str, k: &str| {
        t.strip_prefix(k)
            .is_some_and(|rest| rest.trim_start().starts_with('='))
    };
    let dotted = format!("{table}.");
    let mut out: Vec<String> = Vec::new();
    let mut header_at: Option<usize> = None;
    let mut done = false;
    // None before the first header; then whether we're in `[table]`.
    let mut in_table: Option<bool> = None;
    for l in text.lines() {
        let t = l.trim_start();
        if t.starts_with('[') {
            let name: String = t
                .trim_start_matches('[')
                .split(']')
                .next()
                .unwrap_or_default()
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect();
            let bare: String = name.chars().filter(|c| *c != '"' && *c != '\'').collect();
            if bare != name && (bare == table || bare.starts_with(&dotted)) {
                return Err(format!("[{table}] is written in a way wx doesn't edit"));
            }
            let here = !t.starts_with("[[") && name == table;
            if here {
                if header_at.is_some() {
                    return Err(format!("[{table}] is there twice"));
                }
                header_at = Some(out.len());
            }
            in_table = Some(here);
        } else if in_table.is_none() && (sets(t, table) || t.starts_with(&dotted)) {
            return Err(format!("{table} is set at the top, not as [{table}]"));
        } else if in_table == Some(true) && sets(t, key) {
            if !done {
                out.push(line.clone());
                done = true;
            }
            continue;
        }
        out.push(l.to_owned());
    }
    if !done {
        match header_at {
            Some(i) => out.insert(i + 1, line),
            None => {
                if out.last().is_some_and(|l| !l.trim().is_empty()) {
                    out.push(String::new());
                }
                out.push(format!("[{table}]"));
                out.push(line);
            }
        }
    }
    let mut s = out.join("\n");
    s.push('\n');
    Ok(s)
}

/// The agents' home layers: `~/.local/share/wixzel/agents/<id>/home`.
fn layer(home: &Path, id: &str) -> PathBuf {
    home.join(wx_sandbox::LAYERS)
        .join("agents")
        .join(id)
        .join("home")
}

/// `wx agent theme [light|dark]`: writes the choice (default: the stored
/// one) into every agent that has a layer already; the others get it when
/// they start. Problems are reported per agent, and don't stop the rest.
pub fn apply_all(home: &Path, profiles: &[(String, ThemeSetting)], dark: bool) -> usize {
    let mut failed = 0;
    for (id, t) in profiles {
        let upper = layer(home, id);
        if !upper.is_dir() {
            continue;
        }
        if let Err(e) = apply(home, &upper, t, dark) {
            eprintln!("wx: {id}'s theme: {e}");
            failed += 1;
        }
    }
    failed
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn gemini() -> ThemeSetting {
        ThemeSetting::parse(&json!({"kind": "json", "file": ".gemini/settings.json",
            "key": ["ui", "theme"], "light": "Default Light", "dark": "Default"}))
        .unwrap()
        .unwrap()
    }

    #[test]
    fn theme_settings_parse_and_stay_inside_the_home() {
        assert_eq!(gemini().key, ["ui", "theme"]);
        assert_eq!(ThemeSetting::parse(&Value::Null).unwrap(), None);
        for bad in [
            json!({"kind": "yaml", "file": "x", "key": ["t"], "light": "l", "dark": "d"}),
            json!({"kind": "json", "file": "../x", "key": ["t"], "light": "l", "dark": "d"}),
            json!({"kind": "json", "file": "/etc/x", "key": ["t"], "light": "l", "dark": "d"}),
            json!({"kind": "json", "file": "x", "key": [], "light": "l", "dark": "d"}),
            json!({"kind": "json", "file": "x", "key": ["t"], "light": "l"}),
            json!({"kind": "toml", "file": "x", "key": ["a", "b", "c"], "light": "l", "dark": "d"}),
            json!({"kind": "toml", "file": "x", "key": ["a.b", "c"], "light": "l", "dark": "d"}),
            json!({"kind": "toml", "file": "x", "key": ["t"], "light": "l\"\nx = \"y", "dark": "d"}),
        ] {
            assert!(ThemeSetting::parse(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_theme_goes_into_the_layer_and_keeps_the_agents_settings() {
        let d = capd::dev::temp_dir("agent-theme");
        let (home, upper) = (d.join("home"), d.join("layer"));
        std::fs::create_dir_all(home.join(".gemini")).unwrap();
        let real = r#"{"ui":{"theme":"Dracula","x":1},"mcpServers":{}}"#;
        std::fs::write(home.join(".gemini/settings.json"), real).unwrap();
        apply(&home, &upper, &gemini(), false).unwrap();
        let got: Value = serde_json::from_str(
            &std::fs::read_to_string(upper.join(".gemini/settings.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(got["ui"], json!({"theme": "Default Light", "x": 1}));
        assert_eq!(got["mcpServers"], json!({}));
        apply(&home, &upper, &gemini(), true).unwrap();
        let got: Value = serde_json::from_str(
            &std::fs::read_to_string(upper.join(".gemini/settings.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(got["ui"]["theme"], "Default");
        assert_eq!(
            std::fs::read_to_string(home.join(".gemini/settings.json")).unwrap(),
            real
        );
        // JSONC: left alone.
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        std::fs::write(home.join(".claude/settings.json"), "{ // mine\n}").unwrap();
        let claude = ThemeSetting::parse(&json!({"kind": "json", "file": ".claude/settings.json",
            "key": ["theme"], "light": "light", "dark": "dark"}))
        .unwrap()
        .unwrap();
        assert!(apply(&home, &upper, &claude, true).is_err());
        assert!(!upper.join(".claude/settings.json").exists());
    }

    #[test]
    fn toml_themes_set_one_top_level_key() {
        assert_eq!(set_toml_top_key("", "theme", "dark"), "theme = \"dark\"\n");
        assert_eq!(
            set_toml_top_key(
                "# mine\ntheme = \"auto\"\n[upgrade]\ntheme = \"x\"\n",
                "theme",
                "light"
            ),
            "# mine\ntheme = \"light\"\n[upgrade]\ntheme = \"x\"\n"
        );
        assert_eq!(
            set_toml_top_key("[upgrade]\nauto_install = false\n", "theme", "dark"),
            "theme = \"dark\"\n[upgrade]\nauto_install = false\n"
        );
        // `themes = …` is another key.
        assert_eq!(
            set_toml_top_key("themes = 1\n", "theme", "dark"),
            "theme = \"dark\"\nthemes = 1\n"
        );
    }

    #[test]
    fn toml_themes_in_a_table_set_that_tables_key() {
        let set = |text: &str| set_toml_table_key(text, "ui", "theme", "grokday");
        // No file: the table and the key.
        assert_eq!(set("").unwrap(), "[ui]\ntheme = \"grokday\"\n");
        // Grok's config with os-mcp's table: [ui] goes at the end.
        assert_eq!(
            set("model = \"x\"\n\n[mcp_servers.wixzel]\ncommand = \"/run/wx/os-mcp\"\n").unwrap(),
            "model = \"x\"\n\n[mcp_servers.wixzel]\ncommand = \"/run/wx/os-mcp\"\n\n[ui]\ntheme = \"grokday\"\n"
        );
        // An existing [ui]: its theme is replaced, other keys and tables stay.
        assert_eq!(
            set("theme = \"top\"\n[ui]\nauto_dark_theme = \"tokyonight\"\ntheme = \"auto\"\n[other]\ntheme = \"x\"\n")
                .unwrap(),
            "theme = \"top\"\n[ui]\nauto_dark_theme = \"tokyonight\"\ntheme = \"grokday\"\n[other]\ntheme = \"x\"\n"
        );
        // [ui] without a theme: added under the header; `themes` is another key.
        assert_eq!(
            set("[ui]\nthemes = 1\n[ui.extra]\ntheme = \"y\"\n").unwrap(),
            "[ui]\ntheme = \"grokday\"\nthemes = 1\n[ui.extra]\ntheme = \"y\"\n"
        );
        // Written again: unchanged.
        let once = set("[ui]\ntheme = \"auto\"\n").unwrap();
        assert_eq!(set(&once).unwrap(), once);
        // Ways of setting [ui] that a second copy would break: left alone.
        for bad in [
            "ui = { theme = \"auto\" }\n",
            "ui.theme = \"auto\"\n",
            "[\"ui\"]\ntheme = \"auto\"\n",
            "[ui]\ntheme = \"a\"\n[ui]\ntheme = \"b\"\n",
        ] {
            assert!(set(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn grok_gets_its_ui_theme_in_the_layer() {
        let d = capd::dev::temp_dir("agent-theme-grok");
        let (home, upper) = (d.join("home"), d.join("layer"));
        std::fs::create_dir_all(home.join(".grok")).unwrap();
        let real = "[ui]\ntheme = \"tokyonight\"\n";
        std::fs::write(home.join(".grok/config.toml"), real).unwrap();
        let grok = ThemeSetting::parse(&json!({"kind": "toml", "file": ".grok/config.toml",
            "key": ["ui", "theme"], "light": "grokday", "dark": "groknight"}))
        .unwrap()
        .unwrap();
        apply(&home, &upper, &grok, false).unwrap();
        assert_eq!(
            std::fs::read_to_string(upper.join(".grok/config.toml")).unwrap(),
            "[ui]\ntheme = \"grokday\"\n"
        );
        apply(&home, &upper, &grok, true).unwrap();
        assert_eq!(
            std::fs::read_to_string(upper.join(".grok/config.toml")).unwrap(),
            "[ui]\ntheme = \"groknight\"\n"
        );
        assert_eq!(
            std::fs::read_to_string(home.join(".grok/config.toml")).unwrap(),
            real
        );
        // A file that sets ui another way: refused, nothing written.
        let (home2, upper2) = (d.join("home2"), d.join("layer2"));
        std::fs::create_dir_all(home2.join(".grok")).unwrap();
        std::fs::write(home2.join(".grok/config.toml"), "ui.theme = \"auto\"\n").unwrap();
        assert!(apply(&home2, &upper2, &grok, true).is_err());
        assert!(!upper2.join(".grok/config.toml").exists());
    }

    #[test]
    fn a_link_in_the_layer_isnt_followed() {
        let d = capd::dev::temp_dir("agent-theme-link");
        let (home, upper) = (d.join("home"), d.join("layer"));
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&upper).unwrap();
        let victim = home.join("victim.toml");
        std::fs::write(&victim, "x = 1\n").unwrap();
        std::os::unix::fs::symlink(&victim, upper.join("tui.toml")).unwrap();
        let t = ThemeSetting::parse(&json!({"kind": "toml", "file": "tui.toml",
            "key": ["theme"], "light": "light", "dark": "dark"}))
        .unwrap()
        .unwrap();
        assert!(apply(&home, &upper, &t, true).is_err());
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "x = 1\n");
    }
}
