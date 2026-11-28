//! Settings > Bluetooth's side of the system: one-shot `bluetoothctl`
//! calls for the lists and for connect, disconnect, forget and power, and
//! a `bluetoothctl` session while the page is open, which scans, keeps the
//! computer visible and is the pairing agent (R2.13). Parsing is in the
//! library (wx_settings::bt), with its tests.
//!
//! The session runs in a terminal (a pty) of its own: bluetoothctl only
//! asks its agent's questions ("Confirm passkey 482913 (yes/no):") in
//! interactive mode, which needs one.

use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Write},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    time::Duration,
};

use wx_settings::bt::{self, AgentEvent, AgentParser, Info};

/// The most nearby devices listed.
const MAX_NEARBY: usize = 12;

/// `bluetoothctl args`, held to `secs`; Ok(stdout) when it succeeded.
pub fn ctl(secs: u32, args: &[&str]) -> Result<String, String> {
    let o = Command::new("timeout")
        .arg(secs.to_string())
        .arg("bluetoothctl")
        .args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&o.stdout).into_owned();
    // Some versions exit 0 after a failed command; their words say so.
    let said_no = bt::strip_ansi(&text)
        .lines()
        .any(|l| l.trim_start().starts_with("Failed to") || l.contains("not available"));
    if o.status.success() && !said_no {
        Ok(text)
    } else {
        Err(format!("{}{}", text, String::from_utf8_lossy(&o.stderr)))
    }
}

/// One device as the page lists it.
#[derive(Debug, Clone)]
pub struct Dev {
    pub mac: String,
    pub name: String,
    pub connected: bool,
    pub icon: i32,
    pub battery: Option<u8>,
}

/// What the page shows: whether there's an adapter, whether it's on, the
/// paired devices (connected first) and the nearby ones.
#[derive(Debug, Clone, Default)]
pub struct Look {
    pub present: bool,
    pub on: bool,
    pub mine: Vec<Dev>,
    pub nearby: Vec<Dev>,
}

/// Icons don't change; `info` is asked once a device (and every time for
/// connected ones, for their battery).
pub type InfoCache = Arc<Mutex<HashMap<String, Info>>>;

/// Read the adapter and the devices (off the UI thread).
pub fn look(cache: &InfoCache) -> Look {
    let Some(on) = ctl(3, &["show"]).ok().and_then(|s| bt::powered(&s)) else {
        return Look::default();
    };
    if !on {
        return Look {
            present: true,
            ..Look::default()
        };
    }
    let list = |filter: Option<&str>| {
        let mut args = vec!["devices"];
        args.extend(filter);
        ctl(3, &args)
            .map(|t| bt::parse_device_list(&t))
            .unwrap_or_default()
    };
    let all = list(None);
    let paired: Vec<String> = list(Some("Paired")).into_iter().map(|d| d.0).collect();
    let connected: Vec<String> = list(Some("Connected")).into_iter().map(|d| d.0).collect();
    let info = |mac: &str, fresh: bool| -> Info {
        if !fresh && let Some(i) = cache.lock().ok().and_then(|c| c.get(mac).cloned()) {
            return i;
        }
        let i = ctl(3, &["info", mac])
            .map(|t| bt::parse_info(&t))
            .unwrap_or_default();
        if let Ok(mut c) = cache.lock() {
            c.insert(mac.to_owned(), i.clone());
        }
        i
    };
    let mut mine = Vec::new();
    let mut nearby = Vec::new();
    for (mac, name) in all {
        let is_paired = paired.contains(&mac);
        let is_on = connected.contains(&mac);
        if !is_paired && (bt::unnamed(&mac, &name) || nearby.len() >= MAX_NEARBY) {
            continue;
        }
        let i = info(&mac, is_on);
        let d = Dev {
            name: if bt::unnamed(&mac, &name) {
                "Unnamed device".into()
            } else {
                name
            },
            connected: is_on,
            icon: bt::icon_kind(&i.icon),
            battery: i.battery,
            mac,
        };
        if is_paired {
            mine.push(d);
        } else {
            nearby.push(d);
        }
    }
    mine.sort_by_key(|d| std::cmp::Reverse(d.connected));
    Look {
        present: true,
        on,
        mine,
        nearby,
    }
}

/// A random six-digit code, for a device that wants one typed on it.
pub fn random_code() -> String {
    let mut b = [0u8; 4];
    let n = match File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)) {
        Ok(()) => u32::from_le_bytes(b),
        Err(_) => std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos()),
    };
    format!("{:06}", n % 1_000_000)
}

/// bluetoothctl, interactive, while the Bluetooth page is open.
pub struct Session {
    child: Option<Child>,
    input: File,
}

impl Session {
    /// Start it as the default pairing agent; `event` gets what its agent
    /// and `pair` print, on a thread of its own.
    pub fn start(event: impl Fn(AgentEvent) + Send + 'static) -> std::io::Result<Session> {
        use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
        let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC)?;
        grantpt(&master)?;
        unlockpt(&master)?;
        let name = ptsname(&master, Vec::new())?;
        let side = rustix::fs::open(
            name.as_c_str(),
            rustix::fs::OFlags::RDWR | rustix::fs::OFlags::NOCTTY | rustix::fs::OFlags::CLOEXEC,
            rustix::fs::Mode::empty(),
        )?;
        // Wide, so readline never wraps or scrolls a line.
        let _ = rustix::termios::tcsetwinsize(
            &side,
            rustix::termios::Winsize {
                ws_row: 50,
                ws_col: 400,
                ws_xpixel: 0,
                ws_ypixel: 0,
            },
        );
        let child = Command::new("bluetoothctl")
            .env("TERM", "dumb")
            .env("LC_ALL", "C")
            .stdin(Stdio::from(side.try_clone()?))
            .stdout(Stdio::from(side.try_clone()?))
            .stderr(Stdio::from(side))
            .spawn()?;
        let mut output = File::from(master);
        let input = output.try_clone()?;
        std::thread::spawn(move || {
            let mut parser = AgentParser::default();
            let mut buf = [0u8; 4096];
            // Ends when bluetoothctl does (the read then fails).
            while let Ok(n) = output.read(&mut buf) {
                if n == 0 {
                    break;
                }
                for e in parser.feed(&String::from_utf8_lossy(&buf[..n])) {
                    event(e);
                }
            }
        });
        let mut s = Session {
            child: Some(child),
            input,
        };
        // Its own agent, set up to show codes and to take typed ones, made
        // the one BlueZ asks.
        s.send("agent off");
        s.send("agent KeyboardDisplay");
        s.send("default-agent");
        s.look_around();
        Ok(s)
    }

    /// Search and be visible (again after Bluetooth is turned on).
    pub fn look_around(&mut self) {
        self.send("discoverable on");
        self.send("scan on");
    }

    /// One line, as if typed (also the answer to a question).
    pub fn send(&mut self, line: &str) {
        let _ = self.input.write_all(format!("{line}\n").as_bytes());
        let _ = self.input.flush();
    }

    /// Stop searching, stop being visible, and quit. `wait` blocks for it
    /// (at exit); otherwise a thread finishes it.
    pub fn stop(mut self, wait: bool) {
        self.send("scan off");
        self.send("discoverable off");
        self.send("quit");
        let Some(mut child) = self.child.take() else {
            return;
        };
        let mut finish = move || {
            for _ in 0..10 {
                if matches!(child.try_wait(), Ok(Some(_))) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            let _ = child.kill();
            let _ = child.wait();
        };
        if wait {
            finish();
        } else {
            std::thread::spawn(finish);
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}
