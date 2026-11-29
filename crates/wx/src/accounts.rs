//! More than one account per agent (docs/milestones/m4-agents.md, M4).
//!
//! Each account is a config folder of its own, the way the agents document
//! it (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`, …): a profile's
//! `"accounts": {"env": "CODEX_HOME", "dir": ".codex"}` names the variable
//! and the folder it replaces (`""` when the variable is a root that the
//! agent's own folder goes under, as Gemini CLI's `GEMINI_CLI_HOME`).
//! Accounts live in the agent's own home layer, at `~/.agent-accounts/NAME`
//! as the agent sees it, so no other agent sees them. The one in use is
//! `~/.config/wixzel/accounts/<agent>` (one name; none means the agent's
//! usual folder). New sessions start with it; running ones keep theirs.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::{Profile, Result, home_path};

/// Where accounts are, as the agent sees its home.
pub const ROOT: &str = ".agent-accounts";

#[derive(Debug, Clone, PartialEq)]
pub struct Accounts {
    pub env: String,
    /// The folder an account replaces, relative to the home; empty for a
    /// root variable.
    pub dir: String,
}

impl Accounts {
    pub fn parse(v: &Value) -> Result<Option<Accounts>> {
        if v.is_null() {
            return Ok(None);
        }
        let env = v["env"].as_str().ok_or("accounts.env is missing")?;
        if env.is_empty()
            || !env
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
            || ["HOME", "PATH", "LD_PRELOAD", "LD_LIBRARY_PATH"].contains(&env)
        {
            return Err("accounts.env: not a plain setting".into());
        }
        let dir = match v["dir"].as_str().ok_or("accounts.dir is missing")? {
            "" => String::new(),
            d => home_path("accounts.dir", d)?,
        };
        Ok(Some(Accounts {
            env: env.to_owned(),
            dir,
        }))
    }
}

/// An account name: lower-case letters, digits and dashes, as a file name.
pub fn plain(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && name.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn active_file(home: &Path, agent: &str) -> PathBuf {
    home.join(".config/wixzel/accounts").join(agent)
}

/// The account in use, if one is set and still exists.
pub fn active(home: &Path, agent: &str) -> Option<String> {
    let name = std::fs::read_to_string(active_file(home, agent)).ok()?;
    let name = name.trim();
    (plain(name) && folder(home, agent, name).is_dir()).then(|| name.to_owned())
}

/// The account's folder on disk, in the agent's layer.
pub fn folder(home: &Path, agent: &str, name: &str) -> PathBuf {
    home.join(wx_sandbox::LAYERS)
        .join("agents")
        .join(agent)
        .join("home")
        .join(ROOT)
        .join(name)
}

/// `file` (home-relative) as it is under the account: a file in the folder
/// the account replaces moves into the account; others stay.
pub fn redirect(a: &Accounts, name: &str, file: &str) -> String {
    let into = format!("{ROOT}/{name}");
    if a.dir.is_empty() {
        return format!("{into}/{file}");
    }
    match Path::new(file).strip_prefix(&a.dir) {
        Ok(rest) if !rest.as_os_str().is_empty() => format!("{into}/{}", rest.display()),
        _ => file.to_owned(),
    }
}

/// Points the profile's files at the account in use (or `named`, which must
/// exist) and returns the variable to set, or nothing when the agent's usual
/// folder is in use.
pub fn apply(
    home: &Path,
    agent: &str,
    named: Option<&str>,
    profile: &mut Profile,
) -> Result<Option<(String, String)>> {
    let name = match named {
        Some(n) if plain(n) && folder(home, agent, n).is_dir() => n.to_owned(),
        Some(n) => return Err(format!("{agent} has no account {n:?}")),
        None => match active(home, agent) {
            Some(n) => n,
            None => return Ok(None),
        },
    };
    let Some(a) = profile.accounts.clone() else {
        return match named {
            Some(_) => Err(format!("{agent} doesn't support more than one account")),
            None => Ok(None),
        };
    };
    let r = |f: &mut String| *f = redirect(&a, &name, f);
    match &mut profile.mcp {
        crate::Mcp::Toml(f) => r(f),
        crate::Mcp::Json { file, .. } => r(file),
        crate::Mcp::None | crate::Mcp::Flag(_) => {}
    }
    if let Some(t) = &mut profile.theme {
        r(&mut t.file);
    }
    if let Some(crate::guide::Guide::Skill(f) | crate::guide::Guide::Section(f)) =
        &mut profile.guide
    {
        r(f);
    }
    Ok(Some((
        a.env,
        home.join(ROOT).join(&name).display().to_string(),
    )))
}

/// The accounts made for an agent.
pub fn list(home: &Path, agent: &str) -> Vec<String> {
    let dir = folder(home, agent, "x");
    let mut out: Vec<String> = dir
        .parent()
        .and_then(|d| std::fs::read_dir(d).ok())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| e.file_name().to_str().map(str::to_owned))
        .filter(|n| plain(n))
        .collect();
    out.sort();
    out
}

pub(crate) fn set_active(home: &Path, agent: &str, name: Option<&str>) -> Result<()> {
    let f = active_file(home, agent);
    match name {
        None => match std::fs::remove_file(&f) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                Err(format!("{}: {e}", f.display()))
            }
            _ => Ok(()),
        },
        Some(n) => {
            if let Some(d) = f.parent() {
                std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
            }
            std::fs::write(&f, format!("{n}\n")).map_err(|e| format!("{}: {e}", f.display()))
        }
    }
}

/// `wx agent account ID list|add NAME|use NAME|usual|rename OLD NEW|remove NAME`.
pub fn cli(home: &Path, agent: &str, has_accounts: bool, args: &[String]) -> Result<i32> {
    if !has_accounts {
        return Err(format!("{agent} doesn't support more than one account yet"));
    }
    let check = |n: &str| -> Result<()> {
        if plain(n) {
            Ok(())
        } else {
            Err(format!(
                "{n:?}: use lower-case letters, digits and dashes for an account name"
            ))
        }
    };
    match args {
        [] => {
            let now = active(home, agent);
            println!("{} usual account", if now.is_none() { "*" } else { " " });
            for n in list(home, agent) {
                println!("{} {n}", if now.as_deref() == Some(&n) { "*" } else { " " });
            }
        }
        [c, n] if c == "add" => {
            check(n)?;
            let d = folder(home, agent, n);
            if d.exists() {
                return Err(format!("{agent} already has an account {n}"));
            }
            std::fs::create_dir_all(&d).map_err(|e| format!("{}: {e}", d.display()))?;
            set_active(home, agent, Some(n))?;
            println!("{n} is added and in use");
        }
        [c, n] if c == "use" => {
            check(n)?;
            if !folder(home, agent, n).is_dir() {
                return Err(format!("{agent} has no account {n}"));
            }
            set_active(home, agent, Some(n))?;
            println!("new {agent} sessions use {n}");
        }
        [c] if c == "usual" => {
            set_active(home, agent, None)?;
            println!("new {agent} sessions use its usual account");
        }
        [c, old, new] if c == "rename" => {
            check(old)?;
            check(new)?;
            let (from, to) = (folder(home, agent, old), folder(home, agent, new));
            if !from.is_dir() || to.exists() {
                return Err(format!("can't rename {old} to {new}"));
            }
            std::fs::rename(&from, &to).map_err(|e| e.to_string())?;
            if active(home, agent).is_none()
                && std::fs::read_to_string(active_file(home, agent)).is_ok_and(|s| s.trim() == old)
            {
                set_active(home, agent, Some(new))?;
            }
            println!("{old} is now {new}");
        }
        [c, n] if c == "remove" => {
            check(n)?;
            let d = folder(home, agent, n);
            if !d.is_dir() {
                return Err(format!("{agent} has no account {n}"));
            }
            if active(home, agent).as_deref() == Some(n.as_str()) {
                set_active(home, agent, None)?;
            }
            std::fs::remove_dir_all(&d).map_err(|e| format!("{}: {e}", d.display()))?;
            println!("{n} is removed, with its sign-in");
        }
        _ => {
            return Err(
                "usage: wx agent account ID [add NAME | use NAME | usual | rename OLD NEW | remove NAME]"
                    .into(),
            );
        }
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn accounts_parse_and_names_are_plain() {
        let a = Accounts::parse(&json!({"env": "CODEX_HOME", "dir": ".codex"}))
            .unwrap()
            .unwrap();
        assert_eq!(a.dir, ".codex");
        assert!(
            Accounts::parse(&json!({"env": "GEMINI_CLI_HOME", "dir": ""}))
                .unwrap()
                .is_some()
        );
        for bad in [
            json!({"env": "LD_PRELOAD", "dir": ".x"}),
            json!({"env": "codex_home", "dir": ".x"}),
            json!({"env": "X", "dir": "../x"}),
            json!({"env": "X"}),
        ] {
            assert!(Accounts::parse(&bad).is_err(), "{bad}");
        }
        for ok in ["work", "home-2", "a"] {
            assert!(plain(ok), "{ok}");
        }
        for bad in ["", "Work", "../x", "a/b", "-x", ".x", &"x".repeat(33)] {
            assert!(!plain(bad), "{bad}");
        }
    }

    #[test]
    fn files_in_the_replaced_folder_move_into_the_account() {
        let codex = Accounts {
            env: "CODEX_HOME".into(),
            dir: ".codex".into(),
        };
        assert_eq!(
            redirect(&codex, "work", ".codex/config.toml"),
            ".agent-accounts/work/config.toml"
        );
        assert_eq!(redirect(&codex, "work", ".codexy/x"), ".codexy/x");
        assert_eq!(redirect(&codex, "work", ".config/x"), ".config/x");
        let gemini = Accounts {
            env: "GEMINI_CLI_HOME".into(),
            dir: String::new(),
        };
        assert_eq!(
            redirect(&gemini, "work", ".gemini/settings.json"),
            ".agent-accounts/work/.gemini/settings.json"
        );
    }

    #[test]
    fn add_use_rename_and_remove() {
        let d = capd::dev::temp_dir("agent-accounts");
        let home = d.to_path_buf();
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(cli(&home, "codex", false, &args(&["add", "work"])).is_err());
        cli(&home, "codex", true, &args(&["add", "work"])).unwrap();
        assert_eq!(active(&home, "codex").as_deref(), Some("work"));
        assert!(cli(&home, "codex", true, &args(&["add", "work"])).is_err());
        assert!(cli(&home, "codex", true, &args(&["add", "../x"])).is_err());
        cli(&home, "codex", true, &args(&["add", "home"])).unwrap();
        assert_eq!(list(&home, "codex"), ["home", "work"]);
        cli(&home, "codex", true, &args(&["use", "work"])).unwrap();
        cli(&home, "codex", true, &args(&["rename", "work", "job"])).unwrap();
        assert_eq!(active(&home, "codex").as_deref(), Some("job"));
        cli(&home, "codex", true, &args(&["remove", "job"])).unwrap();
        assert_eq!(active(&home, "codex"), None);
        assert_eq!(list(&home, "codex"), ["home"]);
        assert!(cli(&home, "codex", true, &args(&["use", "job"])).is_err());
        cli(&home, "codex", true, &args(&["usual"])).unwrap();
        // Other agents' accounts are apart.
        assert!(list(&home, "claude").is_empty());
    }

    #[test]
    fn a_sign_in_uses_the_account_it_names() {
        let d = capd::dev::temp_dir("agent-accounts-named");
        let home = d.to_path_buf();
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let profile = || {
            let mut p = Profile::strict("codex");
            p.accounts = Some(Accounts {
                env: "CODEX_HOME".into(),
                dir: ".codex".into(),
            });
            p
        };
        assert_eq!(apply(&home, "codex", None, &mut profile()).unwrap(), None);
        cli(&home, "codex", true, &args(&["add", "work"])).unwrap();
        cli(&home, "codex", true, &args(&["add", "home"])).unwrap();
        let (env, dir) = apply(&home, "codex", None, &mut profile())
            .unwrap()
            .unwrap();
        assert_eq!(env, "CODEX_HOME");
        assert!(dir.ends_with(".agent-accounts/home"), "{dir}");
        let (_, dir) = apply(&home, "codex", Some("work"), &mut profile())
            .unwrap()
            .unwrap();
        assert!(dir.ends_with(".agent-accounts/work"), "{dir}");
        for bad in ["nope", "../work", ""] {
            assert!(
                apply(&home, "codex", Some(bad), &mut profile()).is_err(),
                "{bad}"
            );
        }
        let mut no_accounts = Profile::strict("codex");
        assert!(apply(&home, "codex", Some("work"), &mut no_accounts).is_err());
    }
}
