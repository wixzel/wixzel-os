//! `wx-shell login`: the login screen (ui/lock/lock.slint `LoginScreen`,
//! direction A, approved by Aqeel 2026-11-28), as greetd's greeter.
//!
//! greetd (etc/greetd/config.toml) runs it as the unprivileged wx-greeter
//! user, in a Hyprland session of its own
//! (usr/share/wixzel/login/hyprland.lua), on a full-screen overlay. Everyone
//! on the device shows as an avatar; the password goes to greetd over
//! `GREETD_SOCK`, and greetd checks it with PAM, so the person's keyring
//! unlocks too. On the right password greetd is told to start their desktop
//! (`start-hyprland`) and this exits; the login screen's Hyprland exits
//! after it, and greetd starts the session. After Log out, greetd shows the
//! login screen again.
//!
//! greetd's IPC: each message is a native-endian u32 length and that many
//! bytes of JSON (greetd's `greetd_ipc`).
//!
//! The last person to log in is remembered in `$HOME/last-user` (the
//! greeter's own home, /var/lib/wx-greeter), and picked first next time.

use std::{
    io::{self, Read, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
    rc::Rc,
    sync::mpsc::{Receiver, channel},
    time::Duration,
};

use serde_json::{Value, json};
use slint::{
    ComponentHandle, Image, ModelRc, Rgb8Pixel, SharedPixelBuffer, Timer, TimerMode, VecModel,
};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

use crate::{
    Icons, LoginWindow, Person, layer,
    lock::{self, Gate, Pixels},
};

/// A try's answers from the worker: who, and how it went.
type Answers = Receiver<(String, Outcome)>;

/// What greetd is asked to start for whoever logs in: their desktop.
const SESSION: &[&str] = &["start-hyprland"];
const SESSION_ENV: &[&str] = &["XDG_SESSION_TYPE=wayland"];

/// Someone who can log in: their login name and the name shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Account {
    pub login: String,
    pub shown: String,
}

/// The people on the device, from /etc/passwd: ordinary accounts (uid
/// 1000 to 59999) whose shell lets them log in, oldest first.
pub(crate) fn people(passwd: &str) -> Vec<Account> {
    let mut found: Vec<(u32, Account)> = passwd
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(':').collect();
            if f.len() < 7 {
                return None;
            }
            let uid = f[2].parse::<u32>().ok()?;
            let shell = f[6].trim();
            if !(1000..60000).contains(&uid)
                || shell.is_empty()
                || shell.ends_with("/nologin")
                || shell.ends_with("/false")
            {
                return None;
            }
            let full = f[4].split(',').next().unwrap_or_default().trim();
            let shown = if full.is_empty() { f[0] } else { full };
            Some((
                uid,
                Account {
                    login: f[0].to_string(),
                    shown: shown.to_string(),
                },
            ))
        })
        .collect();
    found.sort_by_key(|(uid, _)| *uid);
    found.into_iter().map(|(_, a)| a).collect()
}

/// How a try to log in went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// greetd starts their desktop once this exits.
    Started,
    /// The password was wrong.
    Wrong,
    /// Something else stopped it; what to show.
    Failed(String),
}

fn send(s: &mut impl Write, v: &Value) -> io::Result<()> {
    let body = serde_json::to_vec(v)?;
    let n = u32::try_from(body.len()).map_err(|_| io::Error::other("message too long"))?;
    s.write_all(&n.to_ne_bytes())?;
    s.write_all(&body)?;
    s.flush()
}

fn recv(s: &mut impl Read) -> io::Result<Value> {
    let mut n = [0u8; 4];
    s.read_exact(&mut n)?;
    let n = u32::from_ne_bytes(n) as usize;
    if n > 1 << 20 {
        return Err(io::Error::other("greetd's answer is too long"));
    }
    let mut body = vec![0u8; n];
    s.read_exact(&mut body)?;
    Ok(serde_json::from_slice(&body)?)
}

/// Ends a half-made session, so the next try can start a new one.
fn cancel(s: &mut (impl Read + Write)) {
    if send(s, &json!({ "type": "cancel_session" })).is_ok() {
        let _ = recv(s);
    }
}

fn description(r: &Value) -> String {
    r["description"]
        .as_str()
        .unwrap_or("greetd said no")
        .to_string()
}

/// Logs `user` in through greetd: create the session, answer PAM's
/// password prompt, and ask greetd to start `cmd` with `env`.
pub(crate) fn log_in(
    s: &mut (impl Read + Write),
    user: &str,
    password: &str,
    cmd: &[&str],
    env: &[&str],
) -> Outcome {
    match try_log_in(s, user, password, cmd, env) {
        Ok(o) => o,
        Err(e) => Outcome::Failed(format!("Can't reach the login service: {e}")),
    }
}

fn try_log_in(
    s: &mut (impl Read + Write),
    user: &str,
    password: &str,
    cmd: &[&str],
    env: &[&str],
) -> io::Result<Outcome> {
    send(s, &json!({ "type": "create_session", "username": user }))?;
    let mut answered = false;
    loop {
        let r = recv(s)?;
        match r["type"].as_str() {
            Some("success") => break,
            Some("auth_message") => {
                let kind = r["auth_message_type"].as_str().unwrap_or_default();
                let reply = match kind {
                    "secret" | "visible" if !answered => {
                        answered = true;
                        json!({ "type": "post_auth_message_response", "response": password })
                    }
                    // A second question (a new password wanted, a code):
                    // not something this screen asks.
                    "secret" | "visible" => {
                        cancel(s);
                        let asked = r["auth_message"].as_str().unwrap_or_default().trim();
                        return Ok(Outcome::Failed(format!("Can't log in here: {asked}")));
                    }
                    // Info and error lines need only an empty answer.
                    _ => json!({ "type": "post_auth_message_response" }),
                };
                send(s, &reply)?;
            }
            Some("error") => {
                cancel(s);
                return Ok(if r["error_type"] == "auth_error" {
                    Outcome::Wrong
                } else {
                    Outcome::Failed(description(&r))
                });
            }
            _ => {
                cancel(s);
                return Ok(Outcome::Failed("The login service answered oddly.".into()));
            }
        }
    }
    send(
        s,
        &json!({ "type": "start_session", "cmd": cmd, "env": env }),
    )?;
    let r = recv(s)?;
    if r["type"] == "success" {
        Ok(Outcome::Started)
    } else {
        cancel(s);
        Ok(Outcome::Failed(description(&r)))
    }
}

fn last_user_file() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("last-user")
}

/// Which person to pick first: the last one to log in, else the first.
pub(crate) fn first_pick(people: &[Account], last: &str) -> usize {
    people
        .iter()
        .position(|a| a.login == last.trim())
        .unwrap_or(0)
}

fn try_with_greetd(user: &str, password: &str) -> Outcome {
    let Some(sock) = std::env::var_os("GREETD_SOCK").filter(|v| !v.is_empty()) else {
        return Outcome::Failed("The login service isn't running.".into());
    };
    match UnixStream::connect(&sock) {
        Ok(mut s) => log_in(&mut s, user, password, SESSION, SESSION_ENV),
        Err(e) => Outcome::Failed(format!("Can't reach the login service: {e}")),
    }
}

pub(crate) fn run(_args: &[String]) -> crate::Result<()> {
    let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    let accounts = Rc::new(people(&passwd));
    let last = std::fs::read_to_string(last_user_file()).unwrap_or_default();

    let window = layer::install()?;
    let ui = LoginWindow::new()?;
    wx_exact_icons!(ui.global::<Icons>());
    ui.set_dark(crate::dark());
    let shown: Vec<Person> = accounts
        .iter()
        .map(|a| Person {
            name: a.shown.as_str().into(),
            initial: lock::initial(&a.shown).into(),
            no_password: false,
        })
        .collect();
    ui.set_people(ModelRc::new(VecModel::from(shown)));
    ui.set_selected(i32::try_from(first_pick(&accounts, &last)).unwrap_or(0));
    if accounts.is_empty() {
        ui.set_error("No one can log in on this device yet.".into());
    }
    ui.set_has_battery(lock::has_battery());
    let (t, d) = lock::clock();
    let mut minute = t.clone();
    ui.set_time(t.into());
    ui.set_date(d.into());

    // The wallpaper decodes on a thread, so the screen goes up at once.
    let (wtx, wrx) = channel::<Option<Pixels>>();
    std::thread::spawn(move || {
        let _ = wtx.send(lock::decode_wallpaper(&lock::wallpaper_path()));
    });

    // A try runs on a worker; the timer below takes its answer.
    let gate = Rc::new(std::cell::RefCell::new(Gate::default()));
    let answers: Rc<std::cell::RefCell<Option<Answers>>> = Rc::default();
    let (g, a, w, people) = (
        gate.clone(),
        answers.clone(),
        ui.as_weak(),
        accounts.clone(),
    );
    ui.on_login(move |i, password| {
        let Some(who) = usize::try_from(i).ok().and_then(|i| people.get(i)) else {
            return;
        };
        if !g.borrow_mut().submit(&password) {
            return;
        }
        if let Some(u) = w.upgrade() {
            u.set_checking(true);
        }
        let (tx, rx) = channel();
        *a.borrow_mut() = Some(rx);
        let (user, pw) = (who.login.clone(), password.to_string());
        std::thread::spawn(move || {
            let o = try_with_greetd(&user, &pw);
            let _ = tx.send((user, o));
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
        let Some((user, outcome)) = answer else {
            return;
        };
        *answers.borrow_mut() = None;
        let mut g = gate.borrow_mut();
        let started = g.answer(outcome == Outcome::Started);
        if let Outcome::Failed(why) = &outcome {
            g.error.clone_from(why);
        }
        u.set_checking(false);
        u.set_error(g.error.as_str().into());
        u.set_errors(g.errors);
        if started {
            let _ = std::fs::write(last_user_file(), format!("{user}\n"));
            layer::quit();
        }
    });

    // The clock: `date` once every 10 s, so the minute turns over on time.
    let tick = Timer::default();
    let w = ui.as_weak();
    tick.start(TimerMode::Repeated, Duration::from_secs(10), move || {
        let Some(u) = w.upgrade() else { return };
        let (t, d) = lock::clock();
        if t != minute {
            minute.clone_from(&t);
            u.set_time(t.into());
            u.set_date(d.into());
        }
    });

    ui.show()?;
    let r = layer::run(
        window,
        layer::Placement {
            namespace: "wx-login",
            layer: Layer::Overlay,
            anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
            width: 0,
            height: 0,
            exclusive_zone: -1,
            keyboard: KeyboardInteractivity::Exclusive,
            input_height: 0,
        },
    );
    drop((timer, tick));
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    #[test]
    fn people_are_the_ordinary_accounts_that_can_log_in() {
        let passwd = "root:x:0:0:root:/root:/bin/bash\n\
             wx-greeter:x:980:980:Wixzel OS login screen:/var/lib/wx-greeter:/usr/sbin/nologin\n\
             sam:x:1001:1001::/home/sam:/bin/bash\n\
             aqeel:x:1000:1000:Aqeel Shamz,,,:/home/aqeel:/bin/bash\n\
             off:x:1002:1002:Off:/home/off:/bin/false\n\
             nobody:x:65534:65534:Kernel Overflow User:/:/usr/sbin/nologin\n\
             broken:x:1003\n";
        let p = people(passwd);
        assert_eq!(
            p,
            vec![
                Account {
                    login: "aqeel".into(),
                    shown: "Aqeel Shamz".into()
                },
                Account {
                    login: "sam".into(),
                    shown: "sam".into()
                },
            ]
        );
        assert_eq!(first_pick(&p, "sam\n"), 1);
        assert_eq!(first_pick(&p, "gone"), 0);
        assert_eq!(first_pick(&[], ""), 0);
    }

    /// A stand-in greetd on the other end of a socket pair: answers each
    /// request from `script` in turn and returns what it was sent.
    fn greetd(script: Vec<Value>) -> (UnixStream, thread::JoinHandle<Vec<Value>>) {
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        let h = thread::spawn(move || {
            let mut got = Vec::new();
            for answer in script {
                let Ok(req) = recv(&mut theirs) else { break };
                got.push(req);
                send(&mut theirs, &answer).unwrap();
            }
            got
        });
        (ours, h)
    }

    #[test]
    fn the_right_password_starts_their_desktop() {
        let (mut s, h) = greetd(vec![
            json!({ "type": "auth_message", "auth_message_type": "secret", "auth_message": "Password: " }),
            json!({ "type": "success" }),
            json!({ "type": "success" }),
        ]);
        let o = log_in(&mut s, "aqeel", "secret", SESSION, SESSION_ENV);
        assert_eq!(o, Outcome::Started);
        let got = h.join().unwrap();
        assert_eq!(
            got[0],
            json!({ "type": "create_session", "username": "aqeel" })
        );
        assert_eq!(
            got[1],
            json!({ "type": "post_auth_message_response", "response": "secret" })
        );
        assert_eq!(
            got[2],
            json!({ "type": "start_session", "cmd": ["start-hyprland"], "env": ["XDG_SESSION_TYPE=wayland"] })
        );
    }

    #[test]
    fn a_wrong_password_cancels_so_the_next_try_starts_clean() {
        let (mut s, h) = greetd(vec![
            json!({ "type": "auth_message", "auth_message_type": "secret", "auth_message": "Password: " }),
            json!({ "type": "error", "error_type": "auth_error", "description": "pam_authenticate: AUTH_ERR" }),
            json!({ "type": "success" }),
        ]);
        assert_eq!(
            log_in(&mut s, "aqeel", "nope", SESSION, SESSION_ENV),
            Outcome::Wrong
        );
        let got = h.join().unwrap();
        assert_eq!(got[2], json!({ "type": "cancel_session" }));
    }

    #[test]
    fn info_lines_get_an_empty_answer_and_a_second_question_stops() {
        let (mut s, h) = greetd(vec![
            json!({ "type": "auth_message", "auth_message_type": "info", "auth_message": "Hello" }),
            json!({ "type": "auth_message", "auth_message_type": "secret", "auth_message": "Password: " }),
            json!({ "type": "auth_message", "auth_message_type": "secret", "auth_message": "New password: " }),
            json!({ "type": "success" }),
        ]);
        assert_eq!(
            log_in(&mut s, "aqeel", "secret", SESSION, SESSION_ENV),
            Outcome::Failed("Can't log in here: New password:".into())
        );
        let got = h.join().unwrap();
        assert_eq!(got[1], json!({ "type": "post_auth_message_response" }));
        assert_eq!(got[3], json!({ "type": "cancel_session" }));
    }

    #[test]
    fn other_errors_say_what_greetd_said() {
        let (mut s, _h) = greetd(vec![
            json!({ "type": "auth_message", "auth_message_type": "secret", "auth_message": "Password: " }),
            json!({ "type": "success" }),
            json!({ "type": "error", "error_type": "error", "description": "no such command" }),
            json!({ "type": "success" }),
        ]);
        assert_eq!(
            log_in(&mut s, "aqeel", "secret", SESSION, SESSION_ENV),
            Outcome::Failed("no such command".into())
        );
    }

    #[test]
    fn a_closed_socket_is_a_failure_not_a_hang() {
        let (mut s, theirs) = UnixStream::pair().unwrap();
        drop(theirs);
        assert!(matches!(
            log_in(&mut s, "aqeel", "secret", SESSION, SESSION_ENV),
            Outcome::Failed(_)
        ));
    }
}
