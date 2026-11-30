//! wx-store: Wixzel Store (docs/milestones/m4-store.md).
//!
//!   wx-store [APP-ID]   open on Discover, or on that app's page
//!
//! A window over Flathub's catalogue, drawn in software on the shell's Slint
//! backend like Settings. Flathub is read over HTTPS off the UI thread;
//! apps are installed, updated and removed with the `flatpak` command,
//! per user (no password).
//!
//! Environment (development):
//!   WX_THEME=dark       draw dark (otherwise the stored choice)
//!   WX_FLATPAK=path     the flatpak to use

// Icons drawn from their SVG at the exact size shown (generated).
#[macro_use]
#[path = "../../../ui/icons/icons.rs"]
mod exact_icons;
// The Slint platform, shared with the shell (crates/wx-platform).
use wx_platform as layer;
#[path = "../../wx-shell/src/theme.rs"]
#[allow(dead_code)]
mod theme;

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    io::Read,
    path::PathBuf,
    process::{Command, Stdio},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicI32, Ordering},
        mpsc::{self, Sender},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use slint::{
    Color, ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, Timer, TimerMode,
    VecModel,
};
use wx_store::{
    flathub::{self, Details, Listing, Summary},
    flatpak::{self, Installed, Scope, Update},
    reach,
};

slint::include_modules!();

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Where Store pages are in the sidebar.
const INSTALLED: i32 = 1;
const UPDATES: i32 = 2;
/// The first category's page; the rest follow in flathub::CATEGORIES order.
const FIRST_CATEGORY: i32 = 3;

/// The largest answer or picture read from Flathub.
const MAX_BYTES: u64 = 12 << 20;
/// Pictures are decoded at this size (device pixels; the Pi's screens are 1x
/// or 2x): icons, and screenshots by width.
const ICON_PX: u32 = 128;
const SHOT_PX: u32 = 640;
const FEATURED_SHOT_PX: u32 = 960;

fn main() {
    if let Err(e) = run() {
        eprintln!("wx-store: {e}");
        std::process::exit(1);
    }
}

/// A decoded picture, ready to become a slint::Image on the UI thread.
struct Pixels {
    w: u32,
    h: u32,
    rgba: Vec<u8>,
}

/// Answers from work done off the UI thread.
enum Msg {
    Discover(std::result::Result<Box<Discovered>, String>),
    Results(u64, std::result::Result<Vec<Listing>, String>),
    Detail(
        String,
        std::result::Result<Box<(Details, Option<Summary>)>, String>,
    ),
    Media(String, Option<Pixels>),
    Installed(Vec<Installed>, Vec<Update>),
    Progress(flatpak::Progress),
    /// A job finished: Ok, an error to show, or stopped (None).
    Done(Option<std::result::Result<(), String>>),
}

struct Discovered {
    featured: Option<Listing>,
    featured_shot: Option<String>,
    popular: Vec<Listing>,
    fresh: Vec<Listing>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Install,
    Update,
    Remove,
}

/// The one flatpak job running: which app (None: every update), what it
/// does, and how far it is: the part flatpak is on ("2/3": a runtime, its
/// translations, the app) and that part's percentage.
struct Job {
    id: Option<String>,
    kind: Kind,
    progress: Option<u8>,
    part: Option<(u16, u16)>,
    pid: Arc<AtomicI32>,
    stopped: Arc<AtomicBool>,
}

/// The app page open.
struct Page {
    id: String,
    loading: bool,
    details: Option<Details>,
    summary: Option<Summary>,
    error: String,
}

#[derive(Default)]
struct St {
    page: i32,
    query: String,
    online: i32,
    featured: Option<Listing>,
    featured_shot: Option<String>,
    popular: Vec<Listing>,
    fresh: Vec<Listing>,
    results: Vec<Listing>,
    results_title: String,
    results_loading: bool,
    results_problem: String,
    results_seq: u64,
    installed: Vec<Installed>,
    updates: Vec<Update>,
    /// Everything listed so far, by app ID: names and icons for Installed.
    known: HashMap<String, Listing>,
    /// Pictures by URL (or "local:ID" for an installed app's own icon).
    media: HashMap<String, Image>,
    asked: HashSet<String>,
    detail: Option<Page>,
    job: Option<Job>,
    /// After Remove: the app Undo installs again.
    undo: Option<String>,
}

#[derive(Clone)]
struct Ctx {
    st: Rc<RefCell<St>>,
    tx: Sender<Msg>,
    ui: slint::Weak<Store>,
}

fn run() -> Result<()> {
    let open = std::env::args().nth(1).filter(|a| flathub::valid_id(a));
    let Some(_only) = only_window(open.as_deref()) else {
        return Ok(());
    };

    let window = layer::install()?;
    let ui = Store::new()?;
    wx_exact_icons!(ui.global::<Icons>());
    ui.set_dark(theme::current().is_dark());
    let _follow = theme::follow(ui.as_weak(), |ui: &Store, dark| ui.set_dark(dark));

    let (tx, rx) = mpsc::channel::<Msg>();
    let cx = Ctx {
        st: Rc::default(),
        tx,
        ui: ui.as_weak(),
    };
    wire(&ui, &cx);
    load_discover(&cx);
    load_installed(&cx);
    if let Some(id) = open {
        open_app(&cx, &id);
    }
    show(&cx);

    // Background answers, and an app asked for by a second `wx-store ID`.
    let poll = Timer::default();
    {
        let cx = cx.clone();
        poll.start(TimerMode::Repeated, Duration::from_millis(80), move || {
            let mut changed = false;
            while let Ok(m) = rx.try_recv() {
                handle(&cx, m);
                changed = true;
            }
            if let Some(id) = asked_app() {
                open_app(&cx, &id);
                changed = true;
            }
            if changed {
                show(&cx);
            }
        });
    }

    ui.global::<Frost>().set_on(layer::frost_drawn());
    ui.on_window_drag(layer::begin_move);
    ui.on_window_maximise(layer::toggle_maximise);
    ui.on_window_menu(layer::window_menu);
    ui.on_window_minimise(layer::minimise);
    ui.on_window_close(layer::quit);
    {
        let weak = ui.as_weak();
        layer::on_frame(move |(maximized, focused)| {
            if let Some(ui) = weak.upgrade() {
                ui.set_maximized(maximized);
                ui.set_focused(focused);
            }
        });
    }

    let r = layer::run_window(
        window,
        layer::WindowSpec {
            title: "Store",
            app_id: "wixzel-store",
            width: 1200,
            height: 860,
            min_width: 720,
            min_height: 480,
            own_frame: true,
        },
    );
    // A job still running is left to finish: flatpak completes it.
    drop(ui);
    r?;
    Ok(())
}

// ---------------------------------------------------------------- one window

fn runtime_dir() -> PathBuf {
    let base = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
    base.join("wixzel")
}

/// The lock that makes this the only Store window, held while it runs.
/// None when another is already open: then the app asked for goes to that
/// one (it checks store-app), and Hyprland brings it forward.
fn only_window(open: Option<&str>) -> Option<std::fs::File> {
    let dir = runtime_dir();
    let _ = std::fs::create_dir_all(&dir);
    let Ok(lock) = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("store.lock"))
    else {
        return std::fs::File::open("/dev/null").ok();
    };
    if rustix::fs::flock(&lock, rustix::fs::FlockOperation::NonBlockingLockExclusive).is_ok() {
        let _ = std::fs::remove_file(dir.join("store-app"));
        return Some(lock);
    }
    if let Some(id) = open {
        let _ = std::fs::write(dir.join("store-app"), id);
    }
    let _ = Command::new("hyprctl")
        .args([
            "dispatch",
            r#"hl.dsp.focus({ window = "class:^wixzel-store$" })"#,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    None
}

/// An app a second `wx-store ID` asked this window to open.
fn asked_app() -> Option<String> {
    let f = runtime_dir().join("store-app");
    let id = std::fs::read_to_string(&f).ok()?;
    let _ = std::fs::remove_file(&f);
    let id = id.trim().to_owned();
    flathub::valid_id(&id).then_some(id)
}

// ---------------------------------------------------------------- the window's callbacks

fn wire(ui: &Store, cx: &Ctx) {
    {
        let cx = cx.clone();
        ui.on_page_picked(move |i| {
            {
                let mut st = cx.st.borrow_mut();
                st.page = i;
                st.query.clear();
                st.detail = None;
            }
            if i >= FIRST_CATEGORY {
                load_category(&cx, i);
            } else if i == INSTALLED || i == UPDATES {
                load_installed(&cx);
            }
            show(&cx);
        });
    }
    // Typing searches after a short pause; Enter searches at once.
    let pause = Rc::new(Timer::default());
    {
        let cx = cx.clone();
        let pause = pause.clone();
        ui.on_query_edited(move |q| {
            let q = q.trim().to_owned();
            cx.st.borrow_mut().detail = None;
            if q.is_empty() {
                pause.stop();
                cx.st.borrow_mut().query.clear();
                show(&cx);
                return;
            }
            let cx2 = cx.clone();
            pause.start(
                TimerMode::SingleShot,
                Duration::from_millis(350),
                move || {
                    search(&cx2, &q);
                },
            );
        });
    }
    {
        let cx = cx.clone();
        ui.on_search(move |q| {
            pause.stop();
            let q = q.trim().to_owned();
            if !q.is_empty() {
                search(&cx, &q);
            }
        });
    }
    {
        let cx = cx.clone();
        ui.on_open_app(move |id| {
            open_app(&cx, &id);
            show(&cx);
        });
    }
    {
        let cx = cx.clone();
        ui.on_back(move || {
            cx.st.borrow_mut().detail = None;
            show(&cx);
        });
    }
    {
        let cx = cx.clone();
        ui.on_get(move |id| {
            start(&cx, Kind::Install, Some(id.to_string()));
            show(&cx);
        });
    }
    {
        let cx = cx.clone();
        ui.on_update(move |id| {
            start(&cx, Kind::Update, Some(id.to_string()));
            show(&cx);
        });
    }
    {
        let cx = cx.clone();
        ui.on_update_all(move || {
            start(&cx, Kind::Update, None);
            show(&cx);
        });
    }
    {
        let cx = cx.clone();
        ui.on_remove(move |id| {
            start(&cx, Kind::Remove, Some(id.to_string()));
            show(&cx);
        });
    }
    ui.on_launch(|id| {
        if let Some(args) = flatpak::run_args(&id) {
            spawn_detached(&flatpak_bin(), &args);
        }
    });
    {
        let cx = cx.clone();
        ui.on_stop(move || {
            if let Some(job) = &cx.st.borrow().job {
                job.stopped.store(true, Ordering::SeqCst);
                let pid = job.pid.load(Ordering::SeqCst);
                if let Some(p) = rustix::process::Pid::from_raw(pid) {
                    let _ = rustix::process::kill_process(p, rustix::process::Signal::TERM);
                }
            }
        });
    }
    {
        let cx = cx.clone();
        ui.on_retry(move || {
            let (page, query) = {
                let st = cx.st.borrow();
                (st.page, st.query.clone())
            };
            if !query.is_empty() {
                search(&cx, &query);
            } else if page >= FIRST_CATEGORY {
                load_category(&cx, page);
            } else {
                load_discover(&cx);
            }
            show(&cx);
        });
    }
    {
        let cx = cx.clone();
        ui.on_toast_acted(move || {
            let id = cx.st.borrow_mut().undo.take();
            if let Some(id) = id {
                start(&cx, Kind::Install, Some(id));
                show(&cx);
            }
        });
    }
}

// ---------------------------------------------------------------- loading

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(8))
        .timeout(Duration::from_secs(25))
        .build()
}

fn read_body(r: ureq::Response) -> std::result::Result<Vec<u8>, String> {
    let mut buf = Vec::new();
    r.into_reader()
        .take(MAX_BYTES)
        .read_to_end(&mut buf)
        .map_err(|e| e.to_string())?;
    Ok(buf)
}

fn get(url: &str) -> std::result::Result<String, String> {
    let r = agent().get(url).call().map_err(|e| e.to_string())?;
    String::from_utf8(read_body(r)?).map_err(|e| e.to_string())
}

fn post(url: &str, body: &str) -> std::result::Result<String, String> {
    let r = agent()
        .post(url)
        .set("Content-Type", "application/json")
        .send_string(body)
        .map_err(|e| e.to_string())?;
    String::from_utf8(read_body(r)?).map_err(|e| e.to_string())
}

fn today() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    flathub::iso_day(secs)
}

fn load_discover(cx: &Ctx) {
    cx.st.borrow_mut().online = 0;
    let tx = cx.tx.clone();
    std::thread::spawn(move || {
        let _ = tx.send(Msg::Discover(discover().map(Box::new)));
    });
}

/// Discover's sections, from Flathub.
fn discover() -> std::result::Result<Discovered, String> {
    let popular = flathub::listings(&get(&flathub::popular_url())?);
    if popular.is_empty() {
        return Err("Flathub sent no apps".to_owned());
    }
    let fresh = get(&flathub::updated_url())
        .map(|j| flathub::listings(&j))
        .unwrap_or_default();
    // The app of the day, else the most popular app.
    let pick = get(&flathub::app_of_the_day_url(&today()))
        .ok()
        .and_then(|j| flathub::app_of_the_day(&j))
        .unwrap_or_else(|| popular[0].id.clone());
    let details = get(&flathub::appstream_url(&pick))
        .ok()
        .and_then(|j| flathub::details(&j));
    let (featured, featured_shot) = match details {
        Some(d) => {
            let verified = popular
                .iter()
                .chain(&fresh)
                .any(|l| l.id == d.id && l.verified);
            let shot = d.screenshots.first().cloned();
            (
                Some(Listing {
                    id: d.id,
                    name: d.name,
                    summary: d.summary,
                    icon: d.icon,
                    verified,
                }),
                shot,
            )
        }
        None => (popular.first().cloned(), None),
    };
    Ok(Discovered {
        featured,
        featured_shot,
        popular,
        fresh,
    })
}

fn begin_results(cx: &Ctx, title: String) -> u64 {
    let mut st = cx.st.borrow_mut();
    st.results_seq += 1;
    st.results.clear();
    st.results_title = title;
    st.results_loading = true;
    st.results_problem.clear();
    st.detail = None;
    st.results_seq
}

fn load_category(cx: &Ctx, page: i32) {
    let Some(&(label, name)) = flathub::CATEGORIES.get((page - FIRST_CATEGORY) as usize) else {
        return;
    };
    let seq = begin_results(cx, label.to_owned());
    let tx = cx.tx.clone();
    std::thread::spawn(move || {
        let r = get(&flathub::category_url(name)).map(|j| flathub::listings(&j));
        let _ = tx.send(Msg::Results(seq, r));
    });
}

fn search(cx: &Ctx, q: &str) {
    cx.st.borrow_mut().query = q.to_owned();
    let seq = begin_results(cx, format!("Results for “{}”", flathub::plain(q)));
    let tx = cx.tx.clone();
    let body = flathub::search_body(q);
    std::thread::spawn(move || {
        let r = post(&flathub::search_url(), &body).map(|j| {
            let mut l = flathub::listings(&j);
            l.truncate(flathub::PAGE);
            l
        });
        let _ = tx.send(Msg::Results(seq, r));
    });
    show(cx);
}

fn open_app(cx: &Ctx, id: &str) {
    if !flathub::valid_id(id) {
        return;
    }
    cx.st.borrow_mut().detail = Some(Page {
        id: id.to_owned(),
        loading: true,
        details: None,
        summary: None,
        error: String::new(),
    });
    let tx = cx.tx.clone();
    let id = id.to_owned();
    std::thread::spawn(move || {
        let r = get(&flathub::appstream_url(&id)).and_then(|j| {
            flathub::details(&j).ok_or_else(|| "Flathub has no page for this app".to_owned())
        });
        let summary = r
            .as_ref()
            .ok()
            .and_then(|_| get(&flathub::summary_url(&id)).ok())
            .and_then(|j| flathub::summary(&j));
        let _ = tx.send(Msg::Detail(id, r.map(|d| Box::new((d, summary)))));
    });
}

fn flatpak_bin() -> String {
    std::env::var("WX_FLATPAK").unwrap_or_else(|_| "flatpak".into())
}

fn flatpak_out(args: &[String]) -> Option<String> {
    let out = Command::new(flatpak_bin())
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn load_installed(cx: &Ctx) {
    let tx = cx.tx.clone();
    std::thread::spawn(move || {
        let list: Vec<String> = flatpak::LIST.iter().map(|s| (*s).to_owned()).collect();
        let installed = flatpak_out(&list)
            .map(|o| flatpak::parse_list(&o))
            .unwrap_or_default();
        let mut updates = Vec::new();
        for scope in [Scope::User, Scope::System] {
            if let Some(o) = flatpak_out(&flatpak::updates_args(scope)) {
                updates.extend(flatpak::parse_updates(&o, scope));
            }
        }
        // Only updates for apps that are installed (not their runtimes).
        updates.retain(|u: &Update| installed.iter().any(|i| i.id == u.id));
        let _ = tx.send(Msg::Installed(installed, updates));
    });
}

/// Fetch and decode pictures not asked for yet, one after another.
fn fetch_media(cx: &Ctx, wanted: Vec<(String, u32)>) {
    let wanted: Vec<(String, u32)> = {
        let mut st = cx.st.borrow_mut();
        wanted
            .into_iter()
            .filter(|(u, _)| flathub::media_ok(u) && st.asked.insert(u.clone()))
            .collect()
    };
    if wanted.is_empty() {
        return;
    }
    let tx = cx.tx.clone();
    std::thread::spawn(move || {
        for (url, px) in wanted {
            let pixels = cached_bytes(&url).and_then(|b| decode(&b, px));
            if tx.send(Msg::Media(url, pixels)).is_err() {
                return;
            }
        }
    });
}

fn cache_dir() -> PathBuf {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".cache")
        });
    base.join("wixzel/store")
}

/// A picture's bytes, from the cache or Flathub (then cached). Flathub's
/// media URLs change when the picture does, so a cached copy stays good.
fn cached_bytes(url: &str) -> Option<Vec<u8>> {
    let h = url.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
    });
    let path = cache_dir().join(format!("{h:016x}"));
    if let Ok(b) = std::fs::read(&path) {
        return Some(b);
    }
    let r = agent().get(url).call().ok()?;
    let b = read_body(r).ok()?;
    let _ = std::fs::create_dir_all(cache_dir());
    let tmp = path.with_extension("part");
    if std::fs::write(&tmp, &b).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
    Some(b)
}

/// Decode a picture no wider (or, for icons, taller) than `px`.
fn decode(bytes: &[u8], px: u32) -> Option<Pixels> {
    let img = image::load_from_memory(bytes).ok()?;
    let img = if img.width() > px || img.height() > px {
        if px == ICON_PX {
            img.resize(px, px, image::imageops::FilterType::Lanczos3)
        } else {
            let h =
                (u64::from(img.height()) * u64::from(px) / u64::from(img.width().max(1))) as u32;
            img.resize_exact(px, h.max(1), image::imageops::FilterType::Triangle)
        }
    } else {
        img
    };
    let rgba = img.to_rgba8();
    Some(Pixels {
        w: rgba.width(),
        h: rgba.height(),
        rgba: rgba.into_raw(),
    })
}

fn image_of(p: &Pixels) -> Image {
    Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
        &p.rgba, p.w, p.h,
    ))
}

/// An installed app's own icon, from Flatpak's exports.
fn local_icon(id: &str) -> Option<Image> {
    let home = std::env::var("HOME").unwrap_or_default();
    let bases = [
        PathBuf::from(format!(
            "{home}/.local/share/flatpak/exports/share/icons/hicolor"
        )),
        PathBuf::from("/var/lib/flatpak/exports/share/icons/hicolor"),
    ];
    for b in &bases {
        for size in ["128x128", "256x256", "512x512", "64x64"] {
            let p = b.join(size).join("apps").join(format!("{id}.png"));
            if let Some(img) = std::fs::read(&p).ok().and_then(|b| decode(&b, ICON_PX)) {
                return Some(image_of(&img));
            }
        }
        let svg = b.join("scalable/apps").join(format!("{id}.svg"));
        if let Ok(data) = std::fs::read(&svg)
            && let Ok(img) = Image::load_from_svg_data(&data)
        {
            return Some(img);
        }
    }
    None
}

// ---------------------------------------------------------------- jobs

/// Start installing, updating or removing (one job at a time).
fn start(cx: &Ctx, kind: Kind, id: Option<String>) {
    let scope = {
        let st = cx.st.borrow();
        if st.job.is_some() {
            drop(st);
            if let Some(d) = cx.st.borrow_mut().detail.as_mut() {
                d.error =
                    "Another app is being installed or updated. Try again when it's done.".into();
            }
            return;
        }
        match (&id, kind) {
            (Some(id), Kind::Update | Kind::Remove) => st
                .installed
                .iter()
                .find(|i| &i.id == id)
                .map_or(Scope::User, |i| i.scope),
            _ => Scope::User,
        }
    };
    // Update all: each installation that has updates, user first.
    let mut runs: Vec<Vec<String>> = Vec::new();
    match (kind, &id) {
        (Kind::Install, Some(id)) => {
            runs.push(flatpak::remote_add_args());
            runs.extend(flatpak::install_args(id));
        }
        (Kind::Update, Some(id)) => runs.extend(flatpak::update_args(scope, Some(id))),
        (Kind::Update, None) => {
            let st = cx.st.borrow();
            for s in [Scope::User, Scope::System] {
                if st.updates.iter().any(|u| u.scope == s) {
                    runs.extend(flatpak::update_args(s, None));
                }
            }
        }
        (Kind::Remove, Some(id)) => runs.extend(flatpak::remove_args(scope, id)),
        _ => {}
    }
    if runs.is_empty() {
        return;
    }
    let pid = Arc::new(AtomicI32::new(0));
    let stopped = Arc::new(AtomicBool::new(false));
    {
        let mut st = cx.st.borrow_mut();
        if let Some(d) = st.detail.as_mut() {
            d.error.clear();
        }
        st.job = Some(Job {
            id,
            kind,
            progress: None,
            part: None,
            pid: pid.clone(),
            stopped: stopped.clone(),
        });
    }
    let tx = cx.tx.clone();
    std::thread::spawn(move || {
        let mut result = Ok(());
        for args in runs {
            if stopped.load(Ordering::SeqCst) {
                break;
            }
            if let Err(e) = run_flatpak(&args, &pid, &tx) {
                result = Err(e);
                break;
            }
        }
        let done = if stopped.load(Ordering::SeqCst) {
            None
        } else {
            Some(result)
        };
        let _ = tx.send(Msg::Done(done));
    });
}

/// Run flatpak, sending the percentages it prints. Err holds its error.
fn run_flatpak(
    args: &[String],
    pid: &AtomicI32,
    tx: &Sender<Msg>,
) -> std::result::Result<(), String> {
    let mut child = Command::new(flatpak_bin())
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Couldn't start flatpak: {e}"))?;
    pid.store(child.id() as i32, Ordering::SeqCst);
    let mut err = child.stderr.take();
    let errs = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(e) = err.as_mut() {
            let _ = e.read_to_string(&mut s);
        }
        s
    });
    let mut seen = String::new();
    let mut pending = String::new();
    if let Some(mut out) = child.stdout.take() {
        let mut buf = [0u8; 2048];
        while let Ok(n) = out.read(&mut buf) {
            if n == 0 {
                break;
            }
            let chunk = String::from_utf8_lossy(&buf[..n]);
            for line in flatpak::complete_lines(&mut pending, &chunk) {
                let p = flatpak::progress(&line);
                if !p.is_empty() {
                    let _ = tx.send(Msg::Progress(p));
                }
            }
            seen.push_str(&chunk);
            if seen.len() > 16_384 {
                let from = seen.len() - 8192;
                let cut = (from..seen.len())
                    .find(|&i| seen.is_char_boundary(i))
                    .unwrap_or(0);
                seen.drain(..cut);
            }
        }
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    pid.store(0, Ordering::SeqCst);
    let stderr = errs.join().unwrap_or_default();
    if status.success() {
        Ok(())
    } else {
        Err(flatpak::error_line(&format!("{seen}\n{stderr}")))
    }
}

/// What the app page says the job is doing: "Installing", or "Installing
/// 2 of 3" when flatpak fetches more than one part (a runtime, its
/// translations, the app), as each part's bar starts again from 0.
fn busy_label(kind: Kind, part: Option<(u16, u16)>) -> String {
    let verb = match kind {
        Kind::Install => "Installing",
        Kind::Update => "Updating",
        Kind::Remove => "Removing",
    };
    match part {
        Some((n, m)) if m > 1 => format!("{verb} {n} of {m}"),
        _ => verb.to_owned(),
    }
}

fn spawn_detached(prog: &str, args: &[String]) {
    match Command::new(prog)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        // Reap it when it exits, so no zombie is left behind.
        Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
        Err(e) => eprintln!("wx-store: couldn't start {prog}: {e}"),
    }
}

// ---------------------------------------------------------------- answers

fn remember(st: &mut St, l: &[Listing]) {
    for x in l {
        st.known.entry(x.id.clone()).or_insert_with(|| x.clone());
    }
}

fn handle(cx: &Ctx, m: Msg) {
    match m {
        Msg::Discover(Ok(d)) => {
            let d = *d;
            let mut st = cx.st.borrow_mut();
            remember(&mut st, &d.popular);
            remember(&mut st, &d.fresh);
            if let Some(f) = &d.featured {
                remember(&mut st, std::slice::from_ref(f));
            }
            st.featured = d.featured;
            st.featured_shot = d.featured_shot;
            st.popular = d.popular;
            st.fresh = d.fresh;
            st.online = 1;
        }
        Msg::Discover(Err(e)) => {
            eprintln!("wx-store: Flathub: {e}");
            cx.st.borrow_mut().online = 2;
        }
        Msg::Results(seq, r) => {
            let mut st = cx.st.borrow_mut();
            if seq != st.results_seq {
                return;
            }
            st.results_loading = false;
            match r {
                Ok(l) => {
                    remember(&mut st, &l);
                    st.results = l;
                }
                Err(e) => {
                    eprintln!("wx-store: Flathub: {e}");
                    st.results_problem = "Can't reach Flathub".into();
                }
            }
        }
        Msg::Detail(id, r) => {
            let mut st = cx.st.borrow_mut();
            let Some(page) = st.detail.as_mut().filter(|p| p.id == id) else {
                return;
            };
            page.loading = false;
            match r {
                Ok(b) => {
                    let (d, s) = *b;
                    page.details = Some(d);
                    page.summary = s;
                }
                Err(e) => {
                    eprintln!("wx-store: Flathub: {e}");
                    page.error = "Can't reach Flathub, so this app's details aren't shown.".into();
                }
            }
        }
        Msg::Media(url, p) => {
            if let Some(p) = p {
                cx.st.borrow_mut().media.insert(url, image_of(&p));
            }
        }
        Msg::Installed(installed, updates) => {
            let mut st = cx.st.borrow_mut();
            for i in &installed {
                let key = format!("local:{}", i.id);
                if !st.media.contains_key(&key)
                    && let Some(img) = local_icon(&i.id)
                {
                    st.media.insert(key, img);
                }
            }
            st.installed = installed;
            st.updates = updates;
        }
        Msg::Progress(p) => {
            if let Some(j) = cx.st.borrow_mut().job.as_mut() {
                // A new part starts from nothing, not from the last one's 100%.
                if let Some(part) = p.part
                    && j.part != Some(part)
                {
                    j.part = Some(part);
                    j.progress = None;
                }
                if let Some(pc) = p.percent {
                    j.progress = Some(pc);
                }
            }
        }
        Msg::Done(r) => {
            let job = cx.st.borrow_mut().job.take();
            let Some(job) = job else { return };
            let name = job
                .id
                .as_deref()
                .map(|id| name_of(&cx.st.borrow(), id))
                .unwrap_or_default();
            match r {
                Some(Ok(())) if job.kind == Kind::Remove => {
                    cx.st.borrow_mut().undo = job.id.clone();
                    if let Some(ui) = cx.ui.upgrade() {
                        ui.set_toast_text(format!("Removed {name}").into());
                        ui.set_toast_action("Undo".into());
                        ui.invoke_show_toast();
                    }
                }
                Some(Err(e)) => {
                    let what = match job.kind {
                        Kind::Install => "install",
                        Kind::Update => "update",
                        Kind::Remove => "remove",
                    };
                    let msg = format!("Couldn't {what} {name}: {e}");
                    let on_page = match cx.st.borrow_mut().detail.as_mut() {
                        Some(d) => {
                            d.error = msg.clone();
                            true
                        }
                        None => false,
                    };
                    if !on_page && let Some(ui) = cx.ui.upgrade() {
                        ui.set_toast_text(msg.into());
                        ui.set_toast_action(Default::default());
                        ui.invoke_show_toast();
                    }
                }
                _ => {}
            }
            load_installed(cx);
        }
    }
}

fn name_of(st: &St, id: &str) -> String {
    st.installed
        .iter()
        .find(|i| i.id == id)
        .map(|i| i.name.clone())
        .or_else(|| st.known.get(id).map(|l| l.name.clone()))
        .or_else(|| {
            st.detail
                .as_ref()
                .and_then(|d| d.details.as_ref())
                .filter(|d| d.id == id)
                .map(|d| d.name.clone())
        })
        .unwrap_or_else(|| id.rsplit('.').next().unwrap_or(id).to_owned())
}

// ---------------------------------------------------------------- showing

/// An app's state for its button: 0 Get, 1 busy, 2 Open, 3 Update.
fn state_of(st: &St, id: &str) -> i32 {
    if let Some(j) = &st.job {
        match &j.id {
            Some(j) if j == id => return 1,
            None if st.updates.iter().any(|u| u.id == id) => return 1,
            _ => {}
        }
    }
    if st.updates.iter().any(|u| u.id == id) {
        3
    } else if st.installed.iter().any(|i| i.id == id) {
        2
    } else {
        0
    }
}

fn color(rgb: u32) -> Color {
    Color::from_rgb_u8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

/// A card's data. The icon: Flathub's (by URL), else the installed copy's.
fn card(st: &St, id: &str, name: &str, line: &str, icon_url: &str, verified: bool) -> StoreApp {
    let icon = st
        .media
        .get(icon_url)
        .or_else(|| st.media.get(&format!("local:{id}")))
        .cloned();
    StoreApp {
        id: id.into(),
        name: name.into(),
        line: line.into(),
        has_icon: icon.is_some(),
        icon: icon.unwrap_or_default(),
        letter: wx_store::initial(name).into(),
        tint: color(wx_store::tint(id)),
        verified,
        state: state_of(st, id),
    }
}

fn card_of(st: &St, l: &Listing) -> StoreApp {
    card(st, &l.id, &l.name, &l.summary, &l.icon, l.verified)
}

fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}

fn reach_icon(icons: &Icons<'_>, name: &str) -> Image {
    match name {
        "hard-drive" => icons.get_hard_drive(),
        "folder" => icons.get_folder(),
        "globe" => icons.get_globe(),
        "microphone" => icons.get_microphone(),
        "bluetooth" => icons.get_bluetooth(),
        _ => icons.get_check_circle(),
    }
}

/// Put the state into the window, and fetch the pictures it now needs.
fn show(cx: &Ctx) {
    let Some(ui) = cx.ui.upgrade() else { return };
    let mut wanted: Vec<(String, u32)> = Vec::new();
    {
        let st = cx.st.borrow();
        ui.set_page(st.page);
        ui.set_updates_count(st.updates.len() as i32);

        // Discover
        ui.set_online(st.online);
        ui.set_has_featured(st.featured.is_some());
        if let Some(f) = &st.featured {
            ui.set_featured(card_of(&st, f));
            wanted.push((f.icon.clone(), ICON_PX));
        }
        match st.featured_shot.as_ref().and_then(|u| st.media.get(u)) {
            Some(img) => {
                ui.set_featured_shot(img.clone());
                ui.set_has_featured_shot(true);
            }
            None => ui.set_has_featured_shot(false),
        }
        if let Some(u) = &st.featured_shot {
            wanted.push((u.clone(), FEATURED_SHOT_PX));
        }
        ui.set_popular(model(st.popular.iter().map(|l| card_of(&st, l)).collect()));
        ui.set_fresh(model(st.fresh.iter().map(|l| card_of(&st, l)).collect()));
        for l in st.popular.iter().chain(&st.fresh) {
            wanted.push((l.icon.clone(), ICON_PX));
        }

        // A category or a search
        ui.set_results_title(st.results_title.clone().into());
        ui.set_results_loading(st.results_loading);
        ui.set_results_problem(st.results_problem.clone().into());
        ui.set_results(model(st.results.iter().map(|l| card_of(&st, l)).collect()));
        for l in &st.results {
            wanted.push((l.icon.clone(), ICON_PX));
        }

        // Installed and updates
        let rows = |i: &Installed, detail: String, action: &str| InstRow {
            app: {
                let k = st.known.get(&i.id);
                card(
                    &st,
                    &i.id,
                    &i.name,
                    "",
                    k.map_or("", |k| k.icon.as_str()),
                    k.is_some_and(|k| k.verified),
                )
            },
            detail: detail.into(),
            action: action.into(),
        };
        let update_rows: Vec<InstRow> = st
            .updates
            .iter()
            .filter_map(|u| {
                let i = st.installed.iter().find(|i| i.id == u.id)?;
                let mut d = if i.version.is_empty() || u.version.is_empty() {
                    String::from("New version")
                } else {
                    format!("{} → {}", i.version, u.version)
                };
                if !u.download.is_empty() {
                    d.push_str(" · ");
                    d.push_str(&u.download);
                }
                Some(rows(i, d, "Update"))
            })
            .collect();
        let app_rows: Vec<InstRow> = st
            .installed
            .iter()
            .filter(|i| !st.updates.iter().any(|u| u.id == i.id))
            .map(|i| {
                let mut d = i.size.clone();
                if i.scope == Scope::System {
                    d = if d.is_empty() {
                        "For everyone".into()
                    } else {
                        format!("For everyone · {d}")
                    };
                }
                rows(i, d, "Open")
            })
            .collect();
        ui.set_update_rows(model(update_rows));
        ui.set_app_rows(model(app_rows));
        let n = st.installed.len();
        ui.set_installed_summary(
            if n == 1 {
                "1 app".to_owned()
            } else {
                format!("{n} apps")
            }
            .into(),
        );
        ui.set_updating_all(st.job.as_ref().is_some_and(|j| j.id.is_none()));

        // An app's page
        ui.set_detail_open(st.detail.is_some());
        if let Some(p) = &st.detail {
            let known = st.known.get(&p.id);
            let inst = st.installed.iter().find(|i| i.id == p.id);
            let d = p.details.as_ref();
            let name = d
                .map(|d| d.name.clone())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| name_of(&st, &p.id));
            let icon_url = d
                .map(|d| d.icon.as_str())
                .filter(|u| !u.is_empty())
                .or(known.map(|k| k.icon.as_str()))
                .unwrap_or("");
            let verified = known.is_some_and(|k| k.verified);
            ui.set_d_app(card(&st, &p.id, &name, "", icon_url, verified));
            wanted.push((icon_url.to_owned(), ICON_PX));
            ui.set_d_developer(d.map(|d| d.developer.clone()).unwrap_or_default().into());
            ui.set_d_summary(
                d.map(|d| d.summary.clone())
                    .or_else(|| known.map(|k| k.summary.clone()))
                    .unwrap_or_default()
                    .into(),
            );
            let size = p
                .summary
                .as_ref()
                .filter(|s| s.installed > 0)
                .map(|s| flathub::size(s.installed))
                .or_else(|| inst.map(|i| i.size.clone()))
                .unwrap_or_default();
            ui.set_d_size(size.into());
            ui.set_d_version(
                d.map(|d| d.version.clone())
                    .filter(|v| !v.is_empty())
                    .or_else(|| inst.map(|i| i.version.clone()))
                    .unwrap_or_default()
                    .into(),
            );
            ui.set_d_updated(
                d.and_then(|d| d.released)
                    .map(flathub::date)
                    .unwrap_or_default()
                    .into(),
            );
            ui.set_d_license(d.map(|d| d.license.clone()).unwrap_or_default().into());
            ui.set_d_about(d.map(|d| d.about.join("\n\n")).unwrap_or_default().into());
            let shots: Vec<Image> = d
                .map(|d| {
                    d.screenshots
                        .iter()
                        .filter_map(|u| st.media.get(u).cloned())
                        .collect()
                })
                .unwrap_or_default();
            ui.set_d_shots(model(shots));
            if let Some(d) = d {
                for u in &d.screenshots {
                    wanted.push((u.clone(), SHOT_PX));
                }
            }
            let icons = ui.global::<Icons>();
            let reach: Vec<ReachRow> = p
                .summary
                .as_ref()
                .map(|s| {
                    reach::reach(&s.permissions)
                        .into_iter()
                        .map(|r| ReachRow {
                            icon: reach_icon(&icons, r.icon),
                            text: r.text.into(),
                        })
                        .collect()
                })
                .unwrap_or_default();
            ui.set_d_reach(model(reach));
            ui.set_d_loading(p.loading);
            ui.set_d_error(p.error.clone().into());
        }

        // The job in progress, on its app's page.
        let (busy, progress, text) = match &st.job {
            Some(j) => (
                busy_label(j.kind, j.part),
                j.progress.map_or(-1.0, |p| f32::from(p) / 100.0),
                j.progress.map(|p| format!("{p}%")).unwrap_or_default(),
            ),
            None => (String::new(), -1.0, String::new()),
        };
        ui.set_d_busy(busy.into());
        ui.set_d_progress(progress);
        ui.set_d_progress_text(text.into());
    }
    let wanted: Vec<(String, u32)> = wanted.into_iter().filter(|(u, _)| !u.is_empty()).collect();
    fetch_media(cx, wanted);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_busy_label_names_the_part_only_when_there_are_several() {
        assert_eq!(busy_label(Kind::Install, None), "Installing");
        assert_eq!(busy_label(Kind::Install, Some((1, 1))), "Installing");
        assert_eq!(busy_label(Kind::Install, Some((2, 3))), "Installing 2 of 3");
        assert_eq!(busy_label(Kind::Update, Some((1, 4))), "Updating 1 of 4");
        assert_eq!(busy_label(Kind::Remove, None), "Removing");
    }
}
