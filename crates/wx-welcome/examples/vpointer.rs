//! Dev tool for dev/welcome-run.sh: one virtual pointer that stays for the
//! whole run, so clicks reach the surface. (wlrctl makes a new device per
//! call, and it is gone before the click is delivered.) Reads commands on
//! stdin, one per line:
//!   at X Y      move to X, Y (pixels on a WIDTH×HEIGHT output)
//!   click       left click
//! Usage: vpointer WIDTH HEIGHT

use std::io::BufRead;

use smithay_client_toolkit::reexports::client::{
    Connection, Dispatch, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_pointer, wl_registry, wl_seat},
};
use smithay_client_toolkit::reexports::protocols_wlr::virtual_pointer::v1::client::{
    zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1,
    zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1,
};

struct State;

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
impl Dispatch<wl_seat::WlSeat, ()> for State {
    fn event(
        _: &mut Self,
        _: &wl_seat::WlSeat,
        _: wl_seat::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
impl Dispatch<ZwlrVirtualPointerManagerV1, ()> for State {
    fn event(
        _: &mut Self,
        _: &ZwlrVirtualPointerManagerV1,
        _: <ZwlrVirtualPointerManagerV1 as smithay_client_toolkit::reexports::client::Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
impl Dispatch<ZwlrVirtualPointerV1, ()> for State {
    fn event(
        _: &mut Self,
        _: &ZwlrVirtualPointerV1,
        _: <ZwlrVirtualPointerV1 as smithay_client_toolkit::reexports::client::Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<u32> = std::env::args()
        .skip(1)
        .filter_map(|a| a.parse().ok())
        .collect();
    let [w, h] = args[..] else {
        return Err("usage: vpointer WIDTH HEIGHT".into());
    };
    let conn = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<State>(&conn)?;
    let qh = queue.handle();
    let seat: wl_seat::WlSeat = globals.bind(&qh, 1..=7, ())?;
    let manager: ZwlrVirtualPointerManagerV1 = globals.bind(&qh, 1..=2, ())?;
    let pointer = manager.create_virtual_pointer(Some(&seat), &qh, ());
    queue.roundtrip(&mut State)?;
    let mut t = 0u32;
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        let words: Vec<&str> = line.split_whitespace().collect();
        t += 10;
        match words.as_slice() {
            ["at", x, y] => {
                pointer.motion_absolute(t, x.parse()?, y.parse()?, w, h);
                pointer.frame();
            }
            ["click"] => {
                pointer.button(t, 0x110, wl_pointer::ButtonState::Pressed);
                pointer.frame();
                conn.flush()?;
                std::thread::sleep(std::time::Duration::from_millis(60));
                pointer.button(t + 60, 0x110, wl_pointer::ButtonState::Released);
                pointer.frame();
            }
            _ => eprintln!("vpointer: {line:?}?"),
        }
        conn.flush()?;
        queue.roundtrip(&mut State)?;
    }
    pointer.destroy();
    conn.flush()?;
    Ok(())
}
