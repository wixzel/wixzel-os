//! The dock's watch on logind (system bus), for the lock screen:
//!
//! - logind's `Lock` for this session (`loginctl lock-session`, which Home's
//!   Lock item runs) starts `wx-shell lock`.
//! - Before sleep: the dock holds a "delay" sleep inhibitor, so on
//!   `PrepareForSleep(true)` it starts the lock screen and lets go once the
//!   screen is locked (or after 2 s), and the machine wakes up locked. It
//!   takes the inhibitor again after waking.
//!
//! Without a system bus or logind, the dock goes on without (Super+L still
//! locks).

use std::{
    thread,
    time::{Duration, Instant},
};

use zbus::{
    blocking::{Connection, Proxy},
    zvariant::{OwnedFd, OwnedObjectPath},
};

const DEST: &str = "org.freedesktop.login1";

pub fn watch() {
    thread::spawn(|| {
        if let Err(e) = run() {
            eprintln!("wx-shell: locking on sleep and on loginctl is off: {e}");
        }
    });
}

fn manager(conn: &Connection) -> zbus::Result<Proxy<'static>> {
    Proxy::new(
        conn,
        DEST,
        "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager",
    )
}

/// This session's object path: the one this process runs in, else
/// `XDG_SESSION_ID`'s.
fn session(mgr: &Proxy<'_>) -> zbus::Result<OwnedObjectPath> {
    mgr.call("GetSessionByPID", &(std::process::id(),))
        .or_else(|e| match std::env::var("XDG_SESSION_ID") {
            Ok(id) if !id.is_empty() => mgr.call("GetSession", &(id,)),
            _ => Err(e),
        })
}

/// A delay inhibitor on sleep, held while the fd is open.
fn inhibit(mgr: &Proxy<'_>) -> Option<OwnedFd> {
    mgr.call(
        "Inhibit",
        &(
            "sleep",
            "Wixzel",
            "Lock the screen before sleeping",
            "delay",
        ),
    )
    .map_err(|e| eprintln!("wx-shell: can't hold off sleep to lock first: {e}"))
    .ok()
}

fn lock_now() {
    crate::me(&["lock"]);
}

/// Wait until the lock screen says the session is locked, at most `limit`.
fn wait_locked(limit: Duration) {
    let start = Instant::now();
    while start.elapsed() < limit {
        if crate::lock::locked_file().exists() {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
}

fn run() -> zbus::Result<()> {
    let conn = Connection::system()?;
    let mgr = manager(&conn)?;
    let path = session(&mgr)?;

    let locks = Proxy::new(
        &conn,
        DEST,
        path.into_inner(),
        "org.freedesktop.login1.Session",
    )?;
    thread::spawn(move || match locks.receive_signal("Lock") {
        Ok(signals) => {
            for _ in signals {
                lock_now();
            }
        }
        Err(e) => eprintln!("wx-shell: loginctl lock-session won't lock: {e}"),
    });

    let mut held = inhibit(&mgr);
    for msg in mgr.receive_signal("PrepareForSleep")? {
        let Ok(going) = msg.body().deserialize::<bool>() else {
            continue;
        };
        if going {
            if !crate::lock::running() {
                // A lock screen that died leaves its marker behind.
                let _ = std::fs::remove_file(crate::lock::locked_file());
                lock_now();
            }
            wait_locked(Duration::from_secs(2));
            held = None;
        } else if held.is_none() {
            held = inhibit(&mgr);
        }
    }
    drop(held);
    Ok(())
}
