//! The Display page's reading and its saved file (docs/milestones/m4-settings.md):
//! monitors from `hyprctl monitors -j`, and `~/.config/wixzel/display`.

use std::path::PathBuf;

use serde_json::Value;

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
    /// Its top left corner in the layout, in logical pixels.
    pub at: (i32, i32),
    /// The display it shows the same picture as, when mirrored.
    pub mirror_of: Option<String>,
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
                at: (
                    m["x"].as_i64().unwrap_or(0) as i32,
                    m["y"].as_i64().unwrap_or(0) as i32,
                ),
                // Hyprland says "none" when it isn't mirroring.
                mirror_of: m["mirrorOf"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && *s != "none")
                    .map(str::to_owned),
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

    /// A laptop's own screen (`eDP-1`, `LVDS-1`, `DSI-1`), whose make and
    /// model are a panel maker's code ("Sharp Corporation 0x14A8").
    pub fn built_in(&self) -> bool {
        ["eDP-", "LVDS-", "DSI-"]
            .iter()
            .any(|p| self.name.starts_with(p))
    }

    /// What to call it: "Built-in display", its make and model, or
    /// "Monitor".
    pub fn label(&self) -> String {
        if self.built_in() {
            return "Built-in display".to_owned();
        }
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

/// The file's text with `s` set for its output, keeping the others and the
/// layout.
pub fn with_saved(text: &str, s: &Saved) -> String {
    let mut saved: Vec<Saved> = parse_saved(text)
        .into_iter()
        .filter(|o| o.output != s.output)
        .collect();
    saved.push(s.clone());
    render(&parse_layout(text), &saved)
}

/// How more than one display is used (m4-settings.md, "More than one
/// display"): the main one, where the dock, the desktop, the ask bar and
/// Home are, and whether the others show the same picture.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Layout {
    pub main: Option<String>,
    pub mirror: bool,
}

/// The `main CONNECTOR` and `mirror on|off` lines; anything else is left
/// to [`parse_saved`].
pub fn parse_layout(text: &str) -> Layout {
    let mut l = Layout::default();
    for line in text.lines() {
        let mut f = line.split_whitespace();
        match (f.next(), f.next(), f.next()) {
            (Some("main"), Some(o), None) if is_output_name(o) => l.main = Some(o.to_owned()),
            (Some("mirror"), Some(v), None) => l.mirror = v == "on",
            _ => {}
        }
    }
    l
}

/// The file's text with `layout` set. Every monitor connected now gets a
/// line (its saved one, or what it runs now), so the desktop config can
/// place it beside the main one or mirror it.
pub fn with_layout(text: &str, layout: &Layout, monitors: &[Monitor]) -> String {
    let mut saved = parse_saved(text);
    for m in monitors {
        if !saved.iter().any(|s| s.output == m.name) {
            saved.push(Saved {
                output: m.name.clone(),
                mode: m.mode,
                scale: if m.scale > 0.0 { m.scale } else { 1.0 },
            });
        }
    }
    render(layout, &saved)
}

/// The main display's connector: the one saved if it's connected, else the
/// one at the layout's top left corner, else the first.
pub fn main_display<'a>(layout: &Layout, monitors: &'a [Monitor]) -> Option<&'a Monitor> {
    layout
        .main
        .as_deref()
        .and_then(|n| monitors.iter().find(|m| m.name == n))
        .or_else(|| {
            monitors
                .iter()
                .find(|m| m.at == (0, 0) && m.mirror_of.is_none())
        })
        .or(monitors.first())
}

fn render(layout: &Layout, saved: &[Saved]) -> String {
    let mut out = String::from(
        "# Written by Settings (Display). The main display, whether the others\n# mirror it, then one monitor per line: connector  mode  scale\n",
    );
    if let Some(m) = &layout.main {
        out.push_str(&format!("main {m}\n"));
    }
    out.push_str(if layout.mirror {
        "mirror on\n"
    } else {
        "mirror off\n"
    });
    for s in saved {
        out.push_str(&line(s));
    }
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

/// `~/.config/wixzel/display`: one line a monitor, read by the desktop
/// config at every `hyprctl reload`.
pub fn file() -> PathBuf {
    crate::config_dir().join("wixzel/display")
}

/// A scale as a whole percentage: 1.25 is 125.
pub fn scale_percent(s: f64) -> u32 {
    (s * 100.0).round() as u32
}
