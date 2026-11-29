//! The surface's side of the clipboard and drag and drop (ADR-0018). Apps
//! ask through [`crate::data`], and this carries the asks out over
//! wl_data_device:
//! - it sets the clipboard and starts drags with the serial of the input
//!   event that asked
//! - it serves what we offer to other apps
//! - it turns drags over the surface into pointer moves (so Slint's
//!   `has-hover` lights the target) and [`DragEvent`]s for the app

use std::os::fd::OwnedFd;

use slint::{
    LogicalPosition,
    platform::{PointerEventButton, WindowEvent},
};
use smithay_client_toolkit::{
    compositor::Region,
    data_device_manager::{
        WritePipe, data_device::DataDeviceHandler, data_offer::DataOfferHandler,
        data_offer::DragOffer, data_source::DataSourceHandler,
    },
    reexports::client::{
        Connection, QueueHandle,
        protocol::{
            wl_data_device::WlDataDevice, wl_data_device_manager::DndAction,
            wl_data_source::WlDataSource, wl_surface::WlSurface,
        },
    },
};

use crate::{
    Surface,
    data::{self, Action, Ask, DragEvent, Payload},
};

fn to_dnd(a: Action) -> DndAction {
    match a {
        Action::None => DndAction::empty(),
        Action::Copy => DndAction::Copy,
        Action::Move => DndAction::Move,
    }
}

fn from_dnd(a: DndAction) -> Action {
    if a.contains(DndAction::Move) {
        Action::Move
    } else if a.contains(DndAction::Copy) {
        Action::Copy
    } else {
        Action::None
    }
}

impl Surface {
    /// Carry out what the app asked for while Slint handled the last input
    /// event: set the clipboard, or start a drag.
    pub(crate) fn data_asks(&mut self) {
        let asks = data::take_asks();
        if asks.is_empty() {
            return;
        }
        let (Some(manager), Some(device)) = (&self.data_manager, &self.data_device) else {
            return;
        };
        for ask in asks {
            match ask {
                Ask::Select(payload) => {
                    let Some(serial) = self.input_serial else {
                        continue;
                    };
                    let source = manager.create_copy_paste_source(&self.qh, payload.mimes());
                    source.set_selection(device, serial);
                    data::hold(Some(payload));
                    self.selection_src = Some(source);
                }
                Ask::Drag {
                    payload,
                    copy_only,
                    through,
                } => {
                    let (Some(serial), Some(origin)) = (self.last_press, self.role.wl_surface())
                    else {
                        continue;
                    };
                    let actions = if copy_only {
                        DndAction::Copy
                    } else {
                        DndAction::Copy | DndAction::Move
                    };
                    let source =
                        manager.create_drag_and_drop_source(&self.qh, payload.mimes(), actions);
                    source.start_drag(device, origin, None, serial);
                    if through && let Some(c) = &self.compositor {
                        // An empty region: no pointer input here at all.
                        if let Ok(region) = Region::new(c) {
                            origin.set_input_region(Some(region.wl_region()));
                            origin.commit();
                            self.drag_through = true;
                        }
                    }
                    data::set_dragging(Some(payload));
                    self.drag_src = Some(source);
                    self.drag_action = Action::None;
                    // The compositor has the pointer now and keeps the
                    // button's release: tell Slint the press is over.
                    self.last_press = None;
                    self.window.dispatch_event(WindowEvent::PointerReleased {
                        position: self.pointer_at,
                        button: PointerEventButton::Left,
                    });
                }
            }
        }
    }

    /// After a drag from [`data::start_drag_through`]: the whole surface
    /// takes pointer input again.
    fn end_drag_through(&mut self) {
        if std::mem::take(&mut self.drag_through)
            && let Some(s) = self.role.wl_surface()
        {
            s.set_input_region(None);
            s.commit();
        }
    }

    /// Tell the source whether the place under the pointer takes the drop,
    /// and how, as the app last said.
    fn answer_drag(&self) {
        let Some((offer, mime)) = &self.drag_in else {
            return;
        };
        match data::drop_action() {
            Action::None => {
                offer.accept_mime_type(offer.serial, None);
                offer.set_actions(DndAction::empty(), DndAction::empty());
            }
            a => {
                offer.accept_mime_type(offer.serial, Some((*mime).to_owned()));
                // Both, preferring the app's choice: a source that can only
                // copy still gets through.
                offer.set_actions(DndAction::Copy | DndAction::Move, to_dnd(a));
            }
        }
    }

    fn is_selection(&self, source: &WlDataSource) -> bool {
        self.selection_src
            .as_ref()
            .is_some_and(|s| s.inner() == source)
    }

    fn is_drag(&self, source: &WlDataSource) -> bool {
        self.drag_src.as_ref().is_some_and(|s| s.inner() == source)
    }
}

impl DataSourceHandler for Surface {
    fn accept_mime(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataSource,
        _: Option<String>,
    ) {
    }

    /// Another app (or this one, through the compositor) reads what we offer.
    fn send_request(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        source: &WlDataSource,
        mime: String,
        fd: WritePipe,
    ) {
        let payload = if self.is_selection(source) {
            data::held()
        } else if self.is_drag(source) {
            data::dragging()
        } else {
            None
        };
        if let Some(bytes) = payload.and_then(|p| p.bytes(&mime)) {
            data::send(OwnedFd::from(fd), bytes);
        }
    }

    fn cancelled(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource) {
        // Someone else took the clipboard.
        if self.is_selection(source) {
            self.selection_src = None;
            data::hold(None);
        }
        // The drag was let go where nothing took it.
        if self.is_drag(source) {
            self.drag_src = None;
            self.end_drag_through();
            data::set_dragging(None);
            data::emit(DragEvent::Done {
                action: Action::None,
            });
        }
    }

    fn dnd_dropped(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}

    fn dnd_finished(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource) {
        if self.is_drag(source) {
            self.drag_src = None;
            self.end_drag_through();
            data::set_dragging(None);
            data::emit(DragEvent::Done {
                action: self.drag_action,
            });
        }
    }

    fn action(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        source: &WlDataSource,
        action: DndAction,
    ) {
        if self.is_drag(source) {
            self.drag_action = from_dnd(action);
        }
    }
}

impl DataDeviceHandler for Surface {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataDevice,
        x: f64,
        y: f64,
        surface: &WlSurface,
    ) {
        if Some(surface) != self.role.wl_surface() {
            return;
        }
        let Some(offer) = self
            .data_device
            .as_ref()
            .and_then(|d| d.data().drag_offer())
        else {
            return;
        };
        let Some((kind, mime)) = offer.with_mime_types(data::best) else {
            // Nothing we can read (an image from a browser, say).
            offer.accept_mime_type(offer.serial, None);
            offer.set_actions(DndAction::empty(), DndAction::empty());
            return;
        };
        let position = LogicalPosition::new(x as f32, y as f32);
        self.pointer_at = position;
        data::set_drop_action(Action::None);
        // The app may read it before the drop, to decide what a drop does.
        // From this very surface it's never read (data::drag_payload has it).
        let (o, conn) = (offer.clone(), self.conn.clone());
        let read: data::DragReader = Box::new(move || {
            let pipe = o.receive(mime.to_owned()).ok()?;
            let _ = conn.flush();
            data::read(pipe).and_then(|b| Payload::parse(mime, &b))
        });
        data::set_drag_reader(Some(read));
        self.drag_in = Some((offer, mime));
        self.window
            .dispatch_event(WindowEvent::PointerMoved { position });
        data::emit(DragEvent::Enter {
            kind,
            x: position.x,
            y: position.y,
        });
        self.answer_drag();
    }

    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {
        if self.drag_in.take().is_some() {
            data::set_drag_reader(None);
            self.window.dispatch_event(WindowEvent::PointerExited);
            data::emit(DragEvent::Leave);
        }
    }

    fn motion(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice, x: f64, y: f64) {
        if self.drag_in.is_none() {
            return;
        }
        let position = LogicalPosition::new(x as f32, y as f32);
        self.pointer_at = position;
        self.window
            .dispatch_event(WindowEvent::PointerMoved { position });
        data::emit(DragEvent::Motion {
            x: position.x,
            y: position.y,
        });
        self.answer_drag();
    }

    fn selection(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {
        let offer = self
            .data_device
            .as_ref()
            .and_then(|d| d.data().selection_offer());
        let conn = self.conn.clone();
        data::set_offer(offer.map(|o| {
            let mimes = o.with_mime_types(|m| m.to_vec());
            let read: data::Reader = Box::new(move |mime: &str| {
                let pipe = o.receive(mime.to_owned()).ok()?;
                let _ = conn.flush();
                data::read(pipe)
            });
            (mimes, read)
        }));
    }

    fn drop_performed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {
        let Some((offer, mime)) = self.drag_in.take() else {
            return;
        };
        // Already read while it was held over us: no second pipe.
        let seen = data::drag_payload();
        data::set_drag_reader(None);
        let agreed = self
            .data_device
            .as_ref()
            .and_then(|d| d.data().drag_offer())
            .map_or(offer.selected_action, |o| o.selected_action);
        let action = match from_dnd(agreed) {
            // A compositor that doesn't negotiate (version < 3): the app's.
            Action::None => data::drop_action(),
            a => a,
        };
        // A drag from this very surface: the payload is here, and reading
        // our own pipe while we must write it would hang.
        let payload = seen.or_else(|| {
            let pipe = offer.receive(mime.to_owned()).ok()?;
            let _ = self.conn.flush();
            data::read(pipe).and_then(|b| Payload::parse(mime, &b))
        });
        match payload {
            Some(payload) if action != Action::None => data::emit(DragEvent::Drop {
                payload,
                action,
                x: self.pointer_at.x,
                y: self.pointer_at.y,
            }),
            _ => data::emit(DragEvent::Leave),
        }
        offer.finish();
        offer.destroy();
        self.window.dispatch_event(WindowEvent::PointerExited);
    }
}

impl DataOfferHandler for Surface {
    fn source_actions(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        _: DndAction,
    ) {
    }

    fn selected_action(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        _: DndAction,
    ) {
    }
}
