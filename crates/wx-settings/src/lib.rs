//! What Settings reads and writes, apart from the window
//! (docs/milestones/m4-settings.md).

use std::path::Path;

use serde_json::Value;

pub mod agents;
pub mod bt;
pub mod search;
pub mod sound;
pub mod system;
pub mod voice;

// ---------------------------------------------------------------- display

/// One monitor, from `hyprctl monitors -j`.
#[derive(Debug, Clone, PartialEq)]
pub struct Monitor {
    pub name: String,
    pub make: String,
    pub model: String,
    /// The current mode.
    pub mode: Mode,
    pub scale: f64,
    /// What the monitor says it can show, as Hyprland lists them.
    pub modes: Vec<Mode>,
    /// Physical size in millimetres (0 when it didn't say).
    pub mm: (u32, u32),
    /// The monitor with the keyboard focus (where a new window opens).
    pub focused: bool,
    /// Room kept for the shell at each edge, in logical pixels: left, top,
    /// right, bottom (Hyprland's `reserved`).
    pub reserved: [u32; 4],
    /// Turned a quarter or three quarters (width and height swap).
    pub sideways: bool,
}

/// A size and refresh rate. `hz` is rounded to whole hertz, as the list
/// shows it and as the saved mode asks for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Mode {
    pub w: u32,
    pub h: u32,
    pub hz: u32,
}

impl Mode {
    /// Hyprland's mode syntax: `2560x1440@60`.
    pub fn spec(self) -> String {
        format!("{}x{}@{}", self.w, self.h, self.hz)
    }

    pub fn size_label(self) -> String {
        format!("{} × {}", self.w, self.h)
    }

    /// `2560x1440@59.95Hz`, `1920x1080@60`, or `1280x720`.
    pub fn parse(s: &str) -> Option<Mode> {
        let s = s.trim().trim_end_matches("Hz");
        let (size, rate) = match s.split_once('@') {
            Some((a, b)) => (a, Some(b)),
            None => (s, None),
        };
        let (w, h) = size.split_once('x')?;
        let w: u32 = w.parse().ok()?;
        let h: u32 = h.parse().ok()?;
        let hz = match rate {
            Some(r) => r
                .parse::<f64>()
                .ok()
                .filter(|r| *r > 0.0 && *r < 1000.0)?
                .round() as u32,
            None => 60,
        };
        ((1..=16384).contains(&w) && (1..=16384).contains(&h)).then_some(Mode { w, h, hz })
    }
}

/// The monitors in `hyprctl monitors -j` output, enabled ones only.
pub fn parse_monitors(json: &str) -> Vec<Monitor> {
    let Ok(Value::Array(list)) = serde_json::from_str::<Value>(json) else {
        return Vec::new();
    };
    list.iter()
        .filter(|m| !m["disabled"].as_bool().unwrap_or(false))
        .filter_map(|m| {
            let s = |k: &str| m[k].as_str().unwrap_or("").trim().to_owned();
            let u = |k: &str| m[k].as_u64().unwrap_or(0) as u32;
            let mode = Mode {
                w: u("width"),
                h: u("height"),
                hz: m["refreshRate"].as_f64().unwrap_or(60.0).round() as u32,
            };
            let modes = m["availableModes"]
                .as_array()
                .map(|a| a.iter().filter_map(|v| Mode::parse(v.as_str()?)).collect())
                .unwrap_or_default();
            Some(Monitor {
                name: s("name"),
                make: s("make"),
                model: s("model"),
                mode,
                scale: m["scale"].as_f64().unwrap_or(1.0),
                modes,
                mm: (u("physicalWidth"), u("physicalHeight")),
                focused: m["focused"].as_bool().unwrap_or(false),
                reserved: {
                    let r = |i: usize| m["reserved"][i].as_u64().unwrap_or(0) as u32;
                    [r(0), r(1), r(2), r(3)]
                },
                sideways: m["transform"].as_u64().unwrap_or(0) % 2 == 1,
            })
            .filter(|m| !m.name.is_empty())
        })
        .collect()
}

/// The make and model Hyprland reads from Wixzel's fallback EDID.
pub const FALLBACK_EDID: (&str, &str) = ("WXZ", "Monitor");

/// Rates offered for a size a monitor didn't describe, highest first.
pub const COMMON_RATES: &[u32] = &[144, 120, 100, 75, 60];

/// Sizes to offer a monitor that didn't describe itself.
pub const COMMON_SIZES: &[(u32, u32)] = &[
    (3840, 2160),
    (3440, 1440),
    (2560, 1440),
    (2560, 1080),
    (1920, 1200),
    (1920, 1080),
    (1680, 1050),
    (1600, 900),
    (1366, 768),
    (1280, 1024),
    (1280, 800),
    (1280, 720),
];

impl Monitor {
    /// No EDID reached the system: no make or model, no physical size, and
    /// only the kernel's fallback modes (nothing above 1024 × 768). Aqeel's
    /// MSI on the Pi 5 (2026-11-28) looked exactly like this.
    /// Or Wixzel's fallback EDID stands in for it (`wixzel-edid-fallback`),
    /// which lists only safe 60 Hz modes, so it's still undescribed.
    pub fn undescribed(&self) -> bool {
        self.fallback_edid()
            || (self.make.is_empty()
                && self.model.is_empty()
                && self.mm == (0, 0)
                && self.modes.iter().all(|m| m.w <= 1024 && m.h <= 768))
    }

    /// Whether this is Wixzel's fallback EDID
    /// (image/rpi5/rootfs/usr/lib/firmware/edid/wixzel-fallback.bin), loaded
    /// for a monitor that gave none.
    pub fn fallback_edid(&self) -> bool {
        self.make == FALLBACK_EDID.0 && self.model == FALLBACK_EDID.1
    }

    /// What to call it: its make and model, or its connector.
    pub fn label(&self) -> String {
        if self.fallback_edid() {
            return "Monitor".to_owned();
        }
        let name = format!("{} {}", self.make, self.model);
        let name = name.trim();
        if name.is_empty() {
            "Monitor".to_owned()
        } else {
            name.to_owned()
        }
    }

    /// The connector, as people read it: `HDMI-A-1` is "HDMI 1".
    pub fn connector(&self) -> String {
        let n = &self.name;
        if let Some(i) = n.strip_prefix("HDMI-A-") {
            format!("HDMI {i}")
        } else if let Some(i) = n.strip_prefix("DP-") {
            format!("DisplayPort {i}")
        } else {
            n.clone()
        }
    }

    /// The diagonal in inches, when the monitor gave its size.
    pub fn inches(&self) -> Option<u32> {
        let (w, h) = self.mm;
        (w > 0 && h > 0).then(|| ((f64::from(w).hypot(f64::from(h))) / 25.4).round() as u32)
    }

    /// Every size to offer, biggest first, each once. A monitor that didn't
    /// describe itself also gets the common sizes (tried as custom modes).
    pub fn sizes(&self) -> Vec<(u32, u32)> {
        let mut v: Vec<(u32, u32)> = self.modes.iter().map(|m| (m.w, m.h)).collect();
        if self.undescribed() {
            v.extend_from_slice(COMMON_SIZES);
        }
        v.push((self.mode.w, self.mode.h));
        v.sort_by(|a, b| (b.0 * b.1).cmp(&(a.0 * a.1)).then(b.0.cmp(&a.0)));
        v.dedup();
        v
    }

    /// Whether the monitor itself offered this size.
    pub fn offers(&self, w: u32, h: u32) -> bool {
        self.modes.iter().any(|m| m.w == w && m.h == h)
    }

    /// Whether the monitor itself offered this size at this rate.
    pub fn offers_rate(&self, w: u32, h: u32, hz: u32) -> bool {
        self.modes
            .iter()
            .any(|m| m.w == w && m.h == h && m.hz == hz)
    }

    /// The rate to start a size at: its best offered one, or 60 Hz for a
    /// size it didn't offer (safest; faster ones are picked by hand).
    pub fn start_rate(&self, w: u32, h: u32) -> u32 {
        self.modes
            .iter()
            .filter(|m| m.w == w && m.h == h)
            .map(|m| m.hz)
            .max()
            .unwrap_or(60)
    }

    /// Refresh rates for a size, highest first. A monitor that didn't
    /// describe itself also gets the usual rates (the MSI on the Pi gave no
    /// EDID, so 2560 × 1440 ran at 60 Hz with nothing faster to pick,
    /// 2026-11-28), each kept only if "Keep" is pressed. Else 60 Hz for a
    /// size it didn't offer.
    pub fn rates(&self, w: u32, h: u32) -> Vec<u32> {
        let mut r: Vec<u32> = self
            .modes
            .iter()
            .filter(|m| m.w == w && m.h == h)
            .map(|m| m.hz)
            .collect();
        if self.undescribed() {
            r.extend_from_slice(COMMON_RATES);
        } else if r.is_empty() {
            r.push(60);
        }
        r.sort_unstable_by(|a, b| b.cmp(a));
        r.dedup();
        r
    }

    /// The best size the monitor offers (the largest).
    pub fn best(&self) -> Option<(u32, u32)> {
        self.modes
            .iter()
            .map(|m| (m.w, m.h))
            .max_by_key(|(w, h)| (w * h, *w))
    }
}

impl Monitor {
    /// The screen's size in logical pixels (what windows are measured in).
    pub fn logical(&self) -> (u32, u32) {
        let s = if self.scale > 0.0 { self.scale } else { 1.0 };
        let (w, h) = if self.sideways {
            (self.mode.h, self.mode.w)
        } else {
            (self.mode.w, self.mode.h)
        };
        (
            (f64::from(w) / s).floor() as u32,
            (f64::from(h) / s).floor() as u32,
        )
    }
}

/// The monitor a new window opens on: the focused one, or the first.
pub fn focused(monitors: &[Monitor]) -> Option<&Monitor> {
    monitors.iter().find(|m| m.focused).or(monitors.first())
}

/// Kept clear around a window that's opened smaller than it wants.
pub const WINDOW_MARGIN: u32 = 24;
/// The title bar Hyprland draws above the window (hyprbars), with room.
pub const TITLE_BAR: u32 = 40;

/// A window's starting and smallest size, cut down to what fits on the
/// screen (with the shell's reserved room, the title bar and a margin):
/// 1200 × 860 ran off a 125 % screen (R2.5). None of the screen known:
/// what was asked for.
pub fn fit_window(
    screen: Option<&Monitor>,
    want: (u32, u32),
    min: (u32, u32),
) -> ((u32, u32), (u32, u32)) {
    let Some(m) = screen else {
        return (want, min);
    };
    let (lw, lh) = m.logical();
    let [l, t, r, b] = m.reserved;
    let room_w = lw.saturating_sub(l + r + 2 * WINDOW_MARGIN);
    let room_h = lh.saturating_sub(t + b + TITLE_BAR + 2 * WINDOW_MARGIN);
    // Never smaller than something that can still show a page.
    let w = want.0.min(room_w).max(480);
    let h = want.1.min(room_h).max(360);
    ((w, h), (min.0.min(w), min.1.min(h)))
}

/// Whether the monitor runs the mode that was asked for (Hyprland reports
/// 143.97 Hz for 144, so a hertz either way counts).
pub fn took(asked: Mode, now: Mode) -> bool {
    (asked.w, asked.h) == (now.w, now.h) && asked.hz.abs_diff(now.hz) <= 1
}

/// What to say when the monitor stayed on (or went back to) another mode.
pub fn refused_message(asked: Mode, now: Mode) -> String {
    if (asked.w, asked.h) != (now.w, now.h) {
        format!(
            "This monitor can't show {} here. It's back to {}.",
            asked.size_label(),
            now.size_label()
        )
    } else {
        format!(
            "This monitor can't run at {} Hz here. It's back to {} Hz.",
            asked.hz, now.hz
        )
    }
}

/// The scales "Size of everything" offers (the approved design).
pub const SCALES: &[f64] = &[1.0, 1.25, 1.5, 2.0];

/// The scale nearest `want` that Hyprland takes for a `w` × `h` mode: a
/// multiple of 1/120 that divides both sides into whole pixels. 150 % of
/// 2560 × 1440 isn't one (1706.67 wide), so it becomes 160 %.
pub fn clean_scale(w: u32, h: u32, want: f64) -> f64 {
    let target = (want * 120.0).round() as i64;
    let (w, h) = (i64::from(w) * 120, i64::from(h) * 120);
    let fits = |k: i64| k > 0 && w % k == 0 && h % k == 0;
    // Search outwards; prefer the larger scale on a tie.
    for d in 0..=120 {
        for k in [target + d, target - d] {
            if fits(k) {
                return k as f64 / 120.0;
            }
        }
    }
    1.0
}

/// One saved line of `~/.config/wixzel/display`.
#[derive(Debug, Clone, PartialEq)]
pub struct Saved {
    pub output: String,
    pub mode: Mode,
    pub scale: f64,
}

/// Connector names as the kernel makes them: `HDMI-A-1`, `DP-2`, `eDP-1`.
fn is_output_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 32 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// Reads the saved display choices; lines it can't read are skipped (the
/// desktop config skips them the same way).
pub fn parse_saved(text: &str) -> Vec<Saved> {
    text.lines()
        .filter_map(|l| {
            let l = l.trim();
            if l.starts_with('#') {
                return None;
            }
            let mut f = l.split_whitespace();
            let output = f.next().filter(|o| is_output_name(o))?.to_owned();
            let mode = Mode::parse(f.next()?)?;
            let scale: f64 = f
                .next()?
                .parse()
                .ok()
                .filter(|s: &f64| (0.5..=4.0).contains(s))?;
            Some(Saved {
                output,
                mode,
                scale,
            })
        })
        .collect()
}

/// The file's text with `s` set for its output, keeping the others.
pub fn with_saved(text: &str, s: &Saved) -> String {
    let mut out = String::from(
        "# Written by Settings (Display). One monitor per line:\n# connector  mode  scale\n",
    );
    for o in parse_saved(text).iter().filter(|o| o.output != s.output) {
        out.push_str(&line(o));
    }
    out.push_str(&line(s));
    out
}

fn line(s: &Saved) -> String {
    format!("{} {} {}\n", s.output, s.mode.spec(), fmt_scale(s.scale))
}

/// `1.25`, `1.6`, `2`: as short as it can be written exactly.
pub fn fmt_scale(s: f64) -> String {
    let t = format!("{s:.4}");
    t.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// "125 %", rounded.
pub fn percent(s: f64) -> String {
    format!("{}%", (s * 100.0).round() as u32)
}

// ---------------------------------------------------------------- network

/// The first address in `nmcli -t -f IP4.ADDRESS device show` output
/// (`IP4.ADDRESS[1]:192.168.1.24/24`), without its prefix length.
pub fn first_ip(out: &str) -> Option<String> {
    out.lines().find_map(|l| {
        let v = l.split_once(':')?.1.trim();
        let ip = v.split('/').next()?.trim();
        (!ip.is_empty()).then(|| ip.to_owned())
    })
}

/// "Connected · strong signal · 192.168.1.24".
pub fn connected_detail(bars: i32, ip: Option<&str>) -> String {
    let signal = match bars {
        3.. => "strong signal",
        2 => "good signal",
        _ => "weak signal",
    };
    match ip {
        Some(ip) => format!("Connected · {signal} · {ip}"),
        None => format!("Connected · {signal}"),
    }
}

// ---------------------------------------------------------------- about

/// The full name in `/etc/passwd` for `uid` (the comment field up to its
/// first comma), or the login name when there is none.
pub fn account_name(passwd: &str, uid: u32) -> Option<String> {
    passwd.lines().find_map(|l| {
        let f: Vec<&str> = l.split(':').collect();
        if f.len() < 7 || f[2].parse::<u32>().ok()? != uid {
            return None;
        }
        let full = f[4].split(',').next().unwrap_or("").trim();
        Some(if full.is_empty() { f[0] } else { full }.to_owned())
    })
}

/// `PRETTY_NAME`, or `NAME VERSION`, from os-release text.
pub fn os_version(os_release: &str) -> (String, String) {
    let get = |k: &str| {
        os_release.lines().find_map(|l| {
            let v = l.strip_prefix(k)?.strip_prefix('=')?;
            Some(v.trim().trim_matches('"').to_owned())
        })
    };
    let name = get("NAME").unwrap_or_else(|| "Wixzel OS".into());
    let version = get("VERSION")
        .or_else(|| get("VERSION_ID"))
        .unwrap_or_default();
    (name, version)
}

/// The board's name from `/proc/device-tree/model` ("Raspberry Pi 5 Model
/// B Rev 1.0", with a trailing NUL), shortened to "Raspberry Pi 5".
pub fn device_model(raw: &str) -> String {
    let m = raw.trim_end_matches('\0').trim();
    let m = m.split(" Model ").next().unwrap_or(m);
    m.to_owned()
}

/// Total memory from `/proc/meminfo`, in bytes.
pub fn mem_total(meminfo: &str) -> Option<u64> {
    meminfo.lines().find_map(|l| {
        let kb: u64 = l
            .strip_prefix("MemTotal:")?
            .trim()
            .strip_suffix("kB")?
            .trim()
            .parse()
            .ok()?;
        Some(kb * 1024)
    })
}

/// Memory as it's sold: a board whose kernel sees 7.9 GiB is an "8 GB"
/// board. Memory well short of a sold size (a VM's 4.8 GiB) is shown as is.
pub fn mem_label(bytes: u64) -> String {
    let gib = bytes as f64 / (1u64 << 30) as f64;
    match [1u32, 2, 4, 8, 16, 32, 64]
        .into_iter()
        .find(|g| gib <= f64::from(*g))
    {
        Some(g) if gib >= f64::from(g) * 0.85 => format!("{g} GB"),
        _ if gib < 10.0 => format!("{gib:.1} GB"),
        _ => format!("{} GB", gib.round() as u64),
    }
}

/// "6.1 GB", "58 GB": one decimal under 10.
pub fn gb(bytes: u64) -> String {
    let g = bytes as f64 / 1e9;
    if g < 10.0 {
        format!("{g:.1} GB")
    } else {
        format!("{} GB", g.round() as u64)
    }
}

/// Processor cores and the model name from `/proc/cpuinfo` (Arm boards
/// name the part as a hex id; the Pi 5's is the Cortex-A76).
pub fn processor(cpuinfo: &str) -> String {
    let cores = cpuinfo
        .lines()
        .filter(|l| l.starts_with("processor"))
        .count();
    let part = cpuinfo.lines().find_map(|l| {
        let v = l.strip_prefix("CPU part")?.split(':').nth(1)?.trim();
        Some(v.to_lowercase())
    });
    let name = cpuinfo.lines().find_map(|l| {
        l.strip_prefix("model name")?
            .split(':')
            .nth(1)
            .map(|v| v.trim().to_owned())
    });
    let name = match part.as_deref() {
        Some("0xd0b") => "Arm Cortex-A76".to_owned(),
        Some("0xd08") => "Arm Cortex-A72".to_owned(),
        Some("0xd03") => "Arm Cortex-A53".to_owned(),
        _ => match name {
            Some(n) => n,
            // No known part and no name: the core count is all there is.
            None if cores == 1 => return "1 core".into(),
            None => return format!("{cores} cores"),
        },
    };
    match cores {
        0 => name,
        1 => format!("{name}, 1 core"),
        n => format!("{name}, {n} cores"),
    }
}

/// Whether a path exists (for checks that are only true on the device).
pub fn exists(p: &str) -> bool {
    Path::new(p).exists()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `hyprctl monitors -j` said on the Pi with the MSI monitor
    /// (2026-11-28, from Aqeel's photo), trimmed to the fields we read.
    const NO_EDID: &str = r#"[{"id":0,"name":"HDMI-A-1","description":"","make":"","model":"","serial":"",
        "width":1024,"height":768,"physicalWidth":0,"physicalHeight":0,"refreshRate":60.00400,"scale":1.00,
        "disabled":false,"availableModes":["1024x768@60.00Hz","800x600@60.32Hz","800x600@56.25Hz","848x480@60.00Hz","640x480@59.94Hz"]}]"#;

    const DELL: &str = r#"[{"name":"DP-1","make":"Dell Inc.","model":"DELL U2723QE","width":2560,"height":1440,
        "physicalWidth":597,"physicalHeight":336,"refreshRate":59.951,"scale":1.25,"disabled":false,
        "availableModes":["3840x2160@60.00Hz","3840x2160@30.00Hz","2560x1440@59.95Hz","1920x1080@60.00Hz","1920x1080@50.00Hz"]},
        {"name":"HDMI-A-2","make":"x","model":"y","width":1,"height":1,"disabled":true,"availableModes":[]}]"#;

    #[test]
    fn reads_a_monitor_without_edid() {
        let m = &parse_monitors(NO_EDID)[0];
        assert_eq!(m.name, "HDMI-A-1");
        assert_eq!(
            m.mode,
            Mode {
                w: 1024,
                h: 768,
                hz: 60
            }
        );
        assert_eq!(m.modes.len(), 5);
        assert!(m.undescribed());
        assert_eq!(m.label(), "Monitor");
        assert_eq!(m.connector(), "HDMI 1");
        assert_eq!(m.inches(), None);
        // The common sizes are offered, biggest first, with its own.
        let s = m.sizes();
        assert_eq!(s[0], (3840, 2160));
        assert!(s.contains(&(2560, 1440)) && s.contains(&(1024, 768)));
        assert!(!m.offers(2560, 1440) && m.offers(800, 600));
        // A size it didn't offer: the usual rates, but it starts at 60 Hz,
        // and every one of them is untested (so "Keep" is asked).
        assert_eq!(m.rates(2560, 1440), vec![144, 120, 100, 75, 60]);
        assert_eq!(m.start_rate(2560, 1440), 60);
        assert!(!m.offers_rate(2560, 1440, 120));
        assert_eq!(m.rates(800, 600), vec![144, 120, 100, 75, 60, 56]);
        assert_eq!(m.start_rate(800, 600), 60);
        assert!(m.offers_rate(800, 600, 56));
    }

    #[test]
    fn treats_the_fallback_edid_as_undescribed() {
        let mut m = parse_monitors(NO_EDID).remove(0);
        m.make = "WXZ".into();
        m.model = "Monitor".into();
        m.modes.push(Mode {
            w: 2560,
            h: 1440,
            hz: 60,
        });
        assert!(m.undescribed());
        assert_eq!(m.label(), "Monitor");
        // Its listed size starts at its listed 60 Hz; faster ones ask "Keep".
        assert_eq!(m.start_rate(2560, 1440), 60);
        assert_eq!(m.rates(2560, 1440), vec![144, 120, 100, 75, 60]);
        assert!(m.offers_rate(2560, 1440, 60) && !m.offers_rate(2560, 1440, 120));
    }

    #[test]
    fn the_fallback_edid_file_is_whole_and_names_itself() {
        let e: &[u8] =
            include_bytes!("../../../image/rpi5/rootfs/usr/lib/firmware/edid/wixzel-fallback.bin");
        assert_eq!(e.len(), 256);
        assert_eq!(&e[..8], &[0, 255, 255, 255, 255, 255, 255, 0]);
        // Both blocks' checksums.
        assert_eq!(e[..128].iter().map(|&b| u32::from(b)).sum::<u32>() % 256, 0);
        assert_eq!(e[128..].iter().map(|&b| u32::from(b)).sum::<u32>() % 256, 0);
        // Maker "WXZ" (three 5-bit letters) and the name "Monitor".
        let id = u16::from_be_bytes([e[8], e[9]]);
        let letter = |s: u16| char::from(b'A' - 1 + ((id >> s) & 31) as u8);
        assert_eq!([letter(10), letter(5), letter(0)], ['W', 'X', 'Z']);
        assert!(e[108..126].windows(7).any(|w| w == b"Monitor"));
        // Its preferred mode: 2560 x 1440, 241.5 MHz (60 Hz, reduced blanking).
        let d = &e[54..72];
        assert_eq!(u16::from_le_bytes([d[0], d[1]]), 24150);
        assert_eq!(u16::from(d[2]) | (u16::from(d[4] >> 4) << 8), 2560);
        assert_eq!(u16::from(d[5]) | (u16::from(d[7] >> 4) << 8), 1440);
        // A CEA extension that says it takes sound (basic audio).
        assert_eq!(e[126], 1);
        assert_eq!(e[128], 2);
        assert_ne!(e[131] & 0x40, 0);
    }

    #[test]
    fn reads_a_described_monitor_and_skips_disabled_ones() {
        let ms = parse_monitors(DELL);
        assert_eq!(ms.len(), 1);
        let m = &ms[0];
        assert!(!m.undescribed());
        assert_eq!(m.label(), "Dell Inc. DELL U2723QE");
        assert_eq!(m.inches(), Some(27));
        assert_eq!(m.mode.hz, 60);
        assert_eq!(m.sizes(), vec![(3840, 2160), (2560, 1440), (1920, 1080)]);
        assert_eq!(m.rates(3840, 2160), vec![60, 30]);
        assert_eq!(m.best(), Some((3840, 2160)));
    }

    #[test]
    fn fits_the_window_on_the_screen() {
        // The Pi's 2560 × 1440 at 125 %: 2048 × 1152 logical, room enough.
        let mut m = parse_monitors(DELL).remove(0);
        m.mode = Mode {
            w: 2560,
            h: 1440,
            hz: 60,
        };
        m.scale = 1.25;
        assert_eq!(m.logical(), (2048, 1152));
        assert_eq!(
            fit_window(Some(&m), (1200, 860), (760, 520)),
            ((1200, 860), (760, 520))
        );
        // The undescribed 1024 × 768 at 125 %: 819 × 614, so it's cut down.
        let mut small = parse_monitors(NO_EDID).remove(0);
        small.scale = 1.25;
        assert_eq!(small.logical(), (819, 614));
        let ((w, h), (mw, mh)) = fit_window(Some(&small), (1200, 860), (760, 520));
        assert_eq!((w, h), (819 - 48, 614 - 40 - 48));
        assert!(mw <= w && mh <= h);
        // The shell's reserved room (a dock at the bottom) is kept clear.
        small.reserved = [0, 0, 0, 80];
        assert_eq!(
            fit_window(Some(&small), (1200, 860), (760, 520)).0.1,
            614 - 80 - 40 - 48
        );
        // Turned sideways: width and height swap.
        m.sideways = true;
        assert_eq!(m.logical(), (1152, 2048));
        // Nothing known: what was asked.
        assert_eq!(
            fit_window(None, (1200, 860), (760, 520)),
            ((1200, 860), (760, 520))
        );
        // Reads focus and reserved room from hyprctl.
        let ms = parse_monitors(
            r#"[{"name":"DP-1","width":1920,"height":1080,"scale":1.0,"focused":false,"availableModes":[]},
                {"name":"HDMI-A-1","width":2560,"height":1440,"scale":1.25,"focused":true,"reserved":[0,0,0,64],"transform":1,"availableModes":[]}]"#,
        );
        let f = focused(&ms).unwrap();
        assert_eq!(f.name, "HDMI-A-1");
        assert_eq!(f.reserved, [0, 0, 0, 64]);
        assert!(f.sideways);
    }

    #[test]
    fn tells_whether_a_mode_was_taken() {
        let asked = Mode {
            w: 2560,
            h: 1440,
            hz: 144,
        };
        assert!(took(asked, Mode { hz: 143, ..asked }));
        assert!(took(asked, asked));
        assert!(!took(asked, Mode { hz: 60, ..asked }));
        assert!(!took(
            asked,
            Mode {
                w: 1920,
                h: 1080,
                hz: 144
            }
        ));
        assert_eq!(
            refused_message(asked, Mode { hz: 60, ..asked }),
            "This monitor can't run at 144 Hz here. It's back to 60 Hz."
        );
        assert_eq!(
            refused_message(
                asked,
                Mode {
                    w: 1024,
                    h: 768,
                    hz: 60
                }
            ),
            "This monitor can't show 2560 × 1440 here. It's back to 1024 × 768."
        );
    }

    #[test]
    fn bad_json_is_no_monitors() {
        assert!(parse_monitors("").is_empty());
        assert!(parse_monitors("{}").is_empty());
        assert!(parse_monitors(r#"[{"width":1}]"#).is_empty());
    }

    #[test]
    fn parses_modes() {
        assert_eq!(
            Mode::parse("2560x1440@59.95Hz"),
            Some(Mode {
                w: 2560,
                h: 1440,
                hz: 60
            })
        );
        assert_eq!(
            Mode::parse("1920x1080"),
            Some(Mode {
                w: 1920,
                h: 1080,
                hz: 60
            })
        );
        assert_eq!(
            Mode::parse("1920x1080@144"),
            Some(Mode {
                w: 1920,
                h: 1080,
                hz: 144
            })
        );
        for bad in [
            "",
            "x",
            "0x0",
            "1920",
            "1920x1080@",
            "1920x1080@-5",
            "99999x1@60",
            "a x b",
        ] {
            assert_eq!(Mode::parse(bad), None, "{bad}");
        }
        assert_eq!(
            Mode {
                w: 2560,
                h: 1440,
                hz: 60
            }
            .spec(),
            "2560x1440@60"
        );
    }

    #[test]
    fn scales_divide_the_screen_into_whole_pixels() {
        assert_eq!(clean_scale(2560, 1440, 1.0), 1.0);
        assert_eq!(clean_scale(2560, 1440, 1.25), 1.25);
        assert_eq!(clean_scale(2560, 1440, 1.5), 1.6);
        assert_eq!(clean_scale(2560, 1440, 2.0), 2.0);
        assert_eq!(clean_scale(1920, 1080, 1.5), 1.5);
        assert_eq!(clean_scale(1920, 1080, 1.25), 1.25);
        assert_eq!(clean_scale(3840, 2160, 1.5), 1.5);
        for (w, h) in [(1024, 768), (1366, 768), (2560, 1440), (1920, 1200)] {
            for s in SCALES {
                let c = clean_scale(w, h, *s);
                let (lw, lh) = (f64::from(w) / c, f64::from(h) / c);
                assert!(
                    (lw - lw.round()).abs() < 1e-9 && (lh - lh.round()).abs() < 1e-9,
                    "{w}x{h} {s} → {c}"
                );
            }
        }
        assert_eq!(fmt_scale(1.6), "1.6");
        assert_eq!(fmt_scale(2.0), "2");
        assert_eq!(fmt_scale(1.25), "1.25");
        assert_eq!(percent(1.6), "160%");
    }

    #[test]
    fn saved_file_keeps_other_monitors_and_skips_junk() {
        let a = Saved {
            output: "HDMI-A-1".into(),
            mode: Mode {
                w: 2560,
                h: 1440,
                hz: 60,
            },
            scale: 1.25,
        };
        let t = with_saved("", &a);
        assert!(t.ends_with("HDMI-A-1 2560x1440@60 1.25\n"));
        assert_eq!(parse_saved(&t), vec![a.clone()]);
        let b = Saved {
            output: "DP-1".into(),
            mode: Mode {
                w: 1920,
                h: 1080,
                hz: 144,
            },
            scale: 1.0,
        };
        let t2 = with_saved(&t, &b);
        assert_eq!(parse_saved(&t2), vec![a.clone(), b.clone()]);
        let a2 = Saved { scale: 2.0, ..a };
        assert_eq!(parse_saved(&with_saved(&t2, &a2)), vec![b, a2]);
        let junk =
            "HDMI-A-1 2560x1440@60\n$(rm) 1x1@60 1\nDP-1 big 1\nDP-1 1x1@60 9\nDP-2 800x600@60 1\n";
        assert_eq!(parse_saved(junk).len(), 1);
    }

    #[test]
    fn reads_network_and_account_facts() {
        assert_eq!(
            first_ip("IP4.ADDRESS[1]:192.168.1.24/24\n"),
            Some("192.168.1.24".into())
        );
        assert_eq!(first_ip(""), None);
        assert_eq!(
            connected_detail(3, Some("10.0.0.2")),
            "Connected · strong signal · 10.0.0.2"
        );
        assert_eq!(connected_detail(1, None), "Connected · weak signal");
        let pw = "root:x:0:0:root:/root:/bin/bash\nalex:x:1000:1000:Alex Morgan,,,:/home/alex:/bin/bash\nsam:x:1001:1001::/home/sam:/bin/sh\n";
        assert_eq!(account_name(pw, 1000).as_deref(), Some("Alex Morgan"));
        assert_eq!(account_name(pw, 1001).as_deref(), Some("sam"));
        assert_eq!(account_name(pw, 5), None);
    }

    #[test]
    fn reads_device_facts() {
        assert_eq!(
            device_model("Raspberry Pi 5 Model B Rev 1.0\0"),
            "Raspberry Pi 5"
        );
        assert_eq!(
            mem_total("MemTotal:        8245536 kB\nMemFree: 1 kB\n"),
            Some(8_443_428_864)
        );
        assert_eq!(mem_label(8_443_428_864), "8 GB");
        assert_eq!(mem_label(4_000_000_000), "4 GB");
        assert_eq!(mem_label(4890 * (1 << 20)), "4.8 GB");
        assert_eq!(gb(6_100_000_000), "6.1 GB");
        assert_eq!(gb(58_400_000_000), "58 GB");
        let cpu =
            "processor\t: 0\nCPU part\t: 0xd0b\nprocessor\t: 1\nprocessor\t: 2\nprocessor\t: 3\n";
        assert_eq!(processor(cpu), "Arm Cortex-A76, 4 cores");
        assert_eq!(
            processor("processor : 0\nmodel name : Apple M2\n"),
            "Apple M2, 1 core"
        );
        assert_eq!(
            processor("processor : 0\nprocessor : 1\nCPU part : 0x000\n"),
            "2 cores"
        );
        let (n, v) = os_version("NAME=\"Wixzel OS\"\nVERSION=\"0.1 (developer preview)\"\n");
        assert_eq!(
            (n.as_str(), v.as_str()),
            ("Wixzel OS", "0.1 (developer preview)")
        );
    }
}
