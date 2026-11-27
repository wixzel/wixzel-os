//! Per-task limits and loop detection (docs/milestones/m2-guardrails.md §1–2).
//!
//! The broker asks [`Guard::admit`] before each action a task's agent takes,
//! and tells [`Guard::outcome`] how it went. Limits are set by the launcher
//! in `agent.start`, bounded by the ceilings here; agents never set them.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// What a launcher may ask for, at most.
pub const MAX_ACTIONS: u64 = 100_000;
pub const MAX_SECONDS: u64 = 24 * 3600;
pub const MAX_REPEATS: u64 = 50;
/// What a task gets when its launcher doesn't say.
pub const DEFAULT_ACTIONS: u64 = 2_000;
pub const DEFAULT_SECONDS: u64 = 8 * 3600;
pub const DEFAULT_REPEATS: u64 = 5;
/// Most different failing calls remembered per task.
const MAX_TRACKED: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    pub actions: u64,
    pub seconds: u64,
    /// The same failing call this many times pauses the task.
    pub repeats: u64,
    /// Hook for the model service (§E): unset until it reports usage.
    pub tokens: Option<u64>,
    pub spend_cents: Option<u64>,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            actions: DEFAULT_ACTIONS,
            seconds: DEFAULT_SECONDS,
            repeats: DEFAULT_REPEATS,
            tokens: None,
            spend_cents: None,
        }
    }
}

impl Limits {
    /// Reads `agent.start`'s `limits`: each of `actions`, `seconds` and
    /// `repeats` is optional and must be a whole number from 1 to its
    /// ceiling. Anything else is refused, including token and spend limits,
    /// which nothing enforces yet.
    pub fn parse(v: Option<&Value>) -> Result<Limits, String> {
        let mut limits = Limits::default();
        let Some(v) = v.filter(|v| !v.is_null()) else {
            return Ok(limits);
        };
        let map = v.as_object().ok_or("limits must be an object")?;
        for (key, value) in map {
            let (slot, max) = match key.as_str() {
                "actions" => (&mut limits.actions, MAX_ACTIONS),
                "seconds" => (&mut limits.seconds, MAX_SECONDS),
                "repeats" => (&mut limits.repeats, MAX_REPEATS),
                other => {
                    return Err(format!(
                        "limits: {other} isn't supported (actions, seconds, repeats)"
                    ));
                }
            };
            *slot = value
                .as_u64()
                .filter(|n| (1..=max).contains(n))
                .ok_or(format!("limits.{key} must be from 1 to {max}"))?;
        }
        Ok(limits)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Running,
    /// Waiting for the user, with the request they answer.
    Paused {
        reason: String,
        request: Option<u64>,
    },
    Stopped {
        kind: &'static str,
        reason: String,
    },
}

/// Why an action was refused before it ran.
#[derive(Debug, PartialEq)]
pub struct Refusal {
    pub message: String,
    pub data: Value,
    /// When this refusal is what stopped the task (log it once).
    pub newly_stopped: bool,
}

/// What [`Guard::outcome`] decided.
#[derive(Debug, PartialEq)]
pub enum After {
    Fine,
    /// This failure paused the task: (capability, times, last reason).
    Paused {
        capability: String,
        times: u64,
        reason: String,
    },
}

/// One task's guardrail state.
pub struct Guard {
    limits: Limits,
    started: Instant,
    actions: u64,
    state: State,
    /// capability + input hash → failures in a row.
    failures: BTreeMap<String, u64>,
}

impl Guard {
    pub fn new(limits: Limits) -> Guard {
        Guard {
            limits,
            started: Instant::now(),
            actions: 0,
            state: State::Running,
            failures: BTreeMap::new(),
        }
    }

    pub fn limits(&self) -> Limits {
        self.limits
    }

    /// The task's state, after checking its time limit.
    pub fn state(&mut self) -> &State {
        self.check_time();
        &self.state
    }

    /// Whether the time limit just stopped the task.
    pub fn check_time(&mut self) -> bool {
        if matches!(self.state, State::Stopped { .. }) {
            return false;
        }
        if self.started.elapsed() >= Duration::from_secs(self.limits.seconds) {
            self.state = State::Stopped {
                kind: "time",
                reason: format!(
                    "it reached its time limit of {}",
                    plain_duration(self.limits.seconds)
                ),
            };
            return true;
        }
        false
    }

    pub fn status(&mut self) -> Value {
        self.check_time();
        let mut v = json!({
            "actions": self.actions,
            "seconds": self.started.elapsed().as_secs(),
            "limits": { "actions": self.limits.actions, "seconds": self.limits.seconds,
                        "repeats": self.limits.repeats },
        });
        match &self.state {
            State::Running => v["state"] = "running".into(),
            State::Paused { reason, request } => {
                v["state"] = "paused".into();
                v["reason"] = reason.clone().into();
                v["request"] = json!(request);
            }
            State::Stopped { kind, reason } => {
                v["state"] = "stopped".into();
                v["reason_kind"] = (*kind).into();
                v["reason"] = reason.clone().into();
            }
        }
        v
    }

    /// Counts one action, or says why it can't happen.
    pub fn admit(&mut self) -> Result<(), Refusal> {
        let newly = self.check_time();
        match &self.state {
            State::Stopped { kind, reason } => {
                return Err(Refusal {
                    message: format!(
                        "this task was stopped: {reason}. Nothing more can be done in it; \
                         the user can start a new one"
                    ),
                    data: json!({ "guardrail": kind, "state": "stopped" }),
                    newly_stopped: newly,
                });
            }
            State::Paused { reason, request } => {
                let how = match request {
                    Some(id) => format!("the user can resume it with `wx allow {id}`"),
                    None => "the user can stop it and start again".to_owned(),
                };
                return Err(Refusal {
                    message: format!(
                        "this task is paused: {reason}. {how}; until then every call is refused. When resumed, try something different"
                    ),
                    data: json!({ "guardrail": "loop", "state": "paused", "request": request }),
                    newly_stopped: false,
                });
            }
            State::Running => {}
        }
        if self.actions >= self.limits.actions {
            let reason = format!("it used all {} of its actions", self.limits.actions);
            self.state = State::Stopped {
                kind: "actions",
                reason: reason.clone(),
            };
            return Err(Refusal {
                message: format!(
                    "this task was stopped: {reason}. Nothing more can be done in it; \
                     the user can start a new one"
                ),
                data: json!({ "guardrail": "actions", "state": "stopped" }),
                newly_stopped: true,
            });
        }
        self.actions += 1;
        Ok(())
    }

    /// Records how a call went. `failure` is the reason it failed, if it did
    /// (and not merely because it waits for the user).
    pub fn outcome(&mut self, capability: &str, input: &Value, failure: Option<&str>) -> After {
        let key = format!(
            "{capability} {}",
            crate::sha256_hex(input.to_string().as_bytes())
        );
        let Some(reason) = failure else {
            self.failures.remove(&key);
            return After::Fine;
        };
        if !self.failures.contains_key(&key) && self.failures.len() >= MAX_TRACKED {
            // Forget the oldest-looking entry: lowest count first.
            if let Some(k) = self
                .failures
                .iter()
                .min_by_key(|(_, n)| **n)
                .map(|(k, _)| k.clone())
            {
                self.failures.remove(&k);
            }
        }
        let n = self.failures.entry(key).or_insert(0);
        *n += 1;
        if *n < self.limits.repeats {
            return After::Fine;
        }
        let times = *n;
        let text = format!(
            "it called {capability} {times} times with the same input, and it failed each time \
             (last: {})",
            short(reason)
        );
        self.state = State::Paused {
            reason: text,
            request: None,
        };
        After::Paused {
            capability: capability.to_owned(),
            times,
            reason: reason.to_owned(),
        }
    }

    /// Notes the user's request for a pause.
    pub fn set_request(&mut self, id: u64) {
        if let State::Paused { request, .. } = &mut self.state {
            *request = Some(id);
        }
    }

    /// The user resumed the task: failure counts start over.
    pub fn resume(&mut self) {
        if matches!(self.state, State::Paused { .. }) {
            self.state = State::Running;
            self.failures.clear();
        }
    }

    /// The user stopped the task.
    pub fn stop(&mut self, reason: &str) {
        if !matches!(self.state, State::Stopped { .. }) {
            self.state = State::Stopped {
                kind: "user",
                reason: reason.to_owned(),
            };
        }
    }

    /// The reason of a paused task.
    pub fn pause_reason(&self) -> Option<&str> {
        match &self.state {
            State::Paused { reason, .. } => Some(reason),
            _ => None,
        }
    }
}

fn short(reason: &str) -> String {
    let mut s: String = reason.chars().take(200).collect();
    if reason.chars().count() > 200 {
        s.push('…');
    }
    s
}

/// "8 hours", "90 seconds", "1 minute".
pub fn plain_duration(secs: u64) -> String {
    let (n, unit) = if secs.is_multiple_of(3600) {
        (secs / 3600, "hour")
    } else if secs.is_multiple_of(60) {
        (secs / 60, "minute")
    } else {
        (secs, "second")
    };
    format!("{n} {unit}{}", if n == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_are_bounded_and_strict() {
        assert_eq!(Limits::parse(None).unwrap(), Limits::default());
        let l = Limits::parse(Some(&json!({ "actions": 3, "seconds": 60 }))).unwrap();
        assert_eq!((l.actions, l.seconds, l.repeats), (3, 60, DEFAULT_REPEATS));
        for bad in [
            json!({ "actions": 0 }),
            json!({ "actions": MAX_ACTIONS + 1 }),
            json!({ "seconds": -1 }),
            json!({ "repeats": 1.5 }),
            json!({ "tokens": 10 }),
            json!([]),
        ] {
            assert!(Limits::parse(Some(&bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn actions_run_out() {
        let mut g = Guard::new(Limits {
            actions: 2,
            ..Limits::default()
        });
        assert!(g.admit().is_ok());
        assert!(g.admit().is_ok());
        let r = g.admit().unwrap_err();
        assert!(r.newly_stopped);
        assert_eq!(r.data["guardrail"], "actions");
        let r = g.admit().unwrap_err();
        assert!(!r.newly_stopped);
        g.resume();
        assert!(g.admit().is_err(), "a stopped task stays stopped");
    }

    #[test]
    fn the_same_failure_pauses_and_a_success_resets() {
        let mut g = Guard::new(Limits {
            repeats: 3,
            ..Limits::default()
        });
        let input = json!({ "a": 1 });
        assert_eq!(g.outcome("x", &input, Some("no")), After::Fine);
        assert_eq!(g.outcome("x", &input, Some("no")), After::Fine);
        assert_eq!(g.outcome("x", &input, None), After::Fine);
        assert_eq!(g.outcome("x", &input, Some("no")), After::Fine);
        assert_eq!(g.outcome("x", &json!({ "a": 2 }), Some("no")), After::Fine);
        assert_eq!(g.outcome("x", &input, Some("no")), After::Fine);
        assert!(matches!(
            g.outcome("x", &input, Some("no")),
            After::Paused { times: 3, .. }
        ));
        g.set_request(7);
        let r = g.admit().unwrap_err();
        assert_eq!(r.data["request"], 7);
        assert!(r.message.contains("wx allow 7"), "{}", r.message);
        g.resume();
        assert!(g.admit().is_ok());
        assert_eq!(g.outcome("x", &input, Some("no")), After::Fine);
    }

    #[test]
    fn durations_read_plainly() {
        assert_eq!(plain_duration(1), "1 second");
        assert_eq!(plain_duration(120), "2 minutes");
        assert_eq!(plain_duration(8 * 3600), "8 hours");
    }
}
