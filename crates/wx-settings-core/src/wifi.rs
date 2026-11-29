//! Wi-Fi through NetworkManager (`nmcli`), for the `settings` provider:
//! on or off, the saved and nearby networks, joining and forgetting.
//!
//! A network name from an agent is used only when it equals a name nmcli
//! itself listed, and then only as one argument. A new secured network
//! isn't joined at all: its password is a secret, typed by the user in
//! Settings › Wi-Fi (ADR-0020).

use crate::Run;

/// How long nmcli waits for a connection, in seconds.
pub const WAIT: &str = "12";
/// Most nearby networks listed.
pub const MAX_NEARBY: usize = 30;
/// Most saved networks listed.
pub const MAX_SAVED: usize = 50;

/// One line of `nmcli -t` output: fields at `:`, with `\:` and `\\` read
/// back as `:` and `\`.
pub fn split_terse(line: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(n) = chars.next() {
                    out.last_mut().expect("never empty").push(n);
                }
            }
            ':' => out.push(String::new()),
            c => out.last_mut().expect("never empty").push(c),
        }
    }
    out
}

/// A network in range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nearby {
    pub ssid: String,
    /// 0 to 100.
    pub signal: u8,
    /// It asks for a password (or more).
    pub secure: bool,
    /// The one in use now.
    pub in_use: bool,
}

/// `nmcli -t -f IN-USE,SSID,SIGNAL,SECURITY device wifi list`: each name
/// once (the one in use, else the strongest), hidden ones left out.
pub fn parse_nearby(out: &str) -> Vec<Nearby> {
    let mut list: Vec<Nearby> = Vec::new();
    for line in out.lines() {
        let f = split_terse(line);
        if f.len() < 4 || f[1].is_empty() || !is_usable_name(&f[1]) {
            continue;
        }
        let n = Nearby {
            ssid: f[1].clone(),
            signal: f[2].trim().parse::<u8>().unwrap_or(0).min(100),
            secure: !matches!(f[3].trim(), "" | "--"),
            in_use: f[0].trim() == "*",
        };
        match list.iter_mut().find(|o| o.ssid == n.ssid) {
            Some(o) => {
                if n.in_use || (!o.in_use && n.signal > o.signal) {
                    *o = n;
                }
            }
            None => list.push(n),
        }
    }
    list.sort_by(|a, b| b.in_use.cmp(&a.in_use).then(b.signal.cmp(&a.signal)));
    list.truncate(MAX_NEARBY);
    list
}

/// The Wi-Fi connections in `nmcli -t -f NAME,TYPE connection show`.
pub fn parse_saved(out: &str) -> Vec<String> {
    let mut names: Vec<String> = out
        .lines()
        .map(split_terse)
        .filter(|f| f.len() >= 2 && f[1].trim() == "802-11-wireless")
        .map(|f| f[0].clone())
        .filter(|n| is_usable_name(n))
        .collect();
    names.dedup();
    names.truncate(MAX_SAVED);
    names
}

/// `nmcli -t radio wifi`: `enabled` or `disabled`.
pub fn parse_radio(out: &str) -> Option<bool> {
    match out.trim() {
        "enabled" => Some(true),
        "disabled" => Some(false),
        _ => None,
    }
}

/// Whether a name can be used at all: 1 to 32 bytes (what Wi-Fi allows),
/// no control characters, and nothing nmcli could read as an option.
pub fn is_usable_name(ssid: &str) -> bool {
    !ssid.is_empty()
        && ssid.len() <= 32
        && !ssid.starts_with('-')
        && !ssid.chars().any(char::is_control)
}

/// Wi-Fi as NetworkManager sees it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct State {
    pub on: bool,
    pub saved: Vec<String>,
    pub nearby: Vec<Nearby>,
}

impl State {
    /// The network in use, if any.
    pub fn connected(&self) -> Option<&str> {
        self.nearby
            .iter()
            .find(|n| n.in_use)
            .map(|n| n.ssid.as_str())
    }
}

/// Reads the radio, the saved networks and (when it's on) the nearby ones.
/// The list is the last scan's: asking for a new one needs polkit, and a
/// join only needs a network NetworkManager already knows.
pub fn read(run: &dyn Run) -> Result<State, String> {
    let radio = run
        .run("nmcli", &["-t", "radio", "wifi"])
        .map_err(|e| format!("Wi-Fi isn't available: {}", crate::first_line(&e)))?;
    let on = parse_radio(&radio).ok_or("Wi-Fi isn't available: nmcli didn't say")?;
    let saved = run
        .run("nmcli", &["-t", "-f", "NAME,TYPE", "connection", "show"])
        .map(|o| parse_saved(&o))
        .unwrap_or_default();
    let nearby = if on {
        run.run(
            "nmcli",
            &[
                "-t",
                "-f",
                "IN-USE,SSID,SIGNAL,SECURITY",
                "device",
                "wifi",
                "list",
                "--rescan",
                "no",
            ],
        )
        .map(|o| parse_nearby(&o))
        .unwrap_or_default()
    } else {
        Vec::new()
    };
    Ok(State { on, saved, nearby })
}

/// Why a network can't be joined or forgotten.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// Neither saved nor nearby.
    NotFound,
    /// A secured network that isn't saved: the user types its password.
    NeedsPassword,
    /// Wi-Fi is off.
    Off,
}

/// nmcli's arguments to join `ssid`: a saved connection, or an open network
/// in range. The name is one argument, after `id` or `connect`.
pub fn join_args(state: &State, ssid: &str) -> Result<Vec<String>, Refusal> {
    if !state.on {
        return Err(Refusal::Off);
    }
    let name = |s: &str| s.to_owned();
    if let Some(saved) = state.saved.iter().find(|s| *s == ssid) {
        return Ok(vec![
            name("-w"),
            name(WAIT),
            name("connection"),
            name("up"),
            name("id"),
            saved.clone(),
        ]);
    }
    match state.nearby.iter().find(|n| n.ssid == ssid) {
        Some(n) if n.secure => Err(Refusal::NeedsPassword),
        Some(n) => Ok(vec![
            name("-w"),
            name(WAIT),
            name("device"),
            name("wifi"),
            name("connect"),
            n.ssid.clone(),
        ]),
        None => Err(Refusal::NotFound),
    }
}

/// nmcli's arguments to forget a saved network.
pub fn forget_args(state: &State, ssid: &str) -> Result<Vec<String>, Refusal> {
    let saved = state
        .saved
        .iter()
        .find(|s| *s == ssid)
        .ok_or(Refusal::NotFound)?;
    Ok(vec![
        "connection".into(),
        "delete".into(),
        "id".into(),
        saved.clone(),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str =
        "*:Home\\:5G:82:WPA2\n:Cafe:60:\n:Cafe:75:\n:Office:40:WPA2 802.1X\n::30:WPA2\n:-o:20:\n";

    #[test]
    fn reads_terse_fields() {
        assert_eq!(split_terse("a\\:b:c\\\\d:"), ["a:b", "c\\d", ""]);
    }

    #[test]
    fn lists_each_network_once_with_the_one_in_use_first() {
        let n = parse_nearby(LIST);
        let names: Vec<&str> = n.iter().map(|n| n.ssid.as_str()).collect();
        assert_eq!(names, ["Home:5G", "Cafe", "Office"]);
        assert!(n[0].in_use && n[0].secure);
        assert_eq!((n[1].signal, n[1].secure), (75, false));
    }

    #[test]
    fn reads_saved_networks_and_the_radio() {
        let out = "Home\\:5G:802-11-wireless\nWired connection 1:802-3-ethernet\nlo:loopback\n";
        assert_eq!(parse_saved(out), ["Home:5G"]);
        assert_eq!(parse_radio("enabled\n"), Some(true));
        assert_eq!(parse_radio("disabled"), Some(false));
        assert_eq!(parse_radio("missing"), None);
    }

    fn state() -> State {
        State {
            on: true,
            saved: vec!["Home; rm -rf ~".into()],
            nearby: parse_nearby(LIST),
        }
    }

    #[test]
    fn joins_saved_or_open_networks_only() {
        let s = state();
        assert_eq!(
            join_args(&s, "Home; rm -rf ~").unwrap(),
            ["-w", WAIT, "connection", "up", "id", "Home; rm -rf ~"]
        );
        assert_eq!(
            join_args(&s, "Cafe").unwrap(),
            ["-w", WAIT, "device", "wifi", "connect", "Cafe"]
        );
        assert_eq!(join_args(&s, "Office"), Err(Refusal::NeedsPassword));
        assert_eq!(join_args(&s, "Nowhere"), Err(Refusal::NotFound));
        assert_eq!(join_args(&s, "-o"), Err(Refusal::NotFound));
        let off = State {
            on: false,
            ..state()
        };
        assert_eq!(join_args(&off, "Cafe"), Err(Refusal::Off));
    }

    #[test]
    fn forgets_saved_networks_only() {
        let s = state();
        assert_eq!(
            forget_args(&s, "Home; rm -rf ~").unwrap(),
            ["connection", "delete", "id", "Home; rm -rf ~"]
        );
        assert_eq!(forget_args(&s, "Cafe"), Err(Refusal::NotFound));
    }

    #[test]
    fn names_nmcli_could_misread_are_never_used() {
        let long = "x".repeat(33);
        for bad in ["", "-h", "--help", "a\nb", long.as_str()] {
            assert!(!is_usable_name(bad), "{bad:?}");
        }
        assert!(is_usable_name("Home; rm -rf ~"));
    }
}
