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

/// A Default apps row: the types it sets, and the ones an app must handle
/// (any of them) to be offered.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AppKind {
    pub id: &'static str,
    pub offer_for: &'static [&'static str],
    pub sets: &'static [&'static str],
}

/// Web browser, Code editor, Music and video, Files. (Terminal has no type
/// to set: the shell opens foot.)
pub const APP_KINDS: [AppKind; 4] = [
    AppKind {
        id: "browser",
        offer_for: &["x-scheme-handler/https", "x-scheme-handler/http"],
        // What `xdg-settings set default-web-browser` sets.
        sets: &[
            "x-scheme-handler/http",
            "x-scheme-handler/https",
            "text/html",
            "application/xhtml+xml",
        ],
    },
    AppKind {
        id: "editor",
        offer_for: &["text/plain"],
        sets: &[
            "text/plain",
            "text/markdown",
            "text/rust",
            "text/x-python",
            "text/x-csrc",
            "application/x-shellscript",
            "application/json",
            "application/xml",
        ],
    },
    AppKind {
        id: "media",
        offer_for: &["video/mp4", "audio/mpeg", "video/webm", "audio/ogg"],
        sets: &[
            "video/mp4",
            "video/x-matroska",
            "video/webm",
            "video/quicktime",
            "audio/mpeg",
            "audio/ogg",
            "audio/flac",
            "audio/x-wav",
            "audio/mp4",
        ],
    },
    AppKind {
        id: "files",
        offer_for: &["inode/directory"],
        sets: &["inode/directory"],
    },
];

/// Whether an app that lists `mimes` handles this kind.
pub fn handles(kind: &AppKind, mimes: &[String]) -> bool {
    kind.offer_for.iter().any(|m| mimes.iter().any(|x| x == m))
}

/// The types this kind sets that the app says it opens. The browser is
/// always set for http and https, as xdg-settings does.
pub fn types_to_set(kind: &AppKind, mimes: &[String]) -> Vec<&'static str> {
    kind.sets
        .iter()
        .copied()
        .filter(|m| {
            mimes.iter().any(|x| x == m) || (kind.id == "browser" && m.starts_with("x-scheme"))
        })
        .collect()
}

/// mimeapps.list with `id` as the default for each of `types`: their lines
/// under `[Default Applications]` replaced (made, with the group, when
/// missing); every other line, comment and group kept as it was.
pub fn with_defaults(text: &str, types: &[&str], id: &str) -> String {
    const GROUP: &str = "[Default Applications]";
    let mut out: Vec<String> = Vec::new();
    let mut inside = false;
    let mut seen_group = false;
    let mut done: Vec<&str> = Vec::new();
    // Where the group's own lines end, to add the missing types there.
    let mut group_end: Option<usize> = None;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            if inside {
                group_end = Some(out.len());
            }
            inside = t == GROUP;
            if inside {
                seen_group = true;
                group_end = None;
            }
            out.push(line.to_owned());
            continue;
        }
        if inside
            && let Some((k, _)) = t.split_once('=')
            && let Some(m) = types.iter().find(|m| **m == k.trim())
        {
            if !done.contains(m) {
                out.push(format!("{m}={id};"));
                done.push(*m);
            }
            continue;
        }
        out.push(line.to_owned());
    }
    let missing: Vec<String> = types
        .iter()
        .filter(|m| !done.contains(*m))
        .map(|m| format!("{m}={id};"))
        .collect();
    if !seen_group {
        if out.last().is_some_and(|l| !l.trim().is_empty()) {
            out.push(String::new());
        }
        out.push(GROUP.to_owned());
        out.extend(missing);
    } else {
        // Before the blank lines that end the group, if any.
        let mut at = group_end.unwrap_or(out.len());
        while at > 0 && out[at - 1].trim().is_empty() {
            at -= 1;
        }
        for (i, l) in missing.into_iter().enumerate() {
            out.insert(at + i, l);
        }
    }
    let mut s = out.join("\n");
    s.push('\n');
    s
}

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

#[cfg(test)]
mod tests {
    use super::*;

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
}
