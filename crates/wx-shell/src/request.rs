//! A request from the ask bar or the voice pill: `wx do --events "…"` and its
//! events (m2-orchestrator.md, "wx do --events"). The shell is the trusted
//! surface that approves: a plan that changes something waits for Run.
//!
//! When no tool fits, the orchestrator may offer a shell command (ADR-0025).
//! The shell shows it with its own risk label (`wx_cmd_risk`, never the
//! orchestrator's word) and runs it only when the user presses Run in
//! Terminal, in a Terminal window with the user's rights. A Risky one needs a
//! second press; the voice pill never runs one.

use std::{
    cell::RefCell,
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::{Command, Stdio},
    rc::Rc,
    sync::mpsc::channel,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use slint::{ModelRc, Timer, TimerMode, VecModel, Weak};

use wx_cmd_risk::{Risk, Verdict};

use crate::{AskOverlay, AskPhase, AskStep};

/// Where a request shows: the ask bar, or the voice pill.
pub trait JobView {
    /// `wx do` has started and is working out a plan.
    fn started(&self);
    /// A plan that changes something waits for Run or Cancel.
    fn plan(&self, steps: &[AskStep], effect: &str);
    /// Run was pressed; the plan is running.
    fn approved(&self);
    /// It finished, in `took` ("18 s"). `steps` are the plan's, all ticked.
    /// `looked`: a change was asked for, but the plan only read (R2.49).
    fn done(&self, answer: &str, steps: &[AskStep], took: &str, looked: bool);
    /// How long it has run so far ("12 s"), every so often while it runs.
    fn elapsed(&self, _took: &str) {}
    fn failed(&self, title: &str, detail: &str, answer: &str);
    /// Whether this view can show an offered command and run it. The voice
    /// pill can't: voice alone never runs one, so it points at the bar.
    fn shows_commands(&self) -> bool {
        false
    }
    /// No tool fits and a command is offered, with the shell's own `risk`.
    fn command(&self, _command: &str, _explanation: &str, _risk: &Verdict) {
        self.failed(
            "No tool can do that",
            "Open the ask bar to see a command you could run.",
            "",
        );
    }
    /// A Risky command was pressed once: it waits for the second press.
    fn command_armed(&self) {}
    /// The command was handed to a Terminal window.
    fn command_started(&self) {}
}

impl JobView for Weak<AskOverlay> {
    fn started(&self) {
        let Some(ui) = self.upgrade() else { return };
        ui.set_phase(AskPhase::Running);
        ui.set_answer("Working out what to do…".into());
        ui.set_steps(ModelRc::default());
        ui.set_result_title("".into());
        ui.set_result_detail("".into());
    }
    fn plan(&self, steps: &[AskStep], effect: &str) {
        let Some(ui) = self.upgrade() else { return };
        ui.set_phase(AskPhase::Confirm);
        ui.set_answer("Here's the plan:".into());
        ui.set_steps(ModelRc::new(VecModel::from(steps.to_vec())));
        ui.set_effect(effect.into());
    }
    fn approved(&self) {
        let Some(ui) = self.upgrade() else { return };
        ui.set_phase(AskPhase::Running);
        ui.set_answer("Running the plan…".into());
    }
    fn done(&self, answer: &str, steps: &[AskStep], took: &str, looked: bool) {
        let Some(ui) = self.upgrade() else { return };
        ui.set_steps(ModelRc::new(VecModel::from(steps.to_vec())));
        ui.set_phase(AskPhase::Done);
        ui.set_answer(if answer.is_empty() {
            "Done.".into()
        } else {
            answer.into()
        });
        ui.set_result_title(if looked {
            format!("Nothing changed, {took}").into()
        } else {
            format!("Done in {took}").into()
        });
        ui.set_result_detail("".into());
    }
    fn elapsed(&self, took: &str) {
        if let Some(ui) = self.upgrade() {
            ui.set_elapsed(took.into());
        }
    }
    fn failed(&self, title: &str, detail: &str, answer: &str) {
        let Some(ui) = self.upgrade() else { return };
        ui.set_answer(answer.into());
        ui.set_phase(AskPhase::Failed);
        ui.set_result_title(title.into());
        ui.set_result_detail(detail.into());
    }
    fn shows_commands(&self) -> bool {
        true
    }
    fn command(&self, command: &str, explanation: &str, risk: &Verdict) {
        let Some(ui) = self.upgrade() else { return };
        ui.set_phase(AskPhase::Command);
        ui.set_answer("None of the tools can do that. This command could:".into());
        ui.set_steps(ModelRc::default());
        ui.set_command(command.into());
        ui.set_explanation(explanation.into());
        ui.set_risk(risk.risk.label().into());
        ui.set_risk_level(match risk.risk {
            Risk::Safe => 0,
            Risk::Changes => 1,
            Risk::Risky => 2,
        });
        ui.set_risk_reason(sentence(&risk.reason).into());
        ui.set_armed(false);
        ui.set_result_title("".into());
        ui.set_result_detail("".into());
    }
    fn command_armed(&self) {
        if let Some(ui) = self.upgrade() {
            ui.set_armed(true);
        }
    }
    fn command_started(&self) {
        let Some(ui) = self.upgrade() else { return };
        ui.set_phase(AskPhase::Done);
        ui.set_answer("It's running in the Terminal window.".into());
        ui.set_result_title("Opened in the Terminal".into());
        ui.set_result_detail(ui.get_command());
    }
}

/// A reason as a sentence: capital first, full stop last.
fn sentence(reason: &str) -> String {
    let mut c = reason.chars();
    let mut s = match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect::<String>(),
        None => return String::new(),
    };
    if !s.ends_with('.') {
        s.push('.');
    }
    s
}

// ---- The request, on its own (m2-orchestrator.md, "A request outlives the bar")

/// A request's state as `wx-shell request-run` keeps it in `request.json`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Req {
    /// The runner's pid.
    pub pid: i32,
    pub request: String,
    /// "planning", "confirm", "running", "done", "failed", "stopped", or
    /// "command": no tool fit, and `command` is offered (ADR-0025).
    pub phase: String,
    pub answer: String,
    pub steps: Vec<AskStep>,
    pub effect: String,
    /// The plan waiting for Run, if any.
    pub plan: Option<u64>,
    pub error: String,
    /// ms since 1970.
    pub started: u64,
    pub ended: u64,
    /// The bar has shown how it ended.
    pub shown: bool,
    /// The command offered when no tool fits, as the orchestrator sent it
    /// (one line, checked here), and its explanation.
    pub command: String,
    pub explanation: String,
    /// A change was asked for and the plan only read (R2.49): the
    /// orchestrator's `looked` event.
    pub looked: bool,
}

impl Req {
    pub fn live_phase(&self) -> bool {
        matches!(self.phase.as_str(), "planning" | "confirm" | "running")
    }

    pub fn to_json(&self) -> Value {
        json!({
            "pid": self.pid, "request": self.request, "phase": self.phase,
            "answer": self.answer,
            "steps": self.steps.iter().map(|s| json!({
                "text": s.text.as_str(), "status": s.status, "flag": s.flag.as_str(),
            })).collect::<Vec<_>>(),
            "effect": self.effect, "plan": self.plan, "error": self.error,
            "started": self.started, "ended": self.ended, "shown": self.shown,
            "command": self.command, "explanation": self.explanation,
            "looked": self.looked,
        })
    }

    pub fn from_json(v: &Value) -> Option<Req> {
        let t = |k: &str| v[k].as_str().unwrap_or_default().to_string();
        Some(Req {
            pid: i32::try_from(v["pid"].as_i64()?).ok()?,
            request: t("request"),
            phase: v["phase"].as_str()?.to_string(),
            answer: t("answer"),
            steps: v["steps"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|s| AskStep {
                    text: s["text"].as_str().unwrap_or_default().into(),
                    status: s["status"].as_i64().unwrap_or(0) as i32,
                    flag: s["flag"].as_str().unwrap_or_default().into(),
                })
                .collect(),
            effect: t("effect"),
            plan: v["plan"].as_u64(),
            error: t("error"),
            started: v["started"].as_u64().unwrap_or(0),
            ended: v["ended"].as_u64().unwrap_or(0),
            shown: v["shown"].as_bool().unwrap_or(false),
            command: t("command"),
            explanation: t("explanation"),
            looked: v["looked"].as_bool().unwrap_or(false),
        })
    }

    /// The request as the dock lists agents: "Wixzel", working, waiting on
    /// you while a plan waits for Run, or done. A runner that died with the
    /// request unfinished is done.
    pub fn session(&self, alive: bool) -> crate::agents::Session {
        use crate::agents::State;
        let state = match self.phase.as_str() {
            "planning" | "running" if alive => State::Working,
            "confirm" if alive => State::Waiting,
            _ => State::Done,
        };
        crate::agents::Session {
            name: SESSION.into(),
            agent: "wixzel".into(),
            title: "Wixzel".into(),
            project: String::new(),
            task: self.request.clone(),
            state,
            started: self.started,
            last_output: self.ended.max(self.started),
            ended: if state == State::Done { self.ended } else { 0 },
        }
    }
}

/// The dock's name for the request's row.
pub const SESSION: &str = "wixzel-ask";

fn state_path() -> PathBuf {
    crate::home::runtime_dir().join("request.json")
}

fn ctl_path() -> PathBuf {
    crate::home::runtime_dir().join("request.ctl")
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn alive(pid: i32) -> bool {
    rustix::process::Pid::from_raw(pid)
        .is_some_and(|p| rustix::process::test_kill_process(p).is_ok())
}

/// The request in `request.json`, and whether its runner is still there.
pub fn current() -> Option<(Req, bool)> {
    let text = std::fs::read_to_string(state_path()).ok()?;
    let r = Req::from_json(&serde_json::from_str(&text).ok()?)?;
    let a = r.live_phase() && alive(r.pid);
    Some((r, a))
}

fn save(r: &Req) {
    let p = state_path();
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let tmp = p.with_extension("json.tmp");
    if std::fs::write(&tmp, r.to_json().to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, &p);
    }
}

/// Run, Cancel or Stop, for the runner (it reads `request.ctl`).
pub fn control(word: &str) {
    let p = ctl_path();
    let tmp = p.with_extension("tmp");
    if std::fs::write(&tmp, word).is_ok() {
        let _ = std::fs::rename(&tmp, &p);
    }
}

/// "18 s", "2 min 5 s", "12 min", "1 h 5 min".
pub fn took(ms: u64) -> String {
    let s = ms / 1000;
    match s {
        0..60 => format!("{s} s"),
        60..600 if !s.is_multiple_of(60) => format!("{} min {} s", s / 60, s % 60),
        60..3600 => format!("{} min", s / 60),
        _ => format!("{} h {} min", s / 3600, (s % 3600) / 60),
    }
}

enum Msg {
    Out(String),
    Err(String),
    Exit(bool),
}

/// `wx-shell request-run -- REQUEST`: runs `wx do --events` with no window
/// and keeps `request.json` up to date until it ends.
pub fn run(args: &[String]) -> crate::Result<()> {
    let request = args
        .iter()
        .skip_while(|a| *a == "--")
        .cloned()
        .collect::<Vec<_>>()
        .join(" ");
    let request = request.trim().to_string();
    if request.is_empty() {
        return Err("usage: wx-shell request-run -- REQUEST".into());
    }
    let _ = std::fs::remove_file(ctl_path());
    let mut r = Req {
        pid: std::process::id() as i32,
        request: request.clone(),
        phase: "planning".into(),
        started: now_ms(),
        ..Req::default()
    };
    save(&r);
    use std::os::unix::process::CommandExt;
    let spawned = Command::new(wx_path())
        .args(["do", "--events", "--", &request])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // Its own group, so Stop ends it and everything it started.
        .process_group(0)
        .spawn();
    let mut child = match spawned {
        Ok(c) => c,
        Err(e) => {
            r.phase = "failed".into();
            r.error = format!("Couldn't start wx do ({e})");
            r.ended = now_ms();
            save(&r);
            return Ok(());
        }
    };
    let group = rustix::process::Pid::from_raw(child.id() as i32);
    let mut stdin = child.stdin.take();
    let (tx, rx) = channel();
    if let Some(err) = child.stderr.take() {
        let tx = tx.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(err).lines().map_while(Result::ok) {
                let _ = tx.send(Msg::Err(line));
            }
        });
    }
    if let Some(out) = child.stdout.take() {
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                let _ = tx.send(Msg::Out(line));
            }
            let ok = child.wait().is_ok_and(|s| s.success());
            let _ = tx.send(Msg::Exit(ok));
        });
    }
    let (mut text, mut last_err, mut stopped) = (Vec::<String>::new(), String::new(), false);
    let mut bad_command = false;
    loop {
        let mut changed = false;
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(Msg::Out(line)) => match serde_json::from_str::<Value>(&line) {
                Ok(e) if e["event"] == "plan" => {
                    r.plan = e["id"].as_u64();
                    r.steps = plan_steps(&e);
                    r.effect = effect_line(e["effect_class"].as_str().unwrap_or("")).into();
                    r.phase = "confirm".into();
                    changed = true;
                }
                Ok(e) if e["event"] == "command" => match offered_command(&e) {
                    Some((c, x)) => (r.command, r.explanation) = (c, x),
                    None => bad_command = true,
                },
                Ok(e) if e["event"] == "looked" => r.looked = true,
                Ok(e) if e.get("event").is_some() => {}
                _ => text.push(line),
            },
            Ok(Msg::Err(line)) => {
                if !line.trim().is_empty() {
                    last_err = line;
                }
            }
            Ok(Msg::Exit(ok)) => {
                // A command counts only when no plan was shown or run.
                let command = !stopped && !r.command.is_empty() && r.steps.is_empty();
                if !command {
                    r.command.clear();
                    r.explanation.clear();
                }
                r.phase = if stopped {
                    "stopped"
                } else if command {
                    "command"
                } else if ok && !bad_command {
                    "done"
                } else {
                    "failed"
                }
                .into();
                if bad_command && !command && last_err.is_empty() {
                    last_err = "The command offered wasn't one line of plain text".into();
                }
                r.answer = text.join("\n").trim().to_string();
                if r.phase == "done" {
                    for s in &mut r.steps {
                        s.status = 2;
                    }
                }
                r.error = if stopped {
                    "Stopped".into()
                } else if command {
                    String::new()
                } else if last_err.is_empty() {
                    "wx do stopped without saying why".into()
                } else {
                    last_err
                };
                r.plan = None;
                r.ended = now_ms();
                save(&r);
                return Ok(());
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                // The reader thread is gone without an exit: treat as failed.
                r.phase = "failed".into();
                r.error = "wx do stopped without saying why".into();
                r.ended = now_ms();
                save(&r);
                return Ok(());
            }
        }
        if let Ok(word) = std::fs::read_to_string(ctl_path()) {
            let _ = std::fs::remove_file(ctl_path());
            match word.trim() {
                w @ ("allow" | "deny") => {
                    if let (Some(id), Some(pipe)) = (r.plan.take(), stdin.as_mut()) {
                        let _ = writeln!(pipe, "{w} {id}");
                        let _ = pipe.flush();
                        if w == "allow" {
                            r.phase = "running".into();
                        } else {
                            // Denied: wx do ends by itself.
                            stdin = None;
                        }
                        changed = true;
                    }
                }
                "stop" => {
                    stopped = true;
                    stdin = None;
                    if let Some(g) = group {
                        let _ =
                            rustix::process::kill_process_group(g, rustix::process::Signal::TERM);
                    }
                }
                _ => {}
            }
        }
        if changed {
            save(&r);
        }
    }
}

// ---- The bar's side: shows the request in request.json ------------------------

/// A command shown in the bar, waiting for Run in Terminal.
struct Offered {
    command: String,
    risk: Risk,
    /// When a Risky one was first pressed.
    armed: Option<Instant>,
}

/// How soon a Risky command's second press counts: a held key or a
/// double-click isn't a second, separate yes.
const SECOND_PRESS: Duration = Duration::from_millis(400);

#[derive(Default)]
struct Seen {
    phase: String,
    plan: Option<u64>,
    /// When it was asked for, for a runner that never wrote its state.
    asked: u64,
}

/// One request at a time, shown in a [`JobView`]. It runs in its own
/// process, so the view can close and come back.
#[derive(Clone)]
pub struct Job {
    view: Rc<dyn JobView>,
    seen: Rc<RefCell<Seen>>,
    timer: Rc<Timer>,
    offered: Rc<RefCell<Option<Offered>>>,
}

impl Job {
    pub fn new(view: impl JobView + 'static) -> Self {
        Job {
            view: Rc::new(view),
            seen: Rc::default(),
            timer: Rc::new(Timer::default()),
            offered: Rc::default(),
        }
    }

    /// Starts `request`, or, while one runs, shows that one.
    pub fn start(&self, request: &str) {
        *self.offered.borrow_mut() = None;
        if current().is_some_and(|(_, a)| a) {
            self.attach();
            return;
        }
        let _ = std::fs::remove_file(state_path());
        let me = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("wx-shell"));
        use std::os::unix::process::CommandExt;
        let spawned = Command::new(me)
            .args(["request-run", "--", request.trim()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            // Not ended with the bar.
            .process_group(0)
            .spawn();
        if let Err(e) = spawned {
            self.view
                .failed("Couldn't start the request", &e.to_string(), "");
            return;
        }
        *self.seen.borrow_mut() = Seen {
            asked: now_ms(),
            ..Seen::default()
        };
        self.view.started();
        self.watch();
    }

    /// Shows the request in `request.json`, if it's running or its end
    /// hasn't been shown yet. Its text, for the field; None if nothing.
    pub fn attach(&self) -> Option<String> {
        let (r, a) = current()?;
        if !a && r.shown {
            return None;
        }
        *self.seen.borrow_mut() = Seen::default();
        self.show(&r, a);
        if a {
            self.watch();
        }
        Some(r.request)
    }

    fn watch(&self) {
        let me = self.clone();
        self.timer
            .start(TimerMode::Repeated, Duration::from_millis(100), move || {
                me.poll()
            });
    }

    fn poll(&self) {
        match current() {
            Some((r, a)) => {
                if !self.show(&r, a) {
                    self.timer.stop();
                }
            }
            None => {
                let asked = self.seen.borrow().asked;
                if asked > 0 && now_ms().saturating_sub(asked) > 5000 {
                    self.timer.stop();
                    self.view
                        .failed("That didn't work", "The request didn't start", "");
                }
            }
        }
    }

    /// Shows what changed; false once it has ended.
    fn show(&self, r: &Req, alive: bool) -> bool {
        let phase = if r.live_phase() && !alive {
            "failed"
        } else {
            r.phase.as_str()
        };
        let first = {
            let mut s = self.seen.borrow_mut();
            let first = s.phase.is_empty();
            let new = s.phase != phase || s.plan != r.plan;
            s.phase = phase.to_string();
            s.plan = r.plan;
            s.asked = 0;
            if !new {
                self.view.elapsed(&took(now_ms().saturating_sub(r.started)));
                return r.live_phase() && alive;
            }
            first
        };
        match phase {
            "planning" => self.view.started(),
            "confirm" => self.view.plan(&r.steps, &r.effect),
            "running" => {
                if first {
                    self.view.started();
                }
                self.view.approved();
            }
            "done" => {
                self.view.done(
                    &r.answer,
                    &r.steps,
                    &took(r.ended.saturating_sub(r.started)),
                    r.looked,
                );
                self.mark_shown(r);
                return false;
            }
            "stopped" => {
                self.view.failed("Stopped", "", &r.answer);
                self.mark_shown(r);
                return false;
            }
            "command" => {
                // The label is made here, from the command itself.
                let risk = wx_cmd_risk::check(&r.command);
                if self.view.shows_commands() {
                    *self.offered.borrow_mut() = Some(Offered {
                        command: r.command.clone(),
                        risk: risk.risk,
                        armed: None,
                    });
                    self.view.command(&r.command, &r.explanation, &risk);
                    self.mark_shown(r);
                } else {
                    // Left for the bar to show; voice can't run it.
                    self.view.command(&r.command, &r.explanation, &risk);
                }
                return false;
            }
            _ => {
                let why = if r.error.is_empty() {
                    "It stopped without saying why"
                } else {
                    r.error.as_str()
                };
                self.view.failed("That didn't work", why, &r.answer);
                self.mark_shown(r);
                return false;
            }
        }
        self.view.elapsed(&took(now_ms().saturating_sub(r.started)));
        true
    }

    fn mark_shown(&self, r: &Req) {
        let mut r = r.clone();
        r.shown = true;
        save(&r);
    }

    /// Run (true) or Cancel (false) on the plan waiting.
    pub fn answer(&self, allow: bool) {
        control(if allow { "allow" } else { "deny" });
        if allow {
            self.view.approved();
        }
    }

    /// Stops the running request.
    pub fn stop(&self) {
        control("stop");
    }

    /// Run in Terminal, pressed on the command shown. A Risky command only
    /// arms on the first press and runs on a second one, at least
    /// [`SECOND_PRESS`] later. Only the bar calls this, on a click or Return.
    pub fn run_command(&self) {
        let mut offered = self.offered.borrow_mut();
        let Some(o) = offered.as_mut() else { return };
        if o.risk == Risk::Risky {
            match o.armed {
                None => {
                    o.armed = Some(Instant::now());
                    drop(offered);
                    self.view.command_armed();
                    return;
                }
                Some(t) if t.elapsed() < SECOND_PRESS => return,
                Some(_) => {}
            }
        }
        let command = std::mem::take(&mut o.command);
        *offered = None;
        drop(offered);
        match open_in_terminal(&command) {
            Ok(()) => self.view.command_started(),
            Err(e) => self.view.failed("Couldn't open the Terminal", &e, ""),
        }
    }
}

/// The command in a `command` event, if it's one line of plain text no
/// longer than the orchestrator's own limit, and its explanation, clipped.
/// The orchestrator is untrusted, so this is checked again here.
fn offered_command(e: &Value) -> Option<(String, String)> {
    let c = e["command"].as_str()?.trim();
    if c.is_empty() || c.chars().count() > 1000 || c.chars().any(char::is_control) {
        return None;
    }
    let x = clip(e["explanation"].as_str().unwrap_or("").trim(), 200);
    Some((c.to_string(), x))
}

/// What a Terminal window runs for an offered command: it shows the
/// command, runs it with `sh -c` exactly as the risk check read it, says how
/// it ended, and leaves a shell open. The command comes in `WX_COMMAND`,
/// never in this script, so nothing in it is read twice.
const TERMINAL_SCRIPT: &str = "printf '\\033[1m$ %s\\033[0m\\n\\n' \"$WX_COMMAND\"; \
     sh -c \"$WX_COMMAND\"; s=$?; \
     printf '\\n\\033[2m(it finished with status %s)\\033[0m\\n' \"$s\"; \
     unset WX_COMMAND; exec \"${SHELL:-/bin/sh}\"";

/// foot's arguments for an offered command, from `home`.
fn terminal_args(home: &str) -> Vec<String> {
    [
        "--working-directory",
        home,
        "--",
        "sh",
        "-c",
        TERMINAL_SCRIPT,
    ]
    .map(String::from)
    .to_vec()
}

/// Runs `command` in a new Terminal window (foot) with the user's own
/// rights, from their home folder.
fn open_in_terminal(command: &str) -> Result<(), String> {
    use std::os::unix::process::CommandExt;
    let home = std::env::var("HOME").unwrap_or_else(|_| "/".into());
    let mut child = Command::new("foot")
        .args(terminal_args(&home))
        .env("WX_COMMAND", command)
        .current_dir(&home)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|e| e.to_string())?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Something dropped on Ask (ADR-0018), attached to the request.
#[derive(Clone, Debug, PartialEq)]
pub enum Attached {
    File(PathBuf),
    Text(String),
}

impl Attached {
    /// What its chip says: the file's name, or the text's first words.
    pub fn chip(&self) -> String {
        match self {
            Attached::File(p) => p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| p.display().to_string()),
            Attached::Text(t) => {
                let words: Vec<&str> = t.split_whitespace().take(4).collect();
                format!("\u{201c}{}\u{201d}", clip(&words.join(" "), 24))
            }
        }
    }
}

/// The request with what was dropped on Ask written after it: the files'
/// paths and the text, as part of what's asked. It grants nothing: a plan
/// that reads or changes one of the files asks for it like any other step,
/// through capd (architecture §4.15), and waits for Run.
pub fn with_attached(request: &str, attached: &[Attached]) -> String {
    let mut out = request.trim().to_string();
    let files: Vec<String> = attached
        .iter()
        .filter_map(|a| match a {
            Attached::File(p) => Some(format!("- {}", p.display())),
            Attached::Text(_) => None,
        })
        .collect();
    if !files.is_empty() {
        out.push_str("\n\nAttached files:\n");
        out.push_str(&files.join("\n"));
    }
    for a in attached {
        if let Attached::Text(t) = a {
            out.push_str("\n\nAttached text:\n");
            out.push_str(t.trim());
        }
    }
    out
}

/// What dropped `payload` attaches: each file, or the text; our own items
/// (pins, tiles) attach nothing.
pub fn attachments(payload: wx_platform::data::Payload) -> Vec<Attached> {
    use wx_platform::data::Payload;
    match payload {
        Payload::Files { paths, .. } => paths.into_iter().map(Attached::File).collect(),
        Payload::Text(t) if !t.trim().is_empty() => vec![Attached::Text(t)],
        _ => Vec::new(),
    }
}

/// `$WX` if set (tests point it at a stand-in), else `wx` next to this
/// binary, else the installed one.
pub(crate) fn wx_path() -> PathBuf {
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

/// The change a plan makes, in plain words (architecture §4: effect classes).
fn effect_line(class: &str) -> &'static str {
    match class {
        "read" => "Only looks; changes nothing.",
        "local_write" => "Changes files on this device.",
        "external" => "Sends something off this device.",
        "consequential" => "Once it's done, it can't be taken back.",
        "hardware_actuation" => "Controls a connected device.",
        "kernel" | "firmware" => "Changes the system itself.",
        _ => "Makes a change.",
    }
}

/// Each step as one line of text: the capability and the values it gets.
/// Values are shown as text, never interpreted.
fn plan_steps(e: &Value) -> Vec<AskStep> {
    let flags = e["flags"].as_array().cloned().unwrap_or_default();
    let steps = e["steps"].as_array().cloned().unwrap_or_default();
    steps
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let values: Vec<String> = match &s["input"] {
                Value::Object(m) => m.values().map(short).collect(),
                Value::Null => Vec::new(),
                v => vec![short(v)],
            };
            let flag = flags
                .iter()
                .find(|f| f["step"].as_u64() == Some(i as u64))
                .map(|f| {
                    let why = f["why"].as_str().unwrap_or("").trim();
                    if why.is_empty() {
                        "From outside content".to_string()
                    } else {
                        clip(why, 40)
                    }
                })
                .unwrap_or_default();
            let mut text = format!(
                "{} {}",
                s["capability"].as_str().unwrap_or("?"),
                values.join(" · ")
            )
            .trim()
            .to_string();
            // capd's own words for a repeated step: that it repeats, and over what.
            if let Some(r) = s["repeats"].as_str() {
                text = format!("{text} · {}", clip(r, 120));
            }
            AskStep {
                text: text.into(),
                status: 0,
                flag: flag.into(),
            }
        })
        .collect()
}

fn short(v: &Value) -> String {
    match v {
        Value::String(s) => clip(s, 60),
        other => clip(&other.to_string(), 60),
    }
}

fn clip(s: &str, n: usize) -> String {
    let clean: String = s
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if clean.chars().count() <= n {
        clean
    } else {
        clean.chars().take(n - 1).collect::<String>() + "…"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn steps_read_as_text_with_flags_on_the_right_step() {
        let e = json!({
            "steps": [
                { "capability": "fs.mkdir", "input": { "path": "~/Documents/invoices" } },
                { "capability": "mail.send", "input": { "to": "sam@x.co", "body": "total\n£4,280" } },
            ],
            "flags": [{ "step": 1, "sink": "to", "value": "sam@x.co", "why": "from an email you got" }],
        });
        let s = plan_steps(&e);
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].text.as_str(), "fs.mkdir ~/Documents/invoices");
        assert_eq!(s[0].flag.as_str(), "");
        assert!(s[1].text.contains("sam@x.co"));
        assert!(
            !s[1].text.contains('\n'),
            "control characters are shown as spaces"
        );
        assert_eq!(s[1].flag.as_str(), "from an email you got");
    }

    #[test]
    fn a_repeated_step_says_it_repeats_and_over_what() {
        let e = json!({ "steps": [
            { "capability": "fs.rename", "input": { "location": "desktop" },
              "repeats": "Repeats for each item in step 1's /entries (at most 50 times)" },
        ] });
        let s = plan_steps(&e);
        assert_eq!(
            s[0].text.as_str(),
            "fs.rename desktop · Repeats for each item in step 1's /entries (at most 50 times)"
        );
    }

    #[test]
    fn every_effect_class_has_plain_words() {
        for c in [
            "read",
            "local_write",
            "external",
            "consequential",
            "hardware_actuation",
            "kernel",
            "firmware",
        ] {
            assert_ne!(effect_line(c), "Makes a change.", "{c}");
        }
    }

    #[test]
    fn a_request_keeps_its_state_and_shows_in_the_dock() {
        use crate::agents::State;
        let r = Req {
            pid: 42,
            request: "create a sample folder on the desktop".into(),
            phase: "confirm".into(),
            steps: vec![AskStep {
                text: "fs.create_directory desktop sample".into(),
                status: 0,
                flag: "".into(),
            }],
            effect: "Changes files on this device.".into(),
            plan: Some(3),
            started: 1_000,
            ..Req::default()
        };
        let back = Req::from_json(&r.to_json()).unwrap();
        assert_eq!(back, r);
        // Waiting for Run is waiting on you; planning and running are work.
        assert_eq!(r.session(true).state, State::Waiting);
        let planning = Req {
            phase: "planning".into(),
            ..r.clone()
        };
        let s = planning.session(true);
        assert_eq!(
            (s.state, s.title.as_str(), s.name.as_str()),
            (State::Working, "Wixzel", SESSION)
        );
        assert_eq!(s.task, "create a sample folder on the desktop");
        // A runner that's gone left it unfinished: done, not working forever.
        assert_eq!(planning.session(false).state, State::Done);
        let done = Req {
            phase: "done".into(),
            ended: 19_000,
            ..r
        };
        let s = done.session(true);
        assert_eq!((s.state, s.started, s.ended), (State::Done, 1_000, 19_000));
        assert!(!done.live_phase());
        // No pid, no state.
        assert!(Req::from_json(&json!({ "phase": "done" })).is_none());
    }

    #[test]
    fn times_read_plainly() {
        assert_eq!(took(400), "0 s");
        assert_eq!(took(18_000), "18 s");
        assert_eq!(took(125_000), "2 min 5 s");
        assert_eq!(took(120_000), "2 min");
        assert_eq!(took(12 * 60_000 + 5_000), "12 min");
        assert_eq!(took(65 * 60_000), "1 h 5 min");
    }

    #[test]
    fn dropped_files_and_text_go_into_the_request() {
        use wx_platform::data::Payload;
        let mut a = attachments(Payload::Files {
            paths: vec![
                PathBuf::from("/home/a/march.pdf"),
                PathBuf::from("/home/a/b c.txt"),
            ],
            cut: true,
        });
        a.extend(attachments(Payload::Text(
            "  the quick brown fox jumps over  ".into(),
        )));
        assert!(attachments(Payload::Text("   ".into())).is_empty());
        assert!(attachments(Payload::Items("pin:foot.desktop".into())).is_empty());
        assert_eq!(a[0].chip(), "march.pdf");
        assert_eq!(a[2].chip(), "\u{201c}the quick brown fox\u{201d}");
        assert_eq!(
            with_attached(" Summarise these ", &a),
            "Summarise these\n\nAttached files:\n- /home/a/march.pdf\n- /home/a/b c.txt\n\nAttached text:\nthe quick brown fox jumps over"
        );
        assert_eq!(with_attached("hi", &[]), "hi");
    }

    #[test]
    fn an_offered_command_is_one_plain_line() {
        let e = json!({ "event": "command", "command": " du -sh ~ ", "explanation": "How big home is." });
        assert_eq!(
            offered_command(&e),
            Some(("du -sh ~".into(), "How big home is.".into()))
        );
        for bad in [
            json!({ "event": "command", "command": "ls\nrm -rf ~" }),
            json!({ "event": "command", "command": "" }),
            json!({ "event": "command", "command": ["ls"] }),
            json!({ "event": "command", "command": "a".repeat(1001) }),
        ] {
            assert_eq!(offered_command(&bad), None, "{bad}");
        }
        let r = Req {
            pid: 1,
            phase: "command".into(),
            command: "du -sh ~".into(),
            explanation: "How big home is.".into(),
            looked: true,
            ..Req::default()
        };
        assert_eq!(Req::from_json(&r.to_json()).unwrap(), r);
        assert!(!r.live_phase());
    }

    /// The command never goes into the Terminal's arguments: it's passed in
    /// the environment and run by `sh -c` as the risk check read it.
    #[test]
    fn the_terminal_runs_the_command_from_the_environment() {
        let a = terminal_args("/home/a");
        assert_eq!(
            &a[..5],
            ["--working-directory", "/home/a", "--", "sh", "-c"]
        );
        assert!(a[5].contains(r#"sh -c "$WX_COMMAND""#), "{}", a[5]);
        assert!(a[5].contains("unset WX_COMMAND"));
        assert_eq!(sentence("it deletes for good"), "It deletes for good.");
    }

    /// A view that writes down what it was told.
    struct Told(Rc<RefCell<Vec<String>>>, bool);

    impl JobView for Told {
        fn started(&self) {}
        fn plan(&self, _: &[AskStep], _: &str) {}
        fn approved(&self) {}
        fn done(&self, _: &str, _: &[AskStep], _: &str, _: bool) {}
        fn failed(&self, title: &str, _: &str, _: &str) {
            self.0.borrow_mut().push(format!("failed: {title}"));
        }
        fn shows_commands(&self) -> bool {
            self.1
        }
        fn command_armed(&self) {
            self.0.borrow_mut().push("armed".into());
        }
        fn command_started(&self) {
            self.0.borrow_mut().push("started".into());
        }
    }

    fn offer(job: &Job, risk: Risk) {
        *job.offered.borrow_mut() = Some(Offered {
            command: "true".into(),
            risk,
            armed: None,
        });
    }

    /// Risky runs only on a second press, and not one that comes at once
    /// (a held key, a double-click). Safe runs on the first.
    #[test]
    fn a_risky_command_runs_only_on_a_second_separate_press() {
        let told = Rc::new(RefCell::new(Vec::new()));
        let job = Job::new(Told(told.clone(), true));
        offer(&job, Risk::Risky);
        job.run_command();
        assert_eq!(*told.borrow(), ["armed"]);
        job.run_command();
        assert_eq!(*told.borrow(), ["armed"], "too soon to count");
        assert!(job.offered.borrow().is_some());
        std::thread::sleep(SECOND_PRESS + Duration::from_millis(50));
        job.run_command();
        // Handed to foot, or foot isn't here: either way it was tried once.
        assert_eq!(told.borrow().len(), 2, "{:?}", told.borrow());
        assert!(job.offered.borrow().is_none());
        job.run_command();
        assert_eq!(told.borrow().len(), 2, "nothing is left to run");

        let told = Rc::new(RefCell::new(Vec::new()));
        let job = Job::new(Told(told.clone(), true));
        offer(&job, Risk::Safe);
        job.run_command();
        assert_eq!(told.borrow().len(), 1);
        assert_ne!(told.borrow()[0], "armed");
    }

    /// The voice pill can't run a command: it says to open the bar.
    #[test]
    fn voice_never_offers_to_run_a_command() {
        let told = Rc::new(RefCell::new(Vec::new()));
        let pill = Told(told.clone(), false);
        assert!(!pill.shows_commands());
        pill.command("ls", "", &wx_cmd_risk::check("ls"));
        assert_eq!(*told.borrow(), ["failed: No tool can do that"]);
    }

    #[test]
    fn long_values_are_clipped() {
        assert_eq!(clip(&"a".repeat(100), 10).chars().count(), 10);
        assert_eq!(clip("short", 10), "short");
    }
}
