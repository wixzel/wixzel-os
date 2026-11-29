//! The Permissions, Default apps and Updates pages (ui/settings/system.slint,
//! the approved design in ui/settings/settings.slint).
//!
//! - Permissions: `wx permissions --json` and `wx permissions expired
//!   --json` (capd's `permissions.list` and `.expired`, owner only), read
//!   off the UI thread. Turn off runs `wx permissions revoke …` (or `wx
//!   untrust` for a folder) at once, with no confirm step; Turn back on runs
//!   `wx permissions restore …`. Then the page is read again.
//! - Default apps: the .desktop files and mimeapps.list, read the way Files
//!   opens things (`wx_files::apps`); a choice is written to
//!   `~/.config/mimeapps.list`, as `xdg-mime default` would.
//! - Updates: the version and build date from os-release.

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    rc::Rc,
    sync::mpsc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel, Weak};
use wx_files::apps::{self, App, Dirs};
use wx_settings::{
    agents as ag,
    system::{self as sys, APP_KINDS, Perm},
};

use crate::{MenuItem, MenuKind, PermGroupData, PermRowData, SettingsApp, SystemData};

pub const PERMISSIONS_PAGE: i32 = 8;
pub const DEFAULTS_PAGE: i32 = 11;
pub const UPDATES_PAGE: i32 = 12;

/// What Permissions shows: what agents may do, what lapsed, their names.
type Read = (Vec<Perm>, Vec<Perm>, Vec<ag::Agent>);

enum Msg {
    Perms(Result<Read, String>),
    Changed(Result<(), String>),
}

#[derive(Default)]
struct State {
    perms: Vec<Perm>,
    lapsed: Vec<Perm>,
    agents: Vec<ag::Agent>,
    /// Default apps: the apps offered for each row, and the current one.
    offered: [Vec<App>; 4],
    current: [Option<String>; 4],
    /// The row whose list is open.
    picking: usize,
}

#[derive(Clone)]
struct Ctx {
    ui: Weak<SettingsApp>,
    state: Rc<RefCell<State>>,
    tx: mpsc::Sender<Msg>,
    offset: i64,
}

pub struct SystemPages {
    ctx: Ctx,
    _poll: Timer,
}

impl SystemPages {
    pub fn new(ui: &SettingsApp) -> SystemPages {
        let (tx, rx) = mpsc::channel::<Msg>();
        let offset = Command::new("date")
            .arg("+%z")
            .stdin(Stdio::null())
            .output()
            .ok()
            .and_then(|o| ag::parse_offset(&String::from_utf8_lossy(&o.stdout)))
            .unwrap_or(0);
        let ctx = Ctx {
            ui: ui.as_weak(),
            state: Rc::default(),
            tx,
            offset,
        };
        wire(ui, &ctx);
        let poll = Timer::default();
        {
            let ctx = ctx.clone();
            poll.start(TimerMode::Repeated, Duration::from_millis(200), move || {
                while let Ok(msg) = rx.try_recv() {
                    ctx.answer(msg);
                }
            });
        }
        SystemPages { ctx, _poll: poll }
    }

    /// A page was opened: read what it shows.
    pub fn opened(&self, page: i32) {
        match page {
            PERMISSIONS_PAGE => self.ctx.read_perms(),
            DEFAULTS_PAGE => self.ctx.read_defaults(),
            UPDATES_PAGE => self.ctx.read_updates(),
            _ => {}
        }
    }
}

// ---------------------------------------------------------------- wx

fn wx_path() -> PathBuf {
    if let Some(p) = std::env::var_os("WX") {
        return PathBuf::from(p);
    }
    let beside = std::env::current_exe().ok().map(|e| e.with_file_name("wx"));
    beside
        .into_iter()
        .chain([PathBuf::from("/usr/bin/wx")])
        .find(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from("wx"))
}

/// Runs `wx ARGS`: Ok(what it printed), or Err(why, as a sentence).
fn wx<S: AsRef<str>>(args: &[S]) -> Result<String, String> {
    let out = Command::new(wx_path())
        .args(args.iter().map(AsRef::<str>::as_ref))
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Couldn't run wx ({e})."))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        if err.contains("can't reach capd") {
            return Err("Wixzel's permission service isn't running.".into());
        }
        Err(ag::wx_error(&err))
    }
}

fn read_all() -> Result<Read, String> {
    let list = sys::parse_permissions(&wx(&["permissions", "--json"])?);
    // Lapsed answers and the agents' names are extras: the page still
    // shows without them.
    let lapsed = wx(&["permissions", "expired", "--json"])
        .map(|j| sys::parse_lapsed(&j))
        .unwrap_or_default();
    let agents = ag::parse_agents(&wx(&["agent", "list", "--json"]).unwrap_or_default());
    Ok((list, lapsed, agents))
}

fn home_dir() -> String {
    std::env::var("HOME").unwrap_or_default()
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}

fn row(r: sys::PermRow) -> PermRowData {
    PermRowData {
        id: r.index as i32,
        icon: r.icon,
        title: r.title.into(),
        subtitle: r.subtitle.into(),
    }
}

// ---------------------------------------------------------------- the pages

impl Ctx {
    fn read_perms(&self) {
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Perms(read_all()));
        });
    }

    fn render_perms(&self, ui: &SettingsApp) {
        let s = self.state.borrow();
        let d = ui.global::<SystemData>();
        let home = home_dir();
        let by_resource = d.get_perms_by() == 1;
        let groups: Vec<PermGroupData> =
            sys::perm_groups(&s.perms, by_resource, &s.agents, now(), self.offset, &home)
                .into_iter()
                .map(|g| PermGroupData {
                    title: g.title.into(),
                    note: g.note.into(),
                    rows: model(g.rows.into_iter().map(row).collect()),
                })
                .collect();
        let lapsed: Vec<PermRowData> = sys::lapsed_rows(&s.lapsed, &s.agents, self.offset, &home)
            .into_iter()
            .map(row)
            .collect();
        d.set_perm_groups(model(groups));
        d.set_lapsed(model(lapsed));
    }

    /// Turn off (`on` false) or Turn back on: the row goes at once, then
    /// `wx` does it and the page is read again.
    fn change(&self, id: i32, on: bool) {
        let Some(ui) = self.ui.upgrade() else { return };
        let p = {
            let mut s = self.state.borrow_mut();
            let list = if on { &mut s.lapsed } else { &mut s.perms };
            let Some(i) = usize::try_from(id).ok().filter(|i| *i < list.len()) else {
                return;
            };
            list.remove(i)
        };
        self.render_perms(&ui);
        let args = p.change_args(if on { "restore" } else { "revoke" });
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Changed(wx(&args).map(|_| ())));
        });
    }

    fn answer(&self, msg: Msg) {
        let Some(ui) = self.ui.upgrade() else { return };
        let d = ui.global::<SystemData>();
        match msg {
            Msg::Perms(Ok((perms, lapsed, agents))) => {
                {
                    let mut s = self.state.borrow_mut();
                    s.perms = perms;
                    s.lapsed = lapsed;
                    s.agents = agents;
                }
                d.set_perms_error("".into());
                d.set_perms_ready(true);
                self.render_perms(&ui);
            }
            Msg::Perms(Err(e)) => {
                {
                    let mut s = self.state.borrow_mut();
                    s.perms.clear();
                    s.lapsed.clear();
                }
                d.set_perms_error(e.into());
                d.set_perms_ready(true);
                self.render_perms(&ui);
            }
            Msg::Changed(r) => {
                if let Err(e) = r {
                    eprintln!("wx-settings: permissions: {e}");
                }
                // What capd now says, whatever happened.
                self.read_perms();
            }
        }
    }

    // ------------------------------------------------------------ default apps

    fn read_defaults(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let dirs = Dirs::from_env();
        let all = apps::all_apps(&dirs);
        let mut values = Vec::new();
        let mut enabled = Vec::new();
        let mut s = self.state.borrow_mut();
        for (i, kind) in APP_KINDS.iter().enumerate() {
            let mut offered: Vec<App> = all
                .iter()
                .filter(|a| !a.hidden && sys::handles(kind, &a.mime_types))
                .cloned()
                .collect();
            offered.sort_by_key(|a| a.name.to_lowercase());
            let current = kind
                .offer_for
                .iter()
                .find_map(|m| apps::default_app(&dirs, m))
                .filter(|a| offered.iter().any(|o| o.id == a.id));
            values.push(match (&current, offered.is_empty()) {
                (_, true) => "None installed".to_owned(),
                (Some(a), _) => a.name.clone(),
                (None, false) => "Not set".to_owned(),
            });
            enabled.push(!offered.is_empty());
            s.current[i] = current.map(|a| a.id);
            s.offered[i] = offered;
        }
        let d = ui.global::<SystemData>();
        d.set_default_values(model(values.into_iter().map(SharedString::from).collect()));
        d.set_default_enabled(model(enabled));
    }

    fn pick_open(&self, i: i32) {
        let Some(ui) = self.ui.upgrade() else { return };
        let mut s = self.state.borrow_mut();
        let Some(i) = usize::try_from(i).ok().filter(|i| *i < APP_KINDS.len()) else {
            return;
        };
        s.picking = i;
        let items: Vec<MenuItem> = s.offered[i]
            .iter()
            .map(|a| MenuItem {
                kind: MenuKind::Radio,
                id: a.id.as_str().into(),
                label: a.name.as_str().into(),
                checked: s.current[i].as_deref() == Some(a.id.as_str()),
                ..Default::default()
            })
            .collect();
        ui.global::<SystemData>().set_pick_items(model(items));
    }

    fn picked(&self, id: &str) {
        let Some(ui) = self.ui.upgrade() else { return };
        let r = {
            let s = self.state.borrow();
            let kind = &APP_KINDS[s.picking];
            match s.offered[s.picking].iter().find(|a| a.id == id) {
                Some(app) => set_default(&sys::types_to_set(kind, &app.mime_types), &app.id),
                None => return,
            }
        };
        let d = ui.global::<SystemData>();
        match r {
            Ok(()) => d.set_defaults_error("".into()),
            Err(e) => {
                eprintln!("wx-settings: default apps: {e}");
                d.set_defaults_error(format!("Couldn't save the choice ({e})").into());
            }
        }
        self.read_defaults();
    }

    // ------------------------------------------------------------ updates

    fn read_updates(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let text = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
        let time = ["/usr/lib/os-release", "/etc/os-release"]
            .iter()
            .find_map(|p| std::fs::metadata(p).ok()?.modified().ok())
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64);
        let built = sys::built_line(&text, time, self.offset).unwrap_or_default();
        ui.global::<SystemData>().set_built(built.into());
    }
}

/// The user's mimeapps.list files that come before the shared ones:
/// `~/.config/mimeapps.list`, and each `~/.config/DESKTOP-mimeapps.list`
/// that exists (it would win otherwise).
fn user_lists() -> Vec<PathBuf> {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(&home_dir()).join(".config"));
    let main = config.join("mimeapps.list");
    let mut out: Vec<PathBuf> = Dirs::from_env()
        .lists
        .into_iter()
        .filter(|p| p.parent() == Some(config.as_path()) && *p != main && p.is_file())
        .collect();
    out.push(main);
    out
}

/// Makes `id` the default for `types` in the user's lists: each rewritten
/// whole, next to itself, then renamed over (a link is followed, so a
/// dotfiles link stays a link).
fn set_default(types: &[&str], id: &str) -> Result<(), String> {
    if types.is_empty() {
        return Err("it opens none of these".into());
    }
    for list in user_lists() {
        let real = if list.is_symlink() {
            list.canonicalize().map_err(|e| e.to_string())?
        } else {
            list
        };
        let text = match std::fs::read_to_string(&real) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e.to_string()),
        };
        let new = sys::with_defaults(&text, types, id);
        if new == text {
            continue;
        }
        if let Some(dir) = real.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let tmp = real.with_extension("list.wx-settings");
        std::fs::write(&tmp, new).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &real).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            e.to_string()
        })?;
    }
    Ok(())
}

fn wire(ui: &SettingsApp, ctx: &Ctx) {
    let d = ui.global::<SystemData>();
    {
        let ctx = ctx.clone();
        d.on_perms_by_chosen(move |i| {
            let Some(ui) = ctx.ui.upgrade() else { return };
            ui.global::<SystemData>().set_perms_by(i);
            ctx.render_perms(&ui);
        });
    }
    {
        let ctx = ctx.clone();
        d.on_turn_off(move |id| ctx.change(id, false));
    }
    {
        let ctx = ctx.clone();
        d.on_turn_on(move |id| ctx.change(id, true));
    }
    {
        let ctx = ctx.clone();
        d.on_pick_open(move |i| ctx.pick_open(i));
    }
    {
        let ctx = ctx.clone();
        d.on_picked(move |id| ctx.picked(&id));
    }
    ctx.read_updates();
}
