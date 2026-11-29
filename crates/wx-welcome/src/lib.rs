//! The welcome setup's step logic (docs/milestones/m4-gui-checklist.md §5).
//!
//! Two programs use it:
//! - `wx-welcome`, the screens, unprivileged: the tables it shows, the
//!   username it suggests, and what it reads from `nmcli`.
//! - `wx-welcome-helper`, run through `sudo` by the setup user: [`helper`]
//!   checks every field again and does the change. Like `wx-sys`, tests give
//!   it a folder that stands in for `/`, and commands are written to that
//!   folder's `commands.log` instead of run.

use std::io::Write;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use rustix::fs::{Mode, OFlags};
use serde_json::{Value, json};

pub mod sign_in;

pub type Result<T> = std::result::Result<T, String>;

/// Written as setup's last step; nothing in setup runs once it's there.
pub const MARKER: &str = "var/lib/wixzel/welcome-done";
/// What the helper remembers between its runs (root's, not the UI's).
pub const STATE: &str = "var/lib/wixzel/welcome.json";
/// One-boot autologin for the new user, so Ready goes straight to the
/// desktop: this boot's greetd (the login screen, etc/greetd/config.toml)
/// reads [`AUTOLOGIN_ONCE`] instead of its own config.
pub const AUTOLOGIN: &str = "run/systemd/system/greetd.service.d/wixzel-welcome.conf";
/// greetd's config for this boot: the login screen's, plus an
/// `[initial_session]` for the new user. greetd runs that once (its runfile
/// in /run says so); after Log out the login screen shows, not the same user
/// logged straight back in (on the Pi, 2026-11-28).
pub const AUTOLOGIN_ONCE: &str = "run/wixzel/greetd-welcome.toml";

pub struct LanguageInfo {
    /// In English, as the list shows it.
    pub name: &'static str,
    /// In itself, in its own script.
    pub native: &'static str,
    pub locale: &'static str,
    /// The keyboard picked with it (a [`LAYOUTS`] name), until the person
    /// picks one themselves.
    pub keyboard: &'static str,
    /// The font the native name is drawn in, or "" for Manrope. Scripts that
    /// need shaping (Indic, Arabic) or that Manrope lacks (CJK, Hangul) are
    /// drawn from the system's Noto fonts at run time: the software renderer
    /// shapes those, while Manrope's baked glyphs are drawn one per letter,
    /// left to right.
    pub font: &'static str,
}

const fn lang(
    name: &'static str,
    native: &'static str,
    locale: &'static str,
    keyboard: &'static str,
    font: &'static str,
) -> LanguageInfo {
    LanguageInfo {
        name,
        native,
        locale,
        keyboard,
        font,
    }
}

/// Languages on the first screen. Each needs its glibc langpack in the
/// image, and a font for `font`.
pub const LANGUAGES: &[LanguageInfo] = &[
    lang("English (US)", "English", "en_US.UTF-8", "US", ""),
    lang("English (UK)", "English", "en_GB.UTF-8", "UK", ""),
    lang("Spanish", "Español", "es_ES.UTF-8", "Spanish", ""),
    lang("French", "Français", "fr_FR.UTF-8", "French (AZERTY)", ""),
    lang("German", "Deutsch", "de_DE.UTF-8", "German (QWERTZ)", ""),
    lang("Portuguese", "Português", "pt_PT.UTF-8", "Portuguese", ""),
    lang("Italian", "Italiano", "it_IT.UTF-8", "Italian", ""),
    lang("Turkish", "Türkçe", "tr_TR.UTF-8", "Turkish", ""),
    lang("Dutch", "Nederlands", "nl_NL.UTF-8", "Dutch", ""),
    lang("Polish", "Polski", "pl_PL.UTF-8", "Polish", ""),
    lang("Indonesian", "Bahasa Indonesia", "id_ID.UTF-8", "US", ""),
    lang("Vietnamese", "Tiếng Việt", "vi_VN.UTF-8", "Vietnamese", ""),
    lang("Russian", "Русский", "ru_RU.UTF-8", "Russian", ""),
    lang(
        "Arabic",
        "العربية",
        "ar_EG.UTF-8",
        "Arabic",
        "Noto Sans Arabic",
    ),
    lang(
        "Hindi",
        "हिन्दी",
        "hi_IN.UTF-8",
        "Hindi",
        "Noto Sans Devanagari",
    ),
    lang(
        "Bengali",
        "বাংলা",
        "bn_IN.UTF-8",
        "Bengali",
        "Noto Sans Bengali",
    ),
    lang(
        "Malayalam",
        "മലയാളം",
        "ml_IN.UTF-8",
        "Malayalam",
        "Noto Sans Malayalam",
    ),
    lang("Tamil", "தமிழ்", "ta_IN.UTF-8", "Tamil", "Noto Sans Tamil"),
    lang(
        "Telugu",
        "తెలుగు",
        "te_IN.UTF-8",
        "Telugu",
        "Noto Sans Telugu",
    ),
    lang(
        "Kannada",
        "ಕನ್ನಡ",
        "kn_IN.UTF-8",
        "Kannada",
        "Noto Sans Kannada",
    ),
    lang(
        "Chinese (Simplified)",
        "简体中文",
        "zh_CN.UTF-8",
        "US",
        "Noto Sans CJK SC",
    ),
    lang(
        "Japanese",
        "日本語",
        "ja_JP.UTF-8",
        "Japanese",
        "Noto Sans CJK JP",
    ),
    lang(
        "Korean",
        "한국어",
        "ko_KR.UTF-8",
        "Korean",
        "Noto Sans CJK KR",
    ),
];

/// Layouts in another script come second to US, so the username and
/// password (Latin) can always be typed; this switches between the two.
/// Alt+Space: Alt+Shift is taken (Alt+Shift+Tab, the switcher) and
/// Super+Space is the ask bar.
pub const SWITCH_LAYOUTS: &str = "grp:alt_space_toggle";

pub struct LayoutInfo {
    pub name: &'static str,
    /// XKB layout, or two: "us,ru".
    pub layout: &'static str,
    /// XKB variant, one per layout: ",mal" is `in(mal)` after US.
    pub variant: &'static str,
}

impl LayoutInfo {
    /// XKB options: the switch, when there are two layouts.
    pub fn options(&self) -> &'static str {
        if self.layout.contains(',') {
            SWITCH_LAYOUTS
        } else {
            ""
        }
    }
}

const fn kb(name: &'static str, layout: &'static str, variant: &'static str) -> LayoutInfo {
    LayoutInfo {
        name,
        layout,
        variant,
    }
}

/// Keyboard layouts, as xkeyboard-config names them (`evdev.lst`).
pub static LAYOUTS: &[LayoutInfo] = &[
    kb("US", "us", ""),
    kb("UK", "gb", ""),
    kb("Spanish", "es", ""),
    kb("French (AZERTY)", "fr", ""),
    kb("German (QWERTZ)", "de", ""),
    kb("Portuguese", "pt", ""),
    kb("Italian", "it", ""),
    kb("Turkish", "tr", ""),
    kb("Dutch", "nl", ""),
    kb("Polish", "pl", ""),
    kb("Vietnamese", "us,vn", ""),
    kb("Russian", "us,ru", ""),
    kb("Arabic", "us,ara", ""),
    kb("Hindi", "us,in", ""),
    kb("Bengali", "us,in", ",ben"),
    kb("Malayalam", "us,in", ",mal"),
    kb("Tamil", "us,in", ",tamilnet"),
    kb("Telugu", "us,in", ",tel"),
    kb("Kannada", "us,in", ",kan"),
    kb("Japanese", "jp", ""),
    kb("Korean", "kr", ""),
];

/// The keyboard that goes with a language: its own, or US.
pub fn keyboard_for(language: usize) -> usize {
    LANGUAGES
        .get(language)
        .and_then(|l| LAYOUTS.iter().position(|k| k.name == l.keyboard))
        .unwrap_or(0)
}

pub fn find_layout(layout: &str, variant: &str) -> Option<&'static LayoutInfo> {
    LAYOUTS
        .iter()
        .find(|k| k.layout == layout && k.variant == variant)
}

/// The shipped wallpapers (files in /usr/share/backgrounds/wixzel), in the
/// order setup and Settings show them; the first is the desktop's default.
pub const WALLPAPERS: &[&str] = &[
    "pastel-sea",
    "lilac-peaks",
    "blue-ridges",
    "golden-fog",
    "haze-valley",
    "white-sands",
    "dusk-shore",
    "pink-dune",
];

pub struct AgentInfo {
    pub id: &'static str,
    pub name: &'static str,
    pub vendor: &'static str,
    pub about: &'static str,
    /// Ticked when the screen opens.
    pub default: bool,
}

/// Agents on the agents screen. Each is a catalogue entry (`profiles/`),
/// installed with `wx agent install` (setup's ids are profile aliases).
pub const AGENTS: &[AgentInfo] = &[
    AgentInfo {
        id: "claude-code",
        name: "Claude Code",
        vendor: "Anthropic",
        about: "Writes and runs code with you, in the terminal",
        default: true,
    },
    AgentInfo {
        id: "codex",
        name: "Codex",
        vendor: "OpenAI",
        about: "Coding agent for the terminal",
        default: false,
    },
    AgentInfo {
        id: "gemini-cli",
        name: "Gemini CLI",
        vendor: "Google",
        about: "Google's agent for the terminal",
        default: false,
    },
    AgentInfo {
        id: "opencode",
        name: "OpenCode",
        vendor: "Open source",
        about: "Works with any model, local or cloud",
        default: false,
    },
];

pub fn is_agent(id: &str) -> bool {
    AGENTS.iter().any(|a| a.id == id)
}

// ---------------------------------------------------------------- models

pub struct CloudInfo {
    /// The key's file name in wx-model's keys folder (`~/.config/wixzel/keys`),
    /// which a backend in `models.json` names as its `key_file`.
    pub id: &'static str,
    pub name: &'static str,
    pub line: &'static str,
    /// Offers Sign in as well as Use a key ([`sign_in`]).
    pub sign_in: bool,
}

/// The cloud accounts on "Where should Wixzel think?". wx-model speaks to
/// each through an `openai` or `anthropic` backend (Gemini and OpenRouter
/// through their OpenAI-compatible endpoints), always with a key. Only
/// OpenRouter documents a sign-in that gives a third-party app a key, so
/// only it offers Sign in (docs/milestones/m4-agents.md, Setup).
pub const CLOUDS: &[CloudInfo] = &[
    CloudInfo {
        id: "anthropic",
        name: "Claude",
        line: "Anthropic",
        sign_in: false,
    },
    CloudInfo {
        id: "openai",
        name: "OpenAI",
        line: "An OpenAI API key",
        sign_in: false,
    },
    CloudInfo {
        id: "gemini",
        name: "Gemini",
        line: "A Gemini API key",
        sign_in: false,
    },
    CloudInfo {
        id: "openrouter",
        name: "OpenRouter",
        line: "One key for many models",
        sign_in: true,
    },
];

/// wx-model's keys folder, inside the user's home. `~/.config/wixzel` is a
/// protected location, hidden from every agent's sandbox.
pub const KEYS_DIR: &str = "keys";

/// Where Wixzel thinks, as picked in setup: "device", "cloud" or "both",
/// in the order the cards are drawn.
pub const THINK: &[&str] = &["device", "cloud", "both"];

/// A pasted key, as wx-model sends it: printable ASCII with no spaces
/// (wx-model trims the file, and a header can't carry anything else).
/// The message is shown under the field; it never repeats the key.
pub fn check_key(key: &str) -> Result<()> {
    let k = key.trim();
    if k.is_empty() {
        return Err("Paste the key first.".into());
    }
    if k.len() < 8 || k.len() > 512 || !k.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("That doesn't look like a key. Copy it again and paste it here.".into());
    }
    Ok(())
}

/// The choice on "Where should Wixzel think?", and the keys added there.
#[derive(Debug, PartialEq)]
pub struct Models {
    pub think: &'static str,
    /// (cloud id, key), in [`CLOUDS`]' order. Empty for "device".
    pub keys: Vec<(&'static str, String)>,
}

impl Models {
    /// `think` one of [`THINK`] (left out: nothing recorded), `keys` an
    /// object of [`CLOUDS`] ids to keys. Keys are kept only when the cloud
    /// is in use; anything unknown or malformed is refused.
    pub fn from_input(input: &Value) -> Result<Option<Models>> {
        let think = match input.get("think") {
            None | Some(Value::Null) => return Ok(None),
            Some(v) => THINK
                .iter()
                .copied()
                .find(|t| v.as_str() == Some(*t))
                .ok_or("think must be device, cloud or both")?,
        };
        let given = match input.get("keys") {
            None | Some(Value::Null) => serde_json::Map::new(),
            Some(Value::Object(m)) => m.clone(),
            Some(_) => return Err("keys must name cloud accounts".into()),
        };
        if given
            .keys()
            .any(|k| !CLOUDS.iter().any(|c| c.id == k.as_str()))
        {
            return Err("keys must name cloud accounts".into());
        }
        let mut keys = Vec::new();
        for c in CLOUDS {
            let Some(v) = given.get(c.id) else { continue };
            let k = v.as_str().ok_or("keys must be text")?;
            check_key(k).map_err(|_| format!("the {} key isn't one", c.name))?;
            if think != "device" {
                keys.push((c.id, k.trim().to_owned()));
            }
        }
        Ok(Some(Models { think, keys }))
    }

    /// What setup's record says (never the keys themselves).
    pub fn record(&self) -> Value {
        json!({
            "think": self.think,
            "local": self.think != "cloud",
            "cloud": self.keys.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        })
    }
}

// ---------------------------------------------------------------- account

/// The username the account screen suggests from a name, until the user
/// edits it: the first word that has Latin letters, lowercased, letters and
/// digits only. "Alex Morgan" → "alex"; "José María" → "jose"; "Nguyễn Văn
/// An" → "nguyen". A name with no Latin letters at all (Русский, हिन्दी,
/// 王) suggests "user", which the person can change; an empty name, nothing.
pub fn derive_username(name: &str) -> String {
    if name.trim().is_empty() {
        return String::new();
    }
    name.split_whitespace()
        .map(username_from_word)
        .find(|u| !u.is_empty())
        .unwrap_or_else(|| "user".into())
}

fn username_from_word(word: &str) -> String {
    let mut out = String::new();
    for c in word.chars().flat_map(char::to_lowercase) {
        let c = fold_accent(c);
        if c.is_ascii_lowercase() || (c.is_ascii_digit() && !out.is_empty()) {
            out.push(c);
        }
        if out.len() == 32 {
            break;
        }
    }
    out
}

/// The plain letter under the Latin accents of setup's languages (Vietnamese
/// and Polish included). Anything else is left as it is, and dropped.
fn fold_accent(c: char) -> char {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' => 'c',
        'đ' => 'd',
        'è' | 'é' | 'ê' | 'ë' | 'ę' => 'e',
        'ì' | 'í' | 'î' | 'ï' | 'ı' | 'ĩ' => 'i',
        'ł' => 'l',
        'ñ' | 'ń' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ơ' => 'o',
        'ù' | 'ú' | 'û' | 'ü' | 'ư' | 'ũ' => 'u',
        'ý' | 'ÿ' => 'y',
        'ş' | 'ś' => 's',
        'ğ' => 'g',
        'ß' => 's',
        'ź' | 'ż' => 'z',
        // Vietnamese letters with a tone mark (Latin Extended Additional).
        '\u{1EA0}'..='\u{1EB7}' => 'a',
        '\u{1EB8}'..='\u{1EC7}' => 'e',
        '\u{1EC8}'..='\u{1ECB}' => 'i',
        '\u{1ECC}'..='\u{1EE3}' => 'o',
        '\u{1EE4}'..='\u{1EF1}' => 'u',
        '\u{1EF2}'..='\u{1EF9}' => 'y',
        other => other,
    }
}

/// A username `useradd` takes and that can't be mistaken for an option or
/// a system account's name. The message is shown under the field.
pub fn check_username(u: &str) -> Result<()> {
    let ok = (1..=32).contains(&u.len())
        && u.starts_with(|c: char| c.is_ascii_lowercase())
        && u.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-');
    if !ok {
        return Err(
            "Use lowercase letters and digits for the username, starting with a letter.".into(),
        );
    }
    Ok(())
}

/// The name as `useradd -c` takes it: no colon (it ends the passwd field),
/// comma (it splits GECOS) or control characters. Removed, not refused.
pub fn clean_full_name(name: &str) -> String {
    let s: String = name
        .chars()
        .filter(|c| !c.is_control() && *c != ':' && *c != ',')
        .collect();
    s.trim().chars().take(100).collect()
}

/// Any password but an empty one. A newline would end `chpasswd`'s line.
pub fn check_password(p: &str) -> Result<()> {
    if p.is_empty() {
        return Err("Type a password.".into());
    }
    if p.contains(['\n', '\r', '\0']) {
        return Err("The password can't contain a line break.".into());
    }
    Ok(())
}

pub struct PasswdEntry {
    pub name: String,
    pub uid: u32,
    pub gid: u32,
    pub home: String,
}

pub fn passwd(root: &Path) -> Vec<PasswdEntry> {
    let text = std::fs::read_to_string(root.join("etc/passwd")).unwrap_or_default();
    text.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(':').collect();
            if f.len() < 7 {
                return None;
            }
            Some(PasswdEntry {
                name: f[0].to_owned(),
                uid: f[2].parse().ok()?,
                gid: f[3].parse().ok()?,
                home: f[5].to_owned(),
            })
        })
        .collect()
}

pub fn is_regular_uid(uid: u32) -> bool {
    (1000..60000).contains(&uid)
}

// ---------------------------------------------------------------- Wi-Fi

#[derive(Debug, Clone, PartialEq)]
pub struct Wifi {
    pub ssid: String,
    /// 1–3 bars.
    pub strength: i32,
    pub secure: bool,
    pub connected: bool,
}

/// Splits one line of `nmcli -t` output, where `:` separates fields and
/// `\:` and `\\` are a literal colon and backslash.
pub fn split_terse(line: &str) -> Vec<String> {
    let mut fields = vec![String::new()];
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(n) = chars.next() {
                    fields.last_mut().expect("never empty").push(n);
                }
            }
            ':' => fields.push(String::new()),
            c => fields.last_mut().expect("never empty").push(c),
        }
    }
    fields
}

pub fn bars(signal: i32) -> i32 {
    match signal {
        67.. => 3,
        34..=66 => 2,
        _ => 1,
    }
}

/// The network list from `nmcli -t -f IN-USE,SSID,SIGNAL,SECURITY device
/// wifi list`: hidden networks left out, one row per name (the strongest),
/// the connected one first, then by strength. At most `max` rows, to fit
/// the card.
pub fn parse_wifi_list(out: &str, max: usize) -> Vec<Wifi> {
    let mut list: Vec<(Wifi, i32)> = Vec::new();
    for line in out.lines() {
        let f = split_terse(line);
        if f.len() < 4 || f[1].is_empty() {
            continue;
        }
        let signal: i32 = f[2].trim().parse().unwrap_or(0);
        let security = f[3].trim();
        let w = Wifi {
            ssid: f[1].clone(),
            strength: bars(signal),
            secure: !(security.is_empty() || security == "--"),
            connected: f[0].trim() == "*",
        };
        match list.iter_mut().find(|(x, _)| x.ssid == w.ssid) {
            Some((x, s)) => {
                x.connected |= w.connected;
                if signal > *s {
                    *s = signal;
                    x.strength = w.strength;
                    x.secure = w.secure;
                }
            }
            None => list.push((w, signal)),
        }
    }
    list.sort_by(|(a, sa), (b, sb)| b.connected.cmp(&a.connected).then(sb.cmp(sa)));
    list.into_iter().take(max).map(|(w, _)| w).collect()
}

/// Whether `nmcli -t -f TYPE,STATE device` shows a connected cable.
pub fn parse_wired(out: &str) -> bool {
    out.lines().any(|l| {
        let f = split_terse(l);
        f.len() >= 2
            && f[0] == "ethernet"
            && f[1].starts_with("connected")
            && !f[1].contains("externally")
    })
}

/// Whether there's a Wi-Fi device ready to scan, from
/// `nmcli -t -f DEVICE,TYPE,STATE device`: Ok(its name), or Err(what to show
/// instead of a list).
pub fn wifi_readiness(devices: &str) -> std::result::Result<String, String> {
    let wifi = devices
        .lines()
        .map(split_terse)
        .find(|f| f.len() >= 3 && f[1] == "wifi");
    let Some(f) = wifi else {
        return Err("This computer's Wi-Fi didn't start. Plug in a cable, or skip for now.".into());
    };
    let (dev, state) = (f[0].as_str(), f[2].as_str());
    match state {
        "unavailable" => Err(format!(
            "Wi-Fi isn't ready ({dev} is unavailable). Plug in a cable, or skip for now."
        )),
        "unmanaged" => Err(format!(
            "Wi-Fi isn't set up on this computer ({dev} isn't managed). Plug in a cable, or skip for now."
        )),
        _ => Ok(dev.to_owned()),
    }
}

/// The first line of an `nmcli` error, without its "Error: " prefix.
pub fn first_line(stderr: &str) -> String {
    let l = stderr
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim();
    l.strip_prefix("Error: ")
        .unwrap_or(l)
        .trim_end_matches('.')
        .to_owned()
}

/// What to show when joining a network failed, from `nmcli`'s error.
pub fn wifi_error(ssid: &str, stderr: &str) -> String {
    let e = stderr.to_lowercase();
    if e.contains("secrets were required")
        || e.contains("psk: property is invalid")
        || e.contains("no secrets")
        || e.contains("802-1x")
    {
        "That password didn't work. Check it and try again.".into()
    } else if e.contains("no network with ssid") {
        format!("{ssid} is out of range now. Pick another network.")
    } else {
        format!("Couldn't join {ssid}. Try again, or skip for now.")
    }
}

// ---------------------------------------------------------------- helper

/// Where the helper works: `/` for real, or a test folder (commands logged).
pub struct Sys {
    pub root: PathBuf,
}

impl Sys {
    pub fn real(&self) -> bool {
        self.root == Path::new("/")
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }

    /// Runs a fixed program with a clean environment, feeding `stdin`; in a
    /// test folder, logs it (stdin shown as `<secret>`).
    fn command(&self, program: &str, args: &[&str], stdin: Option<&str>) -> Result<()> {
        if !self.real() {
            let mut line = format!("{program} {}", args.join(" "));
            if stdin.is_some() {
                line.push_str(" < <secret>");
            }
            let log = self.path("commands.log");
            let mut text = std::fs::read_to_string(&log).unwrap_or_default();
            text.push_str(&line);
            text.push('\n');
            return std::fs::write(&log, text).map_err(|e| e.to_string());
        }
        let mut child = Command::new(program)
            .args(args)
            .env_clear()
            .env("PATH", "/usr/bin:/usr/sbin")
            .env("LANG", "C")
            .stdin(if stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("{program}: {e}"))?;
        if let (Some(text), Some(mut pipe)) = (stdin, child.stdin.take()) {
            pipe.write_all(text.as_bytes())
                .map_err(|e| format!("{program}: {e}"))?;
        }
        let out = child
            .wait_with_output()
            .map_err(|e| format!("{program}: {e}"))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            let last: String = err.lines().last().unwrap_or("").chars().take(300).collect();
            return Err(format!("{program} failed: {last}"));
        }
        Ok(())
    }

    fn state(&self) -> Value {
        std::fs::read_to_string(self.path(STATE))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_else(|| json!({}))
    }

    fn save_state(&self, key: &str, value: Value) -> Result<()> {
        let mut state = self.state();
        state[key] = value;
        write_root_file(&self.path(STATE), &state.to_string())
    }

    pub fn done(&self) -> bool {
        self.path(MARKER).exists()
    }
}

/// A root-owned file, written whole (the folders are created if missing).
fn write_root_file(path: &Path, content: &str) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let tmp = path.with_extension("wx-new");
    std::fs::write(&tmp, content).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
}

/// Runs one helper action: `locale`, `account` or `finish`, with the JSON
/// the screens sent. Returns what to print, or the message to show.
pub fn helper(sys: &Sys, action: &str, input: &Value) -> Result<Value> {
    if sys.done() {
        return Err("Setup is already done.".into());
    }
    let s = |k: &str| {
        input
            .get(k)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned()
    };
    match action {
        "locale" => set_locale(sys, &s("locale"), &s("layout"), &s("variant")),
        "account" => account(sys, &s("full_name"), &s("username"), &s("password")),
        "finish" => {
            let ids = |k: &str| -> Result<Vec<String>> {
                let list = input
                    .get(k)
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let ids: Vec<String> = list
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect();
                if ids.len() != list.len() || ids.iter().any(|i| !is_agent(i)) {
                    return Err(format!("{k} must name known agents"));
                }
                Ok(ids)
            };
            let look = Look::from_input(input)?;
            let models = Models::from_input(input)?;
            finish(
                sys,
                &ids("agents")?,
                &ids("sign_in")?,
                &look,
                models.as_ref(),
            )
        }
        other => Err(format!("{other:?} isn't a setup step")),
    }
}

fn set_locale(sys: &Sys, locale: &str, layout: &str, variant: &str) -> Result<Value> {
    if !LANGUAGES.iter().any(|l| l.locale == locale) {
        return Err(format!("{locale:?} isn't one of setup's languages"));
    }
    let Some(kb) = find_layout(layout, variant) else {
        return Err(format!(
            "{layout:?} {variant:?} isn't one of setup's keyboard layouts"
        ));
    };
    let lang = format!("LANG={locale}");
    sys.command("/usr/bin/localectl", &["set-locale", &lang], None)?;
    // set-x11-keymap LAYOUT [MODEL [VARIANT [OPTIONS]]]; "" leaves the
    // model unset.
    let mut keymap = vec!["set-x11-keymap", kb.layout];
    if !kb.variant.is_empty() || !kb.options().is_empty() {
        keymap.extend(["", kb.variant, kb.options()]);
    }
    sys.command("/usr/bin/localectl", &keymap, None)?;
    sys.save_state("locale", json!(locale))?;
    sys.save_state("layout", json!(kb.layout))?;
    sys.save_state("variant", json!(kb.variant))?;
    Ok(json!({ "locale": locale, "layout": kb.layout, "variant": kb.variant }))
}

fn account(sys: &Sys, full_name: &str, username: &str, password: &str) -> Result<Value> {
    check_username(username)?;
    check_password(password)?;
    let name = clean_full_name(full_name);
    if name.is_empty() {
        return Err("Type your name.".into());
    }
    let users = passwd(&sys.root);
    let ours = sys.state()["user"].as_str().map(str::to_owned);
    if let Some(u) = users.iter().find(|u| u.name == username) {
        if ours.as_deref() != Some(username) {
            let msg = if is_regular_uid(u.uid) {
                "That username is taken."
            } else {
                "That name belongs to the system. Pick another username."
            };
            return Err(msg.into());
        }
        // Setup restarted after making this account: update it.
        sys.command("/usr/sbin/usermod", &["-c", &name, "--", username], None)?;
    } else {
        if let Some(other) = users.iter().find(|u| is_regular_uid(u.uid)) {
            return Err(format!(
                "This computer already has an account ({}).",
                other.name
            ));
        }
        sys.command(
            "/usr/sbin/useradd",
            &["-m", "-G", "wheel", "-c", &name, "--", username],
            None,
        )?;
        if !sys.real() {
            simulate_useradd(sys, username, &name)?;
        }
        sys.save_state("user", json!(username))?;
        add_keyboard(sys, username)?;
    }
    sys.command(
        "/usr/sbin/chpasswd",
        &[],
        Some(&format!("{username}:{password}\n")),
    )?;
    Ok(json!({ "user": username, "name": name }))
}

/// In a test folder, what `useradd -m` would have left: a passwd line and
/// a home with skel's files.
fn simulate_useradd(sys: &Sys, username: &str, name: &str) -> Result<()> {
    let passwd = sys.path("etc/passwd");
    let mut text = std::fs::read_to_string(&passwd).unwrap_or_default();
    text.push_str(&format!(
        "{username}:x:1000:1000:{name}:/home/{username}:/bin/bash\n"
    ));
    write_root_file(&passwd, &text)?;
    let home = sys.path(&format!("home/{username}"));
    copy_dir(&sys.path("etc/skel"), &home).map_err(|e| e.to_string())
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    let Ok(entries) = std::fs::read_dir(from) else {
        return Ok(());
    };
    for e in entries {
        let e = e?;
        let target = to.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_dir(&e.path(), &target)?;
        } else {
            std::fs::copy(e.path(), target)?;
        }
    }
    Ok(())
}

/// The user's Hyprland gets the layout picked on the first screen. Hyprland
/// doesn't read localed, so the line goes at the end of the user's config
/// (from skel). Nothing to do for US, Hyprland's default, or without one.
fn add_keyboard(sys: &Sys, username: &str) -> Result<()> {
    let state = sys.state();
    let layout = state["layout"].as_str().unwrap_or("us");
    let variant = state["variant"].as_str().unwrap_or("");
    let Some(kb) = find_layout(layout, variant) else {
        return Ok(());
    };
    if kb.layout == "us" && kb.variant.is_empty() {
        return Ok(());
    }
    let user = user_entry(sys, username)?;
    let Ok(dir) = open_home_dir(sys, &user, ".config/hypr", false) else {
        return Ok(());
    };
    let fd = match rustix::fs::openat(
        &dir,
        "hyprland.lua",
        OFlags::WRONLY | OFlags::APPEND | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT) => return Ok(()),
        Err(e) => return Err(format!("hyprland.lua: {e}")),
    };
    // Only table values go in (no quotes or backslashes in them).
    let mut keys = format!("kb_layout = \"{}\"", kb.layout);
    if !kb.variant.is_empty() {
        keys.push_str(&format!(", kb_variant = \"{}\"", kb.variant));
    }
    if !kb.options().is_empty() {
        keys.push_str(&format!(", kb_options = \"{}\"", kb.options()));
    }
    let line = format!(
        "\n-- Keyboard picked in the welcome setup.\nhl.config({{ input = {{ {keys} }} }})\n"
    );
    std::fs::File::from(fd)
        .write_all(line.as_bytes())
        .map_err(|e| format!("hyprland.lua: {e}"))
}

fn user_entry(sys: &Sys, username: &str) -> Result<PasswdEntry> {
    passwd(&sys.root)
        .into_iter()
        .find(|u| u.name == username && is_regular_uid(u.uid))
        .ok_or_else(|| format!("no account {username}"))
}

/// Opens `rel` inside the user's home one folder at a time, never through
/// a symlink; with `create`, makes missing folders, owned by the user.
fn open_home_dir(sys: &Sys, user: &PasswdEntry, rel: &str, create: bool) -> Result<OwnedFd> {
    let flags = OFlags::DIRECTORY | OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let home = user.home.trim_start_matches('/');
    if home.is_empty() || home.split('/').any(|p| p == "..") {
        return Err("bad home folder".into());
    }
    let mut fd = rustix::fs::open(&sys.root, flags, Mode::empty()).map_err(|e| e.to_string())?;
    for (i, part) in home
        .split('/')
        .chain(rel.split('/'))
        .filter(|p| !p.is_empty())
        .enumerate()
    {
        let in_home = i >= home.split('/').filter(|p| !p.is_empty()).count();
        fd = match rustix::fs::openat(&fd, part, flags, Mode::empty()) {
            Ok(next) => next,
            Err(rustix::io::Errno::NOENT) if create && in_home => {
                rustix::fs::mkdirat(&fd, part, Mode::from_raw_mode(0o755))
                    .map_err(|e| format!("{part}: {e}"))?;
                let next = rustix::fs::openat(&fd, part, flags, Mode::empty())
                    .map_err(|e| format!("{part}: {e}"))?;
                chown(sys, &next, user)?;
                next
            }
            Err(e) => return Err(format!("{rel}: {e}")),
        };
    }
    Ok(fd)
}

fn chown(sys: &Sys, fd: &OwnedFd, user: &PasswdEntry) -> Result<()> {
    if !sys.real() {
        return Ok(());
    }
    rustix::fs::fchown(
        fd,
        Some(rustix::fs::Uid::from_raw(user.uid)),
        Some(rustix::fs::Gid::from_raw(user.gid)),
    )
    .map_err(|e| e.to_string())
}

/// Writes `name` in a user-owned folder, through a new file and a rename.
fn put_user_file(
    sys: &Sys,
    dir: &OwnedFd,
    user: &PasswdEntry,
    name: &str,
    content: &str,
) -> Result<()> {
    put_user_file_mode(sys, dir, user, name, content, 0o644)
}

/// [`put_user_file`] with the file's mode.
fn put_user_file_mode(
    sys: &Sys,
    dir: &OwnedFd,
    user: &PasswdEntry,
    name: &str,
    content: &str,
    mode: u32,
) -> Result<()> {
    let tmp = format!(".{name}.wx-new");
    let _ = rustix::fs::unlinkat(dir, tmp.as_str(), rustix::fs::AtFlags::empty());
    let fd = rustix::fs::openat(
        dir,
        tmp.as_str(),
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::from_raw_mode(mode),
    )
    .map_err(|e| format!("{name}: {e}"))?;
    chown(sys, &fd, user)?;
    std::fs::File::from(fd)
        .write_all(content.as_bytes())
        .map_err(|e| format!("{name}: {e}"))?;
    rustix::fs::renameat(dir, tmp.as_str(), dir, name).map_err(|e| format!("{name}: {e}"))
}

/// The look picked on "Make it yours": each part left out keeps the
/// desktop's default (light, pastel sea).
#[derive(Debug, Default, PartialEq)]
pub struct Look {
    pub theme: Option<&'static str>,
    pub wallpaper: Option<&'static str>,
}

impl Look {
    /// `theme` light or dark, `wallpaper` one of [`WALLPAPERS`]; anything
    /// else is refused.
    pub fn from_input(input: &Value) -> Result<Look> {
        let theme = match input.get("theme") {
            None | Some(Value::Null) => None,
            Some(v) => Some(
                ["light", "dark"]
                    .into_iter()
                    .find(|t| v.as_str() == Some(*t))
                    .ok_or("theme must be light or dark")?,
            ),
        };
        let wallpaper = match input.get("wallpaper") {
            None | Some(Value::Null) => None,
            Some(v) => Some(
                WALLPAPERS
                    .iter()
                    .copied()
                    .find(|w| v.as_str() == Some(*w))
                    .ok_or("wallpaper must be one of the shipped wallpapers")?,
            ),
        };
        Ok(Look { theme, wallpaper })
    }
}

/// The keys added on "Where should Wixzel think?", where wx-model reads
/// them: `~/.config/wixzel/keys/<id>`, the folder 0700 and each file 0600,
/// both the user's (wx-model runs as the user). Opened one folder at a time,
/// never through a symlink.
fn save_keys(sys: &Sys, config: &OwnedFd, user: &PasswdEntry, models: &Models) -> Result<()> {
    if models.keys.is_empty() {
        return Ok(());
    }
    let flags = OFlags::DIRECTORY | OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    match rustix::fs::mkdirat(config, KEYS_DIR, Mode::from_raw_mode(0o700)) {
        Ok(()) | Err(rustix::io::Errno::EXIST) => {}
        Err(e) => return Err(format!("{KEYS_DIR}: {e}")),
    }
    let dir = rustix::fs::openat(config, KEYS_DIR, flags, Mode::empty())
        .map_err(|e| format!("{KEYS_DIR}: {e}"))?;
    chown(sys, &dir, user)?;
    rustix::fs::fchmod(&dir, Mode::from_raw_mode(0o700)).map_err(|e| format!("{KEYS_DIR}: {e}"))?;
    for (id, key) in &models.keys {
        put_user_file_mode(sys, &dir, user, id, &format!("{key}\n"), 0o600)?;
    }
    Ok(())
}

fn finish(
    sys: &Sys,
    agents: &[String],
    sign_in: &[String],
    look: &Look,
    models: Option<&Models>,
) -> Result<Value> {
    let username = sys.state()["user"]
        .as_str()
        .map(str::to_owned)
        .ok_or("Make your account first.")?;
    let user = user_entry(sys, &username)?;

    // The picks, for Settings and for the first login (sign-ins). Every
    // pick is installed.
    // Where Wixzel thinks goes in too ("models": local, and the cloud
    // accounts given a key), never the keys.
    let mut record = json!({
        "picked": agents,
        "installing": agents,
        "sign_in": sign_in.iter().filter(|s| agents.contains(*s)).collect::<Vec<_>>(),
    });
    if let Some(m) = models {
        record["models"] = m.record();
    }
    let dir = open_home_dir(sys, &user, ".config/wixzel", true)?;
    if let Some(m) = models {
        save_keys(sys, &dir, &user, m)?;
    }
    put_user_file(sys, &dir, &user, "agents.json", &format!("{record:#}\n"))?;

    // The look, where Settings > Appearance keeps it: one word in each file,
    // read at login (Hyprland's theme.lua and desktop.lua, `wx-shell theme
    // --apply`).
    if let Some(t) = look.theme {
        put_user_file(sys, &dir, &user, "theme", &format!("{t}\n"))?;
    }
    if let Some(w) = look.wallpaper {
        put_user_file(sys, &dir, &user, "wallpaper", &format!("{w}\n"))?;
    }

    // Installs run as the user in their own transient units, so they outlive
    // the setup session; the log is the user's. Each waits up to 10 minutes
    // for the network first, then `wx agent install` does the rest (the
    // vendor's installer, or Node and npm, into the home). One that fails is
    // installed on first launch instead.
    // "On this device" (or both) also gets the local model, the same way:
    // `wx get install` downloads it, checks its pinned SHA-256 and adds it
    // to models.json (crates/wx/get-more.json).
    let local_model = models.is_some_and(|m| m.think != "cloud");
    // Cloud or Both with a key: the first account's small model is chosen
    // in the same job, before the local download.
    let cloud = models
        .filter(|m| m.think != "device")
        .and_then(|m| m.keys.first().map(|(id, _)| *id));
    let model_job = local_model || cloud.is_some();
    if !agents.is_empty() || model_job {
        let cache = open_home_dir(sys, &user, ".cache/wixzel", true)?;
        put_user_file(sys, &cache, &user, "agent-install.log", "")?;
    }
    let log = format!("{}/.cache/wixzel/agent-install.log", user.home);
    for id in agents {
        let unit = format!("--unit=wixzel-agent-install-{id}");
        let uid = format!("--uid={}", user.uid);
        let gid = format!("--gid={}", user.gid);
        let home = format!("--setenv=HOME={}", user.home);
        let name = format!("--setenv=USER={username}");
        let out = format!("--property=StandardOutput=append:{log}");
        let err = format!("--property=StandardError=append:{log}");
        sys.command(
            "/usr/bin/systemd-run",
            &[
                "--no-block",
                "--collect",
                &unit,
                &uid,
                &gid,
                &home,
                &name,
                "--setenv=PATH=/usr/local/bin:/usr/bin",
                &out,
                &err,
                "/bin/sh",
                "-c",
                INSTALL,
                "sh",
                id,
            ],
            None,
        )?;
    }

    if model_job {
        let think = models.map_or("device", |m| m.think);
        sys.command(
            "/usr/bin/systemd-run",
            &[
                "--no-block",
                "--collect",
                "--unit=wixzel-model-install",
                &format!("--uid={}", user.uid),
                &format!("--gid={}", user.gid),
                &format!("--setenv=HOME={}", user.home),
                &format!("--setenv=USER={username}"),
                "--setenv=PATH=/usr/local/bin:/usr/bin",
                &format!("--property=StandardOutput=append:{log}"),
                &format!("--property=StandardError=append:{log}"),
                "/bin/sh",
                "-c",
                MODEL_SETUP,
                "sh",
                if local_model { LOCAL_MODEL } else { "-" },
                cloud.unwrap_or("-"),
                think,
            ],
            None,
        )?;
    }

    // Ready → desktop: greetd logs the new user in once, this boot only.
    write_root_file(&sys.path(AUTOLOGIN_ONCE), &greetd_once(&username))?;
    write_root_file(&sys.path(AUTOLOGIN), &autologin_conf(&username))?;
    sys.command("/usr/bin/systemctl", &["daemon-reload"], None)?;
    write_root_file(&sys.path(MARKER), "")?;
    Ok(record)
}

/// The local model setup installs for "On this device": its id in Home's
/// Get more catalogue.
pub const LOCAL_MODEL: &str = "gemma";

/// The model unit's script: `$1` the local model's catalogue id, `$2` the
/// cloud account whose small model the ask bar and voice use, `$3` where
/// they run ("cloud", or "both": this device when the cloud can't be
/// reached); `-` for none. The cloud step comes first (it's quick); one
/// that fails leaves the choice to Settings.
const MODEL_SETUP: &str = "/usr/bin/nm-online -q -t 600 || true; \
     if [ \"$2\" != - ]; then \
     echo \"$(date -Is) $2: choosing a cloud model\"; \
     o=off; [ \"$3\" = both ] && o=on; \
     /usr/bin/wx model cloud use \"$2\" && /usr/bin/wx model offline \"$o\" \
     || echo \"$(date -Is) $2: no cloud model chosen; choose one in Settings > Agents\"; \
     fi; \
     if [ \"$1\" != - ]; then \
     echo \"$(date -Is) $1: installing\"; \
     exec /usr/bin/wx get install \"$1\"; \
     fi";

/// The install unit's script: `$1` is the agent's setup id.
const INSTALL: &str = "/usr/bin/nm-online -q -t 600 || true; \
     echo \"$(date -Is) $1: installing\"; \
     exec /usr/bin/wx agent install \"$1\"";

/// greetd's command for the boot setup finishes on: this boot's config,
/// which logs the new user in once (in /run, gone at the next restart).
fn autologin_conf(username: &str) -> String {
    format!(
        "# Written by the welcome setup: this boot only (in /run), log {username} in once.\n\
         [Service]\n\
         ExecStart=\n\
         ExecStart=greetd --config /{AUTOLOGIN_ONCE}\n"
    )
}

/// The login screen's greetd config (image/rootfs/etc/greetd/config.toml)
/// with the new user's desktop as the session greetd starts first.
fn greetd_once(username: &str) -> String {
    format!(
        "# Written by the welcome setup: /etc/greetd/config.toml, and {username}'s desktop once.\n\
         [terminal]\n\
         vt = 1\n\
         \n\
         [general]\n\
         runfile = \"/run/wixzel/greetd.run\"\n\
         \n\
         [default_session]\n\
         command = \"start-hyprland -- --config /usr/share/wixzel/login/hyprland.lua\"\n\
         user = \"wx-greeter\"\n\
         \n\
         [initial_session]\n\
         command = \"start-hyprland\"\n\
         user = \"{username}\"\n"
    )
}

#[cfg(test)]
mod tests {
    /// Whether Home's Get more catalogue has `id` (setup installs it by id).
    pub(crate) fn shipped_catalogue_has(id: &str) -> bool {
        let v: Value = serde_json::from_str(include_str!("../../wx/get-more.json")).unwrap();
        v.as_array().unwrap().iter().any(|e| e["id"] == id)
    }

    use super::*;

    fn temp_root(label: &str) -> Sys {
        let root = std::env::temp_dir().join(format!("wx-welcome-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("etc/skel/.config/hypr")).unwrap();
        std::fs::write(root.join("etc/skel/.config/hypr/hyprland.lua"), "-- skel\n").unwrap();
        std::fs::write(root.join("etc/passwd"), "root:x:0:0:root:/root:/bin/bash\nsshd:x:74:74::/usr/share/empty.sshd:/usr/sbin/nologin\nwx-welcome:x:980:980::/var/lib/wx-welcome:/usr/sbin/nologin\n").unwrap();
        Sys { root }
    }

    fn log(sys: &Sys) -> String {
        std::fs::read_to_string(sys.root.join("commands.log")).unwrap_or_default()
    }

    fn make(sys: &Sys, user: &str, pw: &str) -> Result<Value> {
        helper(
            sys,
            "account",
            &json!({ "full_name": "Alex Morgan", "username": user, "password": pw }),
        )
    }

    #[test]
    fn wifi_readiness_names_the_problem() {
        assert_eq!(
            wifi_readiness("wld0:wifi:disconnected\nlo:loopback:connected (externally)\n"),
            Ok("wld0".into())
        );
        assert_eq!(wifi_readiness("wld0:wifi:connected\n"), Ok("wld0".into()));
        let e = wifi_readiness("wld0:wifi:unavailable\n").unwrap_err();
        assert!(e.contains("wld0 is unavailable"), "{e}");
        assert!(
            wifi_readiness("wld0:wifi:unmanaged\n")
                .unwrap_err()
                .contains("isn't managed")
        );
        assert!(
            wifi_readiness("eth0:ethernet:connected\n")
                .unwrap_err()
                .contains("didn't start")
        );
        assert!(wifi_readiness("").is_err());
        assert_eq!(
            first_line("Error: NetworkManager is not running.\n"),
            "NetworkManager is not running"
        );
    }

    #[test]
    fn usernames_come_from_the_name() {
        assert_eq!(derive_username("Alex Morgan"), "alex");
        assert_eq!(derive_username("  José María"), "jose");
        assert_eq!(derive_username("Çağrı"), "cagri");
        assert_eq!(derive_username("42 Bob"), "bob");
        assert_eq!(derive_username("R2D2"), "r2d2");
        assert_eq!(derive_username(&"a".repeat(50)).len(), 32);
        // Setup's other Latin languages.
        assert_eq!(derive_username("Nguyễn Văn An"), "nguyen");
        assert_eq!(derive_username("Đức"), "duc");
        assert_eq!(derive_username("Łukasz Żółć"), "lukasz");
        assert_eq!(derive_username("Ğül Ćwik"), "gul");
        // No Latin letters: a username that works, to edit.
        for name in [
            "王",
            "王小明",
            "Иван Петров",
            "अमित शर्मा",
            "മനു",
            "தமிழ்",
            "محمد علي",
            "さくら",
            "김민준",
            "۱۲۳",
        ] {
            assert_eq!(derive_username(name), "user", "{name}");
        }
        // Latin in a later word still wins.
        assert_eq!(derive_username("Иван Ivan"), "ivan");
        assert_eq!(derive_username(""), "");
        assert_eq!(derive_username("   "), "");
        for name in ["Alex Morgan", "Nguyễn Văn An", "Иван", "42 Bob", "हिन्दी"]
        {
            check_username(&derive_username(name)).unwrap();
        }
        for good in ["alex", "a", "dev-1", "x_y"] {
            check_username(good).unwrap();
        }
        for bad in ["", "Alex", "1abc", "-r", "a b", "a:b", "ü", &"a".repeat(33)] {
            assert!(check_username(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn no_password_rules() {
        for ok in ["1", "a", "password", "correct horse", "pa:ss", "ü"] {
            check_password(ok).unwrap();
        }
        assert!(check_password("").is_err());
        assert!(check_password("a\nroot:x").is_err());
        assert_eq!(clean_full_name("  Alex: Morgan,\n "), "Alex Morgan");
    }

    #[test]
    fn nmcli_output_becomes_the_network_list() {
        let out = "\
 :Home-5G:82:WPA2
 :Home:55:WPA2 WPA3
*:Cafe\\: Guest:30:
 ::90:WPA2
 :Home:70:WPA2
 :Lab\\\\1:10:--
";
        let list = parse_wifi_list(out, 6);
        let names: Vec<&str> = list.iter().map(|w| w.ssid.as_str()).collect();
        assert_eq!(names, ["Cafe: Guest", "Home-5G", "Home", "Lab\\1"]);
        assert!(list[0].connected && !list[0].secure && list[0].strength == 1);
        assert_eq!(
            (list[2].strength, list[2].secure),
            (3, true),
            "the strongest Home wins"
        );
        assert!(!list[3].secure, "-- is open");
        assert_eq!(parse_wifi_list(out, 2).len(), 2);
        assert!(parse_wired("ethernet:connected\nwifi:disconnected\n"));
        assert!(!parse_wired(
            "ethernet:unavailable\nwifi:connected\nloopback:connected (externally)\n"
        ));
        assert!(!parse_wired(
            "ethernet:connecting (getting IP configuration)\n"
        ));
        assert!(
            wifi_error(
                "Home",
                "Error: Connection activation failed: Secrets were required, but not provided."
            )
            .contains("password")
        );
        assert!(
            wifi_error("Home", "Error: No network with SSID 'Home' found.")
                .contains("out of range")
        );
        assert!(wifi_error("Home", "Error: something else").contains("Couldn't join Home"));
    }

    #[test]
    fn locale_takes_only_the_listed_choices() {
        let sys = temp_root("locale");
        helper(
            &sys,
            "locale",
            &json!({ "locale": "en_GB.UTF-8", "layout": "gb" }),
        )
        .unwrap();
        assert_eq!(
            log(&sys),
            "/usr/bin/localectl set-locale LANG=en_GB.UTF-8\n/usr/bin/localectl set-x11-keymap gb\n"
        );
        for bad in [
            json!({ "locale": "en_GB.UTF-8; rm -rf /", "layout": "gb" }),
            json!({ "locale": "xx_XX.UTF-8", "layout": "gb" }),
            json!({ "locale": "en_GB.UTF-8", "layout": "-h" }),
            json!({}),
        ] {
            assert!(helper(&sys, "locale", &bad).is_err(), "{bad}");
        }
        assert!(helper(&sys, "shell", &json!({})).is_err());
    }

    #[test]
    fn the_account_is_made_once_with_its_keyboard() {
        let sys = temp_root("account");
        helper(
            &sys,
            "locale",
            &json!({ "locale": "de_DE.UTF-8", "layout": "de" }),
        )
        .unwrap();
        for taken in ["root", "sshd", "wx-welcome"] {
            assert!(make(&sys, taken, "x").is_err(), "{taken}");
        }
        assert!(make(&sys, "alex", "").is_err());
        make(&sys, "alex", "1").unwrap();
        let l = log(&sys);
        assert!(
            l.contains("/usr/sbin/useradd -m -G wheel -c Alex Morgan -- alex\n"),
            "{l}"
        );
        assert!(
            l.ends_with("/usr/sbin/chpasswd  < <secret>\n"),
            "the password goes on stdin, never in argv: {l}"
        );
        assert!(!l.contains(":1"), "{l}");
        let hypr =
            std::fs::read_to_string(sys.root.join("home/alex/.config/hypr/hyprland.lua")).unwrap();
        assert!(
            hypr.starts_with("-- skel\n")
                && hypr.ends_with("hl.config({ input = { kb_layout = \"de\" } })\n"),
            "{hypr}"
        );

        // Setup restarted: the same username updates it; another is refused.
        make(&sys, "alex", "2").unwrap();
        assert!(log(&sys).contains("/usr/sbin/usermod -c Alex Morgan -- alex\n"));
        assert_eq!(
            std::fs::read_to_string(sys.root.join("home/alex/.config/hypr/hyprland.lua")).unwrap(),
            hypr,
            "the keyboard line is added once"
        );
        assert!(
            make(&sys, "other", "x")
                .unwrap_err()
                .contains("already has an account")
        );
    }

    #[test]
    fn every_setup_agent_is_in_the_catalogue() {
        // `wx agent install` finds them by profile name or alias.
        let dir = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../profiles"));
        let mut known = Vec::new();
        for f in std::fs::read_dir(dir).unwrap().flatten() {
            if f.path().extension().is_some_and(|x| x == "json") {
                let v: Value =
                    serde_json::from_str(&std::fs::read_to_string(f.path()).unwrap()).unwrap();
                known.push(v["name"].as_str().unwrap().to_owned());
                for a in v["aliases"].as_array().into_iter().flatten() {
                    known.push(a.as_str().unwrap().to_owned());
                }
            }
        }
        for a in AGENTS {
            assert!(known.iter().any(|k| k == a.id), "{} has no profile", a.id);
        }
    }

    #[test]
    fn finish_saves_agents_installs_and_hands_over_once() {
        let sys = temp_root("finish");
        assert!(
            helper(&sys, "finish", &json!({ "agents": [], "sign_in": [] })).is_err(),
            "no account yet"
        );
        make(&sys, "alex", "pw").unwrap();
        assert!(
            helper(
                &sys,
                "finish",
                &json!({ "agents": ["claude-code", "../../bin/sh"], "sign_in": [] })
            )
            .is_err()
        );
        assert!(
            helper(
                &sys,
                "finish",
                &json!({ "agents": "claude-code" , "sign_in": [] })
            )
            .is_ok(),
            "a non-list is no agents"
        );
        // That run finished setup; start again for the real check.
        std::fs::remove_file(sys.root.join(MARKER)).unwrap();

        let r = helper(
            &sys,
            "finish",
            &json!({ "agents": ["claude-code", "codex"], "sign_in": ["codex", "opencode"] }),
        )
        .unwrap();
        assert_eq!(r["installing"], json!(["claude-code", "codex"]));
        assert_eq!(r["sign_in"], json!(["codex"]), "only picked agents sign in");
        let saved: Value = serde_json::from_str(
            &std::fs::read_to_string(sys.root.join("home/alex/.config/wixzel/agents.json"))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(saved, r);
        let l = log(&sys);
        assert!(l.contains("/usr/bin/systemd-run --no-block --collect --unit=wixzel-agent-install-claude-code --uid=1000 --gid=1000 --setenv=HOME=/home/alex"), "{l}");
        for id in ["claude-code", "codex"] {
            assert!(
                l.contains(&format!(
                    "--unit=wixzel-agent-install-{id} --uid=1000 --gid=1000 --setenv=HOME=/home/alex"
                )),
                "{l}"
            );
            assert!(
                l.contains(&format!("/bin/sh -c {INSTALL} sh {id}\n")),
                "{l}"
            );
        }
        assert!(INSTALL.contains("exec /usr/bin/wx agent install \"$1\""));
        assert!(!l.contains("install-opencode"), "only picked agents: {l}");
        assert!(
            sys.root
                .join("home/alex/.cache/wixzel/agent-install.log")
                .exists()
        );
        let conf = std::fs::read_to_string(sys.root.join(AUTOLOGIN)).unwrap();
        assert!(
            conf.contains(
                "ExecStart=\nExecStart=greetd --config /run/wixzel/greetd-welcome.toml\n"
            ),
            "{conf}"
        );
        // Once: greetd's initial session is alex's desktop; after it, the
        // login screen.
        let once = std::fs::read_to_string(sys.root.join(AUTOLOGIN_ONCE)).unwrap();
        assert!(
            once.contains("[initial_session]\ncommand = \"start-hyprland\"\nuser = \"alex\"\n"),
            "{once}"
        );
        assert!(once.contains("user = \"wx-greeter\""), "{once}");
        assert!(
            once.contains("runfile = \"/run/wixzel/greetd.run\""),
            "{once}"
        );
        assert!(sys.done());

        // Once done, the helper (and so the sudo rule) does nothing.
        for (action, input) in [
            ("locale", json!({ "locale": "en_US.UTF-8", "layout": "us" })),
            (
                "account",
                json!({ "full_name": "X", "username": "x", "password": "x" }),
            ),
            ("finish", json!({ "agents": [], "sign_in": [] })),
        ] {
            assert_eq!(
                helper(&sys, action, &input).unwrap_err(),
                "Setup is already done."
            );
        }
    }

    #[test]
    fn a_symlinked_home_folder_cant_redirect_a_write() {
        let sys = temp_root("symlink");
        make(&sys, "alex", "pw").unwrap();
        // ~/.config/wixzel pointing at a root-owned folder.
        std::fs::create_dir_all(sys.root.join("etc/sudoers.d")).unwrap();
        std::os::unix::fs::symlink(
            sys.root.join("etc/sudoers.d"),
            sys.root.join("home/alex/.config/wixzel"),
        )
        .unwrap();
        assert!(helper(&sys, "finish", &json!({ "agents": [], "sign_in": [] })).is_err());
        assert!(
            std::fs::read_dir(sys.root.join("etc/sudoers.d"))
                .unwrap()
                .next()
                .is_none()
        );
        assert!(!sys.done());
    }

    #[test]
    fn the_tables_match_the_approved_screens() {
        // ui/welcome/welcome.slint's preview data, which the program replaces.
        let slint = include_str!("../../../ui/welcome/welcome.slint");
        for l in LANGUAGES {
            assert!(
                slint.contains(&format!(
                    "{{ name: \"{}\", native: \"{}\", font: \"{}\" }}",
                    l.name, l.native, l.font
                )),
                "{}",
                l.name
            );
        }
        for k in LAYOUTS {
            assert!(slint.contains(&format!("\"{}\"", k.name)), "{}", k.name);
        }
        // The wallpapers, in Settings' order (ui/settings/app.slint).
        let settings = include_str!("../../../ui/settings/app.slint");
        let order = |text: &str| -> Vec<usize> {
            WALLPAPERS
                .iter()
                .map(|w| {
                    text.find(&format!("file: \"{w}\""))
                        .unwrap_or_else(|| panic!("{w}"))
                })
                .collect()
        };
        for text in [slint, settings] {
            let at = order(text);
            assert!(at.windows(2).all(|p| p[0] < p[1]), "{at:?}");
        }
        for a in AGENTS {
            assert!(
                slint.contains(&format!(
                    "id: \"{}\", name: \"{}\", vendor: \"{}\", about: \"{}\", selected: {}",
                    a.id, a.name, a.vendor, a.about, a.default
                )),
                "{}",
                a.id
            );
        }
        // "Where should Wixzel think?": the accounts, in the screen's order.
        let mut last = 0;
        for c in CLOUDS {
            let at = slint
                .find(&format!(
                    "id: \"{}\", name: \"{}\", line: \"{}\", sign-in: {}",
                    c.id, c.name, c.line, c.sign_in
                ))
                .unwrap_or_else(|| panic!("{}", c.id));
            assert!(at > last, "{}", c.id);
            last = at;
        }
    }

    #[test]
    fn every_language_has_a_name_a_locale_and_a_keyboard() {
        assert_eq!(LANGUAGES.len(), 23);
        for (i, l) in LANGUAGES.iter().enumerate() {
            assert!(!l.name.is_empty() && !l.native.trim().is_empty(), "{i}");
            assert!(
                l.locale.ends_with(".UTF-8")
                    && l.locale.len() == "xx_XX.UTF-8".len()
                    && l.locale.as_bytes()[2] == b'_',
                "{}",
                l.locale
            );
            assert!(
                LANGUAGES[..i]
                    .iter()
                    .all(|o| o.locale != l.locale && o.name != l.name),
                "{} twice",
                l.name
            );
            let k = keyboard_for(i);
            assert_eq!(LAYOUTS[k].name, l.keyboard, "{}'s keyboard", l.name);
            // A font only where Manrope can't draw it.
            assert_eq!(
                l.font.is_empty(),
                l.native
                    .chars()
                    .all(|c| (c as u32) < 0x0590 || (0x1E00..0x1F00).contains(&(c as u32))),
                "{}",
                l.name
            );
        }
        assert_eq!(keyboard_for(LANGUAGES.len()), 0, "out of range is US");
        let ar = LANGUAGES.iter().find(|l| l.name == "Arabic").unwrap();
        assert_eq!(ar.locale, "ar_EG.UTF-8");
    }

    #[test]
    fn layouts_are_well_formed_xkb() {
        let xkb = |s: &str| s.chars().all(|c| c.is_ascii_lowercase() || c == ',');
        for (i, k) in LAYOUTS.iter().enumerate() {
            assert!(!k.name.is_empty() && !k.layout.is_empty(), "{i}");
            assert!(xkb(k.layout) && xkb(k.variant), "{}", k.name);
            let n = k.layout.split(',').count();
            assert!(n <= 2, "{}", k.name);
            if !k.variant.is_empty() {
                assert_eq!(
                    k.variant.split(',').count(),
                    n,
                    "{}: a variant per layout",
                    k.name
                );
            }
            // Two layouts: US first, so the account can be typed.
            if n == 2 {
                assert!(k.layout.starts_with("us,"), "{}", k.name);
                assert_eq!(k.options(), SWITCH_LAYOUTS);
            } else {
                assert_eq!(k.options(), "");
            }
            assert!(
                LAYOUTS[..i]
                    .iter()
                    .all(|o| o.name != k.name && (o.layout, o.variant) != (k.layout, k.variant)),
                "{} twice",
                k.name
            );
            assert!(std::ptr::eq(find_layout(k.layout, k.variant).unwrap(), k));
        }
        assert_eq!(LAYOUTS[0].layout, "us");
        assert!(find_layout("us,in", ",xyz").is_none());
    }

    #[test]
    fn a_two_layout_keyboard_reaches_localed_and_hyprland() {
        let sys = temp_root("malayalam");
        helper(
            &sys,
            "locale",
            &json!({ "locale": "ml_IN.UTF-8", "layout": "us,in", "variant": ",mal" }),
        )
        .unwrap();
        assert_eq!(
            log(&sys),
            "/usr/bin/localectl set-locale LANG=ml_IN.UTF-8\n/usr/bin/localectl set-x11-keymap us,in  ,mal grp:alt_space_toggle\n"
        );
        for bad in [
            json!({ "locale": "ml_IN.UTF-8", "layout": "us,in", "variant": ",xyz" }),
            json!({ "locale": "ml_IN.UTF-8", "layout": "us,in", "variant": ",mal\"" }),
            json!({ "locale": "ml_IN.UTF-8", "layout": "in", "variant": "mal" }),
        ] {
            assert!(helper(&sys, "locale", &bad).is_err(), "{bad}");
        }
        make(&sys, "alex", "1").unwrap();
        let hypr =
            std::fs::read_to_string(sys.root.join("home/alex/.config/hypr/hyprland.lua")).unwrap();
        assert!(
            hypr.ends_with("hl.config({ input = { kb_layout = \"us,in\", kb_variant = \",mal\", kb_options = \"grp:alt_space_toggle\" } })\n"),
            "{hypr}"
        );
    }

    #[test]
    fn finish_records_where_wixzel_thinks_and_keeps_keys_from_agents() {
        use std::os::unix::fs::PermissionsExt;
        let sys = temp_root("models");
        make(&sys, "alex", "pw").unwrap();
        let key = "sk-or-v1-8f2c0000000000000000";
        for bad in [
            json!({ "agents": [], "think": "everywhere" }),
            json!({ "agents": [], "think": 2 }),
            json!({ "agents": [], "think": "both", "keys": ["openrouter"] }),
            json!({ "agents": [], "think": "both", "keys": { "../../.ssh/id": key } }),
            json!({ "agents": [], "think": "both", "keys": { "openrouter": "short" } }),
            json!({ "agents": [], "think": "both", "keys": { "openrouter": "sk with spaces in it" } }),
            json!({ "agents": [], "think": "both", "keys": { "openrouter": 42 } }),
        ] {
            let e = helper(&sys, "finish", &bad).unwrap_err();
            assert!(!e.contains(key), "the key is never echoed: {e}");
            assert!(!sys.done(), "{bad}");
        }
        let r = helper(
            &sys,
            "finish",
            &json!({ "agents": [], "think": "both", "keys": { "openrouter": format!(" {key}\n") } }),
        )
        .unwrap();
        assert_eq!(
            r["models"],
            json!({ "think": "both", "local": true, "cloud": ["openrouter"] })
        );
        assert!(!r.to_string().contains(key), "the record has no key: {r}");
        let cfg = sys.root.join("home/alex/.config/wixzel");
        let saved = std::fs::read_to_string(cfg.join("agents.json")).unwrap();
        assert!(!saved.contains(key), "{saved}");
        // Where wx-model reads it (config.rs keys_dir/key_file), 0600 in 0700.
        let file = cfg.join("keys/openrouter");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), format!("{key}\n"));
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&file), 0o600);
        assert_eq!(mode(&cfg.join("keys")), 0o700);
        assert!(!log(&sys).contains(key), "never in a command line");
        // Both, with a key: the account's small model first, then the local one.
        assert!(
            log(&sys).contains(&format!(
                "/bin/sh -c {MODEL_SETUP} sh {LOCAL_MODEL} openrouter both\n"
            )),
            "{}",
            log(&sys)
        );

        // Cloud only: no local download, the cloud step alone.
        let sys = temp_root("models-cloud");
        make(&sys, "alex", "pw").unwrap();
        helper(
            &sys,
            "finish",
            &json!({ "agents": [], "think": "cloud", "keys": { "openai": key, "gemini": key } }),
        )
        .unwrap();
        assert!(
            log(&sys).contains(&format!("/bin/sh -c {MODEL_SETUP} sh - openai cloud\n")),
            "{}",
            log(&sys)
        );

        // On this device only: no keys written, local only.
        let sys = temp_root("models-device");
        make(&sys, "alex", "pw").unwrap();
        let r = helper(
            &sys,
            "finish",
            &json!({ "agents": [], "think": "device", "keys": { "openai": key } }),
        )
        .unwrap();
        assert_eq!(
            r["models"],
            json!({ "think": "device", "local": true, "cloud": [] })
        );
        assert!(!sys.root.join("home/alex/.config/wixzel/keys").exists());
        // ...and the local model, installed in the background as the user.
        let l = log(&sys);
        assert!(
            l.contains(
                "--unit=wixzel-model-install --uid=1000 --gid=1000 --setenv=HOME=/home/alex"
            ),
            "{l}"
        );
        assert!(
            l.contains(&format!(
                "/bin/sh -c {MODEL_SETUP} sh {LOCAL_MODEL} - device\n"
            )),
            "{l}"
        );
        assert!(MODEL_SETUP.contains("exec /usr/bin/wx get install \"$1\""));
        assert!(
            MODEL_SETUP
                .contains("/usr/bin/wx model cloud use \"$2\" && /usr/bin/wx model offline \"$o\"")
        );
        assert!(
            crate::tests::shipped_catalogue_has(LOCAL_MODEL),
            "{LOCAL_MODEL} isn't in crates/wx/get-more.json"
        );

        // Cloud only, no key yet: recorded, not local.
        let m = Models::from_input(&json!({ "think": "cloud" }))
            .unwrap()
            .unwrap();
        assert_eq!(
            m.record(),
            json!({ "think": "cloud", "local": false, "cloud": [] })
        );
        // Left out (an older screen): nothing recorded.
        assert_eq!(Models::from_input(&json!({})).unwrap(), None);
        let sys = temp_root("models-none");
        make(&sys, "alex", "pw").unwrap();
        let r = helper(&sys, "finish", &json!({ "agents": [] })).unwrap();
        assert!(r.get("models").is_none(), "{r}");
    }

    #[test]
    fn keys_are_checked_without_being_repeated() {
        check_key("sk-ant-api03-abcdefgh").unwrap();
        check_key("  AIzaSyD-0123456789  ").unwrap();
        for bad in [
            "",
            "   ",
            "short",
            "has a space in it",
            "tab\there12345",
            "ключ-ключ-ключ",
            &"x".repeat(513),
        ] {
            let e = check_key(bad).unwrap_err();
            assert!(bad.trim().is_empty() || !e.contains(bad.trim()), "{e}");
        }
        assert_eq!(THINK, ["device", "cloud", "both"], "the cards' order");
    }

    #[test]
    fn finish_saves_the_look_where_settings_reads_it() {
        let sys = temp_root("look");
        make(&sys, "alex", "pw").unwrap();
        for bad in [
            json!({ "agents": [], "sign_in": [], "theme": "auto" }),
            json!({ "agents": [], "sign_in": [], "theme": true }),
            json!({ "agents": [], "sign_in": [], "theme": "dark\nx" }),
            json!({ "agents": [], "sign_in": [], "wallpaper": "../../etc/passwd" }),
            json!({ "agents": [], "sign_in": [], "wallpaper": "pastel-sea.jpg" }),
            json!({ "agents": [], "sign_in": [], "wallpaper": 3 }),
        ] {
            assert!(helper(&sys, "finish", &bad).is_err(), "{bad}");
            assert!(!sys.done(), "{bad}");
        }
        helper(
            &sys,
            "finish",
            &json!({ "agents": [], "sign_in": [], "theme": "dark", "wallpaper": "dusk-shore" }),
        )
        .unwrap();
        let cfg = sys.root.join("home/alex/.config/wixzel");
        assert_eq!(
            std::fs::read_to_string(cfg.join("theme")).unwrap(),
            "dark\n"
        );
        assert_eq!(
            std::fs::read_to_string(cfg.join("wallpaper")).unwrap(),
            "dusk-shore\n"
        );
        assert!(sys.done());

        // Left out: nothing written, so the desktop's defaults stay.
        let sys = temp_root("look-default");
        make(&sys, "alex", "pw").unwrap();
        helper(&sys, "finish", &json!({ "agents": [], "sign_in": [] })).unwrap();
        let cfg = sys.root.join("home/alex/.config/wixzel");
        assert!(!cfg.join("theme").exists() && !cfg.join("wallpaper").exists());
        assert_eq!(
            Look::from_input(&json!({ "theme": null })).unwrap(),
            Look::default()
        );
    }
}
