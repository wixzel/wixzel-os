//! What the Permissions, Default apps and Updates pages read and write
//! (docs/milestones/m4-settings.md), apart from the window. Pure: the window
//! runs `wx permissions … --json`, reads the .desktop files and
//! mimeapps.list, and hands the text here.

use serde_json::Value;

use crate::agents::{Agent, day_month, local_day, shown_folder, title_of};

// ---------------------------------------------------------------- permissions

/// One permission, from `wx permissions --json` (capd's `permissions.list`,
/// docs/milestones/m3-permissions.md) or `wx permissions expired --json`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Perm {
    /// grant, net, call, context, ask or project.
    pub kind: String,
    pub agent: String,
    pub target: String,
    /// The project an answer is for, or None for everywhere.
    pub place: Option<String>,
    /// When it was last used.
    pub when: Option<u64>,
}

impl Perm {
    /// What `wx permissions revoke` (or `restore`) takes for it, after the
    /// verb: KIND AGENT TARGET [--project DIR]. A trusted project changes
    /// with `wx untrust PROJECT [--agent NAME]` instead.
    pub fn change_args(&self, verb: &str) -> Vec<String> {
        if self.kind == "project" {
            let mut a = vec!["untrust".to_owned(), self.target.clone()];
            if self.agent != "*" {
                a.extend(["--agent".to_owned(), self.agent.clone()]);
            }
            return a;
        }
        let mut a = vec![
            "permissions".to_owned(),
            verb.to_owned(),
            self.kind.clone(),
            self.agent.clone(),
            self.target.clone(),
        ];
        if let Some(p) = &self.place {
            a.extend(["--project".to_owned(), p.clone()]);
        }
        a
    }
}

fn perms(json: &str, when: &str) -> Vec<Perm> {
    let v: Value = serde_json::from_str(json.trim()).unwrap_or(Value::Null);
    v["permissions"]
        .as_array()
        .into_iter()
        .flatten()
        // Only what an agent may do: a remembered "Don't allow" isn't a
        // permission to turn off, and removing it would only ask again.
        .filter(|p| p["allowed"] != false)
        .filter_map(|p| {
            let s = |k: &str| p[k].as_str().filter(|s| !s.is_empty()).map(str::to_owned);
            Some(Perm {
                kind: s("kind")?,
                agent: s("agent")?,
                target: s("target")?,
                place: s("where").filter(|_| p["kind"] != "project"),
                when: p[when].as_u64(),
            })
        })
        .collect()
}

/// `wx permissions --json`: what each agent may do now.
pub fn parse_permissions(json: &str) -> Vec<Perm> {
    perms(json, "last_used")
}

/// `wx permissions expired --json`: answers that lapsed unused, with when
/// they were last used.
pub fn parse_lapsed(json: &str) -> Vec<Perm> {
    perms(json, "last_used")
}

/// Which icon a row has: 0 folder, 1 site, 2 capability, 3 context.
pub fn perm_icon(p: &Perm) -> i32 {
    match p.kind.as_str() {
        "project" => 0,
        "net" => 1,
        "context" => 3,
        _ if p.target.starts_with("context:") => 3,
        _ => 2,
    }
}

/// The folder, site, capability or context category, as a row's title.
pub fn perm_title(p: &Perm, home: &str) -> String {
    if p.kind == "project" {
        return shown_folder(&p.target, home);
    }
    let category = p
        .target
        .strip_prefix("context:")
        .filter(|_| p.kind == "grant")
        .or_else(|| (p.kind == "context").then_some(p.target.as_str()));
    match category {
        Some(c) => {
            let mut s: String = c.chars().take(1).flat_map(char::to_uppercase).collect();
            s.push_str(&c.chars().skip(1).collect::<String>());
            s
        }
        // A tool for one folder (ADR-0028): "fs.list_directory in documents".
        None if p.kind == "tool" => p.target.replace('@', " in "),
        None => p.target.clone(),
    }
}

/// What it lets the agent do: "Open and change", "Reach the internet".
pub fn perm_what(p: &Perm) -> &'static str {
    match perm_icon(p) {
        0 => "Open and change",
        1 => "Reach the internet",
        3 => "Read what Wixzel knows",
        _ if p.kind == "grant" => "Allowed in your settings",
        _ => "Use without asking",
    }
}

/// "used now", "used 2 minutes ago", "used yesterday", "used 2 Oct";
/// "not used yet" when it never was.
pub fn used_words(now: i64, at: Option<u64>, offset: i64) -> String {
    let Some(at) = at else {
        return "not used yet".into();
    };
    let at = at as i64;
    let secs = (now - at).max(0);
    let plural = |n: i64, one: &str| {
        if n == 1 {
            format!("used 1 {one} ago")
        } else {
            format!("used {n} {one}s ago")
        }
    };
    let today = local_day(now, offset);
    if secs < 60 {
        "used now".into()
    } else if secs < 3600 {
        plural(secs / 60, "minute")
    } else if local_day(at, offset) == today {
        plural(secs / 3600, "hour")
    } else if local_day(at + 86_400, offset) == today {
        "used yesterday".into()
    } else {
        format!("used {}", day_month(at, offset))
    }
}

/// One row: what it is, what it allows and when it was used, and which
/// permission (an index into the list the page keeps).
#[derive(Debug, Clone, PartialEq)]
pub struct PermRow {
    pub index: usize,
    pub icon: i32,
    pub title: String,
    pub subtitle: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PermGroup {
    pub title: String,
    pub note: String,
    pub rows: Vec<PermRow>,
}

/// The row's subtitle: "Reach the internet · in ~/code/app · used yesterday".
fn subtitle(p: &Perm, now: i64, offset: i64, home: &str) -> String {
    let mut s = perm_what(p).to_owned();
    if let Some(place) = &p.place {
        s.push_str(" · in ");
        s.push_str(&shown_folder(place, home));
    }
    // A trusted folder has no record of use.
    if p.kind != "project" {
        s.push_str(" · ");
        s.push_str(&used_words(now, p.when, offset));
    }
    s
}

fn agent_name(agents: &[Agent], id: &str) -> String {
    if id == "*" {
        "Every agent".into()
    } else {
        title_of(agents, id).to_owned()
    }
}

/// "By agent": a group for each agent, its folders, sites and capabilities.
/// "By folder or site": a group for each, the agents that may use it.
pub fn perm_groups(
    list: &[Perm],
    by_resource: bool,
    agents: &[Agent],
    now: i64,
    offset: i64,
    home: &str,
) -> Vec<PermGroup> {
    let mut groups: Vec<PermGroup> = Vec::new();
    for (index, p) in list.iter().enumerate() {
        let (key, title) = if by_resource {
            (perm_title(p, home), agent_name(agents, &p.agent))
        } else {
            (agent_name(agents, &p.agent), perm_title(p, home))
        };
        let row = PermRow {
            index,
            icon: perm_icon(p),
            title,
            subtitle: subtitle(p, now, offset, home),
        };
        match groups.iter_mut().find(|g| g.title == key) {
            Some(g) => g.rows.push(row),
            None => groups.push(PermGroup {
                title: key,
                note: String::new(),
                rows: vec![row],
            }),
        }
    }
    for g in &mut groups {
        g.note = format!("{} allowed", g.rows.len());
    }
    groups
}

/// "Not used for 30 days": answers that lapsed, with "Turn back on".
pub fn lapsed_rows(list: &[Perm], agents: &[Agent], offset: i64, home: &str) -> Vec<PermRow> {
    list.iter()
        .enumerate()
        .map(|(index, p)| {
            let mut subtitle = format!("{} · {}", agent_name(agents, &p.agent), perm_what(p));
            if let Some(at) = p.when {
                subtitle.push_str(&format!(" · last used {}", day_month(at as i64, offset)));
            }
            PermRow {
                index,
                icon: perm_icon(p),
                title: perm_title(p, home),
                subtitle,
            }
        })
        .collect()
}

// ---------------------------------------------------------------- default apps

// Shared with the `settings` provider (ADR-0020).
pub use wx_settings_core::default_apps::{
    APP_KINDS, AppKind, handles, types_to_set, with_defaults,
};

// ---------------------------------------------------------------- updates

/// When the image was built: its os-release `BUILD_ID` (the image builds
/// write the date, image/rpi5/build.sh), else the os-release file's own
/// time (written when the image was made), as "Built 28 Nov 2026".
pub fn built_line(os_release: &str, file_time: Option<i64>, offset: i64) -> Option<String> {
    let id = os_release.lines().find_map(|l| {
        let v = l.strip_prefix("BUILD_ID=")?;
        Some(v.trim().trim_matches('"').to_owned())
    });
    let from_id = id.and_then(|id| {
        let d = id.get(..10)?;
        let b = d.as_bytes();
        let shaped = b.len() == 10
            && b[4] == b'-'
            && b[7] == b'-'
            && d.chars()
                .enumerate()
                .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit());
        if !shaped {
            return None;
        }
        let (y, m, day): (i64, i64, i64) = (
            d[..4].parse().ok()?,
            d[5..7].parse().ok()?,
            d[8..].parse().ok()?,
        );
        if !(1..=12).contains(&m) || !(1..=31).contains(&day) {
            return None;
        }
        Some((y, m, day))
    });
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let (y, m, d) = match from_id {
        Some(v) => v,
        None => {
            let day = local_day(file_time?, offset);
            (
                day[..4].parse().ok()?,
                day[5..7].parse().ok()?,
                day[8..10].parse().ok()?,
            )
        }
    };
    Some(format!("Built {d} {} {y}", MONTHS[(m - 1) as usize]))
}

// ---------------------------------------------------------------- updates

/// What the Updates page is doing itself, between reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UpdateStep {
    #[default]
    Idle,
    Checking,
    /// Installing, or getting the kept build ready to go back to.
    Preparing,
}

/// What failed, for the problem card's title.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateFailed {
    Check,
    Install,
}

/// What the top card's button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UpdateAction {
    #[default]
    None,
    Check,
    Install,
    Restart,
}

/// The top card and the Go back row, as the approved wording
/// (docs/milestones/m4-rpi5.md, "Settings › Updates"; Aqeel approved it 2026-11-30).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct UpdateView {
    /// 0 up to date, 1 busy, 2 ready to install, 3 waiting for a restart,
    /// 4 a problem, 5 this system has no updates here (the version only).
    pub tone: i32,
    pub title: String,
    pub subtitle: String,
    pub button: String,
    pub action: UpdateAction,
    /// "Return to build 129", when a build is kept and nothing is staged.
    pub back: Option<String>,
}

fn build_of(v: &Value) -> Option<u64> {
    v.get("build").and_then(Value::as_u64)
}

/// "2026-11-30.0845" → "30 Nov".
fn short_date(built: &str) -> Option<String> {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let m: usize = built.get(5..7)?.parse().ok()?;
    let d: u32 = built.get(8..10)?.parse().ok()?;
    Some(format!("{d} {}", MONTHS.get(m.checked_sub(1)?)?))
}

fn ago(secs: i64) -> String {
    let n = |v: i64, one: &str, many: &str| {
        if v == 1 {
            format!("1 {one} ago")
        } else {
            format!("{v} {many} ago")
        }
    };
    match secs.max(0) {
        s if s < 60 => "just now".to_owned(),
        s if s < 3600 => n(s / 60, "minute", "minutes"),
        s if s < 86_400 => n(s / 3600, "hour", "hours"),
        s => n(s / 86_400, "day", "days"),
    }
}

/// A running check's or install's `progress` file (`FRACTION\tTEXT`, from
/// wx-sys): the share done (`None` while unknown) and what it's doing.
pub fn parse_progress(text: &str) -> Option<(Option<f32>, String)> {
    let (f, what) = text.lines().next()?.split_once('\t')?;
    let f: f32 = f.trim().parse().ok()?;
    let what = what.trim();
    if what.is_empty() {
        return None;
    }
    let share = (0.0..=1.0).contains(&f).then_some(f);
    Some((share, what.chars().take(120).collect()))
}

/// What Updates shows, from `wx update status --json`, what the page is
/// doing, what last failed (with its reason), and the time now.
pub fn update_view(
    status: &Value,
    step: UpdateStep,
    failed: Option<(UpdateFailed, &str)>,
    now: i64,
) -> UpdateView {
    if status["mode"] != "packages" {
        return UpdateView {
            tone: 5,
            ..UpdateView::default()
        };
    }
    let build = build_of(status).unwrap_or(0);
    let staged = build_of(&status["staged"]);
    let back = match (build_of(&status["previous"]), staged) {
        (Some(p), None) if step == UpdateStep::Idle => Some(format!("Return to build {p}")),
        _ => None,
    };
    let busy = |title: &str| UpdateView {
        tone: 1,
        title: title.to_owned(),
        ..UpdateView::default()
    };
    match step {
        UpdateStep::Checking => return busy("Checking for updates…"),
        UpdateStep::Preparing => return busy("Getting the update ready…"),
        UpdateStep::Idle => {}
    }
    let problem = |what: UpdateFailed, why: &str| UpdateView {
        tone: 4,
        title: match what {
            UpdateFailed::Check => "Couldn't check for updates",
            UpdateFailed::Install => "The update couldn't be installed",
        }
        .to_owned(),
        subtitle: why.to_owned(),
        button: "Try again".to_owned(),
        action: UpdateAction::Check,
        back: back.clone(),
    };
    if let Some((what, why)) = failed {
        return problem(what, why);
    }
    if let Some(s) = staged {
        let title = if s < build {
            format!("Build {s} comes back when you restart")
        } else {
            format!("Build {s} installs when you restart")
        };
        return UpdateView {
            tone: 3,
            title,
            subtitle: "It takes a few minutes. Your files and settings stay.".to_owned(),
            button: "Restart now".to_owned(),
            action: UpdateAction::Restart,
            back: None,
        };
    }
    if let Some(e) = status["last_error"].as_str() {
        return problem(UpdateFailed::Install, e);
    }
    let found = &status["found"];
    match (found["state"].as_str(), build_of(found)) {
        (Some("ready"), Some(b)) if b > build => {
            let mut sub: Vec<String> = Vec::new();
            if let Some(d) = found["built"].as_str().and_then(short_date) {
                sub.push(format!("Built {d}"));
            }
            if let Some(n) = found["notes"].as_str().filter(|n| !n.trim().is_empty()) {
                sub.push(n.trim().to_owned());
            }
            return UpdateView {
                tone: 2,
                title: format!("Build {b} is ready to install"),
                subtitle: sub.join(" · "),
                button: "Install".to_owned(),
                action: UpdateAction::Install,
                back,
            };
        }
        (Some("error"), _) => {
            return problem(
                UpdateFailed::Check,
                found["error"]
                    .as_str()
                    .unwrap_or("The download didn't work."),
            );
        }
        _ => {}
    }
    let checked = status["checked"]
        .as_i64()
        .map(|t| format!(" · checked {}", ago(now - t)))
        .unwrap_or_default();
    UpdateView {
        tone: 0,
        title: "Wixzel OS is up to date".to_owned(),
        subtitle: format!("Build {build}{checked}"),
        button: "Check now".to_owned(),
        action: UpdateAction::Check,
        back,
    }
}

/// What an update service printed when it failed (wx-sys's "wx-sys: …"
/// line), as a sentence for the problem card.
pub fn service_error(stderr: &str) -> String {
    let line = stderr
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let line = line.strip_prefix("wx-sys: ").unwrap_or(line);
    if line.is_empty() {
        return "Something went wrong. `wx update status` in Terminal says more.".to_owned();
    }
    let mut chars = line.chars().take(200);
    let mut out: String = chars
        .next()
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_default();
    out.extend(chars);
    if !out.ends_with('.') {
        out.push('.');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_reads_the_share_and_what_it_is_doing() {
        assert_eq!(
            parse_progress("0.42\tDownloading build 133 (63 of 150 MB)\n"),
            Some((Some(0.42), "Downloading build 133 (63 of 150 MB)".into()))
        );
        assert_eq!(
            parse_progress("-1\tPreparing the install…"),
            Some((None, "Preparing the install…".into()))
        );
        assert_eq!(parse_progress(""), None);
        assert_eq!(parse_progress("half\tx"), None);
        assert_eq!(parse_progress("0.5\t"), None);
    }

    const LIST: &str = r#"{"by":"agent","permissions":[
        {"kind":"grant","agent":"claude","target":"fs.read","where":null,"allowed":true,"source":"policy","last_used":1795000000,"expires":null},
        {"kind":"net","agent":"claude","target":"github.com","where":"/home/a/code/app","allowed":true,"source":"answer","last_used":1795080000,"expires":1797672000},
        {"kind":"net","agent":"claude","target":"evil.example","where":null,"allowed":false,"source":"answer","last_used":null,"expires":null},
        {"kind":"context","agent":"codex","target":"people","where":null,"allowed":true,"source":"answer","last_used":null},
        {"kind":"grant","agent":"codex","target":"context:projects","where":null,"allowed":true,"source":"policy","last_used":null},
        {"kind":"project","agent":"*","target":"/home/a/Documents","where":"/home/a/Documents","allowed":true,"source":"settings","last_used":null},
        {"kind":"net","agent":"","target":"x"}
    ]}"#;

    fn agents() -> Vec<Agent> {
        vec![Agent {
            id: "claude".into(),
            title: "Claude Code".into(),
            ..Agent::default()
        }]
    }

    #[test]
    fn reads_what_agents_may_do_and_leaves_out_refusals_and_junk() {
        let l = parse_permissions(LIST);
        assert_eq!(l.len(), 5);
        assert!(l.iter().all(|p| p.target != "evil.example"));
        assert_eq!(l[1].place.as_deref(), Some("/home/a/code/app"));
        // A project's "where" is itself, not a place.
        assert_eq!(l[4].place, None);
        assert_eq!(l[0].when, Some(1_795_000_000));
        assert!(parse_permissions("not json").is_empty());
        assert!(parse_permissions("").is_empty());
    }

    #[test]
    fn names_each_permission_in_words() {
        let l = parse_permissions(LIST);
        let home = "/home/a";
        let t: Vec<String> = l.iter().map(|p| perm_title(p, home)).collect();
        assert_eq!(
            t,
            ["fs.read", "github.com", "People", "Projects", "~/Documents"]
        );
        let i: Vec<i32> = l.iter().map(perm_icon).collect();
        assert_eq!(i, [2, 1, 3, 3, 0]);
        assert_eq!(perm_what(&l[1]), "Reach the internet");
        assert_eq!(perm_what(&l[4]), "Open and change");
        assert_eq!(perm_what(&l[0]), "Allowed in your settings");
    }

    #[test]
    fn says_when_it_was_used() {
        let now = 1_795_100_000; // 2026-11-19 14:53 UTC
        assert_eq!(used_words(now, None, 0), "not used yet");
        assert_eq!(used_words(now, Some(now as u64 - 5), 0), "used now");
        assert_eq!(
            used_words(now, Some(now as u64 - 60), 0),
            "used 1 minute ago"
        );
        assert_eq!(
            used_words(now, Some(now as u64 - 120), 0),
            "used 2 minutes ago"
        );
        assert_eq!(
            used_words(now, Some(now as u64 - 7200), 0),
            "used 2 hours ago"
        );
        assert_eq!(
            used_words(now, Some(now as u64 - 86_400), 0),
            "used yesterday"
        );
        assert_eq!(
            used_words(now, Some(now as u64 - 5 * 86_400), 0),
            "used 14 Nov"
        );
        // A time in the future (a clock change) is now.
        assert_eq!(used_words(now, Some(now as u64 + 50), 0), "used now");
    }

    #[test]
    fn groups_by_agent_and_by_resource() {
        let l = parse_permissions(LIST);
        let now = 1_795_100_000;
        let g = perm_groups(&l, false, &agents(), now, 0, "/home/a");
        let titles: Vec<&str> = g.iter().map(|g| g.title.as_str()).collect();
        assert_eq!(titles, ["Claude Code", "codex", "Every agent"]);
        assert_eq!(g[0].note, "2 allowed");
        assert_eq!(g[0].rows[1].title, "github.com");
        assert_eq!(
            g[0].rows[1].subtitle,
            "Reach the internet · in ~/code/app · used 5 hours ago"
        );
        assert_eq!(g[2].rows[0].subtitle, "Open and change");
        assert_eq!(g[2].rows[0].index, 4);

        let r = perm_groups(&l, true, &agents(), now, 0, "/home/a");
        assert_eq!(r[0].title, "fs.read");
        assert_eq!(r[0].rows[0].title, "Claude Code");
        assert!(
            r.iter()
                .any(|g| g.title == "~/Documents" && g.rows[0].title == "Every agent")
        );
    }

    #[test]
    fn revoke_and_restore_name_exactly_one_permission() {
        let l = parse_permissions(LIST);
        assert_eq!(
            l[1].change_args("revoke"),
            [
                "permissions",
                "revoke",
                "net",
                "claude",
                "github.com",
                "--project",
                "/home/a/code/app"
            ]
        );
        assert_eq!(
            l[0].change_args("revoke"),
            ["permissions", "revoke", "grant", "claude", "fs.read"]
        );
        // A folder trusted for every agent, and for one.
        assert_eq!(l[4].change_args("revoke"), ["untrust", "/home/a/Documents"]);
        let one = Perm {
            agent: "codex".into(),
            ..l[4].clone()
        };
        assert_eq!(
            one.change_args("revoke"),
            ["untrust", "/home/a/Documents", "--agent", "codex"]
        );
    }

    #[test]
    fn lapsed_answers_say_when_they_were_last_used() {
        let json = r#"{"permissions":[{"kind":"net","agent":"claude","target":"old.example","where":"","allowed":true,"last_used":1795100000,"expired":1797700000}]}"#;
        let l = parse_lapsed(json);
        assert_eq!(l[0].when, Some(1_795_100_000));
        let rows = lapsed_rows(&l, &agents(), 0, "/home/a");
        assert_eq!(rows[0].title, "old.example");
        assert_eq!(
            rows[0].subtitle,
            "Claude Code · Reach the internet · last used 19 Nov"
        );
        assert_eq!(
            l[0].change_args("restore"),
            ["permissions", "restore", "net", "claude", "old.example"]
        );
    }

    fn strings(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn offers_only_apps_that_handle_the_type() {
        let chromium = strings(&[
            "text/html",
            "x-scheme-handler/http",
            "x-scheme-handler/https",
            "image/png",
        ]);
        let files = strings(&["inode/directory"]);
        let [browser, editor, media, folders] = APP_KINDS;
        assert!(handles(&browser, &chromium));
        assert!(!handles(&editor, &chromium));
        assert!(!handles(&media, &chromium));
        assert!(handles(&folders, &files));
        assert!(!handles(&browser, &files));
        assert_eq!(
            types_to_set(&browser, &chromium),
            [
                "x-scheme-handler/http",
                "x-scheme-handler/https",
                "text/html"
            ]
        );
        let player = strings(&["audio/mpeg", "video/webm"]);
        assert_eq!(types_to_set(&media, &player), ["video/webm", "audio/mpeg"]);
    }

    #[test]
    fn sets_defaults_and_keeps_the_rest_of_mimeapps_list() {
        // A new file.
        assert_eq!(
            with_defaults("", &["inode/directory"], "org.wixzel.Files.desktop"),
            "[Default Applications]\ninode/directory=org.wixzel.Files.desktop;\n"
        );
        // An existing one: the type's line replaced in place, a missing one
        // added at the end of the group, other groups and comments kept.
        let text = "# mine\n[Added Associations]\ntext/html=firefox.desktop;\n\n[Default Applications]\ntext/html=firefox.desktop;\nimage/png=viewer.desktop;\n\n[Removed Associations]\ntext/plain=x.desktop;\n";
        let out = with_defaults(
            text,
            &["x-scheme-handler/https", "text/html"],
            "chromium-browser.desktop",
        );
        assert_eq!(
            out,
            "# mine\n[Added Associations]\ntext/html=firefox.desktop;\n\n[Default Applications]\ntext/html=chromium-browser.desktop;\nimage/png=viewer.desktop;\nx-scheme-handler/https=chromium-browser.desktop;\n\n[Removed Associations]\ntext/plain=x.desktop;\n"
        );
        // A type listed twice in the group ends up once.
        let twice = "[Default Applications]\ntext/plain=a.desktop;\ntext/plain = b.desktop;\n";
        assert_eq!(
            with_defaults(twice, &["text/plain"], "c.desktop"),
            "[Default Applications]\ntext/plain=c.desktop;\n"
        );
        // A group-less file gets the group after a blank line.
        assert_eq!(
            with_defaults("[Added Associations]\na/b=x;", &["a/b"], "y.desktop"),
            "[Added Associations]\na/b=x;\n\n[Default Applications]\na/b=y.desktop;\n"
        );
        // The group last in the file.
        assert_eq!(
            with_defaults("[Default Applications]\na/b=x;\n", &["c/d"], "y.desktop"),
            "[Default Applications]\na/b=x;\nc/d=y.desktop;\n"
        );
        // Setting it again changes nothing.
        let once = with_defaults(text, &["text/html"], "c.desktop");
        assert_eq!(with_defaults(&once, &["text/html"], "c.desktop"), once);
    }

    #[test]
    fn says_when_the_image_was_built() {
        let os = "NAME=\"Wixzel OS\"\nBUILD_ID=\"2026-11-28.1041\"\n";
        assert_eq!(
            built_line(os, None, 0).as_deref(),
            Some("Built 28 Nov 2026")
        );
        // No BUILD_ID: the file's time.
        assert_eq!(
            built_line("NAME=x\n", Some(1_795_100_000), 0).as_deref(),
            Some("Built 19 Nov 2026")
        );
        // A BUILD_ID that isn't a date falls back to the file's time.
        assert_eq!(
            built_line("BUILD_ID=abc123\n", Some(1_795_100_000), 0).as_deref(),
            Some("Built 19 Nov 2026")
        );
        assert_eq!(built_line("BUILD_ID=2026-13-01\n", None, 0), None);
        assert_eq!(built_line("", None, 0), None);
    }

    fn st(extra: serde_json::Value) -> serde_json::Value {
        let mut v = serde_json::json!({
            "mode": "packages", "target": "arm64-rpi5", "channel": "dev", "build": 131,
            "keys": 1, "installed": null, "staged": null, "previous": null,
            "last_error": null, "found": null, "checked": null,
        });
        for (k, x) in extra.as_object().unwrap() {
            v[k] = x.clone();
        }
        v
    }

    #[test]
    fn updates_up_to_date_says_when_it_last_checked() {
        let now = 1_800_000_000;
        let v = update_view(
            &st(
                serde_json::json!({ "checked": now - 600, "found": { "state": "up-to-date", "build": 131 } }),
            ),
            UpdateStep::Idle,
            None,
            now,
        );
        assert_eq!(v.tone, 0);
        assert_eq!(v.title, "Wixzel OS is up to date");
        assert_eq!(v.subtitle, "Build 131 · checked 10 minutes ago");
        assert_eq!(
            (v.button.as_str(), v.action),
            ("Check now", UpdateAction::Check)
        );
        assert_eq!(v.back, None);
        let never = update_view(&st(serde_json::json!({})), UpdateStep::Idle, None, now);
        assert_eq!(never.subtitle, "Build 131");
        assert_eq!(ago(30), "just now");
        assert_eq!(ago(3600), "1 hour ago");
        assert_eq!(ago(3 * 86_400), "3 days ago");
    }

    #[test]
    fn updates_a_newer_build_is_offered_an_older_one_is_not() {
        let found = serde_json::json!({ "state": "ready", "build": 132, "built": "2026-11-30.0845", "notes": "Settings › Updates" });
        let v = update_view(
            &st(serde_json::json!({ "found": found })),
            UpdateStep::Idle,
            None,
            0,
        );
        assert_eq!(v.tone, 2);
        assert_eq!(v.title, "Build 132 is ready to install");
        assert_eq!(v.subtitle, "Built 30 Nov · Settings › Updates");
        assert_eq!(
            (v.button.as_str(), v.action),
            ("Install", UpdateAction::Install)
        );
        // Already on it (the download is from before the restart).
        let v = update_view(
            &st(serde_json::json!({ "build": 132, "found": { "state": "ready", "build": 132 } })),
            UpdateStep::Idle,
            None,
            0,
        );
        assert_eq!(v.tone, 0);
    }

    #[test]
    fn updates_staged_waits_for_a_restart_and_hides_go_back() {
        let v = update_view(
            &st(serde_json::json!({ "staged": { "build": 132 }, "previous": { "build": 129 } })),
            UpdateStep::Idle,
            None,
            0,
        );
        assert_eq!(v.tone, 3);
        assert_eq!(v.title, "Build 132 installs when you restart");
        assert_eq!(
            v.subtitle,
            "It takes a few minutes. Your files and settings stay."
        );
        assert_eq!(
            (v.button.as_str(), v.action),
            ("Restart now", UpdateAction::Restart)
        );
        assert_eq!(v.back, None);
        let back = update_view(
            &st(serde_json::json!({ "staged": { "build": 129 } })),
            UpdateStep::Idle,
            None,
            0,
        );
        assert_eq!(back.title, "Build 129 comes back when you restart");
    }

    #[test]
    fn updates_go_back_is_offered_when_a_build_is_kept() {
        let v = update_view(
            &st(serde_json::json!({ "previous": { "build": 129 } })),
            UpdateStep::Idle,
            None,
            0,
        );
        assert_eq!(v.back.as_deref(), Some("Return to build 129"));
        let busy = update_view(
            &st(serde_json::json!({ "previous": { "build": 129 } })),
            UpdateStep::Preparing,
            None,
            0,
        );
        assert_eq!(
            (busy.tone, busy.title.as_str(), busy.back),
            (1, "Getting the update ready…", None)
        );
        let checking = update_view(&st(serde_json::json!({})), UpdateStep::Checking, None, 0);
        assert_eq!(
            (checking.title.as_str(), checking.action),
            ("Checking for updates…", UpdateAction::None)
        );
    }

    #[test]
    fn updates_problems_say_why_and_offer_try_again() {
        let v = update_view(
            &st(serde_json::json!({})),
            UpdateStep::Idle,
            Some((UpdateFailed::Install, "It isn't signed by Wixzel.")),
            0,
        );
        assert_eq!(v.tone, 4);
        assert_eq!(v.title, "The update couldn't be installed");
        assert_eq!(v.subtitle, "It isn't signed by Wixzel.");
        assert_eq!(
            (v.button.as_str(), v.action),
            ("Try again", UpdateAction::Check)
        );
        let v = update_view(
            &st(serde_json::json!({ "found": { "state": "error", "error": "network down" } })),
            UpdateStep::Idle,
            None,
            0,
        );
        assert_eq!(
            (v.title.as_str(), v.subtitle.as_str()),
            ("Couldn't check for updates", "network down")
        );
        let v = update_view(
            &st(serde_json::json!({ "last_error": "build 132 didn't install" })),
            UpdateStep::Idle,
            None,
            0,
        );
        assert_eq!(v.title, "The update couldn't be installed");
        assert_eq!(
            service_error("wx-sys: the bundle's signature isn't from a trusted key\n"),
            "The bundle's signature isn't from a trusted key."
        );
        assert!(service_error("").contains("wx update status"));
    }

    #[test]
    fn updates_other_systems_show_the_version_only() {
        for mode in ["bootc", "none"] {
            let v = update_view(
                &serde_json::json!({ "mode": mode }),
                UpdateStep::Idle,
                None,
                0,
            );
            assert_eq!((v.tone, v.action), (5, UpdateAction::None));
        }
        assert_eq!(
            update_view(&serde_json::Value::Null, UpdateStep::Idle, None, 0).tone,
            5
        );
    }
}
