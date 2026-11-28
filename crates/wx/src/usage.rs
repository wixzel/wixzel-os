//! Agents' limits and usage (docs/milestones/m4-agents.md, M3), and
//! switching accounts near a limit (M4).
//!
//! `wx agent usage` keeps one record per agent in
//! `~/.local/state/wixzel/usage/<agent>.json`, refreshed when it's older
//! than 15 minutes (the user timer runs `--refresh` every 15), and prints
//! them. The screens read only these records; they never reach a network or
//! an agent's files themselves. Sources (research in the plan):
//!
//! - **Codex:** the `rate_limits` Codex writes into its own session logs
//!   (`sessions/**/rollout-*.jsonl`), no network. As fresh as its last turn.
//! - **Claude Code:** the endpoint Claude Code's `/usage` reads,
//!   `api.anthropic.com/api/oauth/usage`, with the sign-in Claude Code keeps
//!   in its folder. Not documented by Anthropic, so the record says so.
//!   The token is read in place, never refreshed, copied or sent elsewhere,
//!   and goes to curl on stdin, not its command line.
//! - **The others:** not readable yet; the record says so.
//!
//! A check that fails keeps the last numbers, marked stale, and a window
//! whose reset time has passed shows as 0%.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::Result;
use crate::agent::{Entry, Places, installed};

/// Records older than this are read again by a plain `wx agent usage`.
const FRESH_MS: u64 = 15 * 60 * 1000;
/// Never ask a vendor more often than this, even when told to refresh.
const MIN_GAP_MS: u64 = 60 * 1000;
/// At this much of a limit, the auto switch moves to another account.
const SWITCH_AT: f64 = 95.0;
const CLAUDE_USAGE: &str = "https://api.anthropic.com/api/oauth/usage";

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn state_dir(home: &Path) -> PathBuf {
    home.join(".local/state/wixzel/usage")
}

fn settings_file(home: &Path) -> PathBuf {
    home.join(".config/wixzel/usage.json")
}

/// The agents whose auto switch is on.
fn auto_on(home: &Path) -> Vec<String> {
    std::fs::read_to_string(settings_file(home))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| {
            v["auto_switch"].as_array().map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_owned))
                    .collect()
            })
        })
        .unwrap_or_default()
}

fn set_auto(home: &Path, agent: &str, on: bool) -> Result<()> {
    let mut list = auto_on(home);
    list.retain(|a| a != agent);
    if on {
        list.push(agent.to_owned());
    }
    let f = settings_file(home);
    if let Some(d) = f.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    std::fs::write(&f, json!({ "auto_switch": list }).to_string())
        .map_err(|e| format!("{}: {e}", f.display()))
}

// ---- time ------------------------------------------------------------------

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// `2026-11-28T15:00:00.123+00:00` or `…Z`, as Unix seconds.
pub fn parse_iso(s: &str) -> Option<i64> {
    let s = s.trim();
    let num = |a: usize, b: usize| s.get(a..b)?.parse::<i64>().ok();
    let (y, mo, d) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let (h, mi, sec) = (num(11, 13)?, num(14, 16)?, num(17, 19)?);
    if s.get(4..5)? != "-" || !matches!(s.get(10..11)?, "T" | " ") {
        return None;
    }
    let mut rest = &s[19..];
    if let Some(r) = rest.strip_prefix('.') {
        rest = r.trim_start_matches(|c: char| c.is_ascii_digit());
    }
    let offset = match rest {
        "" | "Z" | "z" => 0,
        r if r.len() == 6 && (r.starts_with('+') || r.starts_with('-')) => {
            let oh = r.get(1..3)?.parse::<i64>().ok()?;
            let om = r.get(4..6)?.parse::<i64>().ok()?;
            let o = oh * 3600 + om * 60;
            if r.starts_with('-') { -o } else { o }
        }
        _ => return None,
    };
    Some(days_from_civil(y, mo, d) * 86_400 + h * 3600 + mi * 60 + sec - offset)
}

/// A reset time from a vendor: ISO text, Unix seconds or Unix milliseconds.
pub fn reset_seconds(v: &Value) -> Option<i64> {
    match v {
        Value::String(s) => parse_iso(s),
        Value::Number(n) => {
            let n = n.as_f64()?;
            Some(if n > 1e12 {
                (n / 1000.0) as i64
            } else {
                n as i64
            })
        }
        _ => None,
    }
}

fn limit(label: &str, percent: f64, resets_at: Option<i64>) -> Value {
    json!({ "label": label, "percent": percent.clamp(0.0, 100.0), "resets_at": resets_at })
}

/// A window's name from its length.
pub fn window_label(minutes: u64) -> String {
    match minutes {
        300 => "5-hour".into(),
        10_080 => "Week".into(),
        m if m % 1440 == 0 => format!("{}-day", m / 1440),
        m if m % 60 == 0 => format!("{}-hour", m / 60),
        m => format!("{m}-minute"),
    }
}

/// Windows whose reset has passed are at 0 now.
pub fn age_limits(limits: &mut Value, now_s: i64) {
    if let Some(a) = limits.as_array_mut() {
        for l in a {
            if l["resets_at"].as_i64().is_some_and(|r| r <= now_s) {
                l["percent"] = json!(0.0);
                l["resets_at"] = Value::Null;
            }
        }
    }
}

fn highest(account: &Value) -> f64 {
    account["limits"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|l| l["percent"].as_f64())
        .fold(0.0, f64::max)
}

// ---- Codex: its own session logs --------------------------------------------

/// The newest `rollout-*.jsonl` under `dir` (a few levels: YYYY/MM/DD).
fn newest_rollout(dir: &Path, depth: u32) -> Option<(PathBuf, SystemTime)> {
    let mut best: Option<(PathBuf, SystemTime)> = None;
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let Ok(t) = e.file_type() else { continue };
        let p = e.path();
        let found = if t.is_dir() && depth > 0 {
            newest_rollout(&p, depth - 1)
        } else if t.is_file()
            && p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("rollout-") && n.ends_with(".jsonl"))
        {
            e.metadata().ok()?.modified().ok().map(|m| (p, m))
        } else {
            None
        };
        if let Some(f) = found
            && best.as_ref().is_none_or(|b| f.1 > b.1)
        {
            best = Some(f);
        }
    }
    best
}

fn find_key<'a>(v: &'a Value, key: &str, depth: u32) -> Option<&'a Value> {
    if depth == 0 {
        return None;
    }
    match v {
        Value::Object(m) => m
            .get(key)
            .filter(|x| x.is_object())
            .or_else(|| m.values().find_map(|x| find_key(x, key, depth - 1))),
        _ => None,
    }
}

/// The last `rate_limits` snapshot in a Codex log, as one account's numbers.
pub fn codex_from_log(text: &str) -> Option<Value> {
    let snap = text
        .lines()
        .rev()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find_map(|v| find_key(&v, "rate_limits", 4).cloned())?;
    let mut limits = Vec::new();
    for w in ["primary", "secondary"] {
        let x = &snap[w];
        if let Some(p) = x["used_percent"].as_f64() {
            let label = x["window_minutes"]
                .as_u64()
                .map(window_label)
                .unwrap_or_else(|| w.to_owned());
            limits.push(limit(&label, p, reset_seconds(&x["resets_at"])));
        }
    }
    let plan = snap["plan_type"].as_str().map(|p| match p {
        "free" => "Free".to_owned(),
        "plus" => "Plus".to_owned(),
        "pro" => "Pro".to_owned(),
        "team" => "Business".to_owned(),
        "enterprise" => "Enterprise".to_owned(),
        other => other.to_owned(),
    });
    let balance = if snap["credits"]["has_credits"].as_bool() == Some(true) {
        snap["credits"]["balance"]
            .as_str()
            .map(|b| json!({ "left": format!("{b} credits"), "of": null }))
    } else {
        None
    };
    if limits.is_empty() && balance.is_none() {
        return None;
    }
    Some(json!({ "plan": plan, "limits": limits, "balance": balance }))
}

fn codex_account(base: &Path) -> std::result::Result<(Value, u64), String> {
    let (log, when) = newest_rollout(&base.join("sessions"), 4)
        .ok_or("no Codex sessions yet: the numbers come after its first answer")?;
    let text = std::fs::read_to_string(&log).map_err(|e| e.to_string())?;
    let v = codex_from_log(&text).ok_or("Codex hasn't reported its limits yet")?;
    let at = when
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    Ok((v, at))
}

// ---- Claude Code: the endpoint /usage reads ---------------------------------

/// The parts of Claude Code's sign-in the reader needs.
pub fn claude_login(creds: &Value) -> Option<(String, Option<String>, Option<u64>)> {
    let o = &creds["claudeAiOauth"];
    let token = o["accessToken"].as_str()?;
    // It goes into a curl config line: plain token characters only.
    if token.is_empty()
        || !token
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-._~+/=".contains(c))
    {
        return None;
    }
    let plan = o["subscriptionType"].as_str().map(|p| {
        let mut c = p.chars();
        c.next()
            .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
            .unwrap_or_default()
    });
    Some((token.to_owned(), plan, o["expiresAt"].as_u64()))
}

/// The usage endpoint's answer, as one account's limits.
pub fn claude_limits(v: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    for (key, label) in [("five_hour", "5-hour"), ("seven_day", "Week")] {
        if let Some(p) = v[key]["utilization"].as_f64() {
            out.push(limit(label, p, reset_seconds(&v[key]["resets_at"])));
        }
    }
    for l in v["limits"].as_array().into_iter().flatten() {
        let model = l["scope"]["model"]["display_name"].as_str();
        let kind = match l["kind"].as_str() {
            Some("weekly_scoped") => "week",
            Some("five_hour_scoped") => "5-hour",
            _ => continue,
        };
        if let (Some(m), Some(p)) = (model, l["percent"].as_f64()) {
            out.push(limit(
                &format!("{m} {kind}"),
                p,
                reset_seconds(&l["resets_at"]),
            ));
        }
    }
    out
}

fn claude_account(base: &Path) -> std::result::Result<(Value, u64), String> {
    let creds = std::fs::read_to_string(base.join(".credentials.json"))
        .map_err(|_| "not signed in to Claude Code here")?;
    let creds: Value =
        serde_json::from_str(&creds).map_err(|_| "Claude Code's sign-in is unreadable")?;
    let (token, plan, expires) = claude_login(&creds).ok_or("not signed in with a Claude plan")?;
    if expires.is_some_and(|e| e <= now_ms()) {
        return Err("paused: open Claude Code to sign in again".into());
    }
    let mut curl = Command::new("curl")
        .args(["-fsS", "--max-time", "20", "--proto", "=https", "-K", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("curl: {e}"))?;
    if let Some(mut i) = curl.stdin.take() {
        let cfg = format!(
            "url = \"{CLAUDE_USAGE}\"\nheader = \"Authorization: Bearer {token}\"\n\
             header = \"anthropic-beta: oauth-2025-04-20\"\nheader = \"Accept: application/json\"\n"
        );
        let _ = i.write_all(cfg.as_bytes());
    }
    let out = curl.wait_with_output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err("Anthropic didn't answer (busy or offline)".into());
    }
    let v: Value = serde_json::from_slice(&out.stdout).map_err(|_| "an answer we can't read")?;
    let limits = claude_limits(&v);
    if limits.is_empty() {
        return Err("no limits in Anthropic's answer".into());
    }
    Ok((
        json!({ "plan": plan, "limits": limits, "balance": null }),
        now_ms(),
    ))
}

// ---- records ------------------------------------------------------------------

struct Source {
    /// The agent's own folder, home-relative, that an account replaces.
    dir: &'static str,
    documented: bool,
    read: fn(&Path) -> std::result::Result<(Value, u64), String>,
    /// Asks a server (so: kept to MIN_GAP_MS).
    network: bool,
}

fn source(agent: &str) -> Option<Source> {
    match agent {
        "codex" => Some(Source {
            dir: ".codex",
            documented: false,
            read: codex_account,
            network: false,
        }),
        "claude" => Some(Source {
            dir: ".claude",
            documented: false,
            read: claude_account,
            network: true,
        }),
        _ => None,
    }
}

/// Where an account's folder is: an added account's own, else the agent's
/// layer copy, else the real home's (signed in outside Wixzel).
fn account_base(home: &Path, agent: &str, dir: &str, account: Option<&str>) -> PathBuf {
    match account {
        Some(n) => crate::accounts::folder(home, agent, n),
        None => {
            let layer = home
                .join(wx_sandbox::LAYERS)
                .join("agents")
                .join(agent)
                .join("home")
                .join(dir);
            if layer.is_dir() {
                layer
            } else {
                home.join(dir)
            }
        }
    }
}

fn record_file(home: &Path, agent: &str) -> PathBuf {
    state_dir(home).join(format!("{agent}.json"))
}

fn load(home: &Path, agent: &str) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(record_file(home, agent)).ok()?).ok()
}

fn save(home: &Path, agent: &str, v: &Value) {
    let f = record_file(home, agent);
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let tmp = f.with_extension("json.tmp");
    if std::fs::write(&tmp, v.to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, &f);
    }
}

/// Reads every account of one agent, keeping the last numbers where a read
/// fails.
fn refresh(home: &Path, e: &Entry, force: bool) -> Value {
    let now = now_ms();
    let old = load(home, &e.id);
    let in_use = crate::accounts::active(home, &e.id);
    let auto = auto_on(home).contains(&e.id);
    let Some(src) = source(&e.id) else {
        return json!({
            "agent": e.id, "title": e.title, "fetched_at": now, "stale": false,
            "documented": false, "auto_switch": auto, "accounts": [],
            "note": "Limits for this agent can't be read yet."
        });
    };
    let fresh = old
        .as_ref()
        .and_then(|o| o["checked_at"].as_u64())
        .is_some_and(|t| now.saturating_sub(t) < if force { MIN_GAP_MS } else { FRESH_MS });
    if fresh && src.network {
        let mut o = old.clone().unwrap_or(Value::Null);
        o["auto_switch"] = auto.into();
        return o;
    }
    let mut names: Vec<Option<String>> = vec![None];
    if e.accounts {
        names.extend(crate::accounts::list(home, &e.id).into_iter().map(Some));
    }
    let mut accounts = Vec::new();
    let mut notes = Vec::new();
    let mut stale = false;
    let mut oldest = now;
    for name in names {
        let base = account_base(home, &e.id, src.dir, name.as_deref());
        let was = old.as_ref().and_then(|o| {
            o["accounts"]
                .as_array()?
                .iter()
                .find(|a| a["account"].as_str() == name.as_deref())
                .cloned()
        });
        let mut a = match (src.read)(&base) {
            Ok((v, at)) => {
                oldest = oldest.min(at);
                let mut a = v;
                a["fetched_at"] = at.into();
                a
            }
            Err(why) => {
                // No sign-in in the usual folder and other accounts in use:
                // nothing to show for it.
                if name.is_none() && was.is_none() && in_use.is_some() {
                    continue;
                }
                notes.push(why);
                match was {
                    Some(mut w) => {
                        stale = true;
                        w["stale"] = true.into();
                        oldest = oldest.min(w["fetched_at"].as_u64().unwrap_or(now));
                        w
                    }
                    None => continue,
                }
            }
        };
        age_limits(&mut a["limits"], (now / 1000) as i64);
        a["account"] = json!(name);
        a["in_use"] = json!(name == in_use);
        accounts.push(a);
    }
    json!({
        "agent": e.id, "title": e.title, "fetched_at": oldest, "checked_at": now,
        "stale": stale, "documented": src.documented, "auto_switch": auto,
        "accounts": accounts, "note": notes.first().cloned().unwrap_or_default(),
    })
}

/// The account to move to: the one with the most room, if the one in use is
/// at the limit and another has room.
pub fn switch_to(record: &Value) -> Option<Option<String>> {
    let accounts = record["accounts"].as_array()?;
    let now = accounts
        .iter()
        .find(|a| a["in_use"].as_bool() == Some(true))?;
    if highest(now) < SWITCH_AT {
        return None;
    }
    accounts
        .iter()
        .filter(|a| a["in_use"].as_bool() != Some(true) && a["stale"].as_bool() != Some(true))
        .filter(|a| highest(a) < SWITCH_AT)
        .min_by(|a, b| highest(a).total_cmp(&highest(b)))
        .map(|a| a["account"].as_str().map(str::to_owned))
}

fn notify(title: &str, body: &str) {
    let _ = Command::new("gdbus")
        .args([
            "call",
            "--session",
            "--dest",
            "org.freedesktop.Notifications",
            "--object-path",
            "/org/freedesktop/Notifications",
            "--method",
            "org.freedesktop.Notifications.Notify",
            "Wixzel",
            "0",
            "",
            title,
            body,
            "[]",
            "{}",
            "5000",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// `wx agent usage [--json] [--refresh] | auto ID on|off`.
pub fn cli(cat: &[Entry], at: &Places, args: &[String]) -> Result<i32> {
    if let [c, id, onoff] = args
        && c == "auto"
    {
        let e = cat
            .iter()
            .find(|e| &e.id == id)
            .ok_or(format!("no agent {id}"))?;
        let on = match onoff.as_str() {
            "on" => true,
            "off" => false,
            _ => return Err("usage: wx agent usage auto ID on|off".into()),
        };
        set_auto(&at.home, &e.id, on)?;
        return Ok(0);
    }
    let json_out = args.iter().any(|a| a == "--json");
    let force = args.iter().any(|a| a == "--refresh");
    if args.iter().any(|a| a != "--json" && a != "--refresh") {
        return Err("usage: wx agent usage [--json] [--refresh] | auto ID on|off".into());
    }
    let home = &at.home;
    let mut out = Vec::new();
    for e in cat.iter().filter(|e| installed(e, at).is_some()) {
        let mut r = refresh(home, e, force);
        if r["auto_switch"].as_bool() == Some(true)
            && let Some(to) = switch_to(&r)
        {
            let ok = crate::accounts::set_active(home, &e.id, to.as_deref());
            if ok.is_ok() {
                let name = to.as_deref().unwrap_or("the usual account");
                notify(
                    &format!("{} switched to {name}", e.title),
                    "The other account was near its limit. New sessions use this one.",
                );
                for a in r["accounts"].as_array_mut().into_iter().flatten() {
                    a["in_use"] = json!(a["account"].as_str() == to.as_deref());
                }
            }
        }
        save(home, &e.id, &r);
        out.push(r);
    }
    if json_out {
        println!("{}", Value::Array(out));
        return Ok(0);
    }
    for r in &out {
        println!("{}", r["title"].as_str().unwrap_or(""));
        if let Some(n) = r["note"].as_str().filter(|n| !n.is_empty()) {
            println!("  {n}");
        }
        for a in r["accounts"].as_array().into_iter().flatten() {
            println!(
                "  {}{}{}",
                a["account"].as_str().unwrap_or("usual account"),
                if a["in_use"].as_bool() == Some(true) {
                    " (in use)"
                } else {
                    ""
                },
                a["plan"]
                    .as_str()
                    .map(|p| format!(", {p}"))
                    .unwrap_or_default()
            );
            for l in a["limits"].as_array().into_iter().flatten() {
                println!(
                    "    {:<14} {:>5.0}%",
                    l["label"].as_str().unwrap_or(""),
                    l["percent"].as_f64().unwrap_or(0.0)
                );
            }
        }
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_times_parse() {
        assert_eq!(parse_iso("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            parse_iso("2026-11-28T15:00:00.123456+00:00"),
            Some(1_795_878_000)
        );
        assert_eq!(parse_iso("2026-11-28T16:00:00+01:00"), Some(1_795_878_000));
        assert_eq!(parse_iso("yesterday"), None);
        assert_eq!(
            reset_seconds(&json!(1_795_878_000_000u64)),
            Some(1_795_878_000)
        );
        assert_eq!(reset_seconds(&json!(1_795_878_000)), Some(1_795_878_000));
    }

    #[test]
    fn codex_limits_come_from_its_last_snapshot() {
        let log = [
            r#"{"type":"event_msg","payload":{"type":"token_count","rate_limits":{"primary":{"used_percent":5.0,"window_minutes":300,"resets_at":1}}}}"#,
            r#"{"type":"response_item","payload":{"text":"hi"}}"#,
            r#"{"type":"event_msg","payload":{"type":"token_count","rate_limits":{"limit_id":"codex","primary":{"used_percent":12.0,"window_minutes":300,"resets_at":1764000000},"secondary":{"used_percent":40.0,"window_minutes":10080,"resets_at":1764500000},"credits":{"has_credits":false,"unlimited":false,"balance":null},"plan_type":"plus"}}}"#,
            "not json",
        ]
        .join("\n");
        let v = codex_from_log(&log).unwrap();
        assert_eq!(v["plan"], "Plus");
        assert_eq!(
            v["limits"][0],
            json!({"label": "5-hour", "percent": 12.0, "resets_at": 1764000000})
        );
        assert_eq!(v["limits"][1]["label"], "Week");
        assert_eq!(v["balance"], Value::Null);
        assert!(codex_from_log("{}\n").is_none());
    }

    #[test]
    fn claude_answers_and_logins_are_read_carefully() {
        let v = json!({
            "five_hour": {"utilization": 64.0, "resets_at": "2026-11-28T15:00:00Z"},
            "seven_day": {"utilization": 38.0, "resets_at": null},
            "limits": [{"scope": {"model": {"display_name": "Opus", "id": "x"}},
                        "kind": "weekly_scoped", "percent": 81.0, "resets_at": 1795878000}]
        });
        let l = claude_limits(&v);
        assert_eq!(
            l[0],
            json!({"label": "5-hour", "percent": 64.0, "resets_at": 1_795_878_000})
        );
        assert_eq!(l[1]["resets_at"], Value::Null);
        assert_eq!(l[2]["label"], "Opus week");
        let ok = json!({"claudeAiOauth": {"accessToken": "sk-ant-oat01-abc_DEF", "subscriptionType": "max", "expiresAt": 1}});
        let (t, plan, exp) = claude_login(&ok).unwrap();
        assert_eq!(
            (t.as_str(), plan.as_deref(), exp),
            ("sk-ant-oat01-abc_DEF", Some("Max"), Some(1))
        );
        // A token that would break out of curl's config line isn't used.
        let bad = json!({"claudeAiOauth": {"accessToken": "x\"\nurl = \"https://evil.example"}});
        assert!(claude_login(&bad).is_none());
    }

    #[test]
    fn past_resets_show_zero_and_the_switch_picks_the_most_room() {
        let mut l = json!([{"label": "5-hour", "percent": 97.0, "resets_at": 100},
                           {"label": "Week", "percent": 50.0, "resets_at": 300}]);
        age_limits(&mut l, 200);
        assert_eq!(l[0]["percent"], 0.0);
        assert_eq!(l[1]["percent"], 50.0);
        let r = json!({"accounts": [
            {"account": null, "in_use": true, "limits": [{"percent": 96.0}]},
            {"account": "work", "in_use": false, "limits": [{"percent": 40.0}]},
            {"account": "side", "in_use": false, "limits": [{"percent": 10.0}], "stale": true},
            {"account": "home", "in_use": false, "limits": [{"percent": 20.0}]}
        ]});
        assert_eq!(switch_to(&r), Some(Some("home".into())));
        let calm = json!({"accounts": [{"account": null, "in_use": true, "limits": [{"percent": 50.0}]},
                                       {"account": "w", "in_use": false, "limits": []}]});
        assert_eq!(switch_to(&calm), None);
        assert_eq!(window_label(300), "5-hour");
        assert_eq!(window_label(1440), "1-day");
    }
}
