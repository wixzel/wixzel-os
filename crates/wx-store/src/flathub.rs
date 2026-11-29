//! Flathub's public API (https://flathub.org/api/v2), read with serde_json:
//! the listings (popular, recently updated, a category, search), an app's
//! AppStream data and its summary (sizes and permissions).
//! docs/milestones/m4-store.md has which call feeds which part of the window.

use serde_json::Value;

pub const API: &str = "https://flathub.org/api/v2";

/// How many apps a section of Discover shows.
pub const SECTION: usize = 6;
/// How many apps a category or a search shows.
pub const PAGE: usize = 48;

/// An app in a list: what a card needs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Listing {
    pub id: String,
    pub name: String,
    pub summary: String,
    /// Its icon's URL on Flathub's media server ("" for none).
    pub icon: String,
    pub verified: bool,
}

/// An app's page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Details {
    pub id: String,
    pub name: String,
    pub developer: String,
    pub summary: String,
    /// The description, as paragraphs of plain text (list items start "• ").
    pub about: Vec<String>,
    /// Screenshot URLs, about 624 px wide where Flathub has that size.
    pub screenshots: Vec<String>,
    pub version: String,
    /// When the newest release came out (seconds since 1970).
    pub released: Option<i64>,
    /// "GPL-3.0", or "Proprietary".
    pub license: String,
    pub icon: String,
}

/// An app's summary: its sizes and Flatpak permissions.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    pub download: u64,
    pub installed: u64,
    pub permissions: Value,
}

// ---------------------------------------------------------------- URLs

pub fn popular_url() -> String {
    format!("{API}/collection/popular?page=1&per_page={SECTION}")
}

pub fn updated_url() -> String {
    format!("{API}/collection/recently-updated?page=1&per_page={SECTION}")
}

/// A category's apps, most installed first. `name` is one of [`CATEGORIES`].
pub fn category_url(name: &str) -> String {
    format!("{API}/collection/category/{name}?page=1&per_page={PAGE}")
}

pub fn search_url() -> String {
    format!("{API}/search")
}

/// The body of a search request.
pub fn search_body(query: &str) -> String {
    serde_json::json!({ "query": query }).to_string()
}

/// `id` must have passed [`valid_id`].
pub fn appstream_url(id: &str) -> String {
    format!("{API}/appstream/{id}")
}

/// `id` must have passed [`valid_id`].
pub fn summary_url(id: &str) -> String {
    format!("{API}/summary/{id}")
}

/// `date` is YYYY-MM-DD.
pub fn app_of_the_day_url(date: &str) -> String {
    format!("{API}/app-picks/app-of-the-day/{date}")
}

/// The sidebar's categories (from the fourth row on), as Flathub names them.
pub const CATEGORIES: &[(&str, &str)] = &[
    ("Work", "office"),
    ("Create", "graphics"),
    ("Develop", "development"),
    ("Play", "game"),
    ("Internet", "network"),
    ("Music and video", "audiovideo"),
    ("Learn", "education"),
    ("Tools", "utility"),
];

/// A Flatpak app ID: reverse-DNS, at least three parts, letters, digits,
/// `_` and `-`, not starting with `-` (it's passed to flatpak as an
/// argument and put in URLs).
pub fn valid_id(id: &str) -> bool {
    let parts: Vec<&str> = id.split('.').collect();
    id.len() <= 255
        && parts.len() >= 3
        && parts.iter().all(|p| {
            !p.is_empty()
                && !p.starts_with('-')
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        })
        && !parts[0].chars().next().is_some_and(|c| c.is_ascii_digit())
}

/// Only media from Flathub's own server is fetched.
pub fn media_ok(url: &str) -> bool {
    url.starts_with("https://dl.flathub.org/")
}

// ---------------------------------------------------------------- parsing

fn s(v: &Value, k: &str) -> String {
    v[k].as_str().map(plain).unwrap_or_default()
}

/// A listing from a hit of a collection, a category or a search.
fn listing(h: &Value) -> Option<Listing> {
    let id = h["app_id"].as_str()?;
    if !valid_id(id) {
        return None;
    }
    // Only apps: not runtimes, add-ons or console tools without a window.
    if h["type"]
        .as_str()
        .is_some_and(|t| t != "desktop-application" && t != "desktop")
    {
        return None;
    }
    let icon = h["icon"]
        .as_str()
        .filter(|u| media_ok(u))
        .unwrap_or_default();
    Some(Listing {
        id: id.to_owned(),
        name: s(h, "name"),
        summary: s(h, "summary"),
        icon: icon.to_owned(),
        verified: h["verification_verified"].as_bool().unwrap_or(false),
    })
}

/// The apps in a `{"hits": [...]}` answer, in its order.
pub fn listings(json: &str) -> Vec<Listing> {
    let Ok(v) = serde_json::from_str::<Value>(json) else {
        return Vec::new();
    };
    v["hits"]
        .as_array()
        .map(|a| a.iter().filter_map(listing).collect())
        .unwrap_or_default()
}

/// The app ID in an app-of-the-day answer.
pub fn app_of_the_day(json: &str) -> Option<String> {
    let v: Value = serde_json::from_str(json).ok()?;
    let id = v["app_id"].as_str()?;
    valid_id(id).then(|| id.to_owned())
}

/// An app's AppStream data.
pub fn details(json: &str) -> Option<Details> {
    let v: Value = serde_json::from_str(json).ok()?;
    let id = v["id"].as_str()?;
    if !valid_id(id) {
        return None;
    }
    let screenshots = v["screenshots"]
        .as_array()
        .map(|a| a.iter().filter_map(screenshot).take(6).collect())
        .unwrap_or_default();
    let newest = v["releases"].as_array().and_then(|r| r.first());
    let version = newest.map(|r| s(r, "version")).unwrap_or_default();
    let released = newest.and_then(|r| {
        r["timestamp"]
            .as_i64()
            .or_else(|| r["timestamp"].as_str().and_then(|t| t.parse().ok()))
    });
    let icon = v["icon"]
        .as_str()
        .filter(|u| media_ok(u))
        .unwrap_or_default()
        .to_owned();
    Some(Details {
        id: id.to_owned(),
        name: s(&v, "name"),
        developer: s(&v, "developer_name"),
        summary: s(&v, "summary"),
        about: paragraphs(v["description"].as_str().unwrap_or_default()),
        screenshots,
        version,
        released,
        license: license(
            v["project_license"].as_str().unwrap_or_default(),
            v["is_free_license"].as_bool(),
        ),
        icon,
    })
}

/// A screenshot's URL: the size closest to 624 px wide.
fn screenshot(shot: &Value) -> Option<String> {
    let sizes = shot["sizes"].as_array()?;
    sizes
        .iter()
        .filter_map(|z| {
            let w: i64 = z["width"]
                .as_i64()
                .or_else(|| z["width"].as_str()?.parse().ok())?;
            let src = z["src"].as_str().filter(|u| media_ok(u))?;
            Some(((w - 624).abs(), src.to_owned()))
        })
        .min_by_key(|(d, _)| *d)
        .map(|(_, u)| u)
}

/// An app's summary.
pub fn summary(json: &str) -> Option<Summary> {
    let v: Value = serde_json::from_str(json).ok()?;
    Some(Summary {
        download: v["download_size"].as_u64().unwrap_or(0),
        installed: v["installed_size"].as_u64().unwrap_or(0),
        permissions: v["metadata"]["permissions"].clone(),
    })
}

/// "GPL-3.0", or "Proprietary" for a non-free or LicenseRef license.
pub fn license(spdx: &str, free: Option<bool>) -> String {
    if free == Some(false) || spdx.starts_with("LicenseRef-proprietary") {
        return "Proprietary".into();
    }
    let l = spdx.trim();
    if l.is_empty() || l.starts_with("LicenseRef") {
        "Unknown".into()
    } else {
        // "GPL-2.0+" and the like; long expressions are cut to their first.
        l.split([' ', '(', ')'])
            .find(|p| !p.is_empty() && *p != "AND" && *p != "OR")
            .unwrap_or(l)
            .to_owned()
    }
}

/// AppStream's description (a little HTML: p, ul, ol, li, em, code) as
/// plain paragraphs. List items start with "• ".
pub fn paragraphs(html: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut rest = html;
    let flush = |cur: &mut String, out: &mut Vec<String>| {
        let t = cur.split_whitespace().collect::<Vec<_>>().join(" ");
        if !t.is_empty() {
            out.push(plain(&t));
        }
        cur.clear();
    };
    while let Some(i) = rest.find('<') {
        cur.push_str(&rest[..i]);
        let Some(j) = rest[i..].find('>') else {
            rest = "";
            break;
        };
        let tag = rest[i + 1..i + j].trim().to_ascii_lowercase();
        rest = &rest[i + j + 1..];
        let name = tag.trim_start_matches('/');
        let name = name.split_whitespace().next().unwrap_or("");
        match name {
            "p" | "ul" | "ol" | "br" => flush(&mut cur, &mut out),
            "li" => {
                flush(&mut cur, &mut out);
                if !tag.starts_with('/') {
                    cur.push_str("• ");
                }
            }
            _ => {}
        }
    }
    cur.push_str(rest);
    flush(&mut cur, &mut out);
    out.retain(|p| p != "•");
    out.truncate(12);
    out
}

/// Text the window can draw. Its fonts are rasterised at build time for
/// ASCII, Latin-1 and a few marks (ui/store/app.slint `glyphs`), so other
/// punctuation becomes its plain form and other characters are dropped.
/// HTML entities are decoded first.
pub fn plain(s: &str) -> String {
    let s = s
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ");
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\u{2018}' | '\u{2019}' | '\u{201B}' | '\u{2032}' => out.push('\''),
            '\u{201C}' | '\u{201D}' | '\u{201F}' | '\u{2033}' => out.push('"'),
            '\u{2013}' | '\u{2014}' | '\u{2212}' => out.push('-'),
            '\u{2026}' => out.push_str("..."),
            '\u{00A0}' | '\u{2009}' | '\u{202F}' | '\u{2002}' | '\u{2003}' => out.push(' '),
            '\u{2022}' | '\u{00B7}' | '\u{2192}' | '\u{00D7}' => out.push(c),
            '\n' | '\t' => out.push(' '),
            c if c.is_ascii() && !c.is_ascii_control() => out.push(c),
            c if ('\u{00A1}'..='\u{00FF}').contains(&c) => out.push(c),
            _ => {}
        }
    }
    out.trim().to_owned()
}

/// "142 MB", "1.2 GB", "820 KB".
pub fn size(bytes: u64) -> String {
    const K: f64 = 1000.0;
    let b = bytes as f64;
    if b >= K * K * K {
        format!("{:.1} GB", b / (K * K * K))
    } else if b >= K * K {
        format!("{} MB", (b / (K * K)).round() as u64)
    } else if b >= K {
        format!("{} KB", (b / K).round() as u64)
    } else {
        format!("{bytes} B")
    }
}

/// "12 Nov 2026" for seconds since 1970 (UTC).
pub fn date(secs: i64) -> String {
    let (y, m, d) = civil(secs.div_euclid(86_400));
    const M: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    format!("{d} {} {y}", M[(m - 1) as usize])
}

/// "2026-11-29" for seconds since 1970 (UTC).
pub fn iso_day(secs: i64) -> String {
    let (y, m, d) = civil(secs.div_euclid(86_400));
    format!("{y:04}-{m:02}-{d:02}")
}

/// Year, month, day from days since 1970-01-01 (Howard Hinnant's algorithm).
fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_checked() {
        assert!(valid_id("org.videolan.VLC"));
        assert!(valid_id("com.github.tchx84.Flatseal"));
        assert!(valid_id("org.gnome.Calculator"));
        assert!(!valid_id("vlc"));
        assert!(!valid_id("org.videolan"));
        assert!(!valid_id("--user.evil.app"));
        assert!(!valid_id("org.-x.App"));
        assert!(!valid_id("org..App"));
        assert!(!valid_id("org.x.App/../../etc"));
        assert!(!valid_id("org.x.App?q=1"));
        assert!(!valid_id("1org.x.App"));
    }

    #[test]
    fn listings_keep_apps_in_order() {
        let j = r#"{"hits":[
            {"app_id":"org.mozilla.firefox","name":"Firefox","summary":"Fast, Private &amp; Safe",
             "icon":"https://dl.flathub.org/media/f.png","type":"desktop-application","verification_verified":true},
            {"app_id":"org.freedesktop.Platform","name":"Runtime","type":"runtime"},
            {"app_id":"bad id","name":"Bad"},
            {"app_id":"org.videolan.VLC","name":"VLC","summary":"Plays it","icon":"http://evil.example/x.png"}
        ],"totalHits":4}"#;
        let l = listings(j);
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].id, "org.mozilla.firefox");
        assert_eq!(l[0].summary, "Fast, Private & Safe");
        assert!(l[0].verified);
        assert_eq!(l[0].icon, "https://dl.flathub.org/media/f.png");
        assert_eq!(l[1].id, "org.videolan.VLC");
        assert!(!l[1].verified);
        // Media only from Flathub's server.
        assert_eq!(l[1].icon, "");
        assert!(listings("not json").is_empty());
        assert!(listings("{}").is_empty());
    }

    #[test]
    fn details_read_appstream() {
        let j = r#"{"id":"org.videolan.VLC","name":"VLC","developer_name":"VideoLAN et al.",
            "summary":"VLC media player",
            "description":"<p>VLC plays\n      most files.</p><ul><li>DVDs</li><li>Streams</li></ul>",
            "project_license":"GPL-2.0+","is_free_license":true,
            "icon":"https://dl.flathub.org/media/vlc.png",
            "releases":[{"version":"3.0.24","timestamp":"1789603200"},{"version":"3.0.23"}],
            "screenshots":[{"sizes":[
                {"width":"1000","src":"https://dl.flathub.org/a_orig.png"},
                {"width":"624","src":"https://dl.flathub.org/a_624.png"},
                {"width":"224","src":"https://dl.flathub.org/a_224.png"}]},
              {"sizes":[{"width":"752","src":"https://dl.flathub.org/b_752.png"}]}]}"#;
        let d = details(j).unwrap();
        assert_eq!(d.name, "VLC");
        assert_eq!(d.developer, "VideoLAN et al.");
        assert_eq!(d.version, "3.0.24");
        assert_eq!(d.released, Some(1_789_603_200));
        assert_eq!(d.license, "GPL-2.0+");
        assert_eq!(
            d.about,
            vec!["VLC plays most files.", "• DVDs", "• Streams"]
        );
        assert_eq!(
            d.screenshots,
            vec![
                "https://dl.flathub.org/a_624.png",
                "https://dl.flathub.org/b_752.png"
            ]
        );
        assert!(details(r#"{"id":"nope"}"#).is_none());
    }

    #[test]
    fn licenses_in_plain_words() {
        assert_eq!(
            license("LicenseRef-proprietary=https://x", Some(false)),
            "Proprietary"
        );
        assert_eq!(license("MIT", Some(false)), "Proprietary");
        assert_eq!(license("GPL-3.0-or-later", Some(true)), "GPL-3.0-or-later");
        assert_eq!(license("(MIT OR Apache-2.0) AND BSD-3-Clause", None), "MIT");
        assert_eq!(license("", None), "Unknown");
    }

    #[test]
    fn summary_has_sizes_and_permissions() {
        let j = r#"{"download_size":58064423,"installed_size":149803520,
            "metadata":{"permissions":{"shared":["network"]}}}"#;
        let s = summary(j).unwrap();
        assert_eq!(size(s.installed), "150 MB");
        assert_eq!(size(s.download), "58 MB");
        assert_eq!(s.permissions["shared"][0], "network");
    }

    #[test]
    fn sizes_and_dates() {
        assert_eq!(size(512), "512 B");
        assert_eq!(size(820_000), "820 KB");
        assert_eq!(size(1_234_000_000), "1.2 GB");
        assert_eq!(date(1_789_603_200), "17 Sep 2026");
        assert_eq!(date(0), "1 Jan 1970");
        assert_eq!(iso_day(1_796_083_200), "2026-12-01");
        assert_eq!(iso_day(951_782_400), "2000-02-29");
    }

    #[test]
    fn text_is_drawable() {
        assert_eq!(plain("It’s “fast” – really…"), "It's \"fast\" - really...");
        assert_eq!(plain("Café crème"), "Café crème");
        assert_eq!(plain("音楽 Music"), "Music");
        assert_eq!(plain("a\nb"), "a b");
    }

    #[test]
    fn app_of_the_day_is_an_id() {
        assert_eq!(
            app_of_the_day(r#"{"day":"2026-11-29","app_id":"org.gnome.Manuals"}"#).as_deref(),
            Some("org.gnome.Manuals")
        );
        assert_eq!(app_of_the_day(r#"{"app_id":"-x"}"#), None);
    }

    #[test]
    fn urls() {
        assert_eq!(
            category_url("office"),
            "https://flathub.org/api/v2/collection/category/office?page=1&per_page=48"
        );
        assert_eq!(search_body("a \"b\""), r#"{"query":"a \"b\""}"#);
        assert_eq!(CATEGORIES.len(), 8);
    }
}
