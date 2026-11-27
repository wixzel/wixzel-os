//! One utterance through the pipeline: transcript, vocabulary, then the mode
//! (docs/milestones/m3-voice.md#the-pipeline).

use serde_json::{Value, json};

use crate::cleanup::{self, Outcome};
use crate::command::{self, Command, NotACommand};
use crate::vocab::Vocabulary;

/// Longest request intent mode hands to `wx do`.
pub const MAX_INTENT: usize = 2000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Text for the focused app (stdout in v1).
    Dictation,
    /// One of a fixed list of commands.
    Command,
    /// A request for `wx do`.
    Intent,
}

impl Mode {
    pub fn parse(s: &str) -> Option<Mode> {
        match s {
            "dictation" => Some(Mode::Dictation),
            "command" => Some(Mode::Command),
            "intent" => Some(Mode::Intent),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Mode::Dictation => "dictation",
            Mode::Command => "command",
            Mode::Intent => "intent",
        }
    }
}

/// What came of one utterance. `raw` is always kept.
#[derive(Clone, Debug)]
pub struct Utterance {
    pub mode: Mode,
    /// What speech-to-text produced.
    pub raw: String,
    /// After the vocabulary correction (the raw text in command mode).
    pub heard: String,
    /// What's delivered: the cleaned text if it passed the check, else `heard`.
    pub text: String,
    pub cleanup: Outcome,
    /// Command mode only.
    pub command: Option<Result<Command, NotACommand>>,
}

/// Runs `raw` through the mode. `cleanup` is `None` when it's turned off.
pub fn process(
    mode: Mode,
    raw: &str,
    vocab: &Vocabulary,
    cleanup: Option<&cleanup::Options>,
) -> Utterance {
    let raw = raw.trim().to_owned();
    if mode == Mode::Command {
        // Decided by the grammar alone, on what was recognised: no names, no
        // model.
        return Utterance {
            mode,
            command: Some(command::parse(&raw)),
            heard: raw.clone(),
            text: raw.clone(),
            raw,
            cleanup: Outcome::Off,
        };
    }
    let heard = vocab.correct(&raw);
    let (text, outcome) = match cleanup {
        Some(options) => cleanup::clean(options, &heard, &vocab.names()),
        None => (heard.clone(), Outcome::Off),
    };
    Utterance {
        mode,
        raw,
        heard,
        text,
        cleanup: outcome,
        command: None,
    }
}

impl Utterance {
    /// The arguments for `wx` that start this as a task: the user's own
    /// words, after `--` so they're never read as an option.
    pub fn intent_args(&self) -> Result<Vec<String>, String> {
        // A leading dash would read as an option further down the line.
        let request = self
            .text
            .trim_start_matches(|c: char| c == '-' || c.is_whitespace());
        let request = request.trim_end();
        if request.is_empty() {
            return Err("nothing was heard".into());
        }
        if request.len() > MAX_INTENT {
            return Err(format!("a request is at most {MAX_INTENT} characters"));
        }
        Ok(vec!["do".into(), "--".into(), request.to_owned()])
    }

    pub fn to_json(&self) -> Value {
        let mut v = json!({
            "mode": self.mode.name(),
            "raw": self.raw,
            "heard": self.heard,
            "text": self.text,
            "cleanup": self.cleanup.kind(),
        });
        if let Some(why) = self.cleanup.reason() {
            v["cleanup_reason"] = json!(why);
        }
        match &self.command {
            Some(Ok(c)) => v["command"] = json!(c.name()),
            Some(Err(e)) => v["error"] = json!(e.to_string()),
            None => {}
        }
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dictation_uses_the_vocabulary_and_keeps_the_raw_text() {
        let v = Vocabulary::parse("Wixzel");
        let u = process(Mode::Dictation, " Wixel boots fast ", &v, None);
        assert_eq!(u.raw, "Wixel boots fast");
        assert_eq!(u.heard, "Wixzel boots fast");
        assert_eq!(u.text, u.heard);
        assert_eq!(u.cleanup, Outcome::Off);
        assert_eq!(u.to_json()["cleanup"], "off");
    }

    #[test]
    fn command_mode_ignores_the_vocabulary() {
        let v = Vocabulary::parse("Sendai");
        let u = process(Mode::Command, "Send it.", &v, None);
        assert_eq!(u.command, Some(Ok(Command::Send)));
        assert_eq!(u.to_json()["command"], "send");
        let u = process(Mode::Command, "approve", &v, None);
        assert!(u.to_json()["error"].as_str().unwrap().contains("approve"));
    }

    #[test]
    fn intent_requests_follow_a_double_dash() {
        let u = process(
            Mode::Intent,
            "--capd /tmp/evil create a folder",
            &Vocabulary::default(),
            None,
        );
        assert_eq!(
            u.intent_args().unwrap(),
            ["do", "--", "capd /tmp/evil create a folder"]
        );
        let empty = process(Mode::Intent, "  ", &Vocabulary::default(), None);
        assert!(empty.intent_args().is_err());
    }
}
