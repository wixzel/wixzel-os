//! A request from the ask bar or the voice pill: `wx do --events "…"` and its
//! events (m2-orchestrator.md, "wx do --events"). The shell is the trusted
//! surface that approves: a plan that changes something waits for Run.

use std::{
    cell::RefCell,
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::{ChildStdin, Command, Stdio},
    rc::Rc,
    sync::mpsc::{Receiver, channel},
    time::Duration,
};

use serde_json::Value;
use slint::{ModelRc, Timer, TimerMode, VecModel, Weak};

use crate::{AskOverlay, AskPhase, AskStep};

/// Where a request shows: the ask bar, or the voice pill.
pub trait JobView {
    /// `wx do` has started and is working out a plan.
    fn started(&self);
    /// A plan that changes something waits for Run or Cancel.
    fn plan(&self, steps: &[AskStep], effect: &str);
    /// Run was pressed; the plan is running.
    fn approved(&self);
    /// It finished. `steps` are the plan's, all ticked.
    fn done(&self, answer: &str, steps: &[AskStep]);
    fn failed(&self, title: &str, detail: &str, answer: &str);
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
    fn done(&self, answer: &str, steps: &[AskStep]) {
        let Some(ui) = self.upgrade() else { return };
        ui.set_steps(ModelRc::new(VecModel::from(steps.to_vec())));
        ui.set_phase(AskPhase::Done);
        ui.set_answer(if answer.is_empty() {
            "Done.".into()
        } else {
            answer.into()
        });
        ui.set_result_title("Done".into());
        ui.set_result_detail("".into());
    }
    fn failed(&self, title: &str, detail: &str, answer: &str) {
        let Some(ui) = self.upgrade() else { return };
        ui.set_answer(answer.into());
        ui.set_phase(AskPhase::Failed);
        ui.set_result_title(title.into());
        ui.set_result_detail(detail.into());
    }
}

enum Msg {
    Out(String),
    Err(String),
    Exit(bool),
}

#[derive(Default)]
struct State {
    stdin: Option<ChildStdin>,
    plan: Option<u64>,
    running: bool,
    text: Vec<String>,
    last_err: String,
    steps: Vec<AskStep>,
}

/// One request at a time; Enter while it runs does nothing.
#[derive(Clone)]
pub struct Job {
    view: Rc<dyn JobView>,
    state: Rc<RefCell<State>>,
    timer: Rc<Timer>,
}

impl Job {
    pub fn new(view: impl JobView + 'static) -> Self {
        Job {
            view: Rc::new(view),
            state: Rc::default(),
            timer: Rc::new(Timer::default()),
        }
    }

    pub fn start(&self, request: &str) {
        if self.state.borrow().running {
            return;
        }
        let spawned = Command::new(wx_path())
            .args(["do", "--events", "--", request.trim()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        let mut child = match spawned {
            Ok(c) => c,
            Err(e) => {
                self.view.failed("Couldn't start wx do", &e.to_string(), "");
                return;
            }
        };
        let stdin = child.stdin.take();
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
        *self.state.borrow_mut() = State {
            stdin,
            running: true,
            ..State::default()
        };
        self.view.started();

        let me = self.clone();
        let rx = Rc::new(rx);
        self.timer
            .start(TimerMode::Repeated, Duration::from_millis(50), move || {
                me.drain(&rx)
            });
    }

    /// Run (true) or Cancel (false) on the plan waiting in the bar.
    pub fn answer(&self, allow: bool) {
        {
            let mut st = self.state.borrow_mut();
            let (Some(id), Some(stdin)) = (st.plan.take(), st.stdin.as_mut()) else {
                return;
            };
            let word = if allow { "allow" } else { "deny" };
            let _ = writeln!(stdin, "{word} {id}");
            let _ = stdin.flush();
        }
        if allow {
            self.view.approved();
        }
    }

    fn drain(&self, rx: &Receiver<Msg>) {
        while let Ok(msg) = rx.try_recv() {
            match msg {
                Msg::Out(line) => match serde_json::from_str::<Value>(&line) {
                    Ok(e) if e.get("event").is_some() => self.event(&e),
                    _ => self.state.borrow_mut().text.push(line),
                },
                Msg::Err(line) => {
                    if !line.trim().is_empty() {
                        self.state.borrow_mut().last_err = line;
                    }
                }
                Msg::Exit(ok) => {
                    self.timer.stop();
                    self.finish(ok);
                }
            }
        }
    }

    fn event(&self, e: &Value) {
        if e["event"] != "plan" {
            return;
        }
        let steps = plan_steps(e);
        {
            let mut st = self.state.borrow_mut();
            st.plan = e["id"].as_u64();
            st.steps = steps.clone();
        }
        self.view.plan(
            &steps,
            effect_line(e["effect_class"].as_str().unwrap_or("")),
        );
    }

    fn finish(&self, ok: bool) {
        let (text, steps, why) = {
            let mut st = self.state.borrow_mut();
            st.running = false;
            st.stdin = None;
            let why = if st.last_err.is_empty() {
                "wx do stopped without saying why".to_string()
            } else {
                st.last_err.clone()
            };
            (st.text.join("\n").trim().to_string(), st.steps.clone(), why)
        };
        if ok {
            let done: Vec<AskStep> = steps
                .iter()
                .map(|s| AskStep {
                    status: 2,
                    ..s.clone()
                })
                .collect();
            self.view.done(&text, &done);
        } else {
            self.view.failed("That didn't work", &why, &text);
        }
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
            AskStep {
                text: format!(
                    "{} {}",
                    s["capability"].as_str().unwrap_or("?"),
                    values.join(" · ")
                )
                .trim()
                .into(),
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
    fn long_values_are_clipped() {
        assert_eq!(clip(&"a".repeat(100), 10).chars().count(), 10);
        assert_eq!(clip("short", 10), "short");
    }
}
