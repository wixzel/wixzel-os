//! The settings index: every row and section Settings shows, the page it's
//! on, and the words people search with. Settings' search field reads it,
//! and so can Home ("dark mode", "wifi"). A result opens its page and lights
//! the row whose title is `title` (an empty `lit` lights nothing).
//!
//! Matching is plain and forgiving: each word typed has to start a word of
//! the entry (its title, section, page or extra words), and words of four
//! letters or more may be one letter off ("blutooth", "volme"); eight or
//! more, two.

/// One searchable setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    /// The page's id, as `wx-settings <page>` takes it.
    pub page: &'static str,
    /// What the result says.
    pub title: &'static str,
    /// The section it's in ("" for none).
    pub section: &'static str,
    /// A short hint shown after where it is ("" for none).
    pub hint: &'static str,
    /// Other words people use for it.
    pub words: &'static str,
    /// The row's drawn icon in Settings (Icons' name, "mini-mic"), "page"
    /// for the page's own (the sidebar's), "" for none.
    pub art: &'static str,
    /// The row or section title to light on its page ("" for the page itself).
    pub lit: &'static str,
}

/// The pages in sidebar order, with their names.
pub const PAGES: &[(&str, &str)] = &[
    ("wifi", "Wi-Fi & network"),
    ("bluetooth", "Bluetooth"),
    ("display", "Display"),
    ("sound", "Sound"),
    ("appearance", "Appearance"),
    ("voice", "Voice"),
    ("agents", "Agents"),
    ("models", "AI Models"),
    ("permissions", "Permissions"),
    ("activity", "Activity"),
    ("context", "Context"),
    ("apps", "Default apps"),
    ("keyboard", "Keyboard"),
    ("updates", "Updates"),
    ("about", "About"),
];

const fn e(
    page: &'static str,
    title: &'static str,
    section: &'static str,
    hint: &'static str,
    words: &'static str,
    art: &'static str,
) -> Entry {
    Entry {
        page,
        title,
        section,
        hint,
        words,
        art,
        lit: title,
    }
}

/// A page itself: found by its name and words, opens it with nothing lit.
const fn p(page: &'static str, title: &'static str, words: &'static str) -> Entry {
    Entry {
        page,
        title,
        section: "",
        hint: "",
        words,
        art: "page",
        lit: "",
    }
}

/// A section: lights the section's card.
const fn s(page: &'static str, title: &'static str, words: &'static str) -> Entry {
    Entry {
        page,
        title,
        section: "",
        hint: "",
        words,
        art: "",
        lit: title,
    }
}

/// Everything, in sidebar order and then the order on each page.
pub const ENTRIES: &[Entry] = &[
    p("wifi", "Wi-Fi & network", "internet network"),
    e(
        "wifi",
        "Wi-Fi",
        "",
        "",
        "wireless wlan internet on off",
        "mini-wifi",
    ),
    s(
        "wifi",
        "Other networks",
        "join connect ssid hotspot network wireless",
    ),
    e(
        "wifi",
        "Join another network…",
        "Other networks",
        "",
        "hidden network ssid password",
        "",
    ),
    e(
        "wifi",
        "Ethernet",
        "Wired",
        "",
        "wired cable lan internet",
        "",
    ),
    p("bluetooth", "Bluetooth", "devices"),
    e(
        "bluetooth",
        "Bluetooth",
        "",
        "",
        "on off visible",
        "mini-bt",
    ),
    s(
        "bluetooth",
        "My devices",
        "headphones earbuds keyboard mouse speaker connect disconnect forget paired",
    ),
    s(
        "bluetooth",
        "Nearby",
        "pair add device pairing headphones keyboard mouse speaker",
    ),
    p("display", "Display", "screen monitor"),
    e(
        "display",
        "Resolution",
        "",
        "",
        "screen monitor pixels 4k 1080p",
        "",
    ),
    e(
        "display",
        "Size of everything",
        "",
        "",
        "scale scaling zoom bigger smaller dpi text",
        "",
    ),
    e("display", "Refresh rate", "", "", "hz hertz fps screen", ""),
    e(
        "display",
        "Brightness",
        "",
        "",
        "dim screen backlight",
        "mini-display",
    ),
    e(
        "display",
        "Night light",
        "",
        "",
        "warm blue light night shift evening",
        "mini-moon",
    ),
    p("sound", "Sound", "audio"),
    e(
        "sound",
        "Play sound through",
        "Output",
        "",
        "speakers headphones output device audio",
        "",
    ),
    e(
        "sound",
        "Volume",
        "Output",
        "",
        "loud quiet mute audio speakers",
        "mini-sound",
    ),
    e(
        "sound",
        "Microphone",
        "Input",
        "",
        "mic input recording audio",
        "",
    ),
    e(
        "sound",
        "Input level",
        "Input",
        "Speak to test",
        "mic microphone test",
        "mini-mic",
    ),
    e(
        "sound",
        "Input volume",
        "Input",
        "",
        "mic microphone gain",
        "",
    ),
    e(
        "sound",
        "Alert sounds",
        "",
        "",
        "notification beep sounds",
        "mini-bell",
    ),
    p("appearance", "Appearance", "look"),
    s("appearance", "Theme", "dark light mode colour color night"),
    s(
        "appearance",
        "Wallpaper",
        "background picture image photo desktop",
    ),
    e("appearance", "Text size", "", "", "font bigger smaller", ""),
    e(
        "appearance",
        "Reduce motion",
        "",
        "",
        "animations accessibility",
        "",
    ),
    p("voice", "Voice", "dictation speech talk"),
    e(
        "voice",
        "Start talking",
        "",
        "",
        "voice key shortcut push talk dictation hold",
        "mini-mic",
    ),
    e(
        "voice",
        "When a text box is focused",
        "",
        "",
        "dictation type do voice",
        "",
    ),
    e(
        "voice",
        "Clean up what I say",
        "",
        "",
        "punctuation fillers dictation voice tidy",
        "",
    ),
    e(
        "voice",
        "Microphone",
        "",
        "Uses the one chosen in Sound",
        "mic input voice",
        "",
    ),
    e("voice", "Wake word", "", "", "hey wixzel listen voice", ""),
    p("agents", "Agents", "assistant"),
    e(
        "agents",
        "Default agent",
        "",
        "",
        "claude codex gemini assistant agent",
        "",
    ),
    e(
        "agents",
        "Agents start in",
        "",
        "",
        "folder project directory",
        "",
    ),
    s("agents", "Limits", "usage quota tokens spend plan agents"),
    s(
        "agents",
        "Installed",
        "agents claude codex gemini install remove sign",
    ),
    s("agents", "Models for each job", "model ai"),
    e(
        "agents",
        "Ask bar",
        "Models for each job",
        "",
        "model ask",
        "",
    ),
    e(
        "agents",
        "Terminal help",
        "Models for each job",
        "",
        "model command error terminal",
        "",
    ),
    e(
        "agents",
        "When the cloud can't be reached",
        "Models for each job",
        "",
        "offline local model fallback internet",
        "",
    ),
    s("agents", "When an app crashes", "crash help report"),
    e(
        "agents",
        "Muted apps",
        "When an app crashes",
        "",
        "crash notifications mute",
        "",
    ),
    p("models", "AI Models", "model ai"),
    s(
        "models",
        "Cloud",
        "api key account openai anthropic claude gemini openrouter sign models",
    ),
    s(
        "models",
        "On this device",
        "local offline gguf models download",
    ),
    s(
        "models",
        "Get a model for this device",
        "download hugging face local models",
    ),
    e(
        "models",
        "Your own model",
        "Get a model for this device",
        "",
        "gguf file link model",
        "",
    ),
    p(
        "permissions",
        "Permissions",
        "access grants folders sites revoke allow privacy agents",
    ),
    s(
        "permissions",
        "Not used for 30 days",
        "expired old unused permissions",
    ),
    e(
        "permissions",
        "Admin session",
        "",
        "",
        "sudo root system admin",
        "",
    ),
    p(
        "activity",
        "Activity",
        "history log undo audit timeline agents",
    ),
    p(
        "context",
        "Context",
        "memory facts know delete privacy agents",
    ),
    s("context", "Who sees whose", "sharing context agents"),
    p("apps", "Default apps", "open with"),
    e(
        "apps",
        "Web browser",
        "",
        "",
        "default browser chromium links internet",
        "app-web",
    ),
    e(
        "apps",
        "Terminal",
        "",
        "",
        "default shell console",
        "app-terminal",
    ),
    e(
        "apps",
        "Code editor",
        "",
        "",
        "default editor text code",
        "",
    ),
    e(
        "apps",
        "Music and video",
        "",
        "",
        "default player media audio movies",
        "",
    ),
    e(
        "apps",
        "Files",
        "",
        "",
        "default file manager folders",
        "doc-folder",
    ),
    p(
        "keyboard",
        "Keyboard",
        "keys shortcuts hotkeys keybindings super",
    ),
    s(
        "keyboard",
        "Wixzel",
        "home ask talk voice lock terminal power",
    ),
    s(
        "keyboard",
        "Windows",
        "snap half maximise minimise full screen close move resize monitor",
    ),
    s(
        "keyboard",
        "Screenshots",
        "screenshot print screen capture text",
    ),
    p("updates", "Updates", "version upgrade software update"),
    e(
        "updates",
        "Install updates",
        "",
        "",
        "automatic restart tonight update",
        "",
    ),
    e(
        "updates",
        "Get updates early",
        "",
        "",
        "beta preview update",
        "",
    ),
    p("about", "About", "version system information wixzel"),
    e(
        "about",
        "Device",
        "",
        "",
        "model raspberry pi computer hardware",
        "",
    ),
    e("about", "Processor", "", "", "cpu chip", ""),
    e(
        "about",
        "Name on the network",
        "",
        "",
        "hostname computer name host",
        "",
    ),
    e("about", "Storage", "", "", "disk space free memory ram", ""),
    e(
        "about",
        "Licences and source code",
        "",
        "",
        "open source license licenses",
        "",
    ),
    e("about", "Made with Slint", "", "", "toolkit", ""),
];

/// The page's index in [`PAGES`] (the sidebar's order).
pub fn page_index(page: &str) -> Option<usize> {
    PAGES.iter().position(|(id, _)| *id == page)
}

/// The page's name, "Sound".
pub fn page_name(page: &str) -> &'static str {
    PAGES
        .iter()
        .find(|(id, _)| *id == page)
        .map_or("", |(_, n)| n)
}

impl Entry {
    /// Where it lives, as a result shows it: "Sound › Input · Speak to test".
    pub fn place(&self) -> String {
        if self.lit.is_empty() {
            return "Page".into();
        }
        let mut s = page_name(self.page).to_string();
        if !self.section.is_empty() {
            s.push_str(" › ");
            s.push_str(self.section);
        }
        if !self.hint.is_empty() {
            s.push_str(" · ");
            s.push_str(self.hint);
        }
        s
    }

    fn haystack(&self) -> Vec<String> {
        let text = [self.title, self.section, page_name(self.page), self.words].join(" ");
        words(&text)
    }
}

fn words(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| w.to_lowercase())
        .collect()
}

/// Levenshtein distance, stopping early past `max`.
fn distance(a: &str, b: &str, max: usize) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.len().abs_diff(b.len()) > max {
        return max + 1;
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut cur = vec![i + 1; b.len() + 1];
        for (j, cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            cur[j + 1] = (prev[j] + cost).min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        if cur.iter().min().copied().unwrap_or(0) > max {
            return max + 1;
        }
        prev = cur;
    }
    prev[b.len()]
}

/// How well one typed word matches one word of an entry: 3 exact, 2 the
/// start of it, 1 close enough, 0 not at all.
fn word_score(typed: &str, word: &str) -> u8 {
    if typed == word {
        return 3;
    }
    if word.starts_with(typed) {
        return 2;
    }
    let n = typed.chars().count();
    let max = if n >= 8 {
        2
    } else if n >= 4 {
        1
    } else {
        return 0;
    };
    // Against the whole word, or the start of a longer word typed partly.
    let start: String = word.chars().take(n).collect();
    if distance(typed, word, max) <= max
        || (word.chars().count() > n && distance(typed, &start, max) <= max)
    {
        1
    } else {
        0
    }
}

/// The entries that match `query`, best first within each page, pages in
/// sidebar order. Empty for an empty query.
pub fn search(query: &str) -> Vec<&'static Entry> {
    let typed = words(query);
    if typed.is_empty() {
        return Vec::new();
    }
    let mut hits: Vec<(usize, u32, usize, &'static Entry)> = Vec::new();
    for (i, entry) in ENTRIES.iter().enumerate() {
        let hay = entry.haystack();
        let title = words(entry.title);
        let mut score = 0u32;
        let mut all = true;
        for t in &typed {
            let best = hay.iter().map(|w| word_score(t, w)).max().unwrap_or(0);
            if best == 0 {
                all = false;
                break;
            }
            // Words of the title count double.
            let in_title = title.iter().map(|w| word_score(t, w)).max().unwrap_or(0);
            score += u32::from(best) + 2 * u32::from(in_title);
        }
        if all {
            hits.push((
                page_index(entry.page).unwrap_or(usize::MAX),
                score,
                i,
                entry,
            ));
        }
    }
    hits.sort_by_key(|h| (h.0, std::cmp::Reverse(h.1), h.2));
    hits.into_iter().map(|(_, _, _, e)| e).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles(q: &str) -> Vec<(&'static str, &'static str)> {
        search(q).into_iter().map(|e| (e.page, e.title)).collect()
    }

    #[test]
    fn every_entry_is_on_a_known_page() {
        for e in ENTRIES {
            assert!(page_index(e.page).is_some(), "{} is on no page", e.title);
        }
        assert_eq!(PAGES.len(), 15);
    }

    #[test]
    fn shortcuts_finds_the_keyboard_page() {
        assert!(titles("shortcuts").contains(&("keyboard", "Keyboard")));
        assert!(titles("snap").contains(&("keyboard", "Windows")));
    }

    /// Every key the Keyboard page lists is bound in desktop.lua, and the
    /// keys desktop.lua binds for R2.65 are on the page (m4-pi-issues R2.66).
    #[test]
    fn the_keyboard_page_lists_what_desktop_lua_binds() {
        let page = include_str!("../../../ui/settings/keyboard.slint");
        let lua = include_str!("../../../image/rootfs/usr/share/wixzel/hypr/desktop.lua");
        let pairs = [
            (r#"["Super", "Space"]"#, r#"mainMod .. " + SPACE""#),
            (r#"["Super", "D"]"#, r#"mainMod .. " + D""#),
            (r#"["Super", "A"]"#, r#"mainMod .. " + A""#),
            (r#"["Super", "Esc"]"#, r#"mainMod .. " + Escape""#),
            (r#"["Super", "L"]"#, r#"mainMod .. " + L""#),
            (r#"["Super", "Enter"]"#, r#"mainMod .. " + Return""#),
            (r#"["Super", "K"]"#, r#"mainMod .. " + K""#),
            (r#"["Alt", "Tab"]"#, r#""ALT + Tab""#),
            (r#"["Super", "←"]"#, r#"mainMod .. " + left""#),
            (r#"["Super", "→"]"#, r#"mainMod .. " + right""#),
            (r#"["Super", "↑"]"#, r#"mainMod .. " + up""#),
            (r#"["Super", "↓"]"#, r#"mainMod .. " + down""#),
            (r#"["Super", "H"]"#, r#"mainMod .. " + H""#),
            (r#"["Super", "F"]"#, r#"mainMod .. " + F""#),
            (r#"["Super", "W"]"#, r#"mainMod .. " + W""#),
            (
                r#"["Super", "Shift", "←"]"#,
                r#"mainMod .. " + SHIFT + left""#,
            ),
            (
                r#"["Super", "Shift", "→"]"#,
                r#"mainMod .. " + SHIFT + right""#,
            ),
            (r#"["Print"]"#, r#""Print""#),
            (r#"["Super", "Shift", "S"]"#, r#"mainMod .. " + SHIFT + S""#),
            (r#"["Super", "Shift", "T"]"#, r#"mainMod .. " + SHIFT + T""#),
        ];
        for (keys, bind) in pairs {
            assert!(page.contains(keys), "the Keyboard page doesn't list {keys}");
            assert!(
                lua.contains(bind),
                "desktop.lua doesn't bind {bind} ({keys})"
            );
        }
        // The old voice key is gone (R2.63).
        assert!(!lua.contains(r#"mainMod .. " + V""#));
    }

    #[test]
    fn empty_query_finds_nothing() {
        assert!(search("").is_empty());
        assert!(search("  ,. ").is_empty());
    }

    #[test]
    fn mic_finds_sound_and_voice() {
        let t = titles("mic");
        assert!(t.contains(&("sound", "Microphone")));
        assert!(t.contains(&("sound", "Input volume")));
        assert!(t.contains(&("voice", "Microphone")));
        // Pages in sidebar order: Sound before Voice.
        let sound = t.iter().position(|x| x.0 == "sound").unwrap();
        let voice = t.iter().position(|x| x.0 == "voice").unwrap();
        assert!(sound < voice);
        assert!(!t.iter().any(|x| x.0 == "display"));
    }

    #[test]
    fn close_spellings_match() {
        assert!(titles("blutooth").contains(&("bluetooth", "Bluetooth")));
        assert!(titles("volme").contains(&("sound", "Volume")));
        assert!(titles("wallpapr").contains(&("appearance", "Wallpaper")));
    }

    #[test]
    fn short_words_must_be_exact_starts() {
        // "mi" starts "microphone"; "mx" is one letter off but too short.
        assert!(!titles("mi").is_empty());
        assert!(titles("mx").is_empty());
    }

    #[test]
    fn every_typed_word_must_match() {
        let t = titles("dark mode");
        assert_eq!(t.first(), Some(&("appearance", "Theme")));
        assert!(titles("dark printer").is_empty());
    }

    #[test]
    fn nothing_for_unknown_words() {
        assert!(titles("printer").is_empty());
    }

    #[test]
    fn title_matches_rank_first_within_a_page() {
        let t = titles("input");
        let first = t.iter().find(|x| x.0 == "sound").unwrap();
        assert!(first.1.starts_with("Input"), "{first:?}");
    }

    #[test]
    fn places_read_like_the_design() {
        let level = ENTRIES.iter().find(|e| e.title == "Input level").unwrap();
        assert_eq!(level.place(), "Sound › Input · Speak to test");
        let mic = ENTRIES
            .iter()
            .find(|e| e.page == "sound" && e.title == "Microphone")
            .unwrap();
        assert_eq!(mic.place(), "Sound › Input");
        let page = ENTRIES
            .iter()
            .find(|e| e.page == "sound" && e.lit.is_empty())
            .unwrap();
        assert_eq!(page.place(), "Page");
    }
}
