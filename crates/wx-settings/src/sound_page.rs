//! The Sound and Voice pages (ui/settings/sound.slint; docs/milestones/
//! m4-settings.md, "Sound and Voice, in detail"). Both are read when opened.
//!
//! Sound: the outputs and microphones from `pw-dump`, their volumes from
//! `wpctl get-volume`; a choice is made the default with `wpctl
//! set-default`, and volumes are set with `wpctl set-volume`, as the
//! status panel does (crates/wx-shell/src/status.rs). While the Sound page
//! is open, the input level listens with the voice's own recorder.
//!
//! Voice: its two choices in `~/.config/wixzel/voice/settings`
//! (wx_settings::voice). Its Microphone is Sound's: the voice records from
//! the default microphone, so choosing one there chooses it for both.
//!
//! The tools run off the UI thread, each held to a few seconds.

use std::{
    cell::RefCell,
    io::Read,
    process::{Child, Command, Stdio},
    rc::Rc,
    sync::mpsc,
    time::Duration,
};

use slint::{ComponentHandle, ModelRc, Timer, TimerMode, VecModel, Weak};
use wx_settings::{
    sound::{self, Devices},
    voice,
};

use crate::{MenuItem, MenuKind, SettingsApp, SoundData};

pub const SOUND_PAGE: i32 = 3;
pub const VOICE_PAGE: i32 = 5;

/// A slider's moves are sent to PipeWire at most this often.
const VOLUME_EVERY: Duration = Duration::from_millis(80);
/// 100 ms of 16 kHz 16-bit mono: one level reading.
const CHUNK_BYTES: usize = 3200;

/// What PipeWire said: the devices, and the default output's and
/// microphone's volumes.
struct Reading {
    devices: Devices,
    volume: Option<f32>,
    input_volume: Option<f32>,
}

/// Answers from work done off the UI thread.
enum Msg {
    Read(Result<Reading, String>),
    /// A new default was set, and read back; for a microphone, the input
    /// level starts again on it.
    Switched {
        input: bool,
        read: Result<Reading, String>,
        failed: Option<String>,
    },
    Level(f32),
    /// A volume was set.
    Sent,
    /// A choice that couldn't be made.
    Failed(String),
}

#[derive(Default)]
struct State {
    devices: Devices,
    /// The input level's recorder, while the Sound page is open.
    mic: Option<Child>,
    /// Volumes a slider asked for and not yet sent: output, microphone.
    pending: (Option<f32>, Option<f32>),
    sending: bool,
}

#[derive(Clone)]
struct Ctx {
    ui: Weak<SettingsApp>,
    state: Rc<RefCell<State>>,
    tx: mpsc::Sender<Msg>,
}

/// Kept alive while the window is open.
pub struct SoundPage {
    ctx: Ctx,
    _poll: Timer,
}

impl SoundPage {
    pub fn new(ui: &SettingsApp) -> SoundPage {
        let (tx, rx) = mpsc::channel::<Msg>();
        let ctx = Ctx {
            ui: ui.as_weak(),
            state: Rc::default(),
            tx,
        };
        wire(ui, &ctx);
        let poll = Timer::default();
        {
            let ctx = ctx.clone();
            poll.start(TimerMode::Repeated, Duration::from_millis(100), move || {
                while let Ok(msg) = rx.try_recv() {
                    ctx.answer(msg);
                }
            });
        }
        SoundPage { ctx, _poll: poll }
    }

    /// A page was opened: read what it shows. The input level listens only
    /// while Sound is open.
    pub fn opened(&self, page: i32) {
        if page == SOUND_PAGE || page == VOICE_PAGE {
            self.ctx.read();
        }
        if page == VOICE_PAGE {
            self.ctx.show_voice();
        }
        if page == SOUND_PAGE {
            self.ctx.listen();
        } else {
            self.close();
        }
    }

    /// Stops the input level's recorder.
    pub fn close(&self) {
        if let Some(mut c) = self.ctx.state.borrow_mut().mic.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

impl Drop for SoundPage {
    fn drop(&mut self) {
        self.close();
    }
}

/// `prog args` held to 3 seconds: its output, or why not.
fn run(prog: &str, args: &[&str]) -> Result<String, String> {
    let o = Command::new("timeout")
        .arg("3")
        .arg(prog)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("{prog}: {e}"))?;
    if o.status.success() {
        Ok(String::from_utf8_lossy(&o.stdout).into_owned())
    } else {
        let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
        Err(if err.is_empty() {
            format!("{prog} failed")
        } else {
            err
        })
    }
}

fn read() -> Result<Reading, String> {
    let dump = run("pw-dump", &[]).map_err(|e| format!("Sound isn't answering (PipeWire: {e})"))?;
    let volume = |target: &str| {
        run("wpctl", &["get-volume", target])
            .ok()
            .and_then(|t| sound::parse_volume(&t))
            .map(|(v, _)| v.min(1.0))
    };
    Ok(Reading {
        devices: sound::parse_pw_dump(&dump),
        volume: volume("@DEFAULT_AUDIO_SINK@"),
        input_volume: volume("@DEFAULT_AUDIO_SOURCE@"),
    })
}

fn radio(id: String, label: String, checked: bool) -> MenuItem {
    MenuItem {
        kind: MenuKind::Radio,
        id: id.into(),
        label: label.into(),
        checked,
        ..Default::default()
    }
}

fn shown(list: &[sound::Device]) -> String {
    match list.iter().find(|d| d.default) {
        Some(d) => d.label.clone(),
        None if list.is_empty() => "None found".into(),
        None => String::new(),
    }
}

impl Ctx {
    fn bg(&self, work: impl FnOnce() -> Msg + Send + 'static) {
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(work());
        });
    }

    fn read(&self) {
        self.bg(|| Msg::Read(read()));
    }

    fn answer(&self, msg: Msg) {
        let Some(ui) = self.ui.upgrade() else { return };
        let d = ui.global::<SoundData>();
        match msg {
            Msg::Read(Ok(r)) => {
                d.set_ready(true);
                d.set_error("".into());
                d.set_output(shown(&r.devices.outputs).into());
                d.set_input(shown(&r.devices.inputs).into());
                d.set_has_output(!r.devices.outputs.is_empty());
                d.set_has_input(!r.devices.inputs.is_empty());
                let mut s = self.state.borrow_mut();
                // A slider being moved keeps its place.
                if let Some(v) = r.volume
                    && s.pending.0.is_none()
                {
                    d.set_volume(v);
                }
                if let Some(v) = r.input_volume
                    && s.pending.1.is_none()
                {
                    d.set_input_volume(v);
                }
                s.devices = r.devices;
            }
            Msg::Read(Err(e)) => {
                d.set_ready(true);
                d.set_has_output(false);
                d.set_has_input(false);
                d.set_output("".into());
                d.set_input("".into());
                d.set_error(e.into());
            }
            Msg::Switched {
                input,
                read,
                failed,
            } => {
                self.answer(Msg::Read(read));
                if let Some(e) = failed {
                    d.set_error(e.into());
                }
                if input {
                    self.listen_again();
                }
            }
            Msg::Level(v) => d.set_level(v),
            Msg::Sent => {}
            Msg::Failed(e) => d.set_error(e.into()),
        }
    }

    fn show_voice(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let s = voice::load(&voice::file());
        let d = ui.global::<SoundData>();
        d.set_focused(i32::from(s.do_it));
        d.set_cleanup(s.cleanup);
    }

    /// Starts the input level's recorder, if it isn't running.
    fn listen(&self) {
        let mut s = self.state.borrow_mut();
        if s.mic.is_some() {
            return;
        }
        let words = sound::recorder(std::env::var("WX_VOICE_RECORDER").ok().as_deref());
        let Some((prog, args)) = words.split_first() else {
            return;
        };
        let child = Command::new(prog)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        let mut child = match child {
            Ok(c) => c,
            Err(e) => {
                eprintln!("wx-settings: input level: {prog}: {e}");
                return;
            }
        };
        if let Some(mut out) = child.stdout.take() {
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let mut buf = vec![0u8; CHUNK_BYTES];
                while out.read_exact(&mut buf).is_ok() {
                    if tx.send(Msg::Level(sound::level(&buf))).is_err() {
                        return;
                    }
                }
                let _ = tx.send(Msg::Level(0.0));
            });
        }
        s.mic = Some(child);
    }

    /// Restarts the input level, so it follows a new microphone.
    fn listen_again(&self) {
        let old = self.state.borrow_mut().mic.take();
        if let Some(mut c) = old {
            let _ = c.kill();
            let _ = c.wait();
            self.listen();
        }
    }

    /// A slider moved: send the newest value soon, not every one.
    fn volume(&self, input: bool, v: f32) {
        {
            let mut s = self.state.borrow_mut();
            if input {
                s.pending.1 = Some(v);
            } else {
                s.pending.0 = Some(v);
            }
            if s.sending {
                return;
            }
            s.sending = true;
        }
        let ctx = self.clone();
        Timer::single_shot(VOLUME_EVERY, move || ctx.send_volumes());
    }

    fn send_volumes(&self) {
        let (out, input) = {
            let mut s = self.state.borrow_mut();
            s.sending = false;
            (s.pending.0.take(), s.pending.1.take())
        };
        if out.is_none() && input.is_none() {
            return;
        }
        self.bg(move || {
            let mut r = Ok(String::new());
            if let Some(v) = out {
                let v = sound::volume_arg(v);
                r = run("wpctl", &["set-volume", "@DEFAULT_AUDIO_SINK@", &v])
                    .and_then(|_| run("wpctl", &["set-mute", "@DEFAULT_AUDIO_SINK@", "0"]));
            }
            if let Some(v) = input {
                let v = sound::volume_arg(v);
                r = r.and_then(|_| run("wpctl", &["set-volume", "@DEFAULT_AUDIO_SOURCE@", &v]));
            }
            match r {
                Ok(_) => Msg::Sent,
                Err(e) => Msg::Failed(format!("Couldn't change the volume: {e}")),
            }
        });
    }

    /// A drop-down opened: its list, the default ticked.
    fn pick_open(&self, what: &str) {
        let Some(ui) = self.ui.upgrade() else { return };
        let s = self.state.borrow();
        let (prefix, list) = match what {
            "output" => ("out", &s.devices.outputs),
            _ => ("in", &s.devices.inputs),
        };
        let items: Vec<MenuItem> = list
            .iter()
            .map(|d| radio(format!("{prefix}:{}", d.id), d.label.clone(), d.default))
            .collect();
        ui.global::<SoundData>()
            .set_pick_items(ModelRc::new(VecModel::from(items)));
    }

    /// An output or microphone was chosen: make it the default, read again.
    fn picked(&self, id: &str) {
        let Some((kind, n)) = id.split_once(':') else {
            return;
        };
        let Ok(n) = n.parse::<u32>() else { return };
        let input = kind == "in";
        let label = {
            let s = self.state.borrow();
            let list = if input {
                &s.devices.inputs
            } else {
                &s.devices.outputs
            };
            match list.iter().find(|d| d.id == n) {
                Some(d) if d.default => return,
                Some(d) => d.label.clone(),
                None => return,
            }
        };
        // Shown at once; the read that follows says what PipeWire did.
        if let Some(ui) = self.ui.upgrade() {
            let d = ui.global::<SoundData>();
            if input {
                d.set_input(label.into());
            } else {
                d.set_output(label.into());
            }
        }
        self.bg(move || {
            let failed = run("wpctl", &["set-default", &n.to_string()])
                .err()
                .map(|e| format!("Couldn't switch: {e}"));
            Msg::Switched {
                input,
                read: read(),
                failed,
            }
        });
    }
}

fn wire(ui: &SettingsApp, ctx: &Ctx) {
    let d = ui.global::<SoundData>();
    let c = ctx.clone();
    d.on_pick_open(move |what| c.pick_open(&what));
    let c = ctx.clone();
    d.on_picked(move |id| c.picked(&id));
    let c = ctx.clone();
    d.on_volume_changed(move |v| c.volume(false, v));
    let c = ctx.clone();
    d.on_input_volume_changed(move |v| c.volume(true, v));
    let c = ctx.clone();
    d.on_focused_chosen(move |i| {
        let word = if i == 1 { "do" } else { "type" };
        if let Err(e) = voice::store(&voice::file(), "focused", word) {
            eprintln!("wx-settings: voice settings: {e}");
        }
        c.show_voice();
    });
    let c = ctx.clone();
    d.on_cleanup_toggled(move |on| {
        let word = if on { "on" } else { "off" };
        if let Err(e) = voice::store(&voice::file(), "cleanup", word) {
            eprintln!("wx-settings: voice settings: {e}");
        }
        c.show_voice();
    });
}
