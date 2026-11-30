//! What Settings reads and writes, apart from the window
//! (docs/milestones/m4-settings.md).

use std::path::Path;

pub mod agents;
pub mod search;
pub mod system;

// Shared with the `settings` provider (ADR-0020): they live in
// wx-settings-core, which has no window.
pub use wx_settings_core::{bt, sound, voice};

// ---------------------------------------------------------------- display

pub use wx_settings_core::display::*;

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

pub use wx_settings_core::about::{device_model, gb, mem_label, mem_total, os_version};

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

/// Whether a process's command line (`/proc/PID/cmdline`) is the dock
/// (`wx-shell`) or the desktop (`wx-shell desktop`), the two the session
/// starts again when they end (desktop.lua). Settings ends them when the
/// main display changes, so they come back on it.
pub fn shell_part(cmdline: &[u8]) -> bool {
    let mut args = cmdline.split(|b| *b == 0).filter(|a| !a.is_empty());
    let Some(exe) = args.next() else {
        return false;
    };
    (exe == b"wx-shell" || exe.ends_with(b"/wx-shell"))
        && matches!(
            (args.next(), args.next()),
            (None, None) | (Some(b"desktop"), None)
        )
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

    /// A laptop with a monitor beside it, extended; and the same mirrored
    /// (Hyprland says "none" when it isn't mirroring).
    const TWO: &str = r#"[{"name":"eDP-1","make":"Sharp Corporation","model":"0x14A8","width":2256,"height":1504,
        "x":0,"y":0,"scale":1.5,"mirrorOf":"none","availableModes":["2256x1504@60.00Hz"]},
        {"name":"HDMI-A-1","make":"Dell Inc.","model":"DELL U2723QE","width":2560,"height":1440,
        "x":1504,"y":0,"scale":1.0,"mirrorOf":"none","availableModes":["2560x1440@59.95Hz"]}]"#;

    #[test]
    fn reads_more_than_one_display() {
        let ms = parse_monitors(TWO);
        assert_eq!(ms.len(), 2);
        assert!(ms[0].built_in() && !ms[1].built_in());
        assert_eq!(ms[0].label(), "Built-in display");
        assert_eq!(ms[1].label(), "Dell Inc. DELL U2723QE");
        assert_eq!((ms[0].at, ms[1].at), ((0, 0), (1504, 0)));
        assert_eq!(ms[0].mirror_of, None);
        let mirrored =
            parse_monitors(&TWO.replacen(r#""mirrorOf":"none""#, r#""mirrorOf":"HDMI-A-1""#, 1));
        assert_eq!(mirrored[0].mirror_of.as_deref(), Some("HDMI-A-1"));
    }

    #[test]
    fn the_main_display_is_saved_then_top_left_then_first() {
        let ms = parse_monitors(TWO);
        let none = Layout::default();
        assert_eq!(main_display(&none, &ms).unwrap().name, "eDP-1");
        let dell = Layout {
            main: Some("HDMI-A-1".into()),
            mirror: false,
        };
        assert_eq!(main_display(&dell, &ms).unwrap().name, "HDMI-A-1");
        // Saved but unplugged: the one at the top left.
        let gone = Layout {
            main: Some("DP-3".into()),
            mirror: false,
        };
        assert_eq!(main_display(&gone, &ms).unwrap().name, "eDP-1");
        // Nothing at the top left: the first.
        let mut moved = ms.clone();
        moved[0].at = (10, 0);
        assert_eq!(main_display(&none, &moved).unwrap().name, "eDP-1");
        assert!(main_display(&none, &[]).is_none());
    }

    #[test]
    fn the_layout_is_saved_beside_the_monitors() {
        let ms = parse_monitors(TWO);
        let l = Layout {
            main: Some("HDMI-A-1".into()),
            mirror: true,
        };
        // Every connected monitor gets a line, at what it runs now.
        let t = with_layout("", &l, &ms);
        assert_eq!(parse_layout(&t), l);
        let saved = parse_saved(&t);
        assert_eq!(saved.len(), 2);
        assert_eq!(saved[0].output, "eDP-1");
        assert_eq!(saved[0].mode.spec(), "2256x1504@60");
        assert_eq!(saved[0].scale, 1.5);
        assert!(t.contains("main HDMI-A-1\nmirror on\n"));
        // A saved line stays as it was.
        let kept = with_layout("DP-1 1920x1080@144 1\n", &l, &ms);
        assert_eq!(parse_saved(&kept)[0].output, "DP-1");
        assert_eq!(parse_saved(&kept).len(), 3);
        // A resolution change keeps the layout.
        let a = Saved {
            output: "eDP-1".into(),
            mode: Mode {
                w: 1920,
                h: 1280,
                hz: 60,
            },
            scale: 1.25,
        };
        let t2 = with_saved(&t, &a);
        assert_eq!(parse_layout(&t2), l);
        assert_eq!(parse_saved(&t2).len(), 2);
        // Old files have no layout: one display, extended, no main saved.
        assert_eq!(
            parse_layout("HDMI-A-1 2560x1440@60 1.25\n"),
            Layout::default()
        );
        // Junk isn't a main display.
        assert_eq!(parse_layout("main $(rm)\nmain a b\n").main, None);
        assert!(!parse_layout("mirror yes\n").mirror);
    }

    #[test]
    fn ends_only_the_dock_and_the_desktop() {
        assert!(shell_part(b"wx-shell\0"));
        assert!(shell_part(b"/usr/bin/wx-shell\0desktop\0"));
        assert!(!shell_part(b"/usr/bin/wx-shell\0home\0"));
        assert!(!shell_part(b"wx-shell\0desktop\0x\0"));
        assert!(!shell_part(b"/usr/bin/not-wx-shell\0"));
        assert!(!shell_part(
            b"sh\0-c\0while hyprctl version; do wx-shell; done\0"
        ));
        assert!(!shell_part(b""));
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
