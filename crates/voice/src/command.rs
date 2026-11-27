//! Command mode's grammar (docs/milestones/m3-voice.md#the-command-grammar):
//! a short fixed list of phrases, matched exactly. The model is never asked,
//! and there is no way to approve anything by voice.

use crate::wer;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    DeleteThat,
    Undo,
    NewLine,
    NewParagraph,
    Send,
    SelectAll,
    Cancel,
}

/// Each command and the phrases that say it.
const PHRASES: &[(Command, &[&str])] = &[
    (Command::DeleteThat, &["delete that", "scratch that"]),
    (Command::Undo, &["undo", "undo that"]),
    (Command::NewLine, &["new line", "newline"]),
    (Command::NewParagraph, &["new paragraph"]),
    (Command::Send, &["send", "send it", "send that"]),
    (Command::SelectAll, &["select all"]),
    (Command::Cancel, &["cancel", "never mind", "nevermind"]),
];

/// Words that would approve something, anywhere in the phrase.
const APPROVING_WORDS: &[&str] = &[
    "approve",
    "approved",
    "allow",
    "allowed",
    "accept",
    "confirm",
    "authorize",
    "authorise",
    "grant",
];

/// Whole phrases that would approve something.
const APPROVING_PHRASES: &[&str] = &[
    "yes", "yeah", "yep", "ok", "okay", "sure", "go ahead", "do it", "run it", "proceed",
];

impl Command {
    /// The name printed on stdout.
    pub fn name(self) -> &'static str {
        match self {
            Command::DeleteThat => "delete-that",
            Command::Undo => "undo",
            Command::NewLine => "new-line",
            Command::NewParagraph => "new-paragraph",
            Command::Send => "send",
            Command::SelectAll => "select-all",
            Command::Cancel => "cancel",
        }
    }
}

/// Why a transcript isn't a command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotACommand {
    /// It sounded like an approval, which voice can't give.
    Approval,
    /// It isn't one of the phrases.
    Unknown(String),
}

impl std::fmt::Display for NotACommand {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NotACommand::Approval => write!(
                f,
                "voice can't approve anything; approve with a click or a key (wx allow)"
            ),
            NotACommand::Unknown(said) => write!(f, "\"{said}\" isn't a command"),
        }
    }
}

/// The command `text` says, if it's exactly one of the phrases.
pub fn parse(text: &str) -> Result<Command, NotACommand> {
    let mut words = wer::words(text);
    if words.first().is_some_and(|w| w == "please") {
        words.remove(0);
    }
    if words.last().is_some_and(|w| w == "please") {
        words.pop();
    }
    let said = words.join(" ");
    if words.iter().any(|w| APPROVING_WORDS.contains(&w.as_str()))
        || APPROVING_PHRASES.contains(&said.as_str())
    {
        return Err(NotACommand::Approval);
    }
    PHRASES
        .iter()
        .find(|(_, phrases)| phrases.contains(&said.as_str()))
        .map(|(c, _)| *c)
        .ok_or(NotACommand::Unknown(said))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_phrase_parses_however_it_is_written() {
        for (c, phrases) in PHRASES {
            for p in *phrases {
                assert_eq!(parse(p), Ok(*c), "{p}");
            }
        }
        assert_eq!(parse("New paragraph."), Ok(Command::NewParagraph));
        assert_eq!(parse("Um, send it, please!"), Ok(Command::Send));
        assert_eq!(parse("Scratch that."), Ok(Command::DeleteThat));
    }

    #[test]
    fn sentences_containing_a_command_are_not_commands() {
        for s in [
            "send it to everyone in my contacts",
            "delete that file",
            "new line of products",
            "",
        ] {
            assert!(
                matches!(parse(s), Err(NotACommand::Unknown(_))),
                "{s}: {:?}",
                parse(s)
            );
        }
    }

    #[test]
    fn voice_cannot_approve() {
        for s in [
            "approve",
            "Yes.",
            "okay",
            "allow it",
            "go ahead",
            "confirm the payment",
        ] {
            assert_eq!(parse(s), Err(NotACommand::Approval), "{s}");
        }
        assert!(NotACommand::Approval.to_string().contains("can't approve"));
    }
}
