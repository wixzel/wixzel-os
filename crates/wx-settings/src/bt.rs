//! Bluetooth for Settings: reading `bluetoothctl`'s answers, and the
//! pairing agent's questions (R2.13 in docs/milestones/m4-pi-issues.md).
//!
//! The lists come from one-shot calls (`bluetoothctl show`, `devices`,
//! `devices Paired`, `devices Connected`, `info <mac>`), parsed the way the
//! dock's quick settings parse them (crates/wx-shell/src/status.rs). The
//! pairing agent is bluetoothctl's own (`agent KeyboardDisplay`), run in a
//! terminal while the page is open; [`AgentParser`] reads what it prints.

/// `bluetoothctl show`: whether the adapter is powered; None when there's
/// no adapter (or no BlueZ).
pub fn powered(show: &str) -> Option<bool> {
    let s = strip_ansi(show);
    if !s.contains("Controller") {
        return None;
    }
    Some(s.lines().any(|l| l.trim() == "Powered: yes"))
}

/// A Bluetooth address, `AA:BB:CC:DD:EE:FF`.
pub fn is_mac(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 17
        && b.iter().enumerate().all(|(i, c)| {
            if i % 3 == 2 {
                *c == b':'
            } else {
                c.is_ascii_hexdigit()
            }
        })
}

/// `Device AA:BB:CC:DD:EE:FF Name` lines: the address and the name.
pub fn parse_device_list(text: &str) -> Vec<(String, String)> {
    strip_ansi(text)
        .lines()
        .filter_map(|l| {
            let rest = l.trim().strip_prefix("Device ")?;
            let (mac, name) = rest.split_once(' ').unwrap_or((rest, ""));
            is_mac(mac).then(|| (mac.to_owned(), name.trim().to_owned()))
        })
        .collect()
}

/// A device BlueZ hasn't learnt the name of: it lists its address as its
/// name (`AA-BB-CC-DD-EE-FF`). Settings doesn't list those.
pub fn unnamed(mac: &str, name: &str) -> bool {
    let n = name.trim();
    n.is_empty() || n.replace('-', ":").eq_ignore_ascii_case(mac)
}

/// What `bluetoothctl info <mac>` says that the page shows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Info {
    /// BlueZ's icon name: `input-keyboard`, `audio-headset`, `phone`…
    pub icon: String,
    /// 0 to 100, when the device reports it.
    pub battery: Option<u8>,
}

pub fn parse_info(text: &str) -> Info {
    let mut info = Info::default();
    for l in strip_ansi(text).lines() {
        let l = l.trim();
        if let Some(v) = l.strip_prefix("Icon:") {
            info.icon = v.trim().to_owned();
        } else if let Some(v) = l.strip_prefix("Battery Percentage:") {
            // "0x50 (80)"
            info.battery = v
                .split_once('(')
                .and_then(|(_, r)| r.split_once(')'))
                .and_then(|(n, _)| n.trim().parse::<u8>().ok())
                .filter(|n| *n <= 100);
        }
    }
    info
}

/// Which picture a row gets (app.slint `bt-icon`): 0 Bluetooth, 1 keyboard,
/// 2 headphones or speaker, 3 computer, 4 screen.
pub fn icon_kind(icon: &str) -> i32 {
    match icon {
        "input-keyboard" => 1,
        i if i.starts_with("audio-") => 2,
        "computer" => 3,
        "video-display" => 4,
        _ => 0,
    }
}

/// A paired device's second line: "Connected · battery 80%", "Not connected".
pub fn mine_detail(connected: bool, battery: Option<u8>) -> String {
    match (connected, battery) {
        (true, Some(b)) => format!("Connected · battery {b}%"),
        (true, None) => "Connected".into(),
        (false, _) => "Not connected".into(),
    }
}

/// A six-digit code as the dialog shows it: `482 913`.
pub fn spaced(code: &str) -> String {
    let c = code.trim();
    if c.len() == 6 && c.bytes().all(|b| b.is_ascii_digit()) {
        format!("{} {}", &c[..3], &c[3..])
    } else {
        c.to_owned()
    }
}

/// What a failed `pair` means, in plain words.
pub fn pair_error(reason: &str, name: &str) -> String {
    if reason.contains("AuthenticationCanceled") {
        format!("Pairing with {name} was cancelled.")
    } else if reason.contains("AuthenticationFailed") || reason.contains("AuthenticationRejected") {
        format!("{name} didn't accept the code. Try again.")
    } else if reason.contains("ConnectionAttemptFailed")
        || reason.contains("Page Timeout")
        || reason.contains("AuthenticationTimeout")
        || reason.contains("not available")
    {
        format!("Couldn't reach {name}. Make sure it's on and ready to pair.")
    } else {
        format!("Couldn't pair with {name}.")
    }
}

/// What a failed `connect` means.
pub fn connect_error(name: &str) -> String {
    format!("Couldn't connect to {name}. Make sure it's on and nearby.")
}

// ---------------------------------------------------------------- agent

/// What bluetoothctl's agent (and its `pair` command) printed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentEvent {
    /// "Confirm passkey 482913 (yes/no):": both sides show this code; answer
    /// yes (Pair) or no (Cancel).
    Confirm(String),
    /// "Passkey: 730156" or "PIN code: 0000": type this on the device.
    Show(String),
    /// "Enter passkey (number in 0-999999):": the device wants a number
    /// typed on it; Settings picks one, answers with it and shows it.
    AskPasskey,
    /// "Enter PIN code:": the same, for older keyboards.
    AskPin,
    /// "Accept pairing (yes/no):".
    Authorize,
    /// "Authorize service <uuid> (yes/no):", with the service.
    AuthorizeService(String),
    /// "Request canceled": the device gave up.
    Canceled,
    /// "Pairing successful".
    Paired,
    /// "Failed to pair: org.bluez.Error.AuthenticationFailed".
    PairFailed(String),
}

/// Reads bluetoothctl's terminal output as it comes, in pieces. Its
/// questions end without a newline, so the unfinished last line is read
/// too. readline draws a waiting question again whenever something else is
/// printed, so the same thing twice in a row is reported once (until the
/// pairing ends, or [`AgentParser::answered`]).
#[derive(Debug, Default)]
pub struct AgentParser {
    raw: String,
    last: Option<AgentEvent>,
}

impl AgentParser {
    pub fn feed(&mut self, chunk: &str) -> Vec<AgentEvent> {
        self.raw.push_str(chunk);
        let mut out = Vec::new();
        // Whole lines (readline ends them with \r\n, or redraws with \r).
        while let Some(i) = self.raw.find(['\n', '\r']) {
            let line: String = self.raw.drain(..=i).collect();
            self.line(&strip_ansi(&line), &mut out);
        }
        // An escape cut in half waits for the rest.
        if !self.raw.ends_with('\u{1b}') && !ends_in_open_escape(&self.raw) {
            let tail = strip_ansi(&self.raw);
            if is_question(&tail) {
                self.raw.clear();
                self.line(&tail, &mut out);
            }
        }
        // Don't grow without end on output with no line breaks.
        if self.raw.len() > 8192 {
            self.raw.clear();
        }
        out
    }

    /// Forget the question asked last (it was answered).
    pub fn answered(&mut self) {
        self.last = None;
    }

    fn line(&mut self, l: &str, out: &mut Vec<AgentEvent>) {
        let Some(e) = parse_agent_line(l) else { return };
        let ends = matches!(
            e,
            AgentEvent::Paired | AgentEvent::PairFailed(_) | AgentEvent::Canceled
        );
        if !ends && self.last.as_ref() == Some(&e) {
            return;
        }
        self.last = if ends { None } else { Some(e.clone()) };
        out.push(e);
    }
}

/// A question bluetoothctl is waiting on (nothing typed after it yet).
fn is_question(l: &str) -> bool {
    let t = l.trim_end();
    (t.ends_with("(yes/no):")
        && (t.contains("Confirm passkey")
            || t.contains("Accept pairing")
            || t.contains("Authorize service")))
        || (t.ends_with(':') && (t.contains("Enter passkey") || t.contains("Enter PIN code")))
}

fn parse_agent_line(l: &str) -> Option<AgentEvent> {
    let t = l.trim();
    if t.is_empty() {
        return None;
    }
    if is_question(t) {
        if let Some(i) = t.find("Confirm passkey ") {
            let code: String = t[i + 16..]
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            return (!code.is_empty()).then_some(AgentEvent::Confirm(code));
        }
        if t.contains("Enter passkey") {
            return Some(AgentEvent::AskPasskey);
        }
        if t.contains("Enter PIN code") {
            return Some(AgentEvent::AskPin);
        }
        if t.contains("Accept pairing") {
            return Some(AgentEvent::Authorize);
        }
        let service = t
            .split_once("Authorize service")
            .map(|(_, r)| r.trim_end().trim_end_matches("(yes/no):").trim())
            .unwrap_or("");
        return Some(AgentEvent::AuthorizeService(service.to_owned()));
    }
    if let Some(i) = t.find("[agent] Passkey: ") {
        let code: String = t[i + 17..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        return (!code.is_empty()).then_some(AgentEvent::Show(code));
    }
    if let Some(i) = t.find("[agent] PIN code: ") {
        let code = t[i + 18..].trim();
        return (!code.is_empty()).then(|| AgentEvent::Show(code.to_owned()));
    }
    if t.contains("Request canceled") {
        return Some(AgentEvent::Canceled);
    }
    if t.contains("Pairing successful") {
        return Some(AgentEvent::Paired);
    }
    if let Some(i) = t.find("Failed to pair") {
        let why = t[i + 14..].trim_start_matches(':').trim();
        return Some(AgentEvent::PairFailed(why.to_owned()));
    }
    None
}

/// Whether the text ends inside an escape sequence (`ESC [ 0 ;`).
fn ends_in_open_escape(s: &str) -> bool {
    match s.rfind('\u{1b}') {
        Some(i) => {
            let rest = &s[i + 1..];
            if let Some(csi) = rest.strip_prefix('[') {
                !csi.chars().any(|c| ('\u{40}'..='\u{7e}').contains(&c))
            } else {
                rest.is_empty()
            }
        }
        None => false,
    }
}

/// The text without terminal colours and control characters (bluetoothctl
/// colours its tags, and readline adds its own).
pub fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '\u{1b}' {
            match it.next() {
                // CSI: parameters, then one final byte.
                Some('[') => {
                    for d in it.by_ref() {
                        if ('\u{40}'..='\u{7e}').contains(&d) {
                            break;
                        }
                    }
                }
                // OSC: up to BEL or ESC \.
                Some(']') => {
                    let mut esc = false;
                    for d in it.by_ref() {
                        if d == '\u{7}' {
                            break;
                        }
                        if d == '\u{1b}' {
                            esc = true;
                            break;
                        }
                    }
                    if esc {
                        it.next();
                    }
                }
                _ => {}
            }
        } else if c == '\n' || c == '\t' || !c.is_control() {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_adapter() {
        let show = "Controller 2C:CF:67:00:00:01 (public)\n\tName: wixzel\n\tPowered: yes\n\tDiscoverable: no\n";
        assert_eq!(powered(show), Some(true));
        assert_eq!(
            powered("Controller 2C:CF:67:00:00:01 (public)\n\tPowered: no\n"),
            Some(false)
        );
        assert_eq!(powered("No default controller available\n"), None);
        assert_eq!(powered(""), None);
    }

    #[test]
    fn reads_device_lists() {
        let t = "Device 11:22:33:44:55:66 Keychron K3\nDevice AA:BB:CC:DD:EE:FF WH-1000XM5\n\
                 Device 12:34:56:78:9A:BC 12-34-56-78-9A-BC\n[NEW] Device 00:00:00:00:00:01 x\njunk\nDevice nope name\n";
        let d = parse_device_list(t);
        assert_eq!(d.len(), 3);
        assert_eq!(d[0], ("11:22:33:44:55:66".into(), "Keychron K3".into()));
        assert!(unnamed(&d[2].0, &d[2].1));
        assert!(!unnamed(&d[0].0, &d[0].1));
        assert!(unnamed("11:22:33:44:55:66", ""));
        // Colours are dropped.
        let c = parse_device_list("\u{1b}[0;94mDevice\u{1b}[0m 11:22:33:44:55:66 Pixel 9\n");
        assert_eq!(c, vec![("11:22:33:44:55:66".into(), "Pixel 9".into())]);
        assert!(is_mac("aa:bb:cc:dd:ee:ff"));
        for bad in [
            "",
            "AA:BB:CC:DD:EE",
            "AA-BB-CC-DD-EE-FF",
            "GG:BB:CC:DD:EE:FF",
            "AA:BB:CC:DD:EE:FF;",
        ] {
            assert!(!is_mac(bad), "{bad}");
        }
    }

    #[test]
    fn reads_device_info() {
        let t = "Device AA:BB:CC:DD:EE:FF (public)\n\tName: WH-1000XM5\n\tIcon: audio-headset\n\tPaired: yes\n\
                 \tConnected: yes\n\tBattery Percentage: 0x50 (80)\n";
        assert_eq!(
            parse_info(t),
            Info {
                icon: "audio-headset".into(),
                battery: Some(80)
            }
        );
        assert_eq!(parse_info("\tIcon: input-keyboard\n").battery, None);
        assert_eq!(
            parse_info("\tBattery Percentage: 0xff (255)\n").battery,
            None
        );
        assert_eq!(icon_kind("input-keyboard"), 1);
        assert_eq!(icon_kind("audio-headphones"), 2);
        assert_eq!(icon_kind("computer"), 3);
        assert_eq!(icon_kind("video-display"), 4);
        assert_eq!(icon_kind("phone"), 0);
        assert_eq!(icon_kind(""), 0);
        assert_eq!(mine_detail(true, Some(80)), "Connected · battery 80%");
        assert_eq!(mine_detail(true, None), "Connected");
        assert_eq!(mine_detail(false, Some(5)), "Not connected");
    }

    #[test]
    fn words_for_codes_and_failures() {
        assert_eq!(spaced("482913"), "482 913");
        assert_eq!(spaced("0000"), "0000");
        assert_eq!(
            pair_error("org.bluez.Error.AuthenticationFailed", "Pixel 9"),
            "Pixel 9 didn't accept the code. Try again."
        );
        assert_eq!(
            pair_error("org.bluez.Error.AuthenticationCanceled", "Pixel 9"),
            "Pairing with Pixel 9 was cancelled."
        );
        assert_eq!(
            pair_error("org.bluez.Error.ConnectionAttemptFailed Page Timeout", "K3"),
            "Couldn't reach K3. Make sure it's on and ready to pair."
        );
        assert_eq!(
            pair_error("org.bluez.Error.Failed", "K3"),
            "Couldn't pair with K3."
        );
    }

    #[test]
    fn strips_colours_and_controls() {
        assert_eq!(
            strip_ansi(
                "\u{1b}[0;91m[agent]\u{1b}[0m Passkey: \u{1b}[1;30m12\u{1b}[1;37m3456\u{1b}[0m\r\n"
            ),
            "[agent] Passkey: 123456\n"
        );
        assert_eq!(
            strip_ansi("\u{1b}[?2004h[bluetooth]# \u{1}x\u{2}"),
            "[bluetooth]# x"
        );
        assert_eq!(strip_ansi("\u{1b}]0;title\u{7}ok"), "ok");
    }

    #[test]
    fn reads_a_phone_pairing() {
        let mut p = AgentParser::default();
        assert!(p.feed("[bluetooth]# pair 11:22:33:44:55:66\r\n").is_empty());
        assert!(
            p.feed("Attempting to pair with 11:22:33:44:55:66\r\n")
                .is_empty()
        );
        // The question arrives without a newline, in two pieces.
        assert!(
            p.feed("\u{1b}[0;91m[agent]\u{1b}[0m Confirm passk")
                .is_empty()
        );
        assert_eq!(
            p.feed("ey 482913 (yes/no): "),
            vec![AgentEvent::Confirm("482913".into())]
        );
        // readline draws it again when something else is printed: once only.
        assert!(
            p.feed("\r\u{1b}[K[CHG] Device 11:22:33:44:55:66 Bonded: yes\r\n[agent] Confirm passkey 482913 (yes/no): ")
                .is_empty()
        );
        p.answered();
        // Our answer, echoed, is not a new question.
        assert!(p.feed("yes\r\n").is_empty());
        assert_eq!(
            p.feed("[CHG] Device 11:22:33:44:55:66 Paired: yes\r\nPairing successful\r\n"),
            vec![AgentEvent::Paired]
        );
    }

    #[test]
    fn reads_a_keyboard_pairing_and_failures() {
        let mut p = AgentParser::default();
        assert_eq!(
            p.feed("\u{1b}[0;91m[agent]\u{1b}[0m Passkey: \u{1b}[1;37m730156\u{1b}[0m\r\n"),
            vec![AgentEvent::Show("730156".into())]
        );
        // The same code again as keys are typed: once only.
        assert!(
            p.feed("[agent] Passkey: \u{1b}[1;30m73\u{1b}[1;37m0156\u{1b}[0m\r\n")
                .is_empty()
        );
        assert_eq!(
            p.feed("Failed to pair: org.bluez.Error.AuthenticationFailed\r\n"),
            vec![AgentEvent::PairFailed(
                "org.bluez.Error.AuthenticationFailed".into()
            )]
        );
        assert_eq!(
            p.feed("[agent] PIN code: 0000\n"),
            vec![AgentEvent::Show("0000".into())]
        );
        assert_eq!(
            p.feed("[agent] Request canceled\n"),
            vec![AgentEvent::Canceled]
        );
        assert_eq!(
            p.feed("[agent] Enter passkey (number in 0-999999): "),
            vec![AgentEvent::AskPasskey]
        );
        p.answered();
        assert_eq!(p.feed("[agent] Enter PIN code: "), vec![AgentEvent::AskPin]);
        p.answered();
        assert_eq!(
            p.feed("[agent] Accept pairing (yes/no): "),
            vec![AgentEvent::Authorize]
        );
        p.answered();
        assert_eq!(
            p.feed("[agent] Authorize service 0000110d-0000-1000-8000-00805f9b34fb (yes/no): "),
            vec![AgentEvent::AuthorizeService(
                "0000110d-0000-1000-8000-00805f9b34fb".into()
            )]
        );
        // An escape cut in half waits for the rest.
        let mut q = AgentParser::default();
        assert!(
            q.feed("[agent] Confirm passkey 111222 (yes/no): \u{1b}[")
                .is_empty()
        );
        assert_eq!(q.feed("0m"), vec![AgentEvent::Confirm("111222".into())]);
        // Ordinary output is nothing.
        assert!(
            q.feed("[CHG] Controller 2C:CF:67:00:00:01 Discovering: yes\r\n[bluetooth]# ")
                .is_empty()
        );
    }
}
