//! `wx-shell voice`: the voice pill (m4-toolkit.md, "The voice overlay").
//!
//!   wx-shell voice [--file WAV] [--home [--mark-x X]] [-- WX-VOICE-ARGS…]
//!   wx-shell voice --send
//!
//! It runs `wx voice --mode intent --events` and shows what it reports:
//! listening with the live words, thinking, then the request through the ask
//! bar's own code (`request.rs`), so a plan that changes something waits for
//! Run, then done. `--send` (or a line `send` on stdin, or running it again
//! while it listens) lets go. With `--home` it was started by holding the
//! dock's mark: Home shows the listening, fed from here, and the pill takes
//! over once the words are sent.

use std::{
    cell::RefCell,
    collections::VecDeque,
    io::{BufRead, BufReader, Write},
    os::unix::net::{UnixListener, UnixStream},
    path::PathBuf,
    process::{Child, ChildStdin, Command, Stdio},
    rc::Rc,
    sync::mpsc::{Receiver, channel},
    time::Duration,
};

use serde_json::{Value, json};
use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

use crate::{
    AskStep, Icons, VoicePhase, VoiceWindow,
    request::{self, Job, JobView},
};

/// How long done shows before the pill closes.
const DONE_FOR: Duration = Duration::from_millis(1500);
/// How long a failure's reason shows.
const FAILED_FOR: Duration = Duration::from_secs(4);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Listening,
    Thinking,
    Doing,
    Done,
    Failed,
    Closed,
}

/// Everything that can happen to the pill.
#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    // From wx-voice.
    Level(f32),
    Words(String),
    Released,
    Heard(String),
    Intent(String),
    EngineEnded { ok: bool, why: String },
    // From the person.
    Send,
    Esc,
    Enter,
    Run,
    Cancel,
    HomeClosed,
    // From `wx do` (request.rs).
    Plan { steps: Vec<AskStep>, effect: String },
    Approved,
    JobDone { answer: String, steps: Vec<AskStep> },
    JobFailed { why: String },
    // The done or failed time is up.
    Timeout,
}

/// What the host has to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    /// Tell wx-voice to let go.
    Release,
    /// Stop wx-voice; the audio goes with it.
    StopEngine,
    /// Close Home; the pill shows from now on.
    CloseHome,
    StartJob(String),
    /// Dictation: type the words into the window in front.
    Type(String),
    /// Run (true) or Cancel (false) on the plan waiting.
    Answer(bool),
    CloseIn(Duration),
    Quit,
}

/// The pill's state machine. The host feeds it inputs, draws its fields and
/// carries out the effects it returns.
#[derive(Clone, Debug)]
pub struct Voice {
    pub phase: Phase,
    /// The words so far, while listening.
    pub words: String,
    pub level: f32,
    /// The pill's text once the words are sent.
    pub status: String,
    pub steps: Vec<AskStep>,
    /// A plan waits for Run or Cancel.
    pub confirm: bool,
    pub effect: String,
    /// Home is showing the listening (started from the dock's mark).
    pub home: bool,
    /// Dictation (a key held over a window): the words are typed, not run.
    pub typing: bool,
}

impl Voice {
    pub fn new(home: bool) -> Self {
        Voice {
            phase: Phase::Listening,
            words: String::new(),
            level: 0.0,
            status: String::new(),
            steps: Vec::new(),
            confirm: false,
            effect: String::new(),
            home,
            typing: false,
        }
    }

    /// Dictation into the window in front (Part 2 item 3).
    pub fn for_typing() -> Self {
        Voice {
            typing: true,
            ..Voice::new(false)
        }
    }

    /// Whether wx-voice still has the utterance.
    fn hearing(&self) -> bool {
        matches!(self.phase, Phase::Listening | Phase::Thinking)
    }

    /// Hands over from Home to the pill, if Home is showing.
    fn leave_home(&mut self, out: &mut Vec<Effect>) {
        if self.home {
            self.home = false;
            out.push(Effect::CloseHome);
        }
    }

    fn quit(&mut self, out: &mut Vec<Effect>) {
        self.leave_home(out);
        self.phase = Phase::Closed;
        out.push(Effect::Quit);
    }

    fn fail(&mut self, why: &str, out: &mut Vec<Effect>) {
        self.leave_home(out);
        self.phase = Phase::Failed;
        self.confirm = false;
        self.status = clip_line(why, 90);
        out.push(Effect::CloseIn(FAILED_FOR));
    }

    pub fn on(&mut self, input: Input) -> Vec<Effect> {
        let mut out = Vec::new();
        if self.phase == Phase::Closed {
            return out;
        }
        match input {
            Input::Level(l) if self.phase == Phase::Listening => self.level = l.clamp(0.0, 1.0),
            Input::Words(w) if self.hearing() => self.words = w,
            Input::Heard(w) if self.typing && self.hearing() && !w.trim().is_empty() => {
                out.push(Effect::Type(w.trim().to_string()));
                self.quit(&mut out);
            }
            Input::Heard(w) if self.hearing() && !w.trim().is_empty() => self.words = w,
            Input::Send if self.phase == Phase::Listening => out.push(Effect::Release),
            Input::Released if self.phase == Phase::Listening => {
                self.phase = Phase::Thinking;
                self.level = 0.0;
                self.status = if self.typing {
                    "Writing it".into()
                } else {
                    "Working out what to do".into()
                };
                self.leave_home(&mut out);
            }
            Input::Intent(request) if self.hearing() && !self.typing => {
                self.leave_home(&mut out);
                self.phase = Phase::Doing;
                self.status = "Doing it".into();
                out.push(Effect::StartJob(request));
            }
            Input::EngineEnded { ok, why } if self.hearing() => {
                // It ended without a request: nothing heard closes at once.
                if self.words.trim().is_empty() {
                    self.quit(&mut out);
                } else if ok {
                    self.fail("Couldn't tell what to do", &mut out);
                } else {
                    let why = if why.trim().is_empty() {
                        "Voice stopped without saying why".to_string()
                    } else {
                        why
                    };
                    self.fail(&why, &mut out);
                }
            }
            Input::Plan { steps, effect } if self.phase == Phase::Doing => {
                self.steps = steps;
                self.effect = effect;
                self.confirm = true;
                self.status = "Waiting for you".into();
            }
            Input::Run | Input::Enter if self.confirm => {
                self.confirm = false;
                self.status = "Doing it".into();
                out.push(Effect::Answer(true));
            }
            Input::Cancel if self.confirm => {
                out.push(Effect::Answer(false));
                self.quit(&mut out);
            }
            Input::Esc => {
                if self.hearing() {
                    out.push(Effect::StopEngine);
                } else if self.confirm {
                    out.push(Effect::Answer(false));
                }
                // While a plan runs, Esc only closes the pill: wx do carries
                // on, as it does when the ask bar is closed.
                self.quit(&mut out);
            }
            Input::HomeClosed if self.home => {
                // Esc or a click outside Home while listening: cancel.
                self.home = false;
                if self.hearing() {
                    out.push(Effect::StopEngine);
                    self.quit(&mut out);
                }
            }
            Input::JobDone { answer, steps } if self.phase == Phase::Doing => {
                self.phase = Phase::Done;
                self.confirm = false;
                self.steps = steps;
                let answer = answer.trim();
                self.status =
                    if answer.is_empty() || answer.contains('\n') || answer.chars().count() > 90 {
                        "Done".into()
                    } else {
                        answer.into()
                    };
                out.push(Effect::CloseIn(DONE_FOR));
            }
            Input::JobFailed { why } if self.phase == Phase::Doing => self.fail(&why, &mut out),
            Input::Timeout if matches!(self.phase, Phase::Done | Phase::Failed) => {
                self.quit(&mut out)
            }
            _ => {}
        }
        out
    }
}

/// One line of at most `n` characters.
fn clip_line(s: &str, n: usize) -> String {
    let line = s
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim();
    if line.chars().count() <= n {
        line.to_string()
    } else {
        line.chars().take(n - 1).collect::<String>() + "…"
    }
}

/// A line from wx-voice's `--events`, as an input.
pub fn engine_event(line: &str) -> Option<Input> {
    let e: Value = serde_json::from_str(line).ok()?;
    let text = |k: &str| e[k].as_str().unwrap_or("").to_string();
    match e["event"].as_str()? {
        "level" => Some(Input::Level(e["level"].as_f64()? as f32)),
        "words" => Some(Input::Words(text("text"))),
        "released" => Some(Input::Released),
        "heard" => Some(Input::Heard(text("text"))),
        "intent" => Some(Input::Intent(text("request"))),
        _ => None,
    }
}

// ---- The process ----------------------------------------------------------

fn pid_file() -> PathBuf {
    crate::home::runtime_dir().join("voice.pid")
}

fn socket() -> PathBuf {
    crate::home::runtime_dir().join("voice.sock")
}

/// Lets go of a voice that's listening. False if none is.
fn send_to_running() -> bool {
    match UnixStream::connect(socket()) {
        Ok(mut s) => s.write_all(b"send\n").is_ok(),
        Err(_) => false,
    }
}

enum Msg {
    In(Input),
    /// wx-voice's last words on stderr, kept for a failure.
    Err(String),
    EngineExit(bool),
}

pub fn run(args: &[String]) -> crate::Result<()> {
    let (ours, engine_args) = match args.iter().position(|a| a == "--") {
        Some(i) => (&args[..i], &args[i + 1..]),
        None => (args, &[][..]),
    };
    let flag = |name: &str| {
        ours.iter()
            .position(|a| a == name)
            .and_then(|i| ours.get(i + 1))
            .cloned()
    };
    let has = |name: &str| ours.iter().any(|a| a == name);

    // A second press, or the key let go: send. A voice is already running.
    if has("--send") || send_to_running() {
        if has("--send") {
            send_to_running();
        }
        return Ok(());
    }

    std::fs::create_dir_all(crate::home::runtime_dir())?;
    let _ = std::fs::remove_file(socket());
    let listener = UnixListener::bind(socket())?;
    std::fs::write(pid_file(), std::process::id().to_string())?;
    let result = listen(
        listener,
        flag("--file"),
        has("--home"),
        has("--type"),
        flag("--mark-x"),
        engine_args,
    );
    let _ = std::fs::remove_file(socket());
    let _ = std::fs::remove_file(pid_file());
    result
}

fn listen(
    listener: UnixListener,
    file: Option<String>,
    home: bool,
    typing: bool,
    mark_x: Option<String>,
    engine_args: &[String],
) -> crate::Result<()> {
    // Dictation only from a key: Home's listening is always a request.
    let typing = typing && !home;
    let (tx, rx) = channel::<Msg>();

    // wx voice, reporting as it goes.
    let mut cmd = Command::new(request::wx_path());
    let mode = if typing { "dictation" } else { "intent" };
    cmd.args(["voice", "--mode", mode, "--events"]);
    if let Some(f) = &file {
        cmd.args(["--file", f]);
    }
    cmd.args(engine_args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut engine = cmd
        .spawn()
        .map_err(|e| format!("couldn't start wx voice: {e}"))?;
    let engine_in = engine.stdin.take();
    if let Some(err) = engine.stderr.take() {
        let tx = tx.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(err).lines().map_while(Result::ok) {
                if !line.trim().is_empty() {
                    let _ = tx.send(Msg::Err(line.trim_start_matches("wx voice: ").to_string()));
                }
            }
        });
    }
    let out = engine.stdout.take().ok_or("wx voice has no output")?;
    let engine_pid = engine.id();
    {
        let tx = tx.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if let Some(i) = engine_event(&line) {
                    let _ = tx.send(Msg::In(i));
                }
            }
            let ok = engine.wait().is_ok_and(|s| s.success());
            let _ = tx.send(Msg::EngineExit(ok));
        });
    }
    let engine = Engine {
        stdin: Rc::new(RefCell::new(engine_in)),
        pid: engine_pid,
    };

    // "send" from the socket (the key let go, a second press) or stdin (the dock).
    {
        let tx = tx.clone();
        std::thread::spawn(move || {
            for conn in listener.incoming().map_while(Result::ok) {
                for line in BufReader::new(conn).lines().map_while(Result::ok) {
                    if line.trim() == "send" {
                        let _ = tx.send(Msg::In(Input::Send));
                    }
                }
            }
        });
    }
    {
        let tx = tx.clone();
        // Stdin closing means nothing: from a key binding it's /dev/null.
        std::thread::spawn(move || {
            for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                if line.trim() == "send" {
                    let _ = tx.send(Msg::In(Input::Send));
                }
            }
        });
    }

    let voice = Rc::new(RefCell::new(if typing {
        Voice::for_typing()
    } else {
        Voice::new(home)
    }));
    let mut last_err = String::new();
    // Effects from before the pill exists, for it to carry out.
    let mut pending = Vec::new();

    // Held on the dock's mark: Home shows the listening until the words are
    // sent. The pill's surface isn't made until then.
    if home {
        let mut home_args = vec!["home".to_string(), "--listen".to_string()];
        if let Some(x) = mark_x {
            home_args.extend(["--mark-x".to_string(), x]);
        }
        let me = std::env::current_exe()?;
        let mut child: Child = Command::new(me)
            .args(&home_args)
            .stdin(Stdio::piped())
            .spawn()?;
        let mut feed = child.stdin.take();
        {
            let tx = tx.clone();
            std::thread::spawn(move || {
                let _ = child.wait();
                let _ = tx.send(Msg::In(Input::HomeClosed));
            });
        }
        while voice.borrow().home {
            let Ok(msg) = rx.recv() else { break };
            let input = match msg {
                Msg::In(i) => i,
                Msg::Err(e) => {
                    last_err = e;
                    continue;
                }
                Msg::EngineExit(ok) => Input::EngineEnded {
                    ok,
                    why: last_err.clone(),
                },
            };
            let line = match &input {
                Input::Level(l) => Some(json!({ "level": l })),
                Input::Words(w) | Input::Heard(w) => Some(json!({ "words": w })),
                _ => None,
            };
            if let (Some(line), Some(f)) = (line, feed.as_mut())
                && writeln!(f, "{line}").and_then(|()| f.flush()).is_err()
            {
                feed = None;
            }
            let effects = voice.borrow_mut().on(input);
            for e in effects {
                match e {
                    // Closing Home's stdin closes Home.
                    Effect::CloseHome => feed = None,
                    Effect::Release | Effect::StopEngine => engine.apply(&e),
                    other => pending.push(other),
                }
            }
            if voice.borrow().phase == Phase::Closed {
                return Ok(());
            }
        }
        drop(feed);
    }

    show(voice, rx, engine, last_err, pending)
}

/// The running wx-voice.
#[derive(Clone)]
struct Engine {
    stdin: Rc<RefCell<Option<ChildStdin>>>,
    pid: u32,
}

impl Engine {
    /// Release and StopEngine; other effects aren't the engine's.
    fn apply(&self, e: &Effect) {
        match e {
            Effect::Release => {
                if let Some(stdin) = self.stdin.borrow_mut().as_mut() {
                    let _ = writeln!(stdin, "send").and_then(|()| stdin.flush());
                }
            }
            Effect::StopEngine if self.stdin.borrow_mut().take().is_some() => {
                crate::spawn_args("kill", &[&self.pid.to_string()]);
            }
            _ => {}
        }
    }
}

/// What the job reports, queued for the pill's timer (the job calls back
/// while it holds its own state, so it mustn't be called into from here).
struct Pill(Rc<RefCell<VecDeque<Input>>>);

impl JobView for Pill {
    fn started(&self) {}
    fn plan(&self, steps: &[AskStep], effect: &str) {
        self.0.borrow_mut().push_back(Input::Plan {
            steps: steps.to_vec(),
            effect: effect.into(),
        });
    }
    fn approved(&self) {
        self.0.borrow_mut().push_back(Input::Approved);
    }
    fn done(&self, answer: &str, steps: &[AskStep], _took: &str, _looked: bool) {
        self.0.borrow_mut().push_back(Input::JobDone {
            answer: answer.into(),
            steps: steps.to_vec(),
        });
    }
    fn failed(&self, title: &str, detail: &str, _answer: &str) {
        let why = if detail.is_empty() {
            title.to_string()
        } else {
            detail.to_string()
        };
        self.0.borrow_mut().push_back(Input::JobFailed { why });
    }
}

fn show(
    voice: Rc<RefCell<Voice>>,
    rx: Receiver<Msg>,
    engine: Engine,
    last_err: String,
    pending: Vec<Effect>,
) -> crate::Result<()> {
    let window = crate::layer::install()?;
    let ui = VoiceWindow::new()?;
    wx_exact_icons!(ui.global::<Icons>());
    ui.set_dark(crate::dark());
    draw(&ui, &voice.borrow());
    let typing = voice.borrow().typing;

    let queue: Rc<RefCell<VecDeque<Input>>> = Rc::default();
    let job = Job::new(Pill(queue.clone()));
    let closer = Rc::new(Timer::default());
    let last_err = Rc::new(RefCell::new(last_err));

    let apply: Rc<dyn Fn(Vec<Effect>)> = {
        let (w, voice, job, engine, closer, queue) = (
            ui.as_weak(),
            voice.clone(),
            job.clone(),
            engine.clone(),
            closer.clone(),
            queue.clone(),
        );
        Rc::new(move |effects: Vec<Effect>| {
            for e in effects {
                match e {
                    Effect::StartJob(req) => job.start(&req),
                    Effect::Answer(allow) => job.answer(allow),
                    Effect::CloseIn(after) => {
                        let q = queue.clone();
                        closer.start(TimerMode::SingleShot, after, move || {
                            q.borrow_mut().push_back(Input::Timeout)
                        });
                    }
                    Effect::Type(text) => type_text(&text),
                    Effect::Quit => crate::layer::quit(),
                    Effect::CloseHome => {}
                    other => engine.apply(&other),
                }
            }
            if let Some(ui) = w.upgrade() {
                draw(&ui, &voice.borrow());
            }
        })
    };
    let handle: Rc<dyn Fn(Input)> = {
        let (voice, apply) = (voice.clone(), apply.clone());
        Rc::new(move |input: Input| {
            let effects = voice.borrow_mut().on(input);
            apply(effects);
        })
    };
    apply(pending);

    let h = handle.clone();
    ui.on_esc(move || h(Input::Esc));
    let h = handle.clone();
    ui.on_enter(move || h(Input::Enter));
    let h = handle.clone();
    ui.on_send(move || h(Input::Send));
    let h = handle.clone();
    ui.on_run(move || h(Input::Run));
    let h = handle.clone();
    ui.on_cancel(move || h(Input::Cancel));

    // wx-voice's events and the job's, in order.
    let pump = Timer::default();
    {
        let (h, queue, last_err) = (handle.clone(), queue.clone(), last_err.clone());
        pump.start(TimerMode::Repeated, Duration::from_millis(30), move || {
            while let Ok(msg) = rx.try_recv() {
                match msg {
                    Msg::In(i) => h(i),
                    Msg::Err(e) => *last_err.borrow_mut() = e,
                    Msg::EngineExit(ok) => {
                        let why = last_err.borrow().clone();
                        h(Input::EngineEnded { ok, why });
                    }
                }
            }
            loop {
                let next = queue.borrow_mut().pop_front();
                match next {
                    Some(i) => h(i),
                    None => break,
                }
            }
        });
    }

    ui.show()?;
    // Open on the next frame, so the pill fades in.
    let w = ui.as_weak();
    let opener = Timer::default();
    opener.start(
        TimerMode::SingleShot,
        Duration::from_millis(16),
        move || {
            if let Some(ui) = w.upgrade() {
                ui.set_open(true);
            }
        },
    );
    crate::layer::run(
        window,
        crate::layer::Placement {
            namespace: "wx-voice",
            layer: Layer::Overlay,
            // Bottom centre, above the dock (its exclusive zone keeps us clear).
            anchor: Anchor::BOTTOM,
            width: 680,
            height: 380,
            exclusive_zone: 0,
            // Dictation leaves the keyboard with the window it types into.
            keyboard: if typing {
                KeyboardInteractivity::None
            } else {
                KeyboardInteractivity::Exclusive
            },
            input_height: 0,
        },
    )?;
    // A wx-voice still running when we're gone fails its next write and
    // exits, and so does its recorder: the audio goes with them.
    Ok(())
}

/// Types dictated words into the focused window (wtype, the virtual
/// keyboard). A leading dash would read as an option, so it's dropped.
fn type_text(text: &str) {
    let text = text.trim_start_matches('-').trim();
    if !text.is_empty() {
        crate::spawn_args("wtype", &[text]);
    }
}

fn draw(ui: &VoiceWindow, v: &Voice) {
    ui.set_phase(match v.phase {
        Phase::Listening => VoicePhase::Listening,
        Phase::Thinking => VoicePhase::Thinking,
        Phase::Doing => VoicePhase::Doing,
        Phase::Done | Phase::Closed => VoicePhase::Done,
        Phase::Failed => VoicePhase::Failed,
    });
    // While listening the words are the pill's text; after, the status is
    // (review screens 08–10).
    let transcript: SharedString = if v.phase == Phase::Listening {
        v.words.as_str().into()
    } else {
        "".into()
    };
    ui.set_transcript(transcript);
    ui.set_status_text(v.status.as_str().into());
    ui.set_level(v.level);
    ui.set_steps(ModelRc::new(VecModel::from(v.steps.clone())));
    ui.set_confirm(v.confirm);
    ui.set_effect(v.effect.as_str().into());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(text: &str, status: i32) -> AskStep {
        AskStep {
            text: text.into(),
            status,
            flag: "".into(),
        }
    }

    #[test]
    fn dictation_types_the_words_and_never_runs_them() {
        let mut v = Voice::for_typing();
        listening_to(&mut v, "send the invoice");
        assert_eq!(v.on(Input::Send), [Effect::Release]);
        v.on(Input::Released);
        assert_eq!(v.status, "Writing it");
        assert_eq!(v.on(Input::Intent("send the invoice".into())), []);
        assert_eq!(
            v.on(Input::Heard(" Send the invoice. ".into())),
            [Effect::Type("Send the invoice.".into()), Effect::Quit]
        );
        assert_eq!(v.phase, Phase::Closed);
    }

    fn listening_to(v: &mut Voice, words: &str) {
        v.on(Input::Level(0.7));
        v.on(Input::Words(words.into()));
    }

    #[test]
    fn listening_shows_the_words_then_thinking_then_the_request_runs() {
        let mut v = Voice::new(false);
        listening_to(&mut v, "make a folder");
        assert_eq!(v.phase, Phase::Listening);
        assert_eq!(v.words, "make a folder");
        assert_eq!(v.level, 0.7);
        assert_eq!(v.on(Input::Send), [Effect::Release]);
        assert_eq!(
            v.phase,
            Phase::Listening,
            "listening until wx-voice says it let go"
        );
        assert!(v.on(Input::Released).is_empty());
        assert_eq!(v.phase, Phase::Thinking);
        assert_eq!(v.level, 0.0);
        v.on(Input::Heard("Make a folder called invoices.".into()));
        assert_eq!(v.words, "Make a folder called invoices.");
        let e = v.on(Input::Intent("Make a folder called invoices.".into()));
        assert_eq!(
            e,
            [Effect::StartJob("Make a folder called invoices.".into())]
        );
        assert_eq!(v.phase, Phase::Doing);
        // wx-voice exits 0 after the intent: nothing changes.
        assert!(
            v.on(Input::EngineEnded {
                ok: true,
                why: String::new()
            })
            .is_empty()
        );
        assert_eq!(v.phase, Phase::Doing);
    }

    #[test]
    fn a_plan_waits_for_run_then_done_closes_after_a_moment() {
        let mut v = Voice::new(false);
        v.on(Input::Released);
        v.on(Input::Intent("x".into()));
        v.on(Input::Plan {
            steps: vec![step("fs.mkdir invoices", 0)],
            effect: "Changes files on this device.".into(),
        });
        assert!(v.confirm);
        assert_eq!(v.status, "Waiting for you");
        assert_eq!(v.on(Input::Enter), [Effect::Answer(true)]);
        assert!(!v.confirm);
        assert!(v.on(Input::Run).is_empty(), "a second Run sends nothing");
        let e = v.on(Input::JobDone {
            answer: "Made it.".into(),
            steps: vec![step("fs.mkdir invoices", 2)],
        });
        assert_eq!(e, [Effect::CloseIn(DONE_FOR)]);
        assert_eq!(v.phase, Phase::Done);
        assert_eq!(v.status, "Made it.");
        assert_eq!(v.steps[0].status, 2);
        assert_eq!(v.on(Input::Timeout), [Effect::Quit]);
        assert_eq!(v.phase, Phase::Closed);
        assert!(v.on(Input::Esc).is_empty(), "closed is closed");
    }

    #[test]
    fn a_long_answer_shows_as_done() {
        let mut v = Voice::new(false);
        v.on(Input::Intent("x".into()));
        v.on(Input::JobDone {
            answer: "line one\nline two".into(),
            steps: vec![],
        });
        assert_eq!(v.status, "Done");
    }

    #[test]
    fn cancel_or_esc_on_a_plan_denies_it_and_closes() {
        for input in [Input::Cancel, Input::Esc] {
            let mut v = Voice::new(false);
            v.on(Input::Intent("x".into()));
            v.on(Input::Plan {
                steps: vec![step("mail.send", 0)],
                effect: String::new(),
            });
            assert_eq!(v.on(input), [Effect::Answer(false), Effect::Quit]);
            assert_eq!(v.phase, Phase::Closed);
        }
    }

    #[test]
    fn esc_while_listening_or_thinking_stops_the_engine() {
        let mut v = Voice::new(false);
        listening_to(&mut v, "delete");
        assert_eq!(v.on(Input::Esc), [Effect::StopEngine, Effect::Quit]);
        let mut v = Voice::new(false);
        v.on(Input::Released);
        assert_eq!(v.on(Input::Esc), [Effect::StopEngine, Effect::Quit]);
    }

    #[test]
    fn esc_while_a_plan_runs_only_closes() {
        let mut v = Voice::new(false);
        v.on(Input::Intent("x".into()));
        assert_eq!(v.on(Input::Esc), [Effect::Quit]);
    }

    #[test]
    fn nothing_heard_closes_at_once() {
        let mut v = Voice::new(false);
        v.on(Input::Released);
        let e = v.on(Input::EngineEnded {
            ok: false,
            why: "nothing was heard".into(),
        });
        assert_eq!(e, [Effect::Quit]);
    }

    #[test]
    fn an_engine_failure_shows_its_reason_then_closes() {
        let mut v = Voice::new(false);
        listening_to(&mut v, "open the");
        let e = v.on(Input::EngineEnded {
            ok: false,
            why: "couldn't start the recorder (arecord): not found\nmore".into(),
        });
        assert_eq!(e, [Effect::CloseIn(FAILED_FOR)]);
        assert_eq!(v.phase, Phase::Failed);
        assert_eq!(v.status, "couldn't start the recorder (arecord): not found");
        assert_eq!(v.on(Input::Timeout), [Effect::Quit]);
    }

    #[test]
    fn a_failed_request_shows_why() {
        let mut v = Voice::new(false);
        v.on(Input::Intent("x".into()));
        v.on(Input::JobFailed {
            why: "wx: the plan wasn't run".into(),
        });
        assert_eq!(v.phase, Phase::Failed);
        assert_eq!(v.status, "wx: the plan wasn't run");
    }

    #[test]
    fn from_home_the_pill_takes_over_when_the_words_are_sent() {
        let mut v = Voice::new(true);
        listening_to(&mut v, "open terminal");
        assert!(v.home);
        assert_eq!(v.on(Input::Released), [Effect::CloseHome]);
        assert!(!v.home);
        assert_eq!(v.phase, Phase::Thinking);
        assert!(
            v.on(Input::HomeClosed).is_empty(),
            "Home closing after the hand-off is expected"
        );
        assert_eq!(v.phase, Phase::Thinking);
    }

    #[test]
    fn closing_home_while_listening_cancels() {
        let mut v = Voice::new(true);
        listening_to(&mut v, "open");
        assert_eq!(v.on(Input::HomeClosed), [Effect::StopEngine, Effect::Quit]);
        assert_eq!(v.phase, Phase::Closed);
    }

    #[test]
    fn from_home_an_intent_without_a_release_event_still_hands_over() {
        let mut v = Voice::new(true);
        let e = v.on(Input::Intent("x".into()));
        assert_eq!(e, [Effect::CloseHome, Effect::StartJob("x".into())]);
    }

    #[test]
    fn nothing_heard_from_home_closes_home_too() {
        let mut v = Voice::new(true);
        assert_eq!(
            v.on(Input::EngineEnded {
                ok: false,
                why: String::new()
            }),
            [Effect::CloseHome, Effect::Quit]
        );
    }

    #[test]
    fn late_words_and_levels_are_ignored_once_doing() {
        let mut v = Voice::new(false);
        v.on(Input::Intent("x".into()));
        v.on(Input::Words("stray".into()));
        v.on(Input::Level(1.0));
        assert_eq!(v.words, "");
        assert_eq!(v.level, 0.0);
        assert!(v.on(Input::Send).is_empty());
        assert!(v.on(Input::Run).is_empty(), "no plan, nothing to run");
    }

    #[test]
    fn engine_events_parse() {
        assert_eq!(
            engine_event(r#"{"event":"level","level":0.25}"#),
            Some(Input::Level(0.25))
        );
        assert_eq!(
            engine_event(r#"{"event":"words","text":"hi there"}"#),
            Some(Input::Words("hi there".into()))
        );
        assert_eq!(
            engine_event(r#"{"event":"released"}"#),
            Some(Input::Released)
        );
        assert_eq!(
            engine_event(
                r#"{"event":"heard","mode":"intent","raw":"a","heard":"a","text":"A.","cleanup":"off"}"#
            ),
            Some(Input::Heard("A.".into()))
        );
        assert_eq!(
            engine_event(r#"{"event":"intent","request":"open terminal"}"#),
            Some(Input::Intent("open terminal".into()))
        );
        assert_eq!(engine_event("not json"), None);
        assert_eq!(engine_event(r#"{"event":"what"}"#), None);
    }
}
