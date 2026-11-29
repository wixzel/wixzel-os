//! The clipboard and drag and drop (ADR-0018).
//!
//! Apps don't touch Wayland. They ask through this module:
//! - [`copy`] to put something on the clipboard
//! - [`paste`] or [`paste_text`] to read it
//! - [`start_drag`] while the pointer is held, to drag something out
//! - [`on_drag`] to hear things being dragged over their window
//!
//! An ask that needs an input event's serial (setting the clipboard, starting
//! a drag) is queued. The surface carries it out right after Slint has
//! handled the key or click that caused it, the same way a window move is.
//!
//! What gets offered:
//! - Text, under the usual text types.
//! - Files, as `text/uri-list` plus `x-special/gnome-copied-files` (which
//!   marks a cut, and Files on other desktops reads it too) and their paths
//!   as plain text, so a terminal gets the paths.
//! - Our own items (pins, desktop tiles), as an opaque string under
//!   [`ITEMS`], which only our apps read.

use std::{
    cell::RefCell,
    fs::File,
    io::{Read, Write},
    os::fd::{AsFd, OwnedFd},
    path::{Path, PathBuf},
    sync::mpsc,
    time::Duration,
};

use crate::uri;

/// A list of files, one `file://` URI per line (RFC 2483).
pub const URI_LIST: &str = "text/uri-list";
/// "copy" or "cut" on the first line, then one URI per line.
pub const COPIED_FILES: &str = "x-special/gnome-copied-files";
/// Our own items: pins and desktop tiles.
pub const ITEMS: &str = "application/x-wixzel-items";
/// Text, best first.
pub const TEXT: [&str; 4] = [
    "text/plain;charset=utf-8",
    "UTF8_STRING",
    "text/plain",
    "TEXT",
];

/// What is being copied or dragged.
#[derive(Clone, Debug, PartialEq)]
pub enum Payload {
    Text(String),
    /// Files and folders. `cut` means pasting moves them.
    Files {
        paths: Vec<PathBuf>,
        cut: bool,
    },
    /// Our own items, in a form only our apps read.
    Items(String),
}

/// What kind of thing an offer holds, from its types alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    Files,
    Items,
}

/// What a drop does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Action {
    /// Nothing: this place doesn't take it, or the drag was cancelled.
    #[default]
    None,
    Copy,
    Move,
}

/// Something dragged over this app's surface, or the end of a drag that
/// started here.
#[derive(Clone, Debug, PartialEq)]
pub enum DragEvent {
    /// A drag came over the surface, at (x, y) in logical pixels.
    Enter {
        kind: Kind,
        x: f32,
        y: f32,
    },
    Motion {
        x: f32,
        y: f32,
    },
    /// It went away without being dropped.
    Leave,
    /// It was dropped here. `action` is what was agreed with the source.
    Drop {
        payload: Payload,
        action: Action,
        x: f32,
        y: f32,
    },
    /// A drag that started here has ended: what the target did with it, or
    /// `Action::None` if it was cancelled or refused.
    Done {
        action: Action,
    },
}

impl Payload {
    /// The types this payload is offered under, best first.
    pub fn mimes(&self) -> Vec<&'static str> {
        match self {
            Payload::Text(_) => TEXT.to_vec(),
            Payload::Files { .. } => {
                let mut m = vec![COPIED_FILES, URI_LIST];
                m.extend(TEXT);
                m
            }
            Payload::Items(_) => vec![ITEMS],
        }
    }

    /// The payload as `mime`, or None if it isn't offered as that.
    pub fn bytes(&self, mime: &str) -> Option<Vec<u8>> {
        match self {
            Payload::Text(t) if TEXT.contains(&mime) => Some(t.clone().into_bytes()),
            Payload::Files { paths, cut } => match mime {
                URI_LIST => Some(uri_list(paths).into_bytes()),
                COPIED_FILES => {
                    let mut s = String::from(if *cut { "cut" } else { "copy" });
                    for p in paths {
                        s.push('\n');
                        s.push_str(&file_uri(p));
                    }
                    Some(s.into_bytes())
                }
                m if TEXT.contains(&m) => Some(
                    paths
                        .iter()
                        .map(|p| p.to_string_lossy().into_owned())
                        .collect::<Vec<_>>()
                        .join("\n")
                        .into_bytes(),
                ),
                _ => None,
            },
            Payload::Items(s) if mime == ITEMS => Some(s.clone().into_bytes()),
            _ => None,
        }
    }

    /// Read a payload received as `mime`.
    pub fn parse(mime: &str, bytes: &[u8]) -> Option<Payload> {
        let s = String::from_utf8_lossy(bytes);
        match mime {
            URI_LIST => {
                let paths = parse_uri_list(&s);
                (!paths.is_empty()).then_some(Payload::Files { paths, cut: false })
            }
            COPIED_FILES => {
                let mut lines = s.lines();
                let cut = lines.next()? == "cut";
                let paths: Vec<PathBuf> = lines.filter_map(path_of_uri).collect();
                (!paths.is_empty()).then_some(Payload::Files { paths, cut })
            }
            ITEMS => Some(Payload::Items(s.into_owned())),
            m if TEXT.contains(&m) => Some(Payload::Text(s.into_owned())),
            _ => None,
        }
    }
}

/// What an offer with these types holds, and the type to read it as.
pub fn best(mimes: &[String]) -> Option<(Kind, &'static str)> {
    let has = |m: &str| mimes.iter().any(|x| x == m);
    if has(ITEMS) {
        return Some((Kind::Items, ITEMS));
    }
    if has(COPIED_FILES) {
        return Some((Kind::Files, COPIED_FILES));
    }
    if has(URI_LIST) {
        return Some((Kind::Files, URI_LIST));
    }
    TEXT.iter().find(|m| has(m)).map(|m| (Kind::Text, *m))
}

/// The best text type among these.
pub fn best_text(mimes: &[String]) -> Option<&'static str> {
    TEXT.iter().find(|m| mimes.iter().any(|x| x == *m)).copied()
}

/// `file://` and the percent-encoded absolute path.
pub fn file_uri(path: &Path) -> String {
    format!("file://{}", uri::encode(&path.to_string_lossy()))
}

/// A local path from a `file://` URI (`file:///a`, `file://localhost/a`);
/// None for other schemes and other hosts.
pub fn path_of_uri(line: &str) -> Option<PathBuf> {
    let rest = line.trim().strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    rest.starts_with('/')
        .then(|| PathBuf::from(uri::decode(rest)))
}

/// Paths as `text/uri-list`: one URI per line, each ending in CRLF.
pub fn uri_list(paths: &[PathBuf]) -> String {
    paths.iter().map(|p| file_uri(p) + "\r\n").collect()
}

/// The local paths in a `text/uri-list`, skipping comments and anything that
/// isn't a local file.
pub fn parse_uri_list(s: &str) -> Vec<PathBuf> {
    s.lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .filter_map(path_of_uri)
        .collect()
}

/// A listener the host registers (one per process).
type Listener<T> = Option<Box<dyn Fn(T)>>;

/// An ask waiting for the next input event's serial.
pub(crate) enum Ask {
    Select(Payload),
    /// A drag out of this surface. `copy_only`: the source keeps the files
    /// (Ctrl was held, or the app can't give them up).
    Drag {
        payload: Payload,
        copy_only: bool,
        /// The surface lets the pointer through until the drag ends.
        through: bool,
    },
}

/// Reads the current selection offer: given a type, its bytes.
pub(crate) type Reader = Box<dyn Fn(&str) -> Option<Vec<u8>>>;
/// Reads what's being dragged over the surface.
pub(crate) type DragReader = Box<dyn Fn() -> Option<Payload>>;

thread_local! {
    static ASKS: RefCell<Vec<Ask>> = const { RefCell::new(Vec::new()) };
    /// What we hold on the clipboard: our own pastes read it from here, with
    /// no pipe (reading our own pipe while we must write it would hang).
    static HELD: RefCell<Option<Payload>> = const { RefCell::new(None) };
    /// The clipboard's types and a way to read it, set by the surface when
    /// the selection changes.
    static OFFER: RefCell<Option<(Vec<String>, Reader)>> = const { RefCell::new(None) };
    /// The drag that started here, for a drop on our own surface.
    static DRAGGING: RefCell<Option<Payload>> = const { RefCell::new(None) };
    /// What letting go here would do, as the app said for the last motion.
    static DROP_ACTION: RefCell<Action> = const { RefCell::new(Action::None) };
    static ON_DRAG: RefCell<Listener<DragEvent>> = const { RefCell::new(None) };
    /// Reads what's being dragged over the surface now (set on enter), and
    /// what it read, so it's read once per drag.
    static DRAG_READ: RefCell<Option<DragReader>> = const { RefCell::new(None) };
    static DRAG_SEEN: RefCell<Option<Payload>> = const { RefCell::new(None) };
}

/// Put something on the clipboard. Done right after the key press or click
/// being handled now.
pub fn copy(payload: Payload) {
    ASKS.with(|a| a.borrow_mut().push(Ask::Select(payload)));
}

/// Drag `payload` out of this surface. Call while the pointer is held (from
/// a press-and-move in Slint); the compositor takes the pointer from here.
pub fn start_drag(payload: Payload, copy_only: bool) {
    ASKS.with(|a| {
        a.borrow_mut().push(Ask::Drag {
            payload,
            copy_only,
            through: false,
        })
    });
}

/// Like [`start_drag`] (copying), from a surface that covers the place it
/// is dropped: Home, a full-screen overlay, over the dock. Until the drag
/// ends the surface takes no pointer input, so the compositor offers the
/// drag to what is under it; then the whole surface takes input again.
pub fn start_drag_through(payload: Payload) {
    ASKS.with(|a| {
        a.borrow_mut().push(Ask::Drag {
            payload,
            copy_only: true,
            through: true,
        })
    });
}

/// Hear drags over this surface, and the end of drags that started here.
pub fn on_drag(f: impl Fn(DragEvent) + 'static) {
    ON_DRAG.with(|l| *l.borrow_mut() = Some(Box::new(f)));
}

/// Say what letting go at the place the last [`DragEvent::Enter`] or
/// [`DragEvent::Motion`] named would do: `Action::None` refuses the drop.
pub fn set_drop_action(action: Action) {
    DROP_ACTION.with(|a| *a.borrow_mut() = action);
}

/// What's being dragged over the surface, read before it's dropped, so the
/// app can say what letting go would do (a move on the same drive, a copy
/// to another). Read once per drag; None outside a drag.
pub fn drag_payload() -> Option<Payload> {
    if let Some(p) = dragging() {
        return Some(p);
    }
    if let Some(p) = DRAG_SEEN.with(|d| d.borrow().clone()) {
        return Some(p);
    }
    let p = DRAG_READ.with(|r| r.borrow().as_ref().and_then(|read| read()))?;
    DRAG_SEEN.with(|d| *d.borrow_mut() = Some(p.clone()));
    Some(p)
}

/// What kind of thing the clipboard holds, without reading it.
pub fn clipboard_kind() -> Option<Kind> {
    if let Some(p) = HELD.with(|h| h.borrow().clone()) {
        return Some(match p {
            Payload::Text(_) => Kind::Text,
            Payload::Files { .. } => Kind::Files,
            Payload::Items(_) => Kind::Items,
        });
    }
    OFFER.with(|o| {
        o.borrow()
            .as_ref()
            .and_then(|(m, _)| best(m))
            .map(|(k, _)| k)
    })
}

/// What's on the clipboard, read as the best kind it offers.
pub fn paste() -> Option<Payload> {
    if let Some(p) = HELD.with(|h| h.borrow().clone()) {
        return Some(p);
    }
    OFFER.with(|o| {
        let o = o.borrow();
        let (mimes, read) = o.as_ref()?;
        let (_, mime) = best(mimes)?;
        Payload::parse(mime, &read(mime)?)
    })
}

/// The clipboard as text. Files come as their paths, one per line.
pub fn paste_text() -> Option<String> {
    if let Some(p) = HELD.with(|h| h.borrow().clone()) {
        return match p {
            Payload::Text(t) => Some(t),
            Payload::Files { .. } => p
                .bytes(TEXT[0])
                .map(|b| String::from_utf8_lossy(&b).into_owned()),
            Payload::Items(_) => None,
        };
    }
    OFFER.with(|o| {
        let o = o.borrow();
        let (mimes, read) = o.as_ref()?;
        let mime = best_text(mimes)?;
        Some(String::from_utf8_lossy(&read(mime)?).into_owned())
    })
}

// The surface's side.

pub(crate) fn take_asks() -> Vec<Ask> {
    ASKS.with(|a| std::mem::take(&mut *a.borrow_mut()))
}

pub(crate) fn hold(p: Option<Payload>) {
    HELD.with(|h| *h.borrow_mut() = p);
}

pub(crate) fn held() -> Option<Payload> {
    HELD.with(|h| h.borrow().clone())
}

pub(crate) fn set_offer(o: Option<(Vec<String>, Reader)>) {
    OFFER.with(|x| *x.borrow_mut() = o);
}

pub(crate) fn set_dragging(p: Option<Payload>) {
    DRAGGING.with(|d| *d.borrow_mut() = p);
}

pub(crate) fn dragging() -> Option<Payload> {
    DRAGGING.with(|d| d.borrow().clone())
}

/// The drag over the surface now: how to read it, or None when it's gone.
pub(crate) fn set_drag_reader(r: Option<DragReader>) {
    DRAG_READ.with(|x| *x.borrow_mut() = r);
    DRAG_SEEN.with(|d| *d.borrow_mut() = None);
}

pub(crate) fn drop_action() -> Action {
    DROP_ACTION.with(|a| *a.borrow())
}

pub(crate) fn emit(e: DragEvent) {
    ON_DRAG.with(|l| {
        if let Some(f) = l.borrow().as_ref() {
            f(e);
        }
    });
}

/// Write `bytes` into a pipe another client reads. Runs on its own thread,
/// so a slow reader never holds up drawing.
pub(crate) fn send(fd: OwnedFd, bytes: Vec<u8>) {
    std::thread::spawn(move || {
        let _ = File::from(fd).write_all(&bytes);
    });
}

/// Read a pipe another client writes, waiting at most a second.
pub(crate) fn read(pipe: impl AsFd) -> Option<Vec<u8>> {
    let fd = pipe.as_fd().try_clone_to_owned().ok()?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let ok = File::from(fd).read_to_end(&mut buf).is_ok();
        let _ = tx.send(ok.then_some(buf));
    });
    rx.recv_timeout(Duration::from_secs(1)).ok().flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uri_lists_round_trip_odd_names() {
        let paths = vec![
            PathBuf::from("/home/aqeel/My Files/a b.pdf"),
            PathBuf::from("/home/aqeel/日本/naïve #1%.txt"),
        ];
        let list = uri_list(&paths);
        assert!(list.starts_with("file:///home/aqeel/My%20Files/a%20b.pdf\r\n"));
        assert_eq!(parse_uri_list(&list), paths);
    }

    #[test]
    fn uri_lists_skip_comments_and_remote_files() {
        let s = "# a comment\r\nfile:///tmp/a\r\nhttps://example.com/b\r\nfile://localhost/tmp/c\r\nfile://other/tmp/d\r\n\r\n";
        assert_eq!(
            parse_uri_list(s),
            vec![PathBuf::from("/tmp/a"), PathBuf::from("/tmp/c")]
        );
    }

    #[test]
    fn files_carry_cut_or_copy() {
        let p = Payload::Files {
            paths: vec![PathBuf::from("/tmp/x y")],
            cut: true,
        };
        let b = p.bytes(COPIED_FILES).unwrap();
        assert_eq!(
            String::from_utf8(b.clone()).unwrap(),
            "cut\nfile:///tmp/x%20y"
        );
        assert_eq!(Payload::parse(COPIED_FILES, &b), Some(p.clone()));
        // A plain URI list is a copy.
        let b = p.bytes(URI_LIST).unwrap();
        assert_eq!(
            Payload::parse(URI_LIST, &b),
            Some(Payload::Files {
                paths: vec![PathBuf::from("/tmp/x y")],
                cut: false
            })
        );
        // As text: the paths, for a terminal.
        assert_eq!(p.bytes(TEXT[0]).unwrap(), b"/tmp/x y");
    }

    #[test]
    fn the_best_type_wins() {
        let m = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            best(&m(&["text/plain", URI_LIST])),
            Some((Kind::Files, URI_LIST))
        );
        assert_eq!(
            best(&m(&[URI_LIST, COPIED_FILES])),
            Some((Kind::Files, COPIED_FILES))
        );
        assert_eq!(
            best(&m(&["TEXT", "UTF8_STRING"])),
            Some((Kind::Text, "UTF8_STRING"))
        );
        assert_eq!(best(&m(&[ITEMS, URI_LIST])), Some((Kind::Items, ITEMS)));
        assert_eq!(best(&m(&["image/png"])), None);
    }

    #[test]
    fn text_is_offered_as_text_only() {
        let p = Payload::Text("héllo".into());
        assert_eq!(p.bytes("UTF8_STRING").unwrap(), "héllo".as_bytes());
        assert_eq!(p.bytes(URI_LIST), None);
        assert_eq!(
            Payload::parse("text/plain;charset=utf-8", "héllo".as_bytes()),
            Some(p)
        );
    }

    #[test]
    fn our_own_paste_reads_what_we_hold() {
        hold(Some(Payload::Files {
            paths: vec![PathBuf::from("/a"), PathBuf::from("/b")],
            cut: false,
        }));
        assert_eq!(paste_text().as_deref(), Some("/a\n/b"));
        hold(None);
        set_offer(None);
        assert_eq!(paste(), None);
    }
}
