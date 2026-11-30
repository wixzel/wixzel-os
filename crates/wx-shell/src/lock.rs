//! `wx-shell lock`: the lock screen (ui/lock/lock.slint, direction A,
//! approved by Aqeel 2026-11-28), on an ext-session-lock-v1 lock
//! (`layer::run_lock`).
//!
//! Fails closed: the compositor shows nothing of the session until the
//! right password unlocks it, and if this process dies first the session
//! stays locked. Hyprland then shows its "lock screen died" screen, and
//! Super+L (bound `locked = true` in desktop.lua, with
//! `misc:allow_session_lock_restore`) starts a new lock screen in its place.
//!
//! The password is checked by pam_unix's own helper, `unix_chkpwd` (setuid,
//! from Fedora's pam package): the same check pam_unix makes for any program
//! that isn't root, run on a worker thread so the screen keeps drawing. It
//! checks only the local password; other PAM modules (faillock, a
//! fingerprint reader) need libpam itself, which needs unsafe FFI the
//! workspace denies. Wrong tries aren't counted or locked out (the design:
//! "nothing is locked out"); unix_chkpwd logs each failure to the journal.
//!
//! One lock screen at a time: an exclusive `flock` on
//! `$XDG_RUNTIME_DIR/wixzel/lock.pid`, held while this runs. A second
//! `wx-shell lock` finds it taken and exits.
//!
//! Environment (tests):
//!   WX_CHKPWD=path   the password checker to run instead of unix_chkpwd

use std::{
    fs::File,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    rc::Rc,
    sync::mpsc::{Receiver, channel},
    time::Duration,
};

use slint::{ComponentHandle, Image, Rgb8Pixel, SharedPixelBuffer, Timer, TimerMode};

use crate::{Icons, LockWindow, Person, home, layer};

/// What a wrong try says (as in the approved preview).
pub(crate) const WRONG: &str = "Wrong password. Try again.";

/// The password field's state: whether a check is running, and how many
/// wrong tries there have been (each one shakes the field).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Gate {
    pub checking: bool,
    pub errors: i32,
    pub error: String,
}

impl Gate {
    /// A password was typed and submitted: true if it should be checked now
    /// (not while another check runs, and not an empty one).
    pub(crate) fn submit(&mut self, password: &str) -> bool {
        if self.checking || password.is_empty() {
            return false;
        }
        self.checking = true;
        true
    }

    /// The check's answer: true to unlock.
    pub(crate) fn answer(&mut self, right: bool) -> bool {
        self.checking = false;
        if right {
            self.error.clear();
            return true;
        }
        self.errors += 1;
        self.error = WRONG.to_string();
        false
    }
}

/// The checker: `WX_CHKPWD`, else pam_unix's helper.
fn checker() -> PathBuf {
    std::env::var_os("WX_CHKPWD")
        .filter(|v| !v.is_empty())
        .map_or_else(|| PathBuf::from("/usr/sbin/unix_chkpwd"), PathBuf::from)
}

/// Whether `password` is `user`'s. Runs `checker user nonull` with the
/// password and a NUL on its stdin, as pam_unix does; exit 0 means right.
/// Anything going wrong (no helper, a broken pipe) counts as wrong.
pub(crate) fn password_is_right(checker: &Path, user: &str, password: &str) -> bool {
    let child = Command::new(checker)
        .args([user, "nonull"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else {
        return false;
    };
    if let Some(mut stdin) = child.stdin.take() {
        let mut bytes = Vec::with_capacity(password.len() + 1);
        bytes.extend_from_slice(password.as_bytes());
        bytes.push(0);
        let wrote = stdin.write_all(&bytes);
        bytes.fill(0);
        if wrote.is_err() {
            let _ = child.kill();
            let _ = child.wait();
            return false;
        }
    }
    child.wait().is_ok_and(|s| s.success())
}

/// The lock screen's single-instance lock file.
fn pid_file() -> PathBuf {
    home::runtime_dir().join("lock.pid")
}

/// Marks that the session is locked (for the sleep watcher in the dock).
pub(crate) fn locked_file() -> PathBuf {
    home::runtime_dir().join("locked")
}

/// Take the one-lock-screen lock: the open file holds it until it's closed
/// (when this process ends). None if another lock screen holds it.
pub(crate) fn claim(path: &Path) -> Option<File> {
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
        .ok()?;
    rustix::fs::flock(&f, rustix::fs::FlockOperation::NonBlockingLockExclusive).ok()?;
    let _ = f.set_len(0);
    let _ = writeln!(f, "{}", std::process::id());
    Some(f)
}

/// Whether a lock screen is running now.
pub(crate) fn running() -> bool {
    let Ok(f) = File::open(pid_file()) else {
        return false;
    };
    // Shared lock refused: someone holds the exclusive one.
    match rustix::fs::flock(&f, rustix::fs::FlockOperation::NonBlockingLockShared) {
        Ok(()) => {
            let _ = rustix::fs::flock(&f, rustix::fs::FlockOperation::Unlock);
            false
        }
        Err(_) => true,
    }
}

/// The login name and the name to show, from the passwd line for `uid`
/// (its GECOS full name, else the login name).
pub(crate) fn person_from(passwd: &str, uid: u32) -> Option<(String, String)> {
    passwd.lines().find_map(|l| {
        let f: Vec<&str> = l.split(':').collect();
        if f.len() < 5 || f[2].parse::<u32>().ok()? != uid {
            return None;
        }
        let full = f[4].split(',').next().unwrap_or_default().trim();
        let shown = if full.is_empty() { f[0] } else { full };
        Some((f[0].to_string(), shown.to_string()))
    })
}

/// The first letter of a name, as the avatar shows it.
pub(crate) fn initial(name: &str) -> String {
    name.chars()
        .next()
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_default()
}

/// "11:42" and "Saturday 28 November", from `date`.
pub(crate) fn clock() -> (String, String) {
    let out = Command::new("date").arg("+%H:%M|%A %-d %B").output();
    let text = out
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    match text.split_once('|') {
        Some((c, d)) => (c.to_string(), d.to_string()),
        None => (String::new(), String::new()),
    }
}

/// The desktop's wallpaper, as desktop.lua picks it: the word in
/// ~/.config/wixzel/wallpaper, else pastel sea.
pub(crate) fn wallpaper_path() -> PathBuf {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config")
        });
    let word = std::fs::read_to_string(config.join("wixzel/wallpaper")).unwrap_or_default();
    let word = word.trim();
    let ok = !word.is_empty() && word.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    let dir = Path::new("/usr/share/backgrounds/wixzel");
    let path = dir.join(format!("{word}.jpg"));
    if ok && path.is_file() {
        path
    } else {
        dir.join("pastel-sea.jpg")
    }
}

/// The wallpaper decoded at most 1920 px wide (the dimmed ground needs no
/// more), as RGB pixels for Slint.
pub(crate) type Pixels = (u32, u32, Vec<u8>);

pub(crate) fn decode_wallpaper(path: &Path) -> Option<Pixels> {
    let img = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()?;
    let img = if img.width() > 1920 {
        img.resize(1920, 1920, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    let rgb = img.to_rgb8();
    Some((rgb.width(), rgb.height(), rgb.into_raw()))
}

pub(crate) fn has_battery() -> bool {
    std::fs::read_dir("/sys/class/power_supply")
        .map(|d| {
            d.filter_map(Result::ok)
                .any(|e| e.file_name().to_string_lossy().starts_with("BAT"))
        })
        .unwrap_or(false)
}

pub(crate) fn run(_args: &[String]) -> crate::Result<()> {
    // One lock screen: a second Super+L, or logind's Lock while locked,
    // does nothing.
    let Some(_held) = claim(&pid_file()) else {
        return Ok(());
    };
    let _ = std::fs::remove_file(locked_file());

    let uid = rustix::process::getuid().as_raw();
    let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    let (login, shown) = person_from(&passwd, uid).unwrap_or_else(|| {
        let u = std::env::var("USER").unwrap_or_default();
        (u.clone(), u)
    });

    let window = layer::install()?;
    let ui = LockWindow::new()?;
    wx_exact_icons!(ui.global::<Icons>());
    ui.set_dark(crate::dark());
    ui.set_person(Person {
        name: shown.as_str().into(),
        initial: initial(&shown).into(),
        no_password: false,
    });
    ui.set_has_battery(has_battery());
    let (t, d) = clock();
    let mut minute = t.clone();
    ui.set_time(t.into());
    ui.set_date(d.into());

    // The wallpaper decodes on a thread, so the lock goes up at once.
    let (wtx, wrx) = channel::<Option<Pixels>>();
    std::thread::spawn(move || {
        let _ = wtx.send(decode_wallpaper(&wallpaper_path()));
    });

    layer::on_locked(|| {
        let _ = std::fs::write(locked_file(), b"");
    });

    // A password check runs on a worker; the timer below takes its answer.
    let gate = Rc::new(std::cell::RefCell::new(Gate::default()));
    let answers: Rc<std::cell::RefCell<Option<Receiver<bool>>>> = Rc::default();
    let (g, a, w) = (gate.clone(), answers.clone(), ui.as_weak());
    let login = Rc::new(login);
    ui.on_unlock(move |password| {
        if !g.borrow_mut().submit(&password) {
            return;
        }
        if let Some(u) = w.upgrade() {
            u.set_checking(true);
        }
        let (tx, rx) = channel();
        *a.borrow_mut() = Some(rx);
        let (user, pw, chk) = (login.to_string(), password.to_string(), checker());
        std::thread::spawn(move || {
            let _ = tx.send(password_is_right(&chk, &user, &pw));
        });
    });

    let timer = Timer::default();
    let w = ui.as_weak();
    timer.start(TimerMode::Repeated, Duration::from_millis(50), move || {
        let Some(u) = w.upgrade() else { return };
        if let Ok(Some((pw, ph, px))) = wrx.try_recv() {
            let buf = SharedPixelBuffer::<Rgb8Pixel>::clone_from_slice(&px, pw, ph);
            u.set_wallpaper(Image::from_rgb8(buf));
        }
        let answer = answers.borrow().as_ref().and_then(|rx| rx.try_recv().ok());
        if let Some(right) = answer {
            *answers.borrow_mut() = None;
            let mut g = gate.borrow_mut();
            let unlock = g.answer(right);
            u.set_checking(false);
            u.set_error(g.error.as_str().into());
            u.set_errors(g.errors);
            if unlock {
                layer::unlock();
            }
        }
    });

    // The clock: `date` once every 10 s, so the minute turns over on time.
    let tick = Timer::default();
    let w = ui.as_weak();
    tick.start(TimerMode::Repeated, Duration::from_secs(10), move || {
        let Some(u) = w.upgrade() else { return };
        let (t, d) = clock();
        if t != minute {
            minute.clone_from(&t);
            u.set_time(t.into());
            u.set_date(d.into());
        }
    });

    ui.show()?;
    let r = layer::run_lock(window);
    let _ = std::fs::remove_file(locked_file());
    drop((timer, tick));
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("wx-lock-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_wrong_try_shakes_and_a_right_one_unlocks() {
        let mut g = Gate::default();
        assert!(!g.submit(""), "an empty field isn't checked");
        assert!(g.submit("x"));
        // A second Enter while checking is ignored.
        assert!(!g.submit("x"));
        assert!(!g.answer(false));
        assert_eq!((g.checking, g.errors, g.error.as_str()), (false, 1, WRONG));
        assert!(g.submit("y"));
        assert!(!g.answer(false));
        assert_eq!(
            g.errors, 2,
            "each wrong try bumps the count, so it shakes again"
        );
        assert!(g.submit("z"));
        assert!(g.answer(true));
        assert_eq!(g.error, "");
    }

    /// A stand-in for unix_chkpwd: right if stdin is "secret\0" and the
    /// arguments are the user and nonull.
    fn stand_in(dir: &Path) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let p = dir.join("chkpwd");
        std::fs::write(
            &p,
            "#!/bin/sh\n[ \"$1\" = aqeel ] && [ \"$2\" = nonull ] || exit 7\n\
             got=$(od -An -c | tr -d ' \\n')\n[ \"$got\" = 'secret\\0' ]\n",
        )
        .unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    #[test]
    fn the_checker_gets_the_password_and_a_nul_on_stdin() {
        let d = tmp("chk");
        let c = stand_in(&d);
        assert!(password_is_right(&c, "aqeel", "secret"));
        assert!(!password_is_right(&c, "aqeel", "wrong"));
        assert!(!password_is_right(&c, "someone", "secret"));
        assert!(!password_is_right(&d.join("missing"), "aqeel", "secret"));
    }

    #[test]
    fn only_one_lock_screen_at_a_time() {
        let d = tmp("one");
        let p = d.join("lock.pid");
        let first = claim(&p).expect("the first claims it");
        assert!(
            claim(&p).is_none(),
            "a second is refused while the first runs"
        );
        // The first ending, as its process exiting does. Unlock, not just
        // drop: other tests spawn processes, and a child forked from this
        // test binary holds a copy of the descriptor until it execs, which
        // keeps the flock until then (it was flaky in CI). An unlock frees
        // it whoever holds a copy.
        rustix::fs::flock(&first, rustix::fs::FlockOperation::Unlock).unwrap();
        drop(first);
        assert!(claim(&p).is_some(), "free again once the first ends");
    }

    #[test]
    fn names_the_person_from_passwd() {
        let passwd = "root:x:0:0:root:/root:/bin/bash\n\
                      aqeel:x:1000:1000:Aqeel Shamz,,,:/home/aqeel:/bin/bash\n\
                      guest:x:1001:1001::/home/guest:/bin/sh\n";
        assert_eq!(
            person_from(passwd, 1000),
            Some(("aqeel".into(), "Aqeel Shamz".into()))
        );
        assert_eq!(
            person_from(passwd, 1001),
            Some(("guest".into(), "guest".into()))
        );
        assert_eq!(person_from(passwd, 5), None);
        assert_eq!(initial("aqeel"), "A");
        assert_eq!(initial(""), "");
    }
}
