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
//! - **Grok, Kimi Code, Cursor, Gemini CLI, Antigravity, OpenCode Go, Ori
//!   and Amp:** the endpoint each one's own usage view reads, on the
//!   vendor's own host, with the sign-in it keeps in its folder. The same
//!   care as Claude's: read in place, never refreshed, sent only there.
//! - **Devin:** the status its CLI caches when it starts, no network.
//! - **The others** (Copilot, Kiro, Qwen Code, Crush, pi): no limits; the
//!   note says why, with the last day's sessions (Wixzel's own session
//!   records) and, for pi, its tokens (its session logs).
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
    if !plain_token(token) {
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

// ---- the other agents: shared pieces ------------------------------------------

type Read = std::result::Result<(Value, u64), String>;

/// A sign-in that can go into a curl config line: plain token characters.
fn plain_token(t: &str) -> bool {
    !t.is_empty()
        && t.len() < 16_384
        && t.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-._~+/=".contains(c))
}

/// Text inside a quoted curl config value.
fn cfg_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

fn read_json(path: &Path) -> Option<Value> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > 4 * 1024 * 1024 {
        return None;
    }
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

/// A number, or a number written as text (protobuf JSON writes 64-bit
/// numbers as strings).
fn num(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
    .filter(|n| n.is_finite())
}

/// Unix seconds or milliseconds, as a number or text.
fn epoch(v: &Value) -> Option<i64> {
    let n = num(v)?;
    if n <= 0.0 {
        return None;
    }
    Some(if n > 1e12 {
        (n / 1000.0) as i64
    } else {
        n as i64
    })
}

fn lapsed(expires_s: Option<i64>) -> bool {
    expires_s.is_some_and(|e| e <= (now_ms() / 1000) as i64)
}

/// Standard or URL-safe base64, padding optional.
pub fn b64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            b'\n' | b'\r' => continue,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// When a JWT sign-in runs out (its `exp`), without checking it: only the
/// vendor checks it.
pub fn jwt_exp(token: &str) -> Option<i64> {
    let payload = token.split('.').nth(1)?;
    let v: Value = serde_json::from_slice(&b64_decode(payload)?).ok()?;
    v["exp"].as_i64()
}

enum Ask {
    /// The vendor answered with this refusal (401 or 403).
    Refused(u16),
    Failed(String),
}

impl Ask {
    fn why(self, who: &str) -> String {
        match self {
            Ask::Refused(_) => format!("{who} refused the saved sign-in: sign in again in {who}"),
            Ask::Failed(s) => s,
        }
    }
}

/// One request to a vendor's own host (the URL is always one of the
/// constants here), with the agent's sign-in. The token goes to curl on
/// stdin, never on its command line, and curl follows no redirects.
fn ask(
    url: &str,
    token: &str,
    headers: &[&str],
    body: Option<&str>,
) -> std::result::Result<Value, Ask> {
    if !plain_token(token) {
        return Err(Ask::Failed("the saved sign-in isn't one we can use".into()));
    }
    let mut curl = Command::new("curl")
        .args(["-sS", "--max-time", "20", "--proto", "=https", "-K", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| Ask::Failed(format!("curl: {e}")))?;
    let mut cfg = format!(
        "url = \"{}\"\nheader = \"Authorization: Bearer {token}\"\n\
         header = \"Accept: application/json\"\nwrite-out = \"\\n%{{http_code}}\"\n",
        cfg_quote(url)
    );
    for h in headers {
        cfg.push_str(&format!("header = \"{}\"\n", cfg_quote(h)));
    }
    if let Some(b) = body {
        cfg.push_str("header = \"Content-Type: application/json\"\n");
        cfg.push_str(&format!("data = \"{}\"\n", cfg_quote(b)));
    }
    if let Some(mut i) = curl.stdin.take() {
        let _ = i.write_all(cfg.as_bytes());
    }
    let out = curl
        .wait_with_output()
        .map_err(|e| Ask::Failed(e.to_string()))?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let (answer, code) = text.rsplit_once('\n').unwrap_or(("", text.as_str()));
    match code.trim().parse::<u16>().unwrap_or(0) {
        200..=299 => {
            serde_json::from_str(answer).map_err(|_| Ask::Failed("an answer we can't read".into()))
        }
        c @ (401 | 403) => Err(Ask::Refused(c)),
        0 => Err(Ask::Failed("no answer (busy or offline)".into())),
        c => Err(Ask::Failed(format!("the server answered {c}"))),
    }
}

fn account(plan: Option<String>, limits: Vec<Value>, balance: Option<Value>) -> Value {
    json!({ "plan": plan, "limits": limits, "balance": balance })
}

// ---- Grok: the credits endpoint its /usage view reads ------------------------

const GROK_CREDITS: &str = "https://cli-chat-proxy.grok.com/v1/billing?format=credits";
const GROK_MONTHLY: &str = "https://cli-chat-proxy.grok.com/v1/billing";

/// A money field (`{"val": n}`, left out when 0) or a plain number.
fn amount(v: &Value) -> Option<f64> {
    match v {
        Value::Object(m) => Some(m.get("val").and_then(num).unwrap_or(0.0)),
        _ => num(v),
    }
}

/// xAI's credits answer (and, for a unified-billing account, the monthly
/// one), as limits.
pub fn grok_limits(credits: &Value, monthly: Option<&Value>) -> Option<Vec<Value>> {
    let c = &credits["config"];
    let period = &c["currentPeriod"];
    let end = reset_seconds(&period["end"]);
    let label = if period["type"].as_str().unwrap_or("").contains("WEEK") {
        "Week"
    } else {
        "Month"
    };
    let unified = c["isUnifiedBillingUser"].as_bool() == Some(true);
    let mut out = Vec::new();
    // Protobuf JSON leaves a zero out, so no percentage is 0% used, except
    // on a unified-billing account, whose usage is the monthly quota's.
    match num(&c["creditUsagePercent"]) {
        Some(p) => out.push(limit(label, p, end)),
        None if !unified => out.push(limit(label, 0.0, end)),
        None => {}
    }
    if unified && let Some(m) = monthly {
        let m = &m["config"];
        if let (Some(q), Some(u)) = (amount(&m["monthlyLimit"]), amount(&m["used"]))
            && q > 0.0
        {
            out.push(limit(
                "Month",
                u / q * 100.0,
                reset_seconds(&m["billingPeriodEnd"]),
            ));
        }
    }
    if out.is_empty() && unified {
        out.push(limit(label, 0.0, end));
    }
    end.map(|_| out)
}

fn grok_account(base: &Path) -> Read {
    let auth = read_json(&base.join("auth.json")).ok_or("not signed in to Grok here")?;
    let login = auth
        .as_object()
        .and_then(|m| m.values().find(|v| v["key"].is_string()))
        .ok_or("not signed in to Grok here")?;
    let token = login["key"].as_str().unwrap_or_default();
    if lapsed(reset_seconds(&login["expires_at"])) {
        return Err("paused: start Grok to renew its sign-in".into());
    }
    let plan = read_json(&base.join("settings_cache.json"))
        .and_then(|c| serde_json::from_str::<Value>(c["payload"].as_str()?).ok())
        .and_then(|p| {
            p["settings"]["subscription_tier_display"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        });
    let credits = ask(GROK_CREDITS, token, &[], None).map_err(|e| e.why("Grok"))?;
    let monthly = if credits["config"]["isUnifiedBillingUser"].as_bool() == Some(true) {
        ask(GROK_MONTHLY, token, &[], None).ok()
    } else {
        None
    };
    let limits = grok_limits(&credits, monthly.as_ref()).ok_or("no limits in xAI's answer")?;
    Ok((account(plan, limits, None), now_ms()))
}

// ---- Kimi Code: the endpoint its /usage command reads -------------------------

const KIMI_USAGE: &str = "https://api.kimi.com/coding/v1/usages";

fn kimi_reset(d: &Value, now_s: i64) -> Option<i64> {
    for k in ["reset_at", "resetAt", "reset_time", "resetTime"] {
        let v = &d[k];
        let r = match v {
            Value::String(s) if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) => epoch(v),
            _ => reset_seconds(v),
        };
        if r.is_some() {
            return r;
        }
    }
    ["reset_in", "resetIn", "ttl"]
        .iter()
        .find_map(|k| num(&d[*k]).filter(|s| *s > 0.0))
        .map(|s| now_s + s as i64)
}

fn kimi_label(item: &Value, detail: &Value, window: &Value, i: usize) -> String {
    for k in ["name", "title", "scope"] {
        if let Some(s) = item[k]
            .as_str()
            .or_else(|| detail[k].as_str())
            .filter(|s| !s.is_empty())
        {
            return s.to_owned();
        }
    }
    let pick = |k: &str| {
        [window, item, detail].iter().find_map(|x| {
            x[k].as_str()
                .map(str::to_owned)
                .or_else(|| num(&x[k]).map(|n| n.to_string()))
        })
    };
    let duration = pick("duration")
        .and_then(|d| d.parse::<f64>().ok())
        .unwrap_or(0.0) as u64;
    let unit = pick("timeUnit").unwrap_or_default().to_uppercase();
    match duration {
        0 => format!("Limit {}", i + 1),
        d if unit.contains("MINUTE") => window_label(d),
        d if unit.contains("HOUR") => window_label(d * 60),
        d if unit.contains("DAY") => window_label(d * 1440),
        d => format!("{d}-second"),
    }
}

fn kimi_row(d: &Value, label: &str, now_s: i64) -> Option<Value> {
    let lim = num(&d["limit"]).filter(|l| *l > 0.0)?;
    let used = num(&d["used"]).or_else(|| num(&d["remaining"]).map(|r| lim - r))?;
    let label = d["name"]
        .as_str()
        .or_else(|| d["title"].as_str())
        .unwrap_or(label);
    Some(limit(label, used / lim * 100.0, kimi_reset(d, now_s)))
}

/// Kimi's usage answer: `usages` (Kimi Code 2.x, as Omarchy reads it), or
/// `usage` plus `limits` (as kimi-cli's `/usage` reads it).
pub fn kimi_limits(v: &Value, now_s: i64) -> Vec<Value> {
    let mut out = Vec::new();
    if let Some(u) = v["usages"].as_object() {
        for (k, label) in [
            ("limit_5h", "5-hour"),
            ("limit_7d", "Week"),
            ("limit_month_total", "Month"),
            ("limit_month_code", "Month (code)"),
        ] {
            if let Some(d) = u.get(k)
                && let Some(r) = num(&d["used_ratio"])
            {
                out.push(limit(label, r * 100.0, kimi_reset(d, now_s)));
            }
        }
        return out;
    }
    if v["usage"].is_object()
        && let Some(r) = kimi_row(&v["usage"], "Week", now_s)
    {
        out.push(r);
    }
    for (i, item) in v["limits"].as_array().into_iter().flatten().enumerate() {
        let detail = if item["detail"].is_object() {
            &item["detail"]
        } else {
            item
        };
        let label = kimi_label(item, detail, &item["window"], i);
        if let Some(r) = kimi_row(detail, &label, now_s) {
            out.push(r);
        }
    }
    out
}

fn kimi_account(base: &Path) -> Read {
    let creds = read_json(&base.join("credentials/kimi-code.json"))
        .ok_or("not signed in to Kimi Code here")?;
    let token = creds["access_token"]
        .as_str()
        .ok_or("not signed in to Kimi Code here")?;
    if lapsed(epoch(&creds["expires_at"])) {
        return Err("paused: start Kimi Code to renew its sign-in".into());
    }
    let v = ask(KIMI_USAGE, token, &[], None).map_err(|e| e.why("Kimi Code"))?;
    let limits = kimi_limits(&v, (now_ms() / 1000) as i64);
    if limits.is_empty() {
        return Err("no limits in Kimi's answer (usage is for Kimi Code plans)".into());
    }
    Ok((account(None, limits, None), now_ms()))
}

// ---- Cursor: the dashboard calls the Cursor CLI makes -------------------------

const CURSOR_API: &str = "https://api2.cursor.sh/aiserver.v1.DashboardService/";

/// `GetCurrentPeriodUsage` (and `GetPlanInfo`'s `planInfo`), as limits:
/// Cursor's own percentages, never ones worked out from spend.
pub fn cursor_limits(period: &Value, plan_info: &Value) -> Vec<Value> {
    let plan = &period["planUsage"];
    let spend = &period["spendLimitUsage"];
    let cycle_end = epoch(&period["billingCycleEnd"]);
    let weekly = match &plan_info["includedUsagePeriod"] {
        Value::Number(n) => n.as_u64() == Some(2),
        Value::String(s) => matches!(
            s.trim().to_uppercase().as_str(),
            "WEEKLY" | "INCLUDED_USAGE_PERIOD_WEEKLY"
        ),
        _ => false,
    };
    let included_end = if weekly {
        epoch(&plan_info["includedUsageResetsAt"])
    } else {
        cycle_end
    };
    let mut out = Vec::new();
    for (key, label) in [
        ("totalPercentUsed", "Included"),
        ("autoPercentUsed", "Auto models"),
        ("apiPercentUsed", "Named models"),
    ] {
        if let Some(p) = num(&plan[key]) {
            out.push(limit(label, p, included_end));
        }
    }
    if let Some(l) = num(&spend["individualLimit"]).filter(|l| *l > 0.0) {
        let u = num(&spend["individualUsed"]).unwrap_or(0.0);
        out.push(limit(
            &format!("On-demand ${:.2} of ${:.2}", u / 100.0, l / 100.0),
            u / l * 100.0,
            cycle_end,
        ));
    }
    out
}

fn cursor_account(base: &Path) -> Read {
    let auth = read_json(&base.join("auth.json")).ok_or("not signed in to Cursor here")?;
    let token = auth["accessToken"]
        .as_str()
        .ok_or("not signed in to Cursor here")?;
    if lapsed(jwt_exp(token)) {
        return Err("paused: start Cursor to renew its sign-in".into());
    }
    let headers = ["Connect-Protocol-Version: 1", "x-cursor-client-type: cli"];
    let call = |method: &str| {
        ask(
            &format!("{CURSOR_API}{method}"),
            token,
            &headers,
            Some("{}"),
        )
    };
    let period = call("GetCurrentPeriodUsage").map_err(|e| e.why("Cursor"))?;
    let info = call("GetPlanInfo").ok().unwrap_or(Value::Null);
    let info = &info["planInfo"];
    let limits = cursor_limits(&period, info);
    if limits.is_empty() {
        return Err("no limits in Cursor's answer".into());
    }
    let plan = info["planName"]
        .as_str()
        .filter(|p| !p.is_empty())
        .map(str::to_owned);
    Ok((account(plan, limits, None), now_ms()))
}

// ---- Gemini CLI and Antigravity: Google's Cloud Code API ----------------------

const GEMINI_CODE_ASSIST: &str = "https://cloudcode-pa.googleapis.com/v1internal:";
const AGY_CODE_ASSIST: &str = "https://daily-cloudcode-pa.googleapis.com/v1internal:";

/// The plan, from `loadCodeAssist`: the paid tier's name, else the current.
pub fn code_assist_plan(load: &Value) -> Option<String> {
    ["paidTier", "currentTier"].iter().find_map(|k| {
        load[*k]["name"]
            .as_str()
            .filter(|n| !n.is_empty())
            .map(str::to_owned)
    })
}

/// The project `loadCodeAssist` names, as text or `{id}`.
pub fn code_assist_project(load: &Value) -> Option<String> {
    let p = &load["cloudaicompanionProject"];
    p.as_str()
        .or_else(|| p["id"].as_str())
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
}

/// How much of a bucket is spent, in percent. Protobuf JSON leaves a zero
/// out, so a bucket with a reset time and no remainder is all spent.
fn bucket_used(b: &Value) -> Option<f64> {
    if b["disabled"].as_bool() == Some(true) {
        return None;
    }
    match num(&b["remainingFraction"]) {
        Some(f) => Some((1.0 - f) * 100.0),
        None if num(&b["remainingAmount"]) == Some(0.0) => Some(100.0),
        None if b["remainingAmount"].is_null() && b["resetTime"].is_string() => Some(100.0),
        None => None,
    }
}

fn bucket_model(b: &Value) -> String {
    let m = b["modelId"].as_str().unwrap_or("").trim();
    m.strip_prefix("models/").unwrap_or(m).to_owned()
}

/// `retrieveUserQuota`'s buckets, one limit per model, as Gemini CLI's
/// `/stats` shows them.
pub fn gemini_limits(q: &Value) -> Vec<Value> {
    q["buckets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|b| {
            let model = bucket_model(b);
            let used = bucket_used(b)?;
            (!model.is_empty()).then(|| limit(&model, used, reset_seconds(&b["resetTime"])))
        })
        .collect()
}

fn google_token(v: &Value) -> Option<(String, Option<i64>)> {
    let t = if v["token"].is_object() {
        &v["token"]
    } else {
        v
    };
    let token = t["access_token"]
        .as_str()
        .or_else(|| v["access_token"].as_str())?;
    // Gemini CLI writes `expiry_date` in ms; agy writes `expiry` as text.
    let expires = epoch(&t["expiry_date"])
        .or_else(|| reset_seconds(&t["expiry"]))
        .or_else(|| reset_seconds(&v["expiry"]));
    Some((token.to_owned(), expires))
}

const GEMINI_METADATA: &str = r#"{"metadata":{"ideType":"IDE_UNSPECIFIED","platform":"PLATFORM_UNSPECIFIED","pluginType":"GEMINI"}}"#;

fn gemini_account(base: &Path) -> Read {
    let creds = read_json(&base.join(".gemini/oauth_creds.json"))
        .ok_or("not signed in to Gemini CLI with Google here")?;
    let (token, expires) =
        google_token(&creds).ok_or("not signed in to Gemini CLI with Google here")?;
    if lapsed(expires) {
        return Err("paused: start Gemini CLI to renew its sign-in".into());
    }
    let post = |method: &str, body: &str| {
        ask(
            &format!("{GEMINI_CODE_ASSIST}{method}"),
            &token,
            &[],
            Some(body),
        )
        .map_err(|e| e.why("Gemini CLI"))
    };
    let load = post("loadCodeAssist", GEMINI_METADATA)?;
    let project = code_assist_project(&load).ok_or("Google named no project for this sign-in")?;
    let q = post(
        "retrieveUserQuota",
        &json!({ "project": project }).to_string(),
    )?;
    let limits = gemini_limits(&q);
    if limits.is_empty() {
        return Err("no limits in Google's answer".into());
    }
    Ok((account(code_assist_plan(&load), limits, None), now_ms()))
}

/// `retrieveUserQuotaSummary`, as Antigravity's `/usage` groups it: the
/// Gemini group's 5-hour and weekly buckets, and other groups' once used.
pub fn agy_limits(summary: &Value) -> Vec<Value> {
    let mut groups: Vec<Value> = summary["groups"].as_array().cloned().unwrap_or_default();
    if groups.is_empty() && summary["buckets"].is_array() {
        groups.push(json!({ "displayName": "Gemini", "buckets": summary["buckets"] }));
    }
    let window = |b: &Value| {
        let w = b["window"].as_str().unwrap_or("").to_lowercase();
        let id = b["bucketId"].as_str().unwrap_or("").to_lowercase();
        let name = b["displayName"].as_str().unwrap_or("").to_lowercase();
        if w == "5h" || id.contains("5h") || name.contains("five") {
            Some("5-hour")
        } else if w == "weekly" || id.contains("weekly") || name.contains("week") {
            Some("Week")
        } else {
            None
        }
    };
    let mut out = Vec::new();
    for g in &groups {
        let name = g["displayName"].as_str().unwrap_or("").trim();
        let gemini = name.to_lowercase().contains("gemini");
        let short = if name.to_lowercase().contains("claude") {
            "Claude/GPT"
        } else {
            name
        };
        for b in g["buckets"].as_array().into_iter().flatten() {
            let (Some(w), Some(used)) = (window(b), bucket_used(b)) else {
                continue;
            };
            let reset = reset_seconds(&b["resetTime"]);
            if gemini {
                out.push(limit(w, used, reset));
            } else if used > 0.0 {
                out.push(limit(&format!("{short} {w}"), used, reset));
            }
        }
    }
    out
}

/// `retrieveUserQuota`'s fullest Gemini bucket, the 5-hour limit when the
/// summary has no Gemini group (Google AI Ultra, in Omarchy's notes).
pub fn agy_model_limit(q: &Value) -> Option<Value> {
    q["buckets"]
        .as_array()?
        .iter()
        .filter(|b| bucket_model(b).to_lowercase().starts_with("gemini"))
        .filter_map(|b| Some((bucket_used(b)?, b)))
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(used, b)| {
            // An untouched bucket's reset is just "now plus 5 hours".
            let reset = if used > 0.0 {
                reset_seconds(&b["resetTime"])
            } else {
                None
            };
            limit("5-hour", used, reset)
        })
}

fn agy_account(base: &Path) -> Read {
    let saved = read_json(&base.join("antigravity-oauth-token")).ok_or(
        "no Antigravity sign-in in its folder (it may be in the keyring, which isn't read)",
    )?;
    let (token, expires) = google_token(&saved).ok_or("not signed in to Antigravity here")?;
    if lapsed(expires) {
        return Err("paused: start Antigravity to renew its sign-in".into());
    }
    let post = |method: &str, body: &str| {
        ask(
            &format!("{AGY_CODE_ASSIST}{method}"),
            &token,
            &["User-Agent: antigravity"],
            Some(body),
        )
        .map_err(|e| e.why("Antigravity"))
    };
    let load = post("loadCodeAssist", "{}")?;
    let body = match code_assist_project(&load) {
        Some(p) => json!({ "project": p }).to_string(),
        None => "{}".to_owned(),
    };
    let mut limits = agy_limits(&post("retrieveUserQuotaSummary", &body)?);
    if !limits
        .iter()
        .any(|l| matches!(l["label"].as_str(), Some("5-hour" | "Week")))
        && let Ok(q) = post("retrieveUserQuota", &body)
        && let Some(l) = agy_model_limit(&q)
    {
        limits.insert(0, l);
    }
    if limits.is_empty() {
        return Err("no limits in Google's answer".into());
    }
    Ok((account(code_assist_plan(&load), limits, None), now_ms()))
}

// ---- Devin: the status its CLI caches on start --------------------------------

#[derive(Clone, Copy)]
enum Field<'a> {
    Int(u64),
    Bytes(&'a [u8]),
}

type Fields<'a> = std::collections::BTreeMap<u64, Field<'a>>;

fn varint(d: &[u8], p: &mut usize) -> Option<u64> {
    let mut v = 0u64;
    for shift in (0..64).step_by(7) {
        let b = *d.get(*p)?;
        *p += 1;
        v |= u64::from(b & 0x7f) << shift;
        if b & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

/// A protobuf message's fields, the first value of each (no schema: the
/// field numbers below are Omarchy's reading of Devin's answer).
fn proto(d: &[u8]) -> Fields<'_> {
    let mut out = Fields::new();
    let mut p = 0;
    while p < d.len() {
        let Some(tag) = varint(d, &mut p) else { break };
        let v = match tag & 7 {
            0 => match varint(d, &mut p) {
                Some(v) => Some(Field::Int(v)),
                None => break,
            },
            1 => {
                p += 8;
                None
            }
            2 => {
                let Some(n) = varint(d, &mut p) else { break };
                let Some(b) = usize::try_from(n)
                    .ok()
                    .and_then(|n| p.checked_add(n))
                    .and_then(|e| d.get(p..e))
                else {
                    break;
                };
                p += b.len();
                Some(Field::Bytes(b))
            }
            5 => {
                p += 4;
                None
            }
            _ => break,
        };
        if let Some(v) = v {
            out.entry(tag >> 3).or_insert(v);
        }
    }
    out
}

fn sub<'a>(m: &Fields<'a>, n: u64) -> Fields<'a> {
    match m.get(&n) {
        Some(Field::Bytes(b)) => proto(*b),
        _ => Fields::new(),
    }
}

fn int(m: &Fields<'_>, n: u64) -> Option<i64> {
    match m.get(&n) {
        Some(Field::Int(v)) => Some(*v as i64),
        _ => None,
    }
}

fn text(m: &Fields<'_>, n: u64) -> Option<String> {
    match m.get(&n) {
        Some(Field::Bytes(b)) => std::str::from_utf8(b)
            .ok()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        _ => None,
    }
}

fn devin_tier(n: Option<i64>) -> Option<&'static str> {
    Some(match n? {
        1 => "Teams",
        2 => "Pro",
        3 => "Enterprise",
        7 => "Teams Ultimate",
        8 => "Pro Ultimate",
        9 | 20 => "Trial",
        12 => "Enterprise",
        14 | 15 => "Teams",
        16 => "Pro",
        17 | 18 => "Max",
        19 => "Free",
        _ => return None,
    })
}

/// Devin's cached GetUserStatus answer (protobuf), as one account.
pub fn devin_status(payload: &[u8]) -> Option<Value> {
    let status = proto(payload);
    let plan_status = sub(&status, 13);
    let plan = sub(&plan_status, 1);
    let tier = text(&plan, 2).or_else(|| {
        devin_tier(int(&plan, 1))
            .or_else(|| devin_tier(int(&status, 10)))
            .map(str::to_owned)
    });
    let mut limits = Vec::new();
    if !plan_status.is_empty() {
        let quota_plan = int(&plan, 35) == Some(2);
        for (label, hidden, left, reset) in [("Day", 36, 14, 17), ("Week", 37, 15, 18)] {
            if int(&plan, hidden).unwrap_or(0) != 0 {
                continue;
            }
            let r = int(&plan_status, reset).unwrap_or(0);
            if r > 0 || quota_plan {
                // What's left, with a zero left off the wire.
                let left = int(&plan_status, left).unwrap_or(0).clamp(0, 100);
                limits.push(limit(label, (100 - left) as f64, (r > 0).then_some(r)));
            }
        }
        let plan_end = int(&sub(&plan_status, 3), 1).filter(|e| *e > 0);
        for (label, total, used) in [
            ("Prompt credits", 12, 6),
            ("Flow credits", 13, 5),
            ("Flex credits", 14, 7),
        ] {
            let total = int(&plan, total).unwrap_or(0);
            if total > 0 {
                let used = int(&plan_status, used).unwrap_or(0).max(0);
                limits.push(limit(label, used as f64 / total as f64 * 100.0, plan_end));
            }
        }
    }
    (tier.is_some() || !limits.is_empty()).then(|| account(tier, limits, None))
}

fn devin_account(base: &Path) -> Read {
    let mut best: Option<(i64, Value)> = None;
    for e in std::fs::read_dir(base)
        .map_err(|_| "Devin hasn't saved its quota yet: start Devin once")?
        .flatten()
    {
        let name = e.file_name();
        let name = name.to_string_lossy();
        if !(name.starts_with("user_status.") && name.ends_with(".bin")) {
            continue;
        }
        let Some(cache) = read_json(&e.path()) else {
            continue;
        };
        let Some(at) = epoch(&cache["fetched_at_secs"]) else {
            continue;
        };
        if best.as_ref().is_some_and(|b| b.0 >= at) {
            continue;
        }
        if let Some(v) = cache["payload"]
            .as_str()
            .and_then(b64_decode)
            .and_then(|p| devin_status(&p))
        {
            best = Some((at, v));
        }
    }
    let (at, v) = best.ok_or("Devin hasn't saved its quota yet: start Devin once")?;
    Ok((v, at as u64 * 1000))
}

// ---- OpenCode: OpenCode Go's usage endpoint -----------------------------------

const OPENCODE_USAGE: &str = "https://opencode.ai/zen/go/v1/usage";

/// The key opencode saved for its own Go or Zen provider, never another's.
pub fn opencode_key(auth: &Value) -> Option<String> {
    ["opencode-go", "opencode"].iter().find_map(|p| {
        let e = &auth[*p];
        e["key"]
            .as_str()
            .or_else(|| e.as_str())
            .map(str::trim)
            .filter(|k| !k.is_empty() && !k.starts_with(['!', '$']))
            .map(str::to_owned)
    })
}

/// OpenCode Go's windows, as `usage.<window>` or `<window>Usage`.
pub fn opencode_limits(v: &Value, now_s: i64) -> Vec<Value> {
    let usage = if v["usage"].is_object() {
        &v["usage"]
    } else {
        v
    };
    let mut out = Vec::new();
    for (name, label) in [
        ("rolling", "5-hour"),
        ("weekly", "Week"),
        ("monthly", "Month"),
    ] {
        let w = if usage[name].is_object() {
            &usage[name]
        } else {
            &v[format!("{name}Usage").as_str()]
        };
        let Some(mut p) = num(&w["percent"]).or_else(|| num(&w["usagePercent"])) else {
            continue;
        };
        if w["status"].as_str() == Some("rate-limited") {
            p = 100.0;
        }
        let reset = w["resetsAt"].as_str().and_then(parse_iso).or_else(|| {
            num(&w["resetInSec"])
                .filter(|s| *s > 0.0)
                .map(|s| now_s + s as i64)
        });
        out.push(limit(label, p, reset));
    }
    out
}

fn opencode_account(base: &Path) -> Read {
    let auth = read_json(&base.join("auth.json")).ok_or("no OpenCode key saved here")?;
    let key = opencode_key(&auth).ok_or("no OpenCode Zen or Go key saved here")?;
    let v = match ask(
        OPENCODE_USAGE,
        &key,
        &["User-Agent: wixzel-agent-usage"],
        None,
    ) {
        Ok(v) => v,
        Err(Ask::Refused(403)) => {
            return Err("this OpenCode key has no Go plan, so it has no limits".into());
        }
        Err(e) => return Err(e.why("OpenCode")),
    };
    let limits = opencode_limits(&v, (now_ms() / 1000) as i64);
    if limits.is_empty() {
        return Err("no limits in OpenCode's answer".into());
    }
    Ok((account(Some("Go".into()), limits, None), now_ms()))
}

// ---- Ori: OpenRouter's documented key endpoint ----------------------------------

const OPENROUTER_KEY: &str = "https://openrouter.ai/api/v1/key";

fn find_or_key(v: &Value, depth: u32) -> Option<String> {
    match v {
        Value::String(s) if s.starts_with("sk-or-") && plain_token(s) => Some(s.clone()),
        Value::Object(m) if depth > 0 => m.values().find_map(|x| find_or_key(x, depth - 1)),
        Value::Array(a) if depth > 0 => a.iter().find_map(|x| find_or_key(x, depth - 1)),
        _ => None,
    }
}

/// `GET /api/v1/key`'s answer: the key's own spending cap, the free models'
/// daily requests, and what's left under the cap.
pub fn openrouter_key_info(v: &Value) -> Option<Value> {
    let d = v.get("data")?;
    let mut limits = Vec::new();
    let mut balance = None;
    if let Some(cap) = num(&d["limit"]).filter(|c| *c > 0.0) {
        let left = num(&d["limit_remaining"]).unwrap_or(cap);
        let label = match d["limit_reset"].as_str().filter(|r| !r.is_empty()) {
            Some(r) => format!("Key limit, {r}"),
            None => "Key limit".to_owned(),
        };
        limits.push(limit(&label, (cap - left) / cap * 100.0, None));
        balance = Some(json!({ "left": format!("${left:.2}"), "of": format!("${cap:.2}") }));
    }
    let free = &d["free_model_daily_requests"];
    if let (Some(used), Some(cap)) = (num(&free["used"]), num(&free["limit"]))
        && cap > 0.0
    {
        limits.push(limit("Free models, day", used / cap * 100.0, None));
    }
    let plan = (d["is_free_tier"].as_bool() == Some(true)).then(|| "Free".to_owned());
    Some(account(plan, limits, balance))
}

fn ori_account(base: &Path) -> Read {
    let dir = base.join("auth/plaintext");
    let key = std::fs::read_dir(&dir)
        .map_err(|_| "no Ori sign-in in its folder (protected storage isn't read)")?
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .find_map(|e| {
            if let Some(v) = read_json(&e.path()) {
                return find_or_key(&v, 4);
            }
            let t = std::fs::read_to_string(e.path()).ok()?;
            let t = t.trim();
            (t.starts_with("sk-or-") && plain_token(t)).then(|| t.to_owned())
        })
        .ok_or("Ori's sign-in isn't an OpenRouter key we can read")?;
    let v = ask(OPENROUTER_KEY, &key, &[], None).map_err(|e| e.why("Ori"))?;
    let a = openrouter_key_info(&v).ok_or("an answer we can't read")?;
    Ok((a, now_ms()))
}

// ---- Amp: the balance its `amp usage` prints ----------------------------------

const AMP_BALANCE: &str = "https://ampcode.com/api/internal?userDisplayBalanceInfo";

fn money(s: &str) -> Option<f64> {
    s.trim()
        .trim_start_matches('$')
        .replace(',', "")
        .parse::<f64>()
        .ok()
        .filter(|n| n.is_finite())
}

fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            for c in chars.by_ref() {
                if c.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// The text `amp usage` prints (the API's `displayText`), as one account:
/// "Amp Free: $8/$10 remaining …", "<Tier>: agent usage $18.57 of $20
/// remaining …", "Individual credits: $11 remaining".
pub fn amp_display(text: &str) -> Option<Value> {
    let mut plan: Option<String> = None;
    let mut limits = Vec::new();
    let mut balance = None;
    for raw in text.lines() {
        let line = strip_ansi(raw).replace("**", "");
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("Individual credits:") {
            if let Some(a) = rest
                .split_whitespace()
                .next()
                .filter(|w| money(w).is_some())
            {
                balance = Some(json!({ "left": a, "of": null }));
            }
            continue;
        }
        let Some((name, rest)) = line.split_once(':') else {
            continue;
        };
        let (name, rest) = (name.trim(), rest.trim());
        let pair = if let Some(r) = rest.strip_prefix("agent usage ") {
            let w: Vec<&str> = r.split_whitespace().take(3).collect();
            match w.as_slice() {
                [a, "of", b] => money(a).zip(money(b)),
                _ => None,
            }
        } else if name.starts_with("Amp") && rest.starts_with('$') {
            rest.split_whitespace()
                .next()
                .and_then(|t| t.split_once('/'))
                .and_then(|(a, b)| money(a).zip(money(b)))
        } else {
            continue;
        };
        let Some((left, of)) = pair else { continue };
        plan.get_or_insert_with(|| name.to_owned());
        if of > 0.0 {
            limits.push(limit(name, (of - left) / of * 100.0, None));
        }
    }
    (plan.is_some() || balance.is_some()).then(|| account(plan, limits, balance))
}

fn amp_account(base: &Path) -> Read {
    let secrets = read_json(&base.join("secrets.json")).ok_or("not signed in to Amp here")?;
    let token = secrets
        .as_object()
        .and_then(|m| {
            m.iter()
                .find(|(k, v)| k.starts_with("apiKey@https://ampcode.com") && v.is_string())
        })
        .and_then(|(_, v)| v.as_str())
        .ok_or("not signed in to Amp here")?;
    let v = ask(
        AMP_BALANCE,
        token,
        &[],
        Some(r#"{"method":"userDisplayBalanceInfo","params":{}}"#),
    )
    .map_err(|e| e.why("Amp"))?;
    if v["ok"].as_bool() != Some(true) {
        return Err(if v["error"]["code"].as_str() == Some("auth-required") {
            "Amp refused the saved sign-in: sign in again in Amp".to_owned()
        } else {
            "Amp didn't give its balance".to_owned()
        });
    }
    let a = v["result"]["displayText"]
        .as_str()
        .and_then(amp_display)
        .ok_or("Amp's balance is in a form we can't read")?;
    Ok((a, now_ms()))
}

// ---- sessions and tokens, for every agent ---------------------------------------

const DAY_MS: u64 = 24 * 3600 * 1000;

/// Why an agent's limits can't be read (the plan's M3 list).
fn why_not(agent: &str) -> &'static str {
    match agent {
        "copilot" => {
            "GitHub's quota needs Copilot's sign-in, which it keeps in the keyring or in an undocumented form"
        }
        "kiro" => "Kiro keeps its sign-in in a database, behind an endpoint that isn't documented",
        "qwen" => "Qwen Code's plan quotas are only on Alibaba's web console",
        "crush" | "pi" => "it runs on your own model keys, which have no plan limits",
        _ => "there's no known source for them yet",
    }
}

/// Tokens in one pi session log since `since_s` (its documented format:
/// assistant messages', `usage` entries' and summaries' `usage`), and
/// whether anything happened in it since then.
pub fn pi_log_tokens(text: &str, since_s: i64) -> (bool, u64) {
    let (mut active, mut tokens) = (false, 0u64);
    for v in text
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
    {
        if !v["timestamp"]
            .as_str()
            .and_then(parse_iso)
            .is_some_and(|t| t >= since_s)
        {
            continue;
        }
        let usage = match v["type"].as_str() {
            Some("message") if v["message"]["role"].as_str() == Some("assistant") => {
                &v["message"]["usage"]
            }
            Some("message") => {
                active = true;
                continue;
            }
            Some("usage" | "compaction" | "branch_summary") => &v["usage"],
            _ => continue,
        };
        active = true;
        let total = usage["totalTokens"].as_u64().unwrap_or_else(|| {
            ["input", "output", "cacheRead", "cacheWrite"]
                .iter()
                .filter_map(|k| usage[*k].as_u64())
                .sum()
        });
        tokens = tokens.saturating_add(total);
    }
    (active, tokens)
}

/// pi's sessions and tokens since `since_ms`, from `<agent dir>/sessions`.
fn pi_activity(agent_dir: &Path, since_ms: u64) -> (u64, u64) {
    let (mut sessions, mut tokens) = (0, 0u64);
    let since = UNIX_EPOCH + std::time::Duration::from_millis(since_ms);
    let Ok(dirs) = std::fs::read_dir(agent_dir.join("sessions")) else {
        return (0, 0);
    };
    for d in dirs
        .flatten()
        .filter(|d| d.file_type().is_ok_and(|t| t.is_dir()))
    {
        for f in std::fs::read_dir(d.path()).into_iter().flatten().flatten() {
            let p = f.path();
            let recent = f
                .metadata()
                .and_then(|m| m.modified())
                .is_ok_and(|m| m >= since);
            if !recent || p.extension().and_then(|x| x.to_str()) != Some("jsonl") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&p) else {
                continue;
            };
            let (active, t) = pi_log_tokens(&text, (since_ms / 1000) as i64);
            if active {
                sessions += 1;
            }
            tokens = tokens.saturating_add(t);
        }
    }
    (sessions, tokens)
}

/// "18.2k".
pub fn short_count(n: u64) -> String {
    match n {
        n if n < 1000 => n.to_string(),
        n if n < 1_000_000 => format!("{:.1}k", n as f64 / 1e3),
        n => format!("{:.1}M", n as f64 / 1e6),
    }
}

/// The last day's sessions (Wixzel's own session records, kept from one
/// check to the next, since a finished one is cleared once seen) and, where
/// the agent writes them down, its tokens.
fn activity(home: &Path, e: &Entry, old: Option<&Value>, live: &[Value], now: u64) -> Value {
    let since = now.saturating_sub(DAY_MS);
    let mine: Vec<&Value> = live
        .iter()
        .filter(|s| s["agent"].as_str() == Some(e.id.as_str()))
        .collect();
    let mut seen: Vec<Value> = old
        .and_then(|o| o["activity"]["seen"].as_array().cloned())
        .unwrap_or_default();
    for s in &mine {
        let (Some(name), Some(started)) = (s["name"].as_str(), s["started"].as_u64()) else {
            continue;
        };
        if !seen
            .iter()
            .any(|x| x["name"].as_str() == Some(name) && x["started"].as_u64() == Some(started))
        {
            seen.push(json!({ "name": name, "started": started }));
        }
    }
    seen.retain(|x| {
        x["started"].as_u64().is_some_and(|t| t >= since)
            || mine.iter().any(|s| s["name"] == x["name"])
    });
    let mut sessions = seen.len() as u64;
    let mut tokens = Value::Null;
    if e.id == "pi" {
        let mut names: Vec<Option<String>> = vec![None];
        names.extend(crate::accounts::list(home, &e.id).into_iter().map(Some));
        let (mut s, mut t) = (0, 0u64);
        for n in names {
            let (a, b) = pi_activity(&account_base(home, &e.id, ".pi/agent", n.as_deref()), since);
            s += a;
            t = t.saturating_add(b);
        }
        sessions = sessions.max(s);
        tokens = t.into();
    }
    json!({ "since": since, "sessions": sessions, "tokens": tokens, "seen": seen })
}

/// "Last 24 hours: 2 sessions, 18.2k tokens."
fn activity_text(a: &Value) -> String {
    let s = a["sessions"].as_u64().unwrap_or(0);
    let mut t = format!(
        "Last 24 hours: {s} session{}",
        if s == 1 { "" } else { "s" }
    );
    if let Some(n) = a["tokens"].as_u64() {
        t.push_str(&format!(", {} tokens", short_count(n)));
    }
    t.push('.');
    t
}

/// The card's line for an agent without limits: "Last 24 hours: 2
/// sessions · 18.2k tokens".
pub fn counted_text(a: &Value) -> String {
    let s = a["sessions"].as_u64().unwrap_or(0);
    let mut t = format!(
        "Last 24 hours: {s} session{}",
        if s == 1 { "" } else { "s" }
    );
    if let Some(n) = a["tokens"].as_u64() {
        t.push_str(&format!(" · {} tokens", short_count(n)));
    }
    t
}

// ---- records ------------------------------------------------------------------

struct Source {
    /// The agent's own folder, home-relative, that an account replaces.
    dir: &'static str,
    documented: bool,
    read: fn(&Path) -> Read,
    /// Asks a server (so: kept to MIN_GAP_MS).
    network: bool,
}

fn source(agent: &str) -> Option<Source> {
    // (folder, reader, asks a server). None of these sources is documented
    // by its vendor; the plan's M3 section says where each comes from.
    let (dir, read, network): (&'static str, fn(&Path) -> Read, bool) = match agent {
        "codex" => (".codex", codex_account, false),
        "claude" => (".claude", claude_account, true),
        "grok" => (".grok", grok_account, true),
        "kimi" => (".kimi-code", kimi_account, true),
        "cursor" => (".config/cursor", cursor_account, true),
        // Its accounts replace the whole home (GEMINI_CLI_HOME).
        "gemini" => ("", gemini_account, true),
        "antigravity" => (".gemini/antigravity-cli", agy_account, true),
        "devin" => (".cache/devin/cli", devin_account, false),
        "opencode" => (".local/share/opencode", opencode_account, true),
        "ori" => (".ori", ori_account, true),
        "amp" => (".local/share/amp", amp_account, true),
        _ => return None,
    };
    Some(Source {
        dir,
        documented: false,
        read,
        network,
    })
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
fn refresh(home: &Path, e: &Entry, force: bool, live: &[Value]) -> Value {
    let now = now_ms();
    let old = load(home, &e.id);
    let in_use = crate::accounts::active(home, &e.id);
    let auto = auto_on(home).contains(&e.id);
    let act = activity(home, e, old.as_ref(), live, now);
    let Some(src) = source(&e.id) else {
        // Sessions and tokens only.
        return json!({
            "agent": e.id, "title": e.title, "fetched_at": now, "stale": false,
            "documented": false, "auto_switch": auto, "accounts": [],
            "note": format!("Limits can't be read: {}. {}", why_not(&e.id), activity_text(&act)),
            // What Settings shows in the card's place (the approved
            // preview): the counts as its line, why as the note under it.
            "counted": counted_text(&act),
            "why": format!("{}, so this is what Wixzel counted on this device.", why_not(&e.id)),
            "activity": act,
        });
    };
    let fresh = old
        .as_ref()
        .and_then(|o| o["checked_at"].as_u64())
        .is_some_and(|t| now.saturating_sub(t) < if force { MIN_GAP_MS } else { FRESH_MS });
    if fresh && src.network {
        let mut o = old.clone().unwrap_or(Value::Null);
        o["auto_switch"] = auto.into();
        o["activity"] = act;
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
    // Nothing to show for limits: the note says why, with the last day's
    // sessions and tokens.
    let mut note = notes.first().cloned().unwrap_or_default();
    if accounts.is_empty() {
        let why = if note.is_empty() {
            "Limits can't be read here".to_owned()
        } else {
            format!("Limits can't be read: {note}")
        };
        note = format!("{why}. {}", activity_text(&act));
    }
    json!({
        "agent": e.id, "title": e.title, "fetched_at": oldest, "checked_at": now,
        "stale": stale, "documented": src.documented, "auto_switch": auto,
        "accounts": accounts, "note": note, "activity": act,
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
    let live = crate::session::sessions();
    let mut out = Vec::new();
    for e in cat.iter().filter(|e| installed(e, at).is_some()) {
        let mut r = refresh(home, e, force, &live);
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

    // Samples below come from each agent's open-source code or docs, or
    // from Omarchy's collectors and their tests (github.com/basecamp/omarchy,
    // branch quattro, bin/omarchy-agent-usage-* and test/shell.d), as noted.

    #[test]
    fn base64_jwts_and_curl_config_text() {
        assert_eq!(
            b64_decode("aGVsbG8gd29ybGQhPw==").unwrap(),
            b"hello world!?"
        );
        assert!(b64_decode("not base64!").is_none());
        // {"sub":"user_1","exp":1795878000}, URL-safe and unpadded.
        let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJ1c2VyXzEiLCJleHAiOjE3OTU4NzgwMDB9.c2ln";
        assert_eq!(jwt_exp(jwt), Some(1_795_878_000));
        assert_eq!(jwt_exp("opaque-token"), None);
        assert_eq!(cfg_quote("a\"b\\c\nd"), "a\\\"b\\\\c\\nd");
        assert!(plain_token("ya29.a0AfH6SM-x_y"));
        assert!(!plain_token("x\"\nurl = \"https://evil.example"));
        assert!(!plain_token(""));
    }

    #[test]
    fn grok_credits_and_the_monthly_quota() {
        // Shaped as Omarchy's Grok test serves xAI's answer: protobuf JSON
        // under `config`, a zero percentage left out, money as {"val": n}.
        let weekly = json!({"config": {"currentPeriod": {"type": "USAGE_PERIOD_TYPE_WEEKLY",
            "end": "2026-12-07T00:00:00Z"}, "billingPeriodEnd": "2026-12-07T00:00:00Z",
            "creditUsagePercent": 42.0}});
        let l = grok_limits(&weekly, None).unwrap();
        assert_eq!(l[0]["label"], "Week");
        assert_eq!(l[0]["percent"], 42.0);
        assert_eq!(
            l[0]["resets_at"],
            parse_iso("2026-12-07T00:00:00Z").unwrap()
        );
        let fresh = json!({"config": {"currentPeriod": {"type": "USAGE_PERIOD_TYPE_WEEKLY",
            "end": "2026-12-07T00:00:00Z"}}});
        assert_eq!(grok_limits(&fresh, None).unwrap()[0]["percent"], 0.0);
        let unified = json!({"config": {"currentPeriod": {"type": "USAGE_PERIOD_TYPE_WEEKLY",
            "end": "2026-12-07T00:00:00Z"}, "isUnifiedBillingUser": true}});
        let monthly = json!({"config": {"isUnifiedBillingUser": true,
            "billingPeriodEnd": "2026-12-20T00:00:00Z",
            "monthlyLimit": {"val": 1000}, "used": {"val": 900}}});
        let l = grok_limits(&unified, Some(&monthly)).unwrap();
        assert_eq!(l.len(), 1);
        assert_eq!(
            (l[0]["label"].as_str(), l[0]["percent"].as_f64()),
            (Some("Month"), Some(90.0))
        );
        assert!(grok_limits(&json!({}), None).is_none());
    }

    #[test]
    fn kimi_usage_in_both_shapes() {
        let now = 1_795_000_000;
        // kimi-cli's /usage (src/kimi_cli/ui/shell/usage.py): a `usage`
        // summary and `limits` with a window, used or remaining, text
        // numbers, and nanosecond reset times.
        let v = json!({
            "usage": {"limit": 100, "used": 30, "reset_at": "2025-12-23T05:24:18.443553353Z"},
            "limits": [
                {"window": {"duration": 300, "timeUnit": "TIME_UNIT_MINUTE"},
                 "detail": {"limit": "100", "remaining": "75", "reset_in": 3600}},
                {"name": "Monthly", "limit": 0, "used": 5}
            ]
        });
        let l = kimi_limits(&v, now);
        assert_eq!(l.len(), 2);
        assert_eq!(l[0]["label"], "Week");
        assert_eq!(l[0]["percent"], 30.0);
        assert_eq!(
            l[0]["resets_at"],
            parse_iso("2025-12-23T05:24:18Z").unwrap()
        );
        assert_eq!(l[1]["label"], "5-hour");
        assert_eq!(l[1]["percent"], 25.0);
        assert_eq!(l[1]["resets_at"], now + 3600);
        // Kimi Code 2.x, as Omarchy's collector reads it: `usages` by window.
        let v = json!({"usages": {
            "limit_5h": {"used_ratio": 0.5, "reset_at": "1795003600"},
            "limit_7d": {"used_ratio": "0.25", "resetAt": "2026-12-01T00:00:00Z"}}});
        let l = kimi_limits(&v, now);
        assert_eq!(
            (l[0]["label"].as_str(), l[0]["percent"].as_f64()),
            (Some("5-hour"), Some(50.0))
        );
        assert_eq!(l[0]["resets_at"], 1_795_003_600);
        assert_eq!(l[1]["label"], "Week");
    }

    #[test]
    fn cursor_meters_are_its_own_percentages() {
        // Field names from Omarchy's Cursor collector (GetCurrentPeriodUsage,
        // GetPlanInfo); 64-bit numbers arrive as text.
        let period = json!({
            "billingCycleEnd": "1795878000000",
            "planUsage": {"totalPercentUsed": 64, "autoPercentUsed": 40, "apiPercentUsed": 90},
            "spendLimitUsage": {"individualLimit": 2000, "individualUsed": 500}
        });
        let l = cursor_limits(&period, &json!({"planName": "Pro"}));
        assert_eq!(l.len(), 4);
        assert_eq!(
            l[0],
            json!({"label": "Included", "percent": 64.0, "resets_at": 1_795_878_000})
        );
        assert_eq!(l[3]["label"], "On-demand $5.00 of $20.00");
        assert_eq!(l[3]["percent"], 25.0);
        let weekly = json!({"includedUsagePeriod": "INCLUDED_USAGE_PERIOD_WEEKLY",
                            "includedUsageResetsAt": "1795000000"});
        assert_eq!(
            cursor_limits(&period, &weekly)[0]["resets_at"],
            1_795_000_000
        );
    }

    #[test]
    fn google_code_assist_plan_and_quota() {
        // retrieveUserQuota's answer from gemini-cli's own test
        // (packages/core/src/code_assist/server.test.ts).
        let q = json!({"buckets": [{"modelId": "gemini-2.5-pro", "tokenType": "REQUESTS",
            "remainingFraction": 0.75, "resetTime": "2025-10-22T16:01:15Z"}]});
        let l = gemini_limits(&q);
        assert_eq!(
            l[0],
            json!({"label": "gemini-2.5-pro", "percent": 25.0,
                   "resets_at": parse_iso("2025-10-22T16:01:15Z").unwrap()})
        );
        // loadCodeAssist, shaped as Omarchy's Antigravity test answers it
        // (fields from gemini-cli's LoadCodeAssistResponse).
        let load = json!({"paidTier": {"id": "g1-ultra-tier", "name": "Google AI Ultra"},
                          "currentTier": {"id": "standard-tier", "name": "Standard"},
                          "cloudaicompanionProject": "aicode-consumers"});
        assert_eq!(code_assist_plan(&load).as_deref(), Some("Google AI Ultra"));
        assert_eq!(
            code_assist_project(&load).as_deref(),
            Some("aicode-consumers")
        );
        assert_eq!(
            code_assist_project(&json!({"cloudaicompanionProject": {"id": "p-1"}})).as_deref(),
            Some("p-1")
        );
        // Gemini CLI's oauth_creds.json (google-auth-library's Credentials)
        // and agy's saved token (Go's oauth2.Token under `token`).
        let (t, e) =
            google_token(&json!({"access_token": "ya29.a", "expiry_date": 1_795_878_000_000u64}))
                .unwrap();
        assert_eq!((t.as_str(), e), ("ya29.a", Some(1_795_878_000)));
        let (_, e) = google_token(&json!({"token": {"access_token": "ya29.b",
            "expiry": "2026-11-28T15:00:00.123456789+00:00"}}))
        .unwrap();
        assert_eq!(e, Some(1_795_878_000));
    }

    #[test]
    fn antigravity_summary_and_its_fallback() {
        // From Omarchy's Antigravity test (test/shell.d/agent-usage-agy-test.sh).
        let pro = json!({"groups": [{"displayName": "Gemini Models", "buckets": [
            {"window": "5h", "remainingFraction": 0.75, "resetTime": "2026-11-28T15:00:00Z"}]}]});
        assert_eq!(
            agy_limits(&pro),
            vec![json!({"label": "5-hour", "percent": 25.0, "resets_at": 1_795_878_000})]
        );
        let ultra = json!({"groups": [{"displayName": "Claude and GPT models", "buckets": [
            {"bucketId": "3p-5h", "window": "5h", "remainingFraction": 1.0},
            {"bucketId": "3p-weekly", "window": "weekly", "remainingFraction": 0.9}]}]});
        let l = agy_limits(&ultra);
        assert_eq!(l.len(), 1);
        assert_eq!(l[0]["label"], "Claude/GPT Week");
        let q = json!({"buckets": [
            {"modelId": "gemini-3-flash", "remainingFraction": 1.0, "resetTime": "2026-11-28T15:00:00Z"},
            {"modelId": "claude-x", "remainingFraction": 0.1}]});
        assert_eq!(
            agy_model_limit(&q).unwrap(),
            json!({"label": "5-hour", "percent": 0.0, "resets_at": null})
        );
    }

    fn pb_varint(mut v: u64, out: &mut Vec<u8>) {
        loop {
            let b = (v & 0x7f) as u8;
            v >>= 7;
            if v == 0 {
                out.push(b);
                return;
            }
            out.push(b | 0x80);
        }
    }

    fn pb_int(n: u64, v: u64) -> Vec<u8> {
        let mut o = Vec::new();
        pb_varint(n << 3, &mut o);
        pb_varint(v, &mut o);
        o
    }

    fn pb_msg(n: u64, body: &[u8]) -> Vec<u8> {
        let mut o = Vec::new();
        pb_varint((n << 3) | 2, &mut o);
        pb_varint(body.len() as u64, &mut o);
        o.extend_from_slice(body);
        o
    }

    #[test]
    fn devin_status_cache() {
        // Field numbers as Omarchy's Devin collector reads GetUserStatus:
        // status 13 = plan status; in it 1 = plan, 14/15 = daily/weekly
        // percent left, 17/18 = their resets, 6 = prompt credits used,
        // 3.1 = plan end; in the plan 2 = name, 12 = prompt credits.
        let plan = [pb_msg(2, b"Devin Pro"), pb_int(12, 500)].concat();
        let status = [
            pb_msg(1, &plan),
            pb_int(14, 75),
            pb_int(17, 1_795_878_000),
            pb_int(18, 1_796_000_000),
            pb_int(6, 125),
            pb_msg(3, &pb_int(1, 1_797_000_000)),
        ]
        .concat();
        let v = devin_status(&pb_msg(13, &status)).unwrap();
        assert_eq!(v["plan"], "Devin Pro");
        assert_eq!(
            v["limits"][0],
            json!({"label": "Day", "percent": 25.0, "resets_at": 1_795_878_000})
        );
        // Nothing left is a zero, left off the wire.
        assert_eq!(v["limits"][1]["percent"], 100.0);
        assert_eq!(
            v["limits"][2],
            json!({"label": "Prompt credits", "percent": 25.0, "resets_at": 1_797_000_000})
        );
        assert!(devin_status(b"").is_none());
        // Truncated input stops reading rather than panicking.
        assert!(devin_status(&[0x6a, 0xff]).is_none());
    }

    #[test]
    fn opencode_go_windows_and_its_key() {
        // opencode's auth.json entry ({type, key}), and the two answer
        // shapes Omarchy's OpenCode collector reads.
        let auth = json!({"anthropic": {"type": "oauth"}, "opencode-go": {"type": "api", "key": "sk-oc"},
                          "opencode-local": {"type": "api", "key": "elsewhere"}});
        assert_eq!(opencode_key(&auth).as_deref(), Some("sk-oc"));
        assert_eq!(opencode_key(&json!({"opencode": "!cmd"})), None);
        let now = 1_795_000_000;
        let v = json!({"usage": {
            "rolling": {"percent": 12, "resetsAt": "2026-11-28T15:00:00Z"},
            "weekly": {"percent": 30, "status": "rate-limited"}}});
        let l = opencode_limits(&v, now);
        assert_eq!(
            l[0],
            json!({"label": "5-hour", "percent": 12.0, "resets_at": 1_795_878_000})
        );
        assert_eq!(l[1]["percent"], 100.0);
        let v = json!({"monthlyUsage": {"usagePercent": 5, "resetInSec": 60}});
        assert_eq!(opencode_limits(&v, now)[0]["resets_at"], now + 60);
    }

    #[test]
    fn openrouter_key_for_ori() {
        // Values from OpenRouter's documented GET /api/v1/key example.
        let v = json!({"data": {"label": "sk-or-v1-abc", "limit": 500, "limit_reset": "weekly",
            "limit_remaining": 406.54, "usage": 420.01, "is_free_tier": false,
            "free_model_daily_requests": {"used": 1004, "limit": 1000, "remaining": 0}}});
        let a = openrouter_key_info(&v).unwrap();
        assert_eq!(a["plan"], Value::Null);
        assert_eq!(a["limits"][0]["label"], "Key limit, weekly");
        assert!((a["limits"][0]["percent"].as_f64().unwrap() - 18.692).abs() < 0.01);
        assert_eq!(a["limits"][1]["percent"], 100.0);
        assert_eq!(a["balance"], json!({"left": "$406.54", "of": "$500.00"}));
        let saved = json!({"provider": {"openrouter": {"key": "sk-or-v1-0123"}}});
        assert_eq!(find_or_key(&saved, 4).as_deref(), Some("sk-or-v1-0123"));
    }

    #[test]
    fn amp_balance_text() {
        // Verbatim from CodexBar's Amp tests (Tests/CodexBarTests/
        // AmpUsageFetcherTests.swift and AmpUsageParserTests.swift).
        let free = "\u{1B}[2mSigned in as ampcode@3kh0.net (echo)\u{1B}[0m\n\
            Amp Free: $4.71/$10 remaining (replenishes +$0.42/hour) - https://ampcode.com/settings#amp-free\n\
            Individual credits: $25.64 remaining (set up automatic top-up to avoid running out) - https://ampcode.com/settings";
        let a = amp_display(free).unwrap();
        assert_eq!(a["plan"], "Amp Free");
        assert!((a["limits"][0]["percent"].as_f64().unwrap() - 52.9).abs() < 0.01);
        assert_eq!(a["balance"], json!({"left": "$25.64", "of": null}));
        let tier = "Signed in as user@example.com\n\
            Amp Megawatt Tier: agent usage $18.57 of $20 remaining (93%), orb usage 732.8h of 750h a1.small orb hours remaining (98%) - resets upon renewal in 2 days";
        let a = amp_display(tier).unwrap();
        assert_eq!(a["plan"], "Amp Megawatt Tier");
        assert!((a["limits"][0]["percent"].as_f64().unwrap() - 7.15).abs() < 0.001);
        let bold = "**Amp Example Tier:** agent usage $900 of $1,000 remaining - resets upon renewal in 1 month";
        assert_eq!(amp_display(bold).unwrap()["limits"][0]["percent"], 10.0);
        let empty = "Amp Megawatt Tier: agent usage $0 of $0 remaining - resets upon renewal in 27 days\n\
            Individual credits: $12 remaining";
        let a = amp_display(empty).unwrap();
        assert_eq!(a["limits"], json!([]));
        assert_eq!(a["balance"]["left"], "$12");
        assert!(amp_display("Signed in as someone").is_none());
    }

    #[test]
    fn pi_tokens_from_its_session_log() {
        // Lines from pi's docs/session-format.md; the assistant message's
        // `usage` follows the doc's usage-entry example.
        let log = [
            r#"{"type":"session","version":3,"id":"uuid","timestamp":"2024-12-03T14:00:00.000Z","cwd":"/path/to/project"}"#,
            r#"{"type":"message","id":"a1b2c3d4","parentId":"prev1234","timestamp":"2024-12-03T14:00:01.000Z","message":{"role":"user","content":"Hello","timestamp":1733234401000}}"#,
            r#"{"type":"message","id":"b2c3d4e5","parentId":"a1b2c3d4","timestamp":"2024-12-03T14:00:02.000Z","message":{"role":"assistant","content":[{"type":"text","text":"Hi!"}],"api":"anthropic-messages","provider":"anthropic","model":"claude-sonnet-4-5","usage":{"input":100,"output":50,"cacheRead":0,"cacheWrite":0,"totalTokens":150},"stopReason":"stop","timestamp":1733234402000}}"#,
            r#"{"type":"usage","id":"f6g7h8i9","parentId":"e5f6g7h8","timestamp":"2024-12-03T14:08:00.000Z","kind":"cache_warm","provider":"anthropic","model":"claude-sonnet-4-5","usage":{"input":0,"output":0,"cacheRead":50000,"cacheWrite":0,"totalTokens":50000,"cost":{"input":0,"output":0,"cacheRead":0.015,"cacheWrite":0,"total":0.015}}}"#,
            r#"{"type":"compaction","id":"f6g7h8i9","parentId":"e5f6g7h8","timestamp":"2024-12-03T14:10:00.000Z","summary":"User discussed X, Y, Z...","firstKeptEntryId":"c3d4e5f6","tokensBefore":50000}"#,
        ]
        .join("\n");
        let start = parse_iso("2024-12-03T14:00:00Z").unwrap();
        assert_eq!(pi_log_tokens(&log, start), (true, 50_150));
        assert_eq!(pi_log_tokens(&log, start + 300), (true, 50_000));
        assert_eq!(pi_log_tokens(&log, start + 3600), (false, 0));
        assert_eq!(short_count(950), "950");
        assert_eq!(short_count(18_240), "18.2k");
        assert_eq!(short_count(2_500_000), "2.5M");
        let a = json!({"sessions": 1, "tokens": 18_240});
        assert_eq!(activity_text(&a), "Last 24 hours: 1 session, 18.2k tokens.");
        assert_eq!(counted_text(&a), "Last 24 hours: 1 session · 18.2k tokens");
        assert_eq!(
            counted_text(&json!({"sessions": 2})),
            "Last 24 hours: 2 sessions"
        );
        assert_eq!(
            activity_text(&json!({"sessions": 2, "tokens": null})),
            "Last 24 hours: 2 sessions."
        );
    }
}
