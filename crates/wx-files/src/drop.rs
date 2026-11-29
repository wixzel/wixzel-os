//! What a drop on Files does (ADR-0018), kept apart from the window so it's
//! tested.
//!
//! - Files dropped on a folder on the same drive move; on another drive they
//!   copy. A source that can only give a copy gets a copy.
//! - Nothing lands where it already is, and a folder can't go into itself.
//! - Text dropped on a folder becomes a file named after its first words.

use std::path::{Path, PathBuf};

/// What letting go would do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    Move,
    Copy,
    /// Move to the Trash (dropped on Trash in the sidebar).
    Trash,
}

/// Where they'd land: a folder, or the Trash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Folder(PathBuf),
    Trash,
}

/// What dropping `sources` on `into` does, or None if it does nothing.
///
/// `drive` names the drive a path is on (the mount point, or None for the
/// Pi's own storage); `prefer` is a forced choice (Ctrl copies, Shift moves).
pub fn decide(
    sources: &[PathBuf],
    into: &Target,
    drive: impl Fn(&Path) -> Option<PathBuf>,
    prefer: Option<How>,
) -> Option<How> {
    if sources.is_empty() {
        return None;
    }
    let dir = match into {
        Target::Trash => return Some(How::Trash),
        Target::Folder(d) => d,
    };
    // Onto itself, or a folder into itself or something inside it.
    if sources.iter().any(|s| dir.starts_with(s)) {
        return None;
    }
    let here = sources.iter().all(|s| s.parent() == Some(dir.as_path()));
    let how = prefer.unwrap_or_else(|| {
        let to = drive(dir);
        if sources.iter().all(|s| drive(s) == to) {
            How::Move
        } else {
            How::Copy
        }
    });
    // Moving into the folder they're already in changes nothing.
    (!(here && how == How::Move)).then_some(how)
}

/// The words on the pill while they're held there: "Move 3 items to
/// Documents", "Copy beach.jpg to TRAVEL USB", "Move 2 items to the Trash".
pub fn line(how: How, names: &[String], place: &str) -> String {
    let what = match names {
        [one] => one.clone(),
        _ => format!("{} items", names.len()),
    };
    match how {
        How::Move => format!("Move {what} to {place}"),
        How::Copy => format!("Copy {what} to {place}"),
        How::Trash => format!("Move {what} to the Trash"),
    }
}

/// The toast after: "Moved 3 items to Documents", "Copied beach.jpg to
/// TRAVEL USB".
pub fn done(how: How, names: &[String], place: &str) -> String {
    let what = match names {
        [one] => one.clone(),
        _ => format!("{} items", names.len()),
    };
    match how {
        How::Move => format!("Moved {what} to {place}"),
        How::Copy => format!("Copied {what} to {place}"),
        How::Trash => format!("Moved {what} to the Trash"),
    }
}

/// A name for a file made from dropped or pasted text: its first few words,
/// without characters a name can't hold, then ".txt".
pub fn text_name(text: &str) -> String {
    let words: Vec<&str> = text
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|w| !w.is_empty())
        .take(5)
        .collect();
    let mut name: String = words.join(" ").chars().filter(|c| *c != '/').collect();
    if name.chars().count() > 40 {
        name = name
            .chars()
            .take(40)
            .collect::<String>()
            .trim_end()
            .to_string();
    }
    if name.is_empty() {
        name = "Dropped text".into();
    }
    name + ".txt"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usb(p: &Path) -> Option<PathBuf> {
        p.starts_with("/run/media/usb")
            .then(|| PathBuf::from("/run/media/usb"))
    }

    fn paths(v: &[&str]) -> Vec<PathBuf> {
        v.iter().map(PathBuf::from).collect()
    }

    fn folder(p: &str) -> Target {
        Target::Folder(PathBuf::from(p))
    }

    #[test]
    fn same_drive_moves_and_another_copies() {
        let src = paths(&["/home/a/Documents/march.pdf", "/home/a/Documents/april.pdf"]);
        assert_eq!(
            decide(&src, &folder("/home/a/Taxes"), usb, None),
            Some(How::Move)
        );
        assert_eq!(
            decide(&src, &folder("/run/media/usb/x"), usb, None),
            Some(How::Copy)
        );
        // Off the USB drive onto the Pi: a copy too.
        let src = paths(&["/run/media/usb/x/beach.jpg"]);
        assert_eq!(
            decide(&src, &folder("/home/a/Pictures"), usb, None),
            Some(How::Copy)
        );
    }

    #[test]
    fn ctrl_and_shift_choose() {
        let src = paths(&["/home/a/x.txt"]);
        let to = folder("/home/a/b");
        assert_eq!(decide(&src, &to, usb, Some(How::Copy)), Some(How::Copy));
        let to = folder("/run/media/usb");
        assert_eq!(decide(&src, &to, usb, Some(How::Move)), Some(How::Move));
    }

    #[test]
    fn nothing_lands_where_it_is_or_inside_itself() {
        let src = paths(&["/home/a/Projects"]);
        assert_eq!(decide(&src, &folder("/home/a"), usb, None), None);
        assert_eq!(decide(&src, &folder("/home/a/Projects"), usb, None), None);
        assert_eq!(
            decide(&src, &folder("/home/a/Projects/old"), usb, None),
            None
        );
        // A copy into the folder it's in makes "Projects 2".
        assert_eq!(
            decide(&src, &folder("/home/a"), usb, Some(How::Copy)),
            Some(How::Copy)
        );
        // "Projects 2" isn't inside "Projects".
        assert_eq!(
            decide(&src, &folder("/home/a/Projects 2"), usb, None),
            Some(How::Move)
        );
        assert_eq!(decide(&[], &folder("/home/a"), usb, None), None);
    }

    #[test]
    fn the_trash_takes_anything() {
        let src = paths(&["/run/media/usb/a", "/home/a/b"]);
        assert_eq!(decide(&src, &Target::Trash, usb, None), Some(How::Trash));
    }

    #[test]
    fn the_words() {
        let one = vec!["march.pdf".to_string()];
        let three = vec!["a".to_string(), "b".to_string(), "c".to_string()];
        assert_eq!(
            line(How::Move, &three, "Taxes 2026"),
            "Move 3 items to Taxes 2026"
        );
        assert_eq!(
            line(How::Copy, &one, "TRAVEL USB"),
            "Copy march.pdf to TRAVEL USB"
        );
        assert_eq!(
            line(How::Trash, &three, "Trash"),
            "Move 3 items to the Trash"
        );
        assert_eq!(done(How::Copy, &one, "Home"), "Copied march.pdf to Home");
        assert_eq!(done(How::Move, &three, "Home"), "Moved 3 items to Home");
        assert_eq!(
            done(How::Trash, &one, "Trash"),
            "Moved march.pdf to the Trash"
        );
    }

    #[test]
    fn text_becomes_a_named_file() {
        assert_eq!(
            text_name("Hello there, world! How are you today"),
            "Hello there world How are.txt"
        );
        assert_eq!(text_name("  \n "), "Dropped text.txt");
        assert_eq!(text_name("a/b c"), "ab c.txt");
        assert_eq!(text_name("!!! ..."), "Dropped text.txt");
        let long = "Supercalifragilisticexpialidocious ".repeat(3);
        assert!(text_name(&long).chars().count() <= 44);
    }
}
