//! wx-platform: Slint on Wayland, drawn in software, for every Wixzel app.
//!
//! Slint has no layer-shell support, so this is our own small backend
//! (m4-toolkit.md, decided 2026-11-28): smithay-client-toolkit opens a
//! wlr-layer-shell surface and a shared-memory buffer, Slint's
//! `MinimalSoftwareWindow` renders into it, and pointer events are passed
//! through to Slint. One surface per process. The same backend opens a
//! normal window (an xdg toplevel, [`run_window`]) for apps such as Settings
//! and Files, which Hyprland frames with the Wixzel title bar, and the lock
//! screen (ext-session-lock-v1, [`run_lock`]).
//!
//! wx-shell, wx-settings and wx-files all use this crate; it used to be
//! wx-shell's `layer.rs`, included by path, plus a copy of it in Files.
//!
//! At a fractional output scale (1.25 on the Pi's monitor) the surface draws
//! at exactly that scale (wp_fractional_scale_v1 and wp_viewporter), so the
//! compositor shows our pixels as they are instead of shrinking a scale-2
//! buffer, which roughened every edge (m4-pi-issues R2.10).
//!
//! The clipboard and drag and drop (ADR-0018) go through wl_data_device:
//! [`data`] is what apps call, and the surface below carries it out. Slint's
//! text fields copy and paste through it too, so they work with every app.
//! The middle-click selection (primary selection) isn't served yet.

pub mod data;
mod data_surface;
mod main_display;
pub mod uri;

use std::{
    cell::Cell,
    error::Error,
    rc::Rc,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use slint::{
    LogicalPosition, PhysicalSize, PlatformError, SharedString,
    platform::{
        Clipboard, Key, Platform, PointerEventButton, WindowAdapter, WindowEvent,
        software_renderer::{MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType},
    },
};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, FrameCallbackData, Region},
    data_device_manager::{
        DataDeviceManagerState,
        data_device::DataDevice,
        data_offer::DragOffer,
        data_source::{CopyPasteSource, DragSource},
    },
    delegate_registry,
    dispatch2::Dispatch2,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::{EventLoop, LoopHandle},
        calloop_wayland_source::WaylandSource,
        client::{
            Connection, Proxy, QueueHandle,
            globals::registry_queue_init,
            protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface},
        },
        protocols::wp::{
            cursor_shape::v1::client::wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1},
            fractional_scale::v1::client::{
                wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
                wp_fractional_scale_v1::{self, WpFractionalScaleV1},
            },
            viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
        },
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        Capability, SeatHandler, SeatState,
        keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers},
        pointer::{
            PointerEvent, PointerEventKind, PointerHandler, cursor_shape::CursorShapeManager,
        },
    },
    session_lock::{
        SessionLock, SessionLockHandler, SessionLockState, SessionLockSurface,
        SessionLockSurfaceConfigure,
    },
    shell::{
        WaylandSurface,
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
        xdg::{
            XdgShell,
            window::{Window as XdgWindow, WindowConfigure, WindowDecorations, WindowHandler},
        },
    },
    shm::{Shm, ShmHandler, slot::SlotPool},
};

/// Where a surface sits and how much of the screen it keeps for itself.
pub struct Placement {
    pub namespace: &'static str,
    pub layer: Layer,
    pub anchor: Anchor,
    /// Requested size; 0 means "stretch along the anchored edges".
    pub width: u32,
    pub height: u32,
    /// Pixels other windows keep clear of (the dock's reserve).
    pub exclusive_zone: i32,
    pub keyboard: KeyboardInteractivity,
    /// Take clicks only on the bottom this many pixels (0: the whole
    /// surface). The dock is taller than its reserve so app names can show
    /// above it; clicks above the reserve go to the window underneath.
    pub input_height: u32,
}

/// The Slint platform: every component gets the one software window.
struct LayerPlatform {
    window: Rc<MinimalSoftwareWindow>,
}

impl Platform for LayerPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.window.clone())
    }
    // Text fields' Ctrl C, X and V (ADR-0018). The middle-click selection
    // isn't served yet, so Slint keeps that one to itself.
    fn set_clipboard_text(&self, text: &str, clipboard: Clipboard) {
        if matches!(clipboard, Clipboard::DefaultClipboard) {
            data::copy(data::Payload::Text(text.to_owned()));
        }
    }
    fn clipboard_text(&self, clipboard: Clipboard) -> Option<String> {
        if matches!(clipboard, Clipboard::DefaultClipboard) {
            data::paste_text()
        } else {
            None
        }
    }
}

/// Install the platform. Call before creating any Slint component.
pub fn install() -> Result<Rc<MinimalSoftwareWindow>, PlatformError> {
    // NewBuffer: we hand Slint a fresh buffer each frame and it paints all of
    // it. Fine for a 72 px strip; damage tracking can come with the overlays.
    install_with(RepaintBufferType::NewBuffer)
}

/// Install the platform, keeping the window's pixels between frames: Slint
/// repaints only what changed and only that is sent to the compositor as
/// damage. For a big window that changes a little at a time (Files).
pub fn install_reused() -> Result<Rc<MinimalSoftwareWindow>, PlatformError> {
    install_with(RepaintBufferType::ReusedBuffer)
}

fn install_with(repaint: RepaintBufferType) -> Result<Rc<MinimalSoftwareWindow>, PlatformError> {
    REUSE.with(|r| r.set(matches!(repaint, RepaintBufferType::ReusedBuffer)));
    let window = MinimalSoftwareWindow::new(repaint);
    slint::platform::set_platform(Box::new(LayerPlatform {
        window: window.clone(),
    }))
    .map_err(|e| PlatformError::Other(e.to_string()))?;
    Ok(window)
}

static QUIT: AtomicBool = AtomicBool::new(false);
/// The lock screen's password was right: unlock and return from [`run_lock`].
static UNLOCK: AtomicBool = AtomicBool::new(false);

/// A listener the host registers (one of each per process).
type Listener<T> = Option<Box<dyn Fn(T)>>;

thread_local! {
    /// Called with whether Alt is held, each time the held modifiers change
    /// (and once when the surface gets the keyboard). The switcher acts when
    /// Alt is let go, even if that happened before it got the keyboard.
    static ON_ALT: std::cell::RefCell<Listener<bool>> = const { std::cell::RefCell::new(None) };
    /// Called with whether the pointer is on the surface, as it enters and
    /// leaves (the desktop closes its menu when the pointer goes elsewhere).
    static ON_POINTER: std::cell::RefCell<Listener<bool>> = const { std::cell::RefCell::new(None) };
    /// Called with the new scale each time it changes.
    static ON_SCALE: std::cell::RefCell<Listener<f32>> = const { std::cell::RefCell::new(None) };
    /// The surface's scale: device pixels per logical pixel (1.25, 2…).
    static SCALE: Cell<f32> = const { Cell::new(1.0) };
    /// The window keeps its pixels between frames ([`install_reused`]).
    static REUSE: Cell<bool> = const { Cell::new(false) };
}

/// What a window that draws its own frame (Frost, ADR-0016) asked of the
/// compositor from a click: done right after Slint has handled the event,
/// where the press's serial is at hand.
#[derive(Clone, Copy, PartialEq)]
enum FrameAsk {
    None,
    Move,
    Maximise,
    Minimise,
}

thread_local! {
    static FRAME_ASK: Cell<FrameAsk> = const { Cell::new(FrameAsk::None) };
    /// Called with the window's state when it changes: maximised, focused.
    static ON_FRAME: std::cell::RefCell<Listener<(bool, bool)>> = const { std::cell::RefCell::new(None) };
}

/// Start moving the window with the pointer (call from a press on the
/// app's header; a window with its own frame only).
pub fn begin_move() {
    FRAME_ASK.with(|a| a.set(FrameAsk::Move));
}

/// Maximise the window, or restore it if it is maximised.
pub fn toggle_maximise() {
    FRAME_ASK.with(|a| a.set(FrameAsk::Maximise));
}

/// How far a scroll moves, in logical pixels. A wheel notch is 60, as Slint
/// gives on other platforms (Hyprland's own figure is 15, which made lists
/// crawl); Slint's Flickable animates it. A touchpad's continuous scroll
/// stays one to one with the fingers.
fn scroll_pixels(axis: &smithay_client_toolkit::seat::pointer::AxisScroll) -> f32 {
    const NOTCH: f32 = 60.0;
    if axis.value120 != 0 {
        axis.value120 as f32 / 120.0 * NOTCH
    } else {
        axis.absolute as f32
    }
}

/// Whether a window is maximised, under Hyprland. Hyprland tells every
/// window it's maximised (so apps draw no shadow), so the configure's state
/// can't say, and the app's maximise icon never changed (R2.28). The window
/// is maximised from the size our maximise gave until its size changes
/// again: restored, resized, or maximised by a shortcut we don't see (which
/// leaves the icon showing maximise).
#[derive(Default)]
struct MaxTrack {
    /// The maximise asked for and not yet seen as a new size: true to
    /// maximise, false to restore.
    pending: Option<bool>,
    /// The size our maximise gave, while the window keeps it.
    size: Option<(u32, u32)>,
}

impl MaxTrack {
    /// Our maximise button toggled the window.
    fn asked(&mut self) {
        self.pending = Some(self.size.is_none());
    }

    /// A configure came, `resized` to `size` or not: maximised now?
    fn configured(&mut self, resized: bool, size: (u32, u32)) -> bool {
        if resized {
            match self.pending.take() {
                Some(true) => self.size = Some(size),
                Some(false) => self.size = None,
                None => {
                    if self.size.is_some_and(|s| s != size) {
                        self.size = None;
                    }
                }
            }
        }
        self.size.is_some()
    }
}

/// Whether the compositor is Hyprland.
fn under_hyprland() -> bool {
    std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some()
}

/// Toggle the active window's maximise as the title bar's button does
/// (crates/design's `tile_maximise_cmd`), without waiting for it. False if
/// hyprctl couldn't be started.
fn hyprland_maximise() -> bool {
    let child = std::process::Command::new("hyprctl")
        .args([
            "dispatch",
            "hl.dsp.window.fullscreen({ mode = \"maximized\" })",
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    match child {
        Ok(mut child) => {
            // Reap it off the UI thread.
            std::thread::spawn(move || child.wait());
            true
        }
        Err(_) => false,
    }
}

/// Minimise the window (Hyprland moves it to special:minimized).
pub fn minimise() {
    FRAME_ASK.with(|a| a.set(FrameAsk::Minimise));
}

/// Show the window's menu (Minimise, Maximise, Full screen, Close) at the
/// pointer: a right-click on the header of a window that draws its own
/// frame, where hyprbars draws no bar to right-click (R2.64). `wx-shell
/// window-menu --pid` finds this window and the pointer itself.
pub fn window_menu() {
    if let Ok(mut menu) = std::process::Command::new("wx-shell")
        .args(["window-menu", "--pid", &std::process::id().to_string()])
        .spawn()
    {
        // Reaped when it closes, so no zombie is left per right-click.
        std::thread::spawn(move || menu.wait());
    }
}

/// Hear the window's (maximised, focused) state as it changes.
pub fn on_frame(f: impl Fn((bool, bool)) + 'static) {
    ON_FRAME.with(|l| *l.borrow_mut() = Some(Box::new(f)));
}

/// A listener for the session being locked.
type LockedListener = Option<Box<dyn Fn()>>;

thread_local! {
    /// Called once the compositor says the session is locked (every output
    /// covered), so a caller waiting to sleep knows it's safe.
    static ON_LOCKED: std::cell::RefCell<LockedListener> = const { std::cell::RefCell::new(None) };
}

/// Hear when the session is locked (see `ON_LOCKED`).
pub fn on_locked(f: impl Fn() + 'static) {
    ON_LOCKED.with(|h| *h.borrow_mut() = Some(Box::new(f)));
}

/// Unlock the session and return from [`run_lock`] (the right password).
pub fn unlock() {
    UNLOCK.store(true, Ordering::Relaxed);
}

/// Hear whether Alt is held (see `ON_ALT`). One listener per process (only
/// the shell's switcher listens).
pub fn on_alt(f: impl Fn(bool) + 'static) {
    ON_ALT.with(|h| *h.borrow_mut() = Some(Box::new(f)));
}

/// Hear the pointer enter (true) and leave (false) the surface.
pub fn on_pointer(f: impl Fn(bool) + 'static) {
    ON_POINTER.with(|h| *h.borrow_mut() = Some(Box::new(f)));
}

/// Hear the surface's scale change, to redo anything sized to it (the apps'
/// own icons are scaled to the pixels they're drawn at).
pub fn on_scale(f: impl Fn(f32) + 'static) {
    ON_SCALE.with(|h| *h.borrow_mut() = Some(Box::new(f)));
}

/// The surface's scale now: 1 until the compositor has said.
pub fn scale() -> f32 {
    SCALE.with(Cell::get)
}

thread_local! {
    /// A layer surface's new layer and keyboard mode, applied on the next
    /// turn of [`run`]'s loop.
    static LAYER_ASK: Cell<Option<(Layer, KeyboardInteractivity)>> = const { Cell::new(None) };
    /// A layer surface's new input region: the top this many pixels, the
    /// whole surface for 0, or none of it for [`NO_INPUT`].
    static INPUT_ASK: Cell<Option<u32>> = const { Cell::new(None) };
}

/// Take clicks only on the top `px` pixels of a layer surface (0: all of
/// it), from the next turn of [`run`]'s loop: the full-screen bar waits
/// as a thin strip at the top edge and takes the whole bar once shown.
pub fn set_input_top(px: u32) {
    INPUT_ASK.with(|a| a.set(Some(px)));
}

/// [`set_input_top`]'s mark for an empty region.
const NO_INPUT: u32 = u32::MAX;

/// Take no clicks at all, from the next turn of [`run`]'s loop: the snap
/// preview covers the screen while a window is dragged under it.
pub fn set_no_input() {
    INPUT_ASK.with(|a| a.set(Some(NO_INPUT)));
}

/// Move a layer surface to another layer and keyboard mode while it runs:
/// setup steps aside (bottom, no keyboard) while a browser window it opened
/// is up, and comes back after. Windows and the lock screen ignore it.
pub fn set_layer(layer: Layer, keyboard: KeyboardInteractivity) {
    LAYER_ASK.with(|a| a.set(Some((layer, keyboard))));
}

/// Close the surface and return from [`run`] (Esc in the ask bar, say).
pub fn quit() {
    QUIT.store(true, Ordering::Relaxed);
}

/// Whether the compositor draws the Frost texture behind see-through windows
/// (ADR-0017): only our Hyprland does. `WX_FROST=0` turns it off, and the
/// frame keeps its flat tint.
pub fn frost_drawn() -> bool {
    std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some()
        && std::env::var("WX_FROST").as_deref() != Ok("0")
}

struct Surface {
    registry_state: RegistryState,
    seat_state: SeatState,
    output_state: OutputState,
    shm: Shm,
    pool: SlotPool,
    role: Role,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    /// Keyboards whose seat capability went away (a USB keyboard unplugged,
    /// or each `wtype` run in tests). Kept, never released: the compositor
    /// confirms a release inside a later dispatch, where sctk then drops its
    /// key-repeat source while calloop is dispatching, which panics
    /// ("RefCell already borrowed"). An inert wl_keyboard costs nothing.
    stale_keyboards: Vec<wl_keyboard::WlKeyboard>,
    loop_handle: LoopHandle<'static, Surface>,
    pointer: Option<wl_pointer::WlPointer>,
    /// The serial of the button press still held, if any: a move started
    /// while dragging uses it.
    last_press: Option<u32>,
    /// The seat the pointer belongs to: a window's move needs it.
    seat: Option<wl_seat::WlSeat>,
    /// The window's last (maximised, focused) state, to report changes only.
    frame_state: (bool, bool),
    /// Whether the window is maximised, under Hyprland.
    maximised: MaxTrack,
    // The compositor draws the pointer from its cursor theme (Wixzel); we
    // only name the shape. None when the compositor lacks cursor-shape-v1.
    cursor_shapes: Option<CursorShapeManager>,
    shape_device: Option<WpCursorShapeDeviceV1>,
    window: Rc<MinimalSoftwareWindow>,
    pixels: Vec<PremultipliedRgbaColor>,
    /// `pixels` are kept between frames and Slint paints only what changed
    /// ([`install_reused`]); otherwise each frame is painted whole.
    reuse: bool,
    /// The buffer size (device pixels) of the last frame drawn. When it
    /// changes, a kept window is painted again whole: its pixels are laid
    /// out for the old size, and Slint would only paint what changed.
    drawn_size: (u32, u32),
    /// The surface's size in logical pixels (what the compositor configures).
    width: u32,
    height: u32,
    /// The output's integer scale (wl_surface buffer scale): the buffer is
    /// width × scale by height × scale device pixels, so text is sharp on a
    /// scaled monitor instead of being stretched by the compositor. Used
    /// only without fractional scaling: at 1.25 the compositor sends 2 here
    /// and would shrink our buffer to fit, roughening every edge.
    scale: u32,
    /// The preferred fractional scale in 120ths (150 is 1.25), 0 until the
    /// compositor sends one. With the viewport it wins over `scale`: the
    /// buffer is drawn at exactly this scale and shown 1:1.
    scale120: u32,
    /// Kept alive for the surface's life; None without the protocols.
    _fractional_scale: Option<WpFractionalScaleV1>,
    viewport: Option<WpViewport>,
    /// The two protocols' managers, when the compositor has both: a lock
    /// makes its Slint surface later, per output, and attaches them then.
    scalers: Option<(WpFractionalScaleManagerV1, WpViewporter)>,
    configured: bool,
    /// A frame callback is outstanding: the compositor hasn't shown the last
    /// frame yet, so drawing now would be wasted.
    waiting_for_frame: bool,
    closed: bool,
    // The clipboard and drag and drop (ADR-0018, `data`).
    qh: QueueHandle<Surface>,
    conn: Connection,
    /// None when the compositor has no wl_data_device_manager.
    data_manager: Option<DataDeviceManagerState>,
    /// The seat's data device, made with the seat's first pointer or keyboard.
    data_device: Option<DataDevice>,
    /// The serial of the last key press or button press: the clipboard is
    /// set with it.
    input_serial: Option<u32>,
    /// Where the pointer last was on the surface, logical pixels.
    pointer_at: LogicalPosition,
    /// What we offer as the clipboard, while we hold it.
    selection_src: Option<CopyPasteSource>,
    /// A drag that started here, while it lasts, and what the target chose.
    drag_src: Option<DragSource>,
    drag_action: data::Action,
    /// The drag out of here lets the pointer through ([`data::start_drag_through`]).
    drag_through: bool,
    /// For input regions; None when the compositor didn't answer the bind.
    compositor: Option<CompositorState>,
    /// A drag over this surface, while it's here: its offer and the type
    /// it will be read as.
    drag_in: Option<(DragOffer, &'static str)>,
}

/// A normal app window: its title, app id and starting size in logical
/// pixels. The compositor may give it another size (Hyprland tiles it).
pub struct WindowSpec {
    pub title: &'static str,
    pub app_id: &'static str,
    pub width: u32,
    pub height: u32,
    pub min_width: u32,
    pub min_height: u32,
    /// The app draws its own frame (Frost, ADR-0016): the window buttons in
    /// its header's corner and no title bar. It asks for client-side
    /// decorations, so hyprbars leaves it alone; its header calls
    /// [`begin_move`], [`toggle_maximise`] and [`minimise`].
    pub own_frame: bool,
}

/// What the surface is to the compositor.
enum Role {
    Layer(LayerSurface),
    /// The window, and the size to use when the compositor leaves it to us.
    Window(XdgWindow, (u32, u32)),
    /// The lock screen (only wx-shell's `lock` makes one).
    Lock(LockRole),
}

/// A session lock: one lock surface on each output. Slint draws on the
/// first (`main`); the others are plain dark, as is any output plugged in
/// while locked. The compositor shows nothing of the session on any of
/// them until [`unlock`].
struct LockRole {
    lock: SessionLock,
    compositor: CompositorState,
    main: Option<SessionLockSurface>,
    others: Vec<SessionLockSurface>,
    /// The outputs that have a lock surface (one each, the protocol's rule).
    covered: Vec<wl_output::WlOutput>,
}

impl Role {
    /// The surface Slint draws into (None until a lock has its surfaces).
    fn wl_surface(&self) -> Option<&wl_surface::WlSurface> {
        match self {
            Role::Layer(l) => Some(l.wl_surface()),
            Role::Window(w, _) => Some(w.wl_surface()),
            Role::Lock(l) => l.main.as_ref().map(SessionLockSurface::wl_surface),
        }
    }
    fn commit(&self) {
        match self {
            Role::Layer(l) => l.commit(),
            Role::Window(w, _) => w.commit(),
            Role::Lock(l) => {
                if let Some(m) = &l.main {
                    m.wl_surface().commit();
                }
            }
        }
    }
}

/// Open the surface and run until the compositor closes it.
pub fn run(window: Rc<MinimalSoftwareWindow>, place: Placement) -> Result<(), Box<dyn Error>> {
    let conn = Connection::connect_to_env()?;
    let (globals, event_queue) = registry_queue_init(&conn)?;
    let qh: QueueHandle<Surface> = event_queue.handle();

    let compositor = CompositorState::bind(&globals, &qh)?;
    let layer_shell = LayerShell::bind(&globals, &qh)?;

    let wl_surface = compositor.create_surface(&qh);
    // The dock, the desktop, the ask bar and Home on the main display.
    let output = main_display::output_for(&conn, &globals, place.namespace);
    let layer = layer_shell.create_layer_surface(
        &qh,
        wl_surface,
        place.layer,
        Some(place.namespace),
        output.as_ref(),
    );
    layer.set_anchor(place.anchor);
    layer.set_size(place.width, place.height);
    layer.set_exclusive_zone(place.exclusive_zone);
    layer.set_keyboard_interactivity(place.keyboard);
    if place.input_height > 0 && place.height > place.input_height {
        // The region is copied when it's set, so it can go right after.
        if let Ok(region) = Region::new(&compositor) {
            let top = (place.height - place.input_height) as i32;
            // Wider than any screen: the surface stretches along the bottom.
            region.add(0, top, 1 << 16, place.input_height as i32);
            layer
                .wl_surface()
                .set_input_region(Some(region.wl_region()));
        }
    }
    // The first commit has no buffer; the compositor answers with a configure.
    layer.commit();
    serve(
        window,
        conn,
        globals,
        event_queue,
        Role::Layer(layer),
        (place.width, place.height),
    )
}

/// Open a normal window and run until it's closed (its close button, or
/// [`quit`]).
pub fn run_window(
    window: Rc<MinimalSoftwareWindow>,
    spec: WindowSpec,
) -> Result<(), Box<dyn Error>> {
    let conn = Connection::connect_to_env()?;
    let (globals, event_queue) = registry_queue_init(&conn)?;
    let qh: QueueHandle<Surface> = event_queue.handle();

    let compositor = CompositorState::bind(&globals, &qh)?;
    let xdg = XdgShell::bind(&globals, &qh)?;
    let wl_surface = compositor.create_surface(&qh);
    // The compositor draws the title bar (hyprbars in Hyprland), unless the
    // app draws its own frame.
    let deco = if spec.own_frame {
        WindowDecorations::RequestClient
    } else {
        WindowDecorations::RequestServer
    };
    let w = xdg.create_window(wl_surface, deco, &qh);
    w.set_title(spec.title);
    w.set_app_id(spec.app_id);
    w.set_min_size(Some((spec.min_width, spec.min_height)));
    w.commit();
    serve(
        window,
        conn,
        globals,
        event_queue,
        Role::Window(w, (spec.width, spec.height)),
        (spec.width, spec.height),
    )
}

/// Lock the session and show the lock screen until [`unlock`]. If this
/// process dies first, the session stays locked (the protocol's rule);
/// Hyprland then lets a new `wx-shell lock` take over
/// (`misc:allow_session_lock_restore`). An error if the compositor refused
/// the lock (another lock screen holds it) or has no session lock.
pub fn run_lock(window: Rc<MinimalSoftwareWindow>) -> Result<(), Box<dyn Error>> {
    let conn = Connection::connect_to_env()?;
    let (globals, event_queue) = registry_queue_init(&conn)?;
    let qh: QueueHandle<Surface> = event_queue.handle();
    let compositor = CompositorState::bind(&globals, &qh)?;
    let lock = SessionLockState::new(&globals, &qh).lock(&qh)?;
    serve(
        window,
        conn,
        globals,
        event_queue,
        Role::Lock(LockRole {
            lock,
            compositor,
            main: None,
            others: Vec::new(),
            covered: Vec::new(),
        }),
        (1, 1),
    )?;
    if UNLOCK.load(Ordering::Relaxed) {
        Ok(())
    } else {
        Err("the compositor ended or refused the lock".into())
    }
}

fn serve(
    window: Rc<MinimalSoftwareWindow>,
    conn: Connection,
    globals: smithay_client_toolkit::reexports::client::globals::GlobalList,
    event_queue: smithay_client_toolkit::reexports::client::EventQueue<Surface>,
    role: Role,
    size: (u32, u32),
) -> Result<(), Box<dyn Error>> {
    let qh: QueueHandle<Surface> = event_queue.handle();
    let shm = Shm::bind(&globals, &qh)?;
    let pool = SlotPool::new((size.0.max(1) * size.1.max(1) * 4) as usize, &shm)?;
    let mut event_loop: EventLoop<'static, Surface> = EventLoop::try_new()?;
    let mut surface = Surface {
        registry_state: RegistryState::new(&globals),
        seat_state: SeatState::new(&globals, &qh),
        output_state: OutputState::new(&globals, &qh),
        shm,
        pool,
        role,
        keyboard: None,
        stale_keyboards: Vec::new(),
        loop_handle: event_loop.handle(),
        pointer: None,
        seat: None,
        last_press: None,
        frame_state: (false, false),
        maximised: MaxTrack::default(),
        cursor_shapes: CursorShapeManager::bind(&globals, &qh).ok(),
        shape_device: None,
        window: window.clone(),
        pixels: Vec::new(),
        reuse: REUSE.with(Cell::get),
        drawn_size: (0, 0),
        width: 0,
        height: 0,
        scale: 1,
        scale120: 0,
        _fractional_scale: None,
        viewport: None,
        scalers: None,
        configured: false,
        waiting_for_frame: false,
        closed: false,
        qh: qh.clone(),
        conn: conn.clone(),
        data_manager: DataDeviceManagerState::bind(&globals, &qh).ok(),
        data_device: None,
        input_serial: None,
        pointer_at: LogicalPosition::new(0.0, 0.0),
        selection_src: None,
        drag_src: None,
        drag_action: data::Action::None,
        drag_through: false,
        compositor: CompositorState::bind(&globals, &qh).ok(),
        drag_in: None,
    };
    // Draw at the output's exact scale where the compositor offers it (both
    // protocols, or neither: a fractional scale needs the viewport to show
    // the bigger buffer at the surface's size).
    let fractions = globals
        .bind::<WpFractionalScaleManagerV1, _, _>(&qh, 1..=1, Scaling)
        .ok();
    let viewporter = globals.bind::<WpViewporter, _, _>(&qh, 1..=1, Scaling).ok();
    surface.scalers = fractions.zip(viewporter);
    // A lock has no surface yet: `cover` attaches them to its first one.
    if let Some(s) = surface.role.wl_surface().cloned() {
        surface.scale_exactly(&s, &qh);
    }

    // A lock surface on every output there is now.
    surface.lock_outputs(&qh);

    let flush = conn.clone();
    WaylandSource::new(conn, event_queue)
        .insert(event_loop.handle())
        .map_err(|e| e.error)?;

    while !surface.closed && !QUIT.load(Ordering::Relaxed) {
        if UNLOCK.load(Ordering::Relaxed) {
            if let Role::Lock(l) = &surface.role {
                l.lock.unlock();
            }
            flush.flush()?;
            break;
        }
        slint::platform::update_timers_and_animations();
        if let Some((layer, keyboard)) = LAYER_ASK.with(Cell::take)
            && let Role::Layer(l) = &surface.role
        {
            l.set_layer(layer);
            l.set_keyboard_interactivity(keyboard);
            l.commit();
        }
        if let Some(px) = INPUT_ASK.with(Cell::take)
            && let Role::Layer(l) = &surface.role
        {
            let region = (px > 0)
                .then(|| {
                    surface
                        .compositor
                        .as_ref()
                        .and_then(|c| Region::new(c).ok())
                })
                .flatten();
            if let Some(r) = &region
                && px != NO_INPUT
            {
                // Wider than any screen: the surface stretches along the top.
                r.add(0, 0, 1 << 16, px as i32);
            }
            l.wl_surface()
                .set_input_region(region.as_ref().map(Region::wl_region));
            l.commit();
        }
        surface.draw(&qh)?;
        // Sleep until Wayland has something for us or a Slint timer is due;
        // while something animates, wake for the next frame.
        let timeout = if window.has_active_animations() {
            Some(Duration::from_millis(16))
        } else {
            slint::platform::duration_until_next_timer_update()
        };
        event_loop.dispatch(timeout, &mut surface)?;
    }
    // Take the surface down and wait until the compositor has done the same,
    // so what the caller does next happens after it's gone. Hyprland refuses
    // to focus a window while a layer that holds the keyboard is mapped:
    // Alt+Tab's pick stayed behind until the switcher had gone (Pi, R2.20).
    drop(surface);
    let _ = flush.roundtrip();
    Ok(())
}

impl Surface {
    fn draw(&mut self, qh: &QueueHandle<Self>) -> Result<(), Box<dyn Error>> {
        if !self.configured || self.waiting_for_frame || self.width == 0 || self.height == 0 {
            return Ok(());
        }
        let (bw, bh) = self.buffer_size();
        let (w, h) = (bw as usize, bh as usize);
        let reuse = self.reuse;
        let new_size = self.drawn_size != (bw, bh);
        if reuse && new_size {
            self.pixels.clear();
        }
        self.pixels.resize(w * h, PremultipliedRgbaColor::default());
        let pixels = &mut self.pixels;
        // What changed, for a kept window: (x, y, width, height).
        let mut dirty = None;
        let drawn = self.window.draw_if_needed(|renderer| {
            if !reuse {
                pixels.fill(PremultipliedRgbaColor::default());
                renderer.render(pixels, w);
                return;
            }
            // Kept between frames: Slint paints only what changed, and all
            // of it after a resize (or the output's scale changing after the
            // window opened). Changing the repaint type drops what the
            // renderer kept from earlier frames.
            if new_size {
                renderer.set_repaint_buffer_type(RepaintBufferType::NewBuffer);
            }
            let region = renderer.render(pixels, w);
            if new_size {
                renderer.set_repaint_buffer_type(RepaintBufferType::ReusedBuffer);
            }
            let (o, s) = (region.bounding_box_origin(), region.bounding_box_size());
            dirty = Some((o.x, o.y, s.width as i32, s.height as i32));
        });
        if !drawn {
            return Ok(());
        }
        self.drawn_size = (bw, bh);

        let stride = bw as i32 * 4;
        let (buffer, canvas) =
            self.pool
                .create_buffer(bw as i32, bh as i32, stride, wl_shm::Format::Argb8888)?;
        // wl_shm ARGB8888 is premultiplied and little-endian: B, G, R, A in memory.
        for (out, p) in canvas
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(self.pixels.iter())
        {
            out.copy_from_slice(&[p.blue, p.green, p.red, p.alpha]);
        }
        let Some(s) = self.role.wl_surface() else {
            return Ok(());
        };
        if let Some(v) = self.viewport.as_ref().filter(|_| self.scale120 > 0) {
            // Drawn at the fractional scale: shown at the surface's size.
            s.set_buffer_scale(1);
            v.set_destination(self.width as i32, self.height as i32);
        } else {
            s.set_buffer_scale(self.scale as i32);
        }
        // The whole buffer is new to the compositor, but for a kept window
        // only the changed part differs from the last frame.
        let (x, y, dw, dh) = match dirty {
            Some(d) if !new_size => d,
            _ => (0, 0, bw as i32, bh as i32),
        };
        s.damage_buffer(x, y, dw.max(1), dh.max(1));
        s.frame(qh, FrameCallbackData(s.clone()));
        buffer.attach_to(s)?;
        self.role.commit();
        self.waiting_for_frame = true;
        Ok(())
    }
}

impl Surface {
    /// Whether the buffer is drawn at the fractional scale.
    fn fractional(&self) -> bool {
        self.viewport.is_some() && self.scale120 > 0
    }

    /// Device pixels per logical pixel.
    fn scale_factor(&self) -> f32 {
        if self.fractional() {
            self.scale120 as f32 / 120.0
        } else {
            self.scale as f32
        }
    }

    /// The buffer's size in device pixels: the logical size times the
    /// scale, rounded half up as the fractional-scale protocol asks.
    fn buffer_size(&self) -> (u32, u32) {
        if self.fractional() {
            let px = |v: u32| (v * self.scale120 + 60) / 120;
            (px(self.width).max(1), px(self.height).max(1))
        } else {
            (self.width * self.scale, self.height * self.scale)
        }
    }

    /// Tells Slint the buffer's new size in device pixels; Slint lays out
    /// in logical pixels, size / scale factor.
    fn resized(&mut self) {
        let (w, h) = self.buffer_size();
        self.window.set_size(PhysicalSize::new(w, h));
        self.window.request_redraw();
    }

    /// The scale changed (either kind): tell Slint, resize, and let the host
    /// redo what it sized to the old one.
    fn rescaled(&mut self) {
        let factor = self.scale_factor();
        self.window.dispatch_event(WindowEvent::ScaleFactorChanged {
            scale_factor: factor,
        });
        self.resized();
        SCALE.with(|s| s.set(factor));
        ON_SCALE.with(|h| {
            if let Some(f) = h.borrow().as_ref() {
                f(factor);
            }
        });
    }
}

impl CompositorHandler for Surface {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        factor: i32,
    ) {
        // A lock's plain surfaces on other outputs don't change how Slint draws.
        if self.role.wl_surface() != Some(surface) {
            return;
        }
        let scale = factor.clamp(1, 4) as u32;
        if scale != self.scale {
            self.scale = scale;
            // Kept for when there's no fractional scale; ignored while
            // there is one.
            if !self.fractional() {
                self.rescaled();
            }
        }
    }
    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }
    fn frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        _: u32,
    ) {
        if self.role.wl_surface() == Some(surface) {
            self.waiting_for_frame = false;
        }
    }
    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for Surface {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }
    fn new_output(&mut self, _: &Connection, qh: &QueueHandle<Self>, output: wl_output::WlOutput) {
        // The main display is back: end, and the session starts this again
        // on it (main_display).
        let name = self.output_state.info(&output).and_then(|i| i.name);
        if main_display::awaited(name.as_deref()) {
            QUIT.store(true, Ordering::Relaxed);
        }
        // sctk says this for the outputs there at the start too, and for a
        // screen plugged in while locked: each gets one lock surface.
        self.cover(output, qh);
    }
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl Surface {
    /// For a lock: a lock surface on each output, Slint's on the first.
    /// Draw `s` at the output's exact scale, if the compositor offers it.
    fn scale_exactly(&mut self, s: &wl_surface::WlSurface, qh: &QueueHandle<Self>) {
        if let Some((f, v)) = &self.scalers {
            self._fractional_scale = Some(f.get_fractional_scale(s, qh, Scaling));
            self.viewport = Some(v.get_viewport(s, qh, Scaling));
        }
    }

    fn lock_outputs(&mut self, qh: &QueueHandle<Self>) {
        let outputs: Vec<wl_output::WlOutput> = self.output_state.outputs().collect();
        for o in outputs {
            self.cover(o, qh);
        }
    }

    /// For a lock: a lock surface on `output` unless it has one. The first
    /// is Slint's; the rest are plain.
    fn cover(&mut self, output: wl_output::WlOutput, qh: &QueueHandle<Self>) {
        let Role::Lock(l) = &mut self.role else {
            return;
        };
        if l.covered.contains(&output) {
            return;
        }
        let s = l.compositor.create_surface(qh);
        let ls = l.lock.create_lock_surface(s, &output, qh);
        l.covered.push(output);
        if l.main.is_some() {
            l.others.push(ls);
            return;
        }
        // Slint's surface: drawn at the exact scale, like the others.
        let ws = ls.wl_surface().clone();
        l.main = Some(ls);
        self.scale_exactly(&ws, qh);
    }

    /// Fill a lock surface on another output with the lock's dark ground.
    fn blank(&mut self, s: &SessionLockSurface, (w, h): (u32, u32)) {
        let (w, h) = (w.max(1) as i32, h.max(1) as i32);
        let Ok((buffer, canvas)) = self
            .pool
            .create_buffer(w, h, w * 4, wl_shm::Format::Argb8888)
        else {
            return;
        };
        // #191815, as B, G, R, A in memory.
        for px in canvas.as_chunks_mut::<4>().0 {
            px.copy_from_slice(&[0x15, 0x18, 0x19, 0xFF]);
        }
        let ws = s.wl_surface();
        ws.damage_buffer(0, 0, w, h);
        if buffer.attach_to(ws).is_ok() {
            ws.commit();
        }
    }
}

impl SessionLockHandler for Surface {
    fn locked(&mut self, _: &Connection, _: &QueueHandle<Self>, _: SessionLock) {
        ON_LOCKED.with(|h| {
            if let Some(f) = h.borrow().as_ref() {
                f();
            }
        });
    }

    fn finished(&mut self, _: &Connection, _: &QueueHandle<Self>, _: SessionLock) {
        self.closed = true;
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: SessionLockSurface,
        configure: SessionLockSurfaceConfigure,
        _: u32,
    ) {
        if self.role.wl_surface() != Some(surface.wl_surface()) {
            self.blank(&surface, configure.new_size);
            return;
        }
        let (w, h) = configure.new_size;
        if (w, h) != (self.width, self.height) {
            self.width = w;
            self.height = h;
            self.resized();
        }
        // Answered by the next draw's commit; draw even if nothing changed.
        self.configured = true;
        self.window.request_redraw();
    }
}

impl LayerShellHandler for Surface {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface) {
        self.closed = true;
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _: u32,
    ) {
        let (w, h) = configure.new_size;
        if (w, h) != (self.width, self.height) {
            self.width = w;
            self.height = h;
            self.resized();
        }
        self.configured = true;
        // A configure can arrive while we wait for a frame; the next frame
        // callback still comes, so there is nothing else to do here.
    }
}

impl WindowHandler for Surface {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &XdgWindow) {
        self.closed = true;
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &XdgWindow,
        configure: WindowConfigure,
        _: u32,
    ) {
        let Role::Window(_, (dw, dh)) = &self.role else {
            return;
        };
        // No size from the compositor: ours to pick (the last one, or the
        // window's starting size).
        let keep = |cur: u32, d: u32| if cur > 0 { cur } else { d };
        let w = configure
            .new_size
            .0
            .map_or(keep(self.width, *dw), |v| v.get());
        let h = configure
            .new_size
            .1
            .map_or(keep(self.height, *dh), |v| v.get());
        let resized = (w, h) != (self.width, self.height);
        if resized {
            self.width = w;
            self.height = h;
            self.resized();
        }
        let maximised = if under_hyprland() {
            self.maximised.configured(resized, (w, h))
        } else {
            configure.is_maximized()
        };
        let state = (maximised, configure.is_activated());
        if state != self.frame_state {
            self.frame_state = state;
            ON_FRAME.with(|l| {
                if let Some(f) = l.borrow().as_ref() {
                    f(state);
                }
            });
        }
        // A configure must be answered by a commit; the next draw makes one
        // (redraw it even if nothing in it changed).
        self.configured = true;
        self.window.request_redraw();
    }
}

impl SeatHandler for Surface {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
    fn new_capability(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            // Client-side repeat for compositors that don't repeat keys themselves.
            let repeat = Box::new(
                |s: &mut Surface, _: &wl_keyboard::WlKeyboard, e: KeyEvent| s.key(e, true, None),
            );
            self.keyboard = self
                .seat_state
                .get_keyboard_with_repeat(qh, &seat, None, self.loop_handle.clone(), repeat)
                .ok();
        }
        // The clipboard and drag and drop: one data device for the seat.
        if (capability == Capability::Pointer || capability == Capability::Keyboard)
            && self.data_device.is_none()
            && let Some(m) = &self.data_manager
        {
            self.data_device = Some(m.get_data_device(qh, &seat));
        }
        if capability == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seat_state.get_pointer(qh, &seat).ok();
            self.seat = Some(seat.clone());
            if let (Some(p), Some(m)) = (&self.pointer, &self.cursor_shapes) {
                self.shape_device = Some(m.get_shape_device(p, qh));
            }
        }
    }
    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard
            && let Some(k) = self.keyboard.take()
        {
            self.stale_keyboards.push(k);
        }
        if capability == Capability::Pointer {
            if let Some(d) = self.shape_device.take() {
                d.destroy();
            }
            if let Some(p) = self.pointer.take() {
                p.release();
            }
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

/// Tell the host the pointer entered or left (see `ON_POINTER`).
fn pointer_hook(on: bool) {
    ON_POINTER.with(|h| {
        if let Some(f) = h.borrow().as_ref() {
            f(on);
        }
    });
}

/// Linux input button codes (linux/input-event-codes.h).
fn button(code: u32) -> PointerEventButton {
    match code {
        0x110 => PointerEventButton::Left,
        0x111 => PointerEventButton::Right,
        0x112 => PointerEventButton::Middle,
        _ => PointerEventButton::Other,
    }
}

impl PointerHandler for Surface {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        for event in events {
            if Some(&event.surface) != self.role.wl_surface() {
                continue;
            }
            let position = LogicalPosition::new(event.position.0 as f32, event.position.1 as f32);
            self.pointer_at = position;
            let e = match event.kind {
                PointerEventKind::Enter { serial } => {
                    // Without this the compositor keeps whatever pointer was last shown.
                    if let Some(d) = &self.shape_device {
                        d.set_shape(serial, Shape::Default);
                    }
                    pointer_hook(true);
                    WindowEvent::PointerMoved { position }
                }
                PointerEventKind::Motion { .. } => WindowEvent::PointerMoved { position },
                PointerEventKind::Leave { .. } => {
                    pointer_hook(false);
                    WindowEvent::PointerExited
                }
                PointerEventKind::Press {
                    button: b, serial, ..
                } => {
                    self.last_press = Some(serial);
                    self.input_serial = Some(serial);
                    WindowEvent::PointerPressed {
                        position,
                        button: button(b),
                    }
                }
                PointerEventKind::Release { button: b, .. } => {
                    self.last_press = None;
                    WindowEvent::PointerReleased {
                        position,
                        button: button(b),
                    }
                }
                PointerEventKind::Axis {
                    horizontal,
                    vertical,
                    ..
                } => WindowEvent::PointerScrolled {
                    position,
                    delta_x: -scroll_pixels(&horizontal),
                    delta_y: -scroll_pixels(&vertical),
                },
            };
            self.window.dispatch_event(e);
            self.frame_ask(position);
            self.data_asks();
        }
    }
}

impl Surface {
    /// Do what the app's own frame asked for while handling the last
    /// pointer event, at `position`.
    fn frame_ask(&mut self, position: LogicalPosition) {
        let ask = FRAME_ASK.with(|a| a.replace(FrameAsk::None));
        let Role::Window(w, _) = &self.role else {
            return;
        };
        match ask {
            FrameAsk::None => {}
            FrameAsk::Move => {
                if let (Some(seat), Some(serial)) = (&self.seat, self.last_press) {
                    w.move_(seat, serial);
                    // The compositor keeps the button's release: tell Slint
                    // the press is over, or it stays pressed.
                    self.last_press = None;
                    self.window.dispatch_event(WindowEvent::PointerReleased {
                        position,
                        button: PointerEventButton::Left,
                    });
                }
            }
            FrameAsk::Maximise => {
                // Under Hyprland, ask for the title bar's own maximise (R2.28):
                // the window was just clicked, so it's the active one. The
                // xdg request below was ignored there: the config new users
                // got from Hyprland's example suppressed every app's maximise
                // request (fixed in image/desktop-setup.sh).
                if under_hyprland() && hyprland_maximise() {
                    self.maximised.asked();
                    return;
                }
                if self.frame_state.0 {
                    w.unset_maximized();
                } else {
                    w.set_maximized();
                }
            }
            FrameAsk::Minimise => w.set_minimized(),
        }
    }
}

impl ShmHandler for Surface {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

delegate_registry!(Surface);
// The data device's objects dispatch through `delegate_dispatch2!` below,
// to the handlers in `data_surface.rs`.

impl ProvidesRegistryState for Surface {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState, SeatState];
}

smithay_client_toolkit::delegate_dispatch2!(Surface);

/// The user data of the fractional-scale and viewporter objects.
struct Scaling;

impl Dispatch2<WpFractionalScaleManagerV1, Surface> for Scaling {
    fn event(
        &self,
        _: &mut Surface,
        _: &WpFractionalScaleManagerV1,
        _: <WpFractionalScaleManagerV1 as Proxy>::Event,
        _: &Connection,
        _: &QueueHandle<Surface>,
    ) {
        // No events.
    }
}

impl Dispatch2<WpViewporter, Surface> for Scaling {
    fn event(
        &self,
        _: &mut Surface,
        _: &WpViewporter,
        _: <WpViewporter as Proxy>::Event,
        _: &Connection,
        _: &QueueHandle<Surface>,
    ) {
        // No events.
    }
}

impl Dispatch2<WpViewport, Surface> for Scaling {
    fn event(
        &self,
        _: &mut Surface,
        _: &WpViewport,
        _: <WpViewport as Proxy>::Event,
        _: &Connection,
        _: &QueueHandle<Surface>,
    ) {
        // No events.
    }
}

impl Dispatch2<WpFractionalScaleV1, Surface> for Scaling {
    fn event(
        &self,
        s: &mut Surface,
        _: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        _: &Connection,
        _: &QueueHandle<Surface>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            // 120ths; kept within 1x to 4x like the integer scale.
            let scale = scale.clamp(120, 480);
            if scale != s.scale120 {
                s.scale120 = scale;
                s.rescaled();
            }
        }
    }
}

/// The Slint key for keys that type no text; None for the rest.
fn special(sym: Keysym) -> Option<Key> {
    Some(match sym {
        Keysym::Escape => Key::Escape,
        Keysym::Return | Keysym::KP_Enter => Key::Return,
        Keysym::BackSpace => Key::Backspace,
        Keysym::Delete | Keysym::KP_Delete => Key::Delete,
        Keysym::Tab => Key::Tab,
        Keysym::ISO_Left_Tab => Key::Backtab,
        Keysym::Left | Keysym::KP_Left => Key::LeftArrow,
        Keysym::Right | Keysym::KP_Right => Key::RightArrow,
        Keysym::Up | Keysym::KP_Up => Key::UpArrow,
        Keysym::Down | Keysym::KP_Down => Key::DownArrow,
        Keysym::Home | Keysym::KP_Home => Key::Home,
        Keysym::End | Keysym::KP_End => Key::End,
        Keysym::Page_Up | Keysym::KP_Page_Up => Key::PageUp,
        Keysym::Page_Down | Keysym::KP_Page_Down => Key::PageDown,
        Keysym::Shift_L | Keysym::Shift_R => Key::Shift,
        Keysym::Control_L | Keysym::Control_R => Key::Control,
        Keysym::Alt_L | Keysym::Alt_R => Key::Alt,
        Keysym::Super_L | Keysym::Super_R => Key::Meta,
        // Rename, in Files.
        Keysym::F2 => Key::F2,
        _ => return None,
    })
}

impl Surface {
    /// Pass a key to Slint: a press (or a repeat, which is another press),
    /// or a release.
    fn key(&mut self, event: KeyEvent, pressed: bool, serial: Option<u32>) {
        if serial.is_some() {
            self.input_serial = serial;
        }
        let text: SharedString = match special(event.keysym) {
            Some(k) => k.into(),
            None => match event.utf8.as_deref() {
                Some(t) if !t.is_empty() && !t.chars().any(char::is_control) => t.into(),
                // A release carries no text: name the key by its symbol's char.
                _ => match event.keysym.key_char() {
                    Some(c) if !c.is_control() => c.into(),
                    _ => return,
                },
            },
        };
        let e = if pressed {
            WindowEvent::KeyPressed { text }
        } else {
            WindowEvent::KeyReleased { text }
        };
        self.window.dispatch_event(e);
        // Ctrl C in a text field, or an app's copy: set it with this key.
        self.data_asks();
    }
}

impl KeyboardHandler for Surface {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: &wl_surface::WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
        self.window
            .dispatch_event(WindowEvent::WindowActiveChanged(true));
    }
    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: &wl_surface::WlSurface,
        _: u32,
    ) {
        self.window
            .dispatch_event(WindowEvent::WindowActiveChanged(false));
    }
    fn press_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        serial: u32,
        event: KeyEvent,
    ) {
        self.key(event, true, Some(serial));
    }
    fn repeat_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        self.key(event, true, None);
    }
    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        self.key(event, false, None);
    }
    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        m: Modifiers,
        _: RawModifiers,
        _: u32,
    ) {
        // Slint tracks modifiers from the Shift, Control, Alt and Meta key
        // events themselves; only the switcher listens here.
        ON_ALT.with(|h| {
            if let Some(f) = h.borrow().as_ref() {
                f(m.alt);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::MaxTrack;

    #[test]
    fn maximise_shows_until_the_size_changes() {
        let mut m = MaxTrack::default();
        assert!(
            !m.configured(true, (800, 600)),
            "a new window isn't maximised"
        );
        m.asked();
        assert!(!m.configured(false, (800, 600)), "not before the new size");
        assert!(
            m.configured(true, (1900, 1000)),
            "maximised at the new size"
        );
        assert!(m.configured(false, (1900, 1000)), "a focus change keeps it");
        m.asked();
        assert!(!m.configured(true, (800, 600)), "restored");
        m.asked();
        assert!(m.configured(true, (1900, 1000)));
        assert!(!m.configured(true, (1200, 900)), "a resize ends it");
    }
}
