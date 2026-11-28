//! A test tool: a pointer for headless Sway, driven from stdin.
//!
//! Headless Sway has no input devices, so clients never get pointer events,
//! and Sway's own `seat cursor` commands don't send motion while a button is
//! held. This adds a virtual pointer to the seat and reads one command per
//! line: `move X Y` (on a W × H output, given as arguments), `down`, `up`,
//! `rdown`, `rup`. That's how the desktop's dragging and clicking are tested
//! (target-test/desk-do.sh). Not installed anywhere.

use std::io::BufRead;

use wayland_client::{
    Connection, Dispatch, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_pointer::ButtonState, wl_registry, wl_seat},
};
use wayland_protocols_wlr::virtual_pointer::v1::client::{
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

wayland_client::delegate_noop!(State: ignore wl_seat::WlSeat);
wayland_client::delegate_noop!(State: ZwlrVirtualPointerManagerV1);
wayland_client::delegate_noop!(State: ZwlrVirtualPointerV1);

const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<u32> = std::env::args()
        .skip(1)
        .filter_map(|a| a.parse().ok())
        .collect();
    let (w, h) = match args[..] {
        [w, h] => (w, h),
        _ => (1600, 900),
    };
    let conn = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<State>(&conn)?;
    let qh = queue.handle();
    let seat: wl_seat::WlSeat = globals.bind(&qh, 1..=7, ())?;
    let manager: ZwlrVirtualPointerManagerV1 = globals.bind(&qh, 1..=2, ())?;
    let p = manager.create_virtual_pointer(Some(&seat), &qh, ());
    queue.roundtrip(&mut State)?;
    let start = std::time::Instant::now();
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        let t = start.elapsed().as_millis() as u32;
        let words: Vec<&str> = line.split_whitespace().collect();
        match words[..] {
            ["move", x, y] => {
                let (x, y): (u32, u32) = (x.parse()?, y.parse()?);
                p.motion_absolute(t, x.min(w - 1), y.min(h - 1), w, h);
            }
            ["down"] => p.button(t, BTN_LEFT, ButtonState::Pressed),
            ["up"] => p.button(t, BTN_LEFT, ButtonState::Released),
            ["rdown"] => p.button(t, BTN_RIGHT, ButtonState::Pressed),
            ["rup"] => p.button(t, BTN_RIGHT, ButtonState::Released),
            _ => {
                eprintln!("virtual-pointer: unknown command {line:?}");
                continue;
            }
        }
        p.frame();
        queue.roundtrip(&mut State)?;
    }
    Ok(())
}
