//! Slint in a normal Wayland window (an xdg toplevel), drawn in software.
//!
//! A copy of wx-shell's layer backend (`crates/wx-shell/src/layer.rs`) with
//! the layer surface swapped for a window, because Slint's own windowing
//! needs a GPU or a font stack we don't ship. The Settings branch is giving
//! `layer.rs` the same window mode (`run_window`, `WindowSpec`); once that
//! is merged, Files should use it and this file goes.
//!
//! The compositor draws the title bar (hyprbars in Hyprland), so the window
//! asks for server-side decorations and draws none of its own.
//!
//! At a fractional output scale (1.25 on the Pi's monitor) it draws at
//! exactly that scale (wp_fractional_scale_v1 and wp_viewporter), as
//! layer.rs does, instead of a scale-2 buffer the compositor shrinks
//! (m4-pi-issues R2.10).
use std::{cell::Cell, error::Error, rc::Rc, time::Duration};

use slint::{
    LogicalPosition, PhysicalSize, PlatformError, SharedString,
    platform::{
        Key, Platform, PointerEventButton, WindowAdapter, WindowEvent,
        software_renderer::{MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType},
    },
};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, FrameCallbackData},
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
    shell::{
        WaylandSurface,
        xdg::{
            XdgShell,
            window::{Window as XdgWindow, WindowConfigure, WindowDecorations, WindowHandler},
        },
    },
    shm::{Shm, ShmHandler, slot::SlotPool},
};

/// A window: its title, app id and starting size in logical pixels. The
/// compositor may give it another size (Hyprland tiles it).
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

/// What the app's own frame asked of the compositor from a click: done right
/// after Slint has handled the event, where the press's serial is at hand.
#[derive(Clone, Copy, PartialEq)]
enum FrameAsk {
    None,
    Move,
    Maximise,
    Minimise,
}

/// Called with the window's (maximised, focused) state.
type FrameListener = Option<Box<dyn Fn((bool, bool))>>;

thread_local! {
    static FRAME_ASK: Cell<FrameAsk> = const { Cell::new(FrameAsk::None) };
    /// The app's own close button was pressed.
    static QUIT: Cell<bool> = const { Cell::new(false) };
    static ON_FRAME: std::cell::RefCell<FrameListener> = const { std::cell::RefCell::new(None) };
}

/// Close the window: [`run`] returns.
pub fn quit() {
    QUIT.with(|q| q.set(true));
}

/// Whether the compositor draws the Frost texture behind see-through windows
/// (ADR-0017): only our Hyprland does. `WX_FROST=0` turns it off, and the
/// frame keeps its flat tint.
pub fn frost_drawn() -> bool {
    std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some()
        && std::env::var("WX_FROST").as_deref() != Ok("0")
}

/// Start moving the window with the pointer (from a drag on the header).
pub fn begin_move() {
    FRAME_ASK.with(|a| a.set(FrameAsk::Move));
}

/// Maximise the window, or restore it if it is maximised.
pub fn toggle_maximise() {
    FRAME_ASK.with(|a| a.set(FrameAsk::Maximise));
}

/// Minimise the window (Hyprland moves it to special:minimized).
pub fn minimise() {
    FRAME_ASK.with(|a| a.set(FrameAsk::Minimise));
}

/// Hear the window's (maximised, focused) state as it changes.
pub fn on_frame(f: impl Fn((bool, bool)) + 'static) {
    ON_FRAME.with(|l| *l.borrow_mut() = Some(Box::new(f)));
}

/// The Slint platform: every component gets the one software window.
struct WindowPlatform {
    window: Rc<MinimalSoftwareWindow>,
}

impl Platform for WindowPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.window.clone())
    }
}

/// Install the platform. Call before creating any Slint component.
pub fn install() -> Result<Rc<MinimalSoftwareWindow>, PlatformError> {
    // ReusedBuffer: our copy of the window is kept between frames and Slint
    // repaints only what changed, which matters for a window this size.
    let window = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    slint::platform::set_platform(Box::new(WindowPlatform {
        window: window.clone(),
    }))
    .map_err(|e| PlatformError::Other(e.to_string()))?;
    Ok(window)
}

struct Surface {
    registry_state: RegistryState,
    seat_state: SeatState,
    output_state: OutputState,
    shm: Shm,
    pool: SlotPool,
    xdg: XdgWindow,
    /// The size to use when the compositor leaves it to us.
    default_size: (u32, u32),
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
    /// The seat the pointer belongs to: a move needs it.
    seat: Option<wl_seat::WlSeat>,
    /// The last (maximised, focused) state, to report changes only.
    frame_state: (bool, bool),
    // The compositor draws the pointer from its cursor theme (Wixzel); we
    // only name the shape. None when the compositor lacks cursor-shape-v1.
    cursor_shapes: Option<CursorShapeManager>,
    shape_device: Option<WpCursorShapeDeviceV1>,
    window: Rc<MinimalSoftwareWindow>,
    pixels: Vec<PremultipliedRgbaColor>,
    /// The buffer size (device pixels) of the last frame drawn. When it
    /// changes, the whole window is painted again: the kept pixels are laid
    /// out for the old size, and Slint would only paint what changed.
    drawn_size: (u32, u32),
    /// The surface's size in logical pixels (what the compositor configures).
    width: u32,
    height: u32,
    /// The output's integer scale (wl_surface buffer scale), used only
    /// without fractional scaling: at 1.25 the compositor sends 2 here and
    /// would shrink our buffer to fit, roughening every edge.
    scale: u32,
    /// The preferred fractional scale in 120ths (150 is 1.25), 0 until the
    /// compositor sends one. With the viewport it wins over `scale`.
    scale120: u32,
    /// Kept alive for the surface's life; None without the protocols.
    _fractional_scale: Option<WpFractionalScaleV1>,
    viewport: Option<WpViewport>,
    configured: bool,
    /// A frame callback is outstanding: the compositor hasn't shown the last
    /// frame yet, so drawing now would be wasted.
    waiting_for_frame: bool,
    closed: bool,
}

/// Open the window and run until it's closed (its close button).
pub fn run(window: Rc<MinimalSoftwareWindow>, spec: WindowSpec) -> Result<(), Box<dyn Error>> {
    let conn = Connection::connect_to_env()?;
    let (globals, event_queue) = registry_queue_init(&conn)?;
    let qh: QueueHandle<Surface> = event_queue.handle();

    let compositor = CompositorState::bind(&globals, &qh)?;
    let xdg_shell = XdgShell::bind(&globals, &qh)?;
    let shm = Shm::bind(&globals, &qh)?;

    let wl_surface = compositor.create_surface(&qh);
    // The compositor draws the title bar (hyprbars in Hyprland).
    // The compositor draws the title bar (hyprbars), unless the app draws
    // its own frame.
    let deco = if spec.own_frame {
        WindowDecorations::RequestClient
    } else {
        WindowDecorations::RequestServer
    };
    let xdg = xdg_shell.create_window(wl_surface, deco, &qh);
    xdg.set_title(spec.title);
    xdg.set_app_id(spec.app_id);
    xdg.set_min_size(Some((spec.min_width, spec.min_height)));
    // The first commit has no buffer; the compositor answers with a configure.
    xdg.commit();

    let pool = SlotPool::new((spec.width.max(1) * spec.height.max(1) * 4) as usize, &shm)?;
    let mut event_loop: EventLoop<'static, Surface> = EventLoop::try_new()?;
    let mut surface = Surface {
        registry_state: RegistryState::new(&globals),
        seat_state: SeatState::new(&globals, &qh),
        output_state: OutputState::new(&globals, &qh),
        shm,
        pool,
        xdg,
        default_size: (spec.width, spec.height),
        keyboard: None,
        stale_keyboards: Vec::new(),
        loop_handle: event_loop.handle(),
        pointer: None,
        seat: None,
        last_press: None,
        frame_state: (false, false),
        cursor_shapes: CursorShapeManager::bind(&globals, &qh).ok(),
        shape_device: None,
        window: window.clone(),
        pixels: Vec::new(),
        drawn_size: (0, 0),
        width: 0,
        height: 0,
        scale: 1,
        scale120: 0,
        _fractional_scale: None,
        viewport: None,
        configured: false,
        waiting_for_frame: false,
        closed: false,
    };

    // Draw at the output's exact scale where the compositor offers both
    // protocols (a fractional scale needs the viewport).
    let fractions = globals
        .bind::<WpFractionalScaleManagerV1, _, _>(&qh, 1..=1, Scaling)
        .ok();
    let viewporter = globals.bind::<WpViewporter, _, _>(&qh, 1..=1, Scaling).ok();
    if let (Some(f), Some(v)) = (&fractions, &viewporter) {
        let s = surface.xdg.wl_surface().clone();
        surface._fractional_scale = Some(f.get_fractional_scale(&s, &qh, Scaling));
        surface.viewport = Some(v.get_viewport(&s, &qh, Scaling));
    }

    WaylandSource::new(conn, event_queue)
        .insert(event_loop.handle())
        .map_err(|e| e.error)?;

    while !surface.closed && !QUIT.with(Cell::get) {
        slint::platform::update_timers_and_animations();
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
    Ok(())
}

impl Surface {
    fn draw(&mut self, qh: &QueueHandle<Self>) -> Result<(), Box<dyn Error>> {
        if !self.configured || self.waiting_for_frame || self.width == 0 || self.height == 0 {
            return Ok(());
        }
        let (bw, bh) = self.buffer_size();
        let (w, h) = (bw as usize, bh as usize);
        // Kept between frames (ReusedBuffer): Slint paints only what changed,
        // and all of it after a resize.
        let new_size = self.drawn_size != (bw, bh);
        if new_size {
            self.pixels.clear();
        }
        self.pixels.resize(w * h, PremultipliedRgbaColor::default());
        let pixels = &mut self.pixels;
        let mut dirty = None;
        let drawn = self.window.draw_if_needed(|renderer| {
            // A new buffer size (a resize, or the output's scale changing
            // after the window opened): paint all of it. Changing the repaint
            // type drops what the renderer kept from earlier frames.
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
        let s = self.xdg.wl_surface();
        if let Some(v) = self.viewport.as_ref().filter(|_| self.scale120 > 0) {
            // Drawn at the fractional scale: shown at the surface's size.
            s.set_buffer_scale(1);
            v.set_destination(self.width as i32, self.height as i32);
        } else {
            s.set_buffer_scale(self.scale as i32);
        }
        // The whole buffer is new to the compositor, but only the changed
        // part differs from the last frame.
        let (x, y, dw, dh) = match dirty {
            Some(d) if !new_size => d,
            _ => (0, 0, bw as i32, bh as i32),
        };
        s.damage_buffer(x, y, dw.max(1), dh.max(1));
        s.frame(qh, FrameCallbackData(s.clone()));
        buffer.attach_to(s)?;
        self.xdg.commit();
        self.waiting_for_frame = true;
        Ok(())
    }
}

impl Surface {
    /// Whether the buffer is drawn at the fractional scale.
    fn fractional(&self) -> bool {
        self.viewport.is_some() && self.scale120 > 0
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

    /// The scale changed (either kind): tell Slint and resize.
    fn rescaled(&mut self) {
        let scale_factor = if self.fractional() {
            self.scale120 as f32 / 120.0
        } else {
            self.scale as f32
        };
        self.window
            .dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor });
        self.resized();
    }
}

impl CompositorHandler for Surface {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        factor: i32,
    ) {
        let scale = factor.clamp(1, 4) as u32;
        if scale != self.scale {
            self.scale = scale;
            // Ignored while there's a fractional scale.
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
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {
        self.waiting_for_frame = false;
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
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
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
        // No size from the compositor: ours to pick (the last one, or the
        // window's starting size).
        let keep = |cur: u32, d: u32| if cur > 0 { cur } else { d };
        let w = configure
            .new_size
            .0
            .map_or(keep(self.width, self.default_size.0), |v| v.get());
        let h = configure
            .new_size
            .1
            .map_or(keep(self.height, self.default_size.1), |v| v.get());
        if (w, h) != (self.width, self.height) {
            self.width = w;
            self.height = h;
            self.resized();
        }
        let state = (configure.is_maximized(), configure.is_activated());
        if state != self.frame_state {
            self.frame_state = state;
            ON_FRAME.with(|l| {
                if let Some(f) = l.borrow().as_ref() {
                    f(state);
                }
            });
        }
        // A configure is answered by a commit; the next draw makes one.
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
                |s: &mut Surface, _: &wl_keyboard::WlKeyboard, e: KeyEvent| s.key(e, true),
            );
            self.keyboard = self
                .seat_state
                .get_keyboard_with_repeat(qh, &seat, None, self.loop_handle.clone(), repeat)
                .ok();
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
            if &event.surface != self.xdg.wl_surface() {
                continue;
            }
            let position = LogicalPosition::new(event.position.0 as f32, event.position.1 as f32);
            let e = match event.kind {
                PointerEventKind::Enter { serial } => {
                    // Without this the compositor keeps whatever pointer was last shown.
                    if let Some(d) = &self.shape_device {
                        d.set_shape(serial, Shape::Default);
                    }
                    WindowEvent::PointerMoved { position }
                }
                PointerEventKind::Motion { .. } => WindowEvent::PointerMoved { position },
                PointerEventKind::Leave { .. } => WindowEvent::PointerExited,
                PointerEventKind::Press {
                    button: b, serial, ..
                } => {
                    self.last_press = Some(serial);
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
                    delta_x: -horizontal.absolute as f32,
                    delta_y: -vertical.absolute as f32,
                },
            };
            self.window.dispatch_event(e);
            self.frame_ask(position);
        }
    }
}

impl Surface {
    /// Do what the app's own frame asked for while handling the last
    /// pointer event, at `position`.
    fn frame_ask(&mut self, position: LogicalPosition) {
        match FRAME_ASK.with(|a| a.replace(FrameAsk::None)) {
            FrameAsk::None => {}
            FrameAsk::Move => {
                if let (Some(seat), Some(serial)) = (&self.seat, self.last_press) {
                    self.xdg.move_(seat, serial);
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
                if self.frame_state.0 {
                    self.xdg.unset_maximized();
                } else {
                    self.xdg.set_maximized();
                }
            }
            FrameAsk::Minimise => self.xdg.set_minimized(),
        }
    }
}

impl ShmHandler for Surface {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

delegate_registry!(Surface);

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
        // Rename.
        Keysym::F2 => Key::F2,
        _ => return None,
    })
}

impl Surface {
    /// Pass a key to Slint: a press (or a repeat, which is another press),
    /// or a release.
    fn key(&mut self, event: KeyEvent, pressed: bool) {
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
        _: u32,
        event: KeyEvent,
    ) {
        self.key(event, true);
    }
    fn repeat_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        self.key(event, true);
    }
    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        self.key(event, false);
    }
    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        _: Modifiers,
        _: RawModifiers,
        _: u32,
    ) {
        // Slint tracks modifiers from the Shift, Control, Alt and Meta key
        // events themselves.
    }
}
