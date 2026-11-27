//! The user's vocabulary: names of people and projects, corrected after
//! recognition (docs/milestones/m3-voice.md#context-vocabulary-names).
//!
//! A run of heard words is replaced by a name when it's spelled the same once
//! joined ("git hub" is "GitHub"), or when it sounds close enough and is
//! spelled close enough. Nothing is ever inserted, only replaced, and a
//! single common English word is never replaced by a sound-alike.

use std::path::{Path, PathBuf};

/// Most names kept, and the longest one.
pub const MAX_ENTRIES: usize = 1000;
const MAX_NAME: usize = 64;
/// Longest run of heard words compared with a name.
const MAX_RUN: usize = 4;

#[derive(Clone, Debug)]
struct Entry {
    text: String,
    words: usize,
    letters: String,
    key: Vec<char>,
}

/// Names to recognise, in the user's spelling.
#[derive(Clone, Debug, Default)]
pub struct Vocabulary {
    entries: Vec<Entry>,
}

impl Vocabulary {
    /// One name or phrase per line; blank lines and `#` comments skipped, and
    /// sherpa-onnx's per-word boost suffix (` :2.0`) ignored.
    pub fn parse(text: &str) -> Vocabulary {
        let mut v = Vocabulary::default();
        for line in text.lines() {
            let mut name = line.trim();
            if let Some((before, boost)) = name.rsplit_once(" :")
                && boost.trim().parse::<f32>().is_ok()
            {
                name = before.trim();
            }
            v.add(name);
        }
        v
    }

    /// Reads a vocabulary file.
    pub fn load(path: &Path) -> Result<Vocabulary, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("can't read the vocabulary {}: {e}", path.display()))?;
        Ok(Vocabulary::parse(&text))
    }

    /// Adds one name; ignores ones that are empty, too long, or have too many
    /// words, and ones already there.
    pub fn add(&mut self, name: &str) {
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        let words = name.split(' ').count();
        if name.is_empty()
            || name.starts_with('#')
            || name.len() > MAX_NAME
            || words > MAX_RUN
            || self.entries.len() >= MAX_ENTRIES
            || name.chars().any(|c| c.is_control())
        {
            return;
        }
        let letters = letters(&name);
        if letters.is_empty() || self.entries.iter().any(|e| e.text == name) {
            return;
        }
        let key = sound_key(&letters);
        self.entries.push(Entry {
            text: name,
            words,
            letters,
            key,
        });
    }

    /// Adds every name from `other`.
    pub fn extend(&mut self, other: &Vocabulary) {
        for e in &other.entries {
            self.add(&e.text);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The names, in the user's spelling.
    pub fn names(&self) -> Vec<String> {
        self.entries.iter().map(|e| e.text.clone()).collect()
    }

    /// `text` with the runs that sound like a name replaced by it.
    pub fn correct(&self, text: &str) -> String {
        if self.entries.is_empty() {
            return text.to_owned();
        }
        let tokens: Vec<Token> = text.split_whitespace().map(Token::new).collect();
        let mut found: Vec<Match> = Vec::new();
        for start in 0..tokens.len() {
            for len in 1..=MAX_RUN.min(tokens.len() - start) {
                let run = &tokens[start..start + len];
                if run.iter().any(|t| t.core.is_empty())
                    || run[..len - 1].iter().any(|t| !t.trail.is_empty())
                    || run[1..].iter().any(|t| !t.lead.is_empty())
                {
                    break;
                }
                let heard: String = run.iter().map(|t| letters(&t.core)).collect();
                for (i, e) in self.entries.iter().enumerate() {
                    if let Some(cost) = score(run, &heard, e) {
                        found.push(Match {
                            start,
                            len,
                            entry: i,
                            cost,
                        });
                    }
                }
            }
        }
        // Best first: exact spellings, then the closest sound and letters,
        // then the longer run.
        found.sort_by(|a, b| a.cost.total_cmp(&b.cost).then(b.len.cmp(&a.len)));
        let mut chosen: Vec<Match> = Vec::new();
        let mut taken = vec![false; tokens.len()];
        for m in found {
            let span = &mut taken[m.start..m.start + m.len];
            if span.iter().any(|&t| t) {
                continue;
            }
            span.fill(true);
            chosen.push(m);
        }
        let mut out = Vec::new();
        let mut i = 0;
        while i < tokens.len() {
            let t = &tokens[i];
            match chosen.iter().find(|m| m.start == i) {
                Some(m) => {
                    let last = &tokens[m.start + m.len - 1];
                    out.push(format!(
                        "{}{}{}",
                        t.lead, self.entries[m.entry].text, last.trail
                    ));
                    i += m.len;
                }
                None => {
                    out.push(format!("{}{}{}", t.lead, t.core, t.trail));
                    i += 1;
                }
            }
        }
        out.join(" ")
    }
}

/// `~/.config/wixzel/voice/vocabulary.txt` (or under `$XDG_CONFIG_HOME`).
pub fn default_file() -> PathBuf {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config")
        });
    config.join("wixzel/voice/vocabulary.txt")
}

/// Names from the context store: the people and projects the user lets the
/// voice service read. This is where `capd`'s `context.list` plugs in (M3 §A,
/// §B), filtered to the `people` and `projects` categories. Until the store
/// lands there is nothing to read, so it returns no names.
pub fn from_context() -> Vocabulary {
    Vocabulary::default()
}

struct Token {
    lead: String,
    core: String,
    trail: String,
}

impl Token {
    fn new(raw: &str) -> Token {
        let is_core = |c: char| c.is_alphanumeric();
        let start = raw.find(is_core).unwrap_or(raw.len());
        let end = raw.rfind(is_core).map_or(start, |i| {
            i + raw[i..].chars().next().map_or(0, char::len_utf8)
        });
        Token {
            lead: raw[..start].to_owned(),
            core: raw[start..end.max(start)].to_owned(),
            trail: raw[end.max(start)..].to_owned(),
        }
    }
}

struct Match {
    start: usize,
    len: usize,
    entry: usize,
    cost: f64,
}

/// How far the heard run is from the name, or `None` if it isn't a match.
/// Exact spellings cost 0; sound-alikes cost their key distance plus how
/// different the letters are.
fn score(run: &[Token], heard: &str, e: &Entry) -> Option<f64> {
    if heard == e.letters {
        // The same letters: only a single common word stays as it was
        // ("mark" isn't the name Mark).
        let common = run.len() == 1 && e.words == 1 && COMMON.contains(&heard);
        return (!common).then_some(0.0);
    }
    // A sound-alike run has the name's number of words or one more ("wixel
    // always" for "Wixzel OS"). One fewer only when it sounds exactly the
    // same and is spelled nearly the same ("WixelOS"), since otherwise the
    // name would add a word.
    let fewer = run.len() + 1 == e.words;
    if !(fewer || (e.words..=e.words + 1).contains(&run.len())) || e.key.len() < 3 {
        return None;
    }
    if run
        .iter()
        .all(|t| COMMON.contains(&t.core.to_lowercase().as_str()))
    {
        return None;
    }
    // The run must start like a name to the recognizer: capitalised.
    // Recognizers capitalise words they don't know ("Durvla", "Tory"), and
    // write ordinary words in lowercase ("weather is" stays clear of
    // "Weatherby").
    if !run[0].core.starts_with(char::is_uppercase) {
        return None;
    }
    let key = sound_key(heard);
    let allowed = match e.key.len() {
        0..=3 => 0,
        4..=6 => 1,
        _ => 2,
    };
    let kd = distance(&key, &e.key);
    let h: Vec<char> = heard.chars().collect();
    let n: Vec<char> = e.letters.chars().collect();
    let ld = distance(&h, &n) as f64 / h.len().max(n.len()) as f64;
    // Names are often spelled far from how they sound ("Saoirse", heard as
    // "Searcia"), so an exact sound key allows more spelling difference.
    let spelling = match (kd, fewer) {
        (0, true) => 0.25,
        (0, false) => 0.75,
        _ if fewer => -1.0,
        _ => 0.5,
    };
    (kd <= allowed && ld <= spelling).then_some(1.0 + kd as f64 + ld)
}

/// Lowercase letters and digits only.
fn letters(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// A rough key for how a word sounds: like Metaphone, much simpler. Vowels
/// after the first letter are dropped, voiced and unvoiced pairs merge, and
/// repeats collapse.
pub fn sound_key(letters: &str) -> Vec<char> {
    let c: Vec<char> = letters.chars().collect();
    let at = |i: usize| c.get(i).copied().unwrap_or(' ');
    let soft = |x: char| matches!(x, 'e' | 'i' | 'y');
    let mut out: Vec<char> = Vec::new();
    let mut i = 0;
    while i < c.len() {
        let (x, next) = (c[i], at(i + 1));
        // Silent first letters: knife, gnome, pneumatic, write.
        if i == 0 && matches!((x, next), ('k' | 'g' | 'p', 'n') | ('w', 'r')) {
            i += 1;
            continue;
        }
        let (code, used): (String, usize) = match (x, next) {
            ('s', 'c') if at(i + 2) == 'h' => ("sk".into(), 3),
            ('p', 'h') => ("f".into(), 2),
            ('s' | 'c', 'h') => ("x".into(), 2),
            ('t', 'h') => ("0".into(), 2),
            ('c', 'k') => ("k".into(), 2),
            ('w', 'h') => ("w".into(), 2),
            ('q', 'u') => ("kw".into(), 2),
            ('d', 'g') if soft(at(i + 2)) => ("j".into(), 3),
            ('g', 'h') if i > 0 => (String::new(), 2),
            ('c', n) if soft(n) => ("s".into(), 1),
            ('g', n) if soft(n) => ("j".into(), 1),
            ('c' | 'g' | 'q' | 'k', _) => ("k".into(), 1),
            ('x', _) => ("ks".into(), 1),
            ('z' | 's', _) => ("s".into(), 1),
            ('v' | 'f', _) => ("f".into(), 1),
            ('d' | 't', _) => ("t".into(), 1),
            ('b' | 'p', _) => ("p".into(), 1),
            ('w' | 'h' | 'y', _) if i == 0 => ("w".into(), 1),
            ('a' | 'e' | 'i' | 'o' | 'u', _) if i == 0 => ("a".into(), 1),
            ('a' | 'e' | 'i' | 'o' | 'u' | 'y' | 'h' | 'w', _) => (String::new(), 1),
            // l, m, n, r, j, digits and letters outside ASCII stand for themselves.
            (other, _) => (other.to_string(), 1),
        };
        out.extend(code.chars());
        i += used;
    }
    out.dedup();
    out
}

/// Edit distance between two sequences.
fn distance<T: PartialEq>(a: &[T], b: &[T]) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let substitute = diagonal + usize::from(x != y);
            diagonal = row[j + 1];
            row[j + 1] = substitute.min(row[j] + 1).min(row[j + 1] + 1);
        }
    }
    row[b.len()]
}

/// Common English words, never replaced by a name that merely sounds like
/// them. Roughly the most frequent words in everyday writing, plus a few that
/// sound like common names ("cloud", "call", "mark").
const COMMON: &[&str] = &[
    "a",
    "about",
    "above",
    "across",
    "act",
    "add",
    "after",
    "again",
    "against",
    "age",
    "ago",
    "air",
    "all",
    "allow",
    "almost",
    "alone",
    "along",
    "already",
    "also",
    "always",
    "am",
    "an",
    "and",
    "another",
    "answer",
    "any",
    "anyone",
    "anything",
    "are",
    "area",
    "around",
    "art",
    "as",
    "ask",
    "at",
    "away",
    "back",
    "bad",
    "bank",
    "be",
    "because",
    "become",
    "bed",
    "been",
    "before",
    "began",
    "begin",
    "behind",
    "being",
    "believe",
    "below",
    "best",
    "better",
    "between",
    "big",
    "bill",
    "bit",
    "black",
    "blue",
    "board",
    "body",
    "book",
    "both",
    "box",
    "boy",
    "bring",
    "brought",
    "build",
    "business",
    "but",
    "buy",
    "by",
    "call",
    "called",
    "came",
    "can",
    "car",
    "card",
    "care",
    "carry",
    "case",
    "cat",
    "cause",
    "center",
    "change",
    "check",
    "child",
    "city",
    "class",
    "clear",
    "close",
    "cloud",
    "clock",
    "code",
    "cold",
    "color",
    "come",
    "common",
    "company",
    "could",
    "count",
    "country",
    "course",
    "cover",
    "cut",
    "dark",
    "data",
    "day",
    "dear",
    "deal",
    "deep",
    "did",
    "different",
    "do",
    "does",
    "dog",
    "done",
    "door",
    "down",
    "draw",
    "draft",
    "dream",
    "drive",
    "during",
    "each",
    "early",
    "earth",
    "east",
    "easy",
    "eat",
    "end",
    "enough",
    "even",
    "evening",
    "ever",
    "every",
    "eye",
    "face",
    "fact",
    "fall",
    "family",
    "far",
    "fast",
    "feel",
    "few",
    "field",
    "file",
    "files",
    "fill",
    "find",
    "fine",
    "fire",
    "first",
    "fish",
    "five",
    "fix",
    "floor",
    "fly",
    "folder",
    "follow",
    "food",
    "for",
    "form",
    "found",
    "four",
    "free",
    "friend",
    "from",
    "front",
    "full",
    "game",
    "gave",
    "get",
    "girl",
    "give",
    "go",
    "gold",
    "good",
    "got",
    "great",
    "green",
    "group",
    "grow",
    "had",
    "half",
    "hand",
    "happen",
    "hard",
    "has",
    "have",
    "he",
    "head",
    "hear",
    "heard",
    "help",
    "her",
    "here",
    "high",
    "him",
    "his",
    "hold",
    "home",
    "hope",
    "hot",
    "hour",
    "house",
    "how",
    "however",
    "i",
    "idea",
    "if",
    "important",
    "in",
    "into",
    "is",
    "it",
    "its",
    "job",
    "just",
    "keep",
    "key",
    "kind",
    "king",
    "knew",
    "know",
    "land",
    "large",
    "last",
    "late",
    "later",
    "lead",
    "learn",
    "least",
    "leave",
    "left",
    "less",
    "let",
    "letter",
    "life",
    "light",
    "like",
    "line",
    "list",
    "little",
    "live",
    "long",
    "look",
    "lost",
    "lot",
    "love",
    "low",
    "made",
    "mail",
    "main",
    "make",
    "man",
    "many",
    "map",
    "mark",
    "may",
    "me",
    "mean",
    "meet",
    "meeting",
    "men",
    "message",
    "might",
    "mind",
    "minute",
    "minutes",
    "miss",
    "money",
    "more",
    "morning",
    "most",
    "mother",
    "move",
    "much",
    "music",
    "must",
    "my",
    "name",
    "near",
    "need",
    "never",
    "new",
    "next",
    "nice",
    "night",
    "no",
    "north",
    "not",
    "note",
    "nothing",
    "now",
    "number",
    "of",
    "off",
    "office",
    "often",
    "old",
    "on",
    "once",
    "one",
    "only",
    "open",
    "or",
    "order",
    "other",
    "our",
    "out",
    "over",
    "own",
    "page",
    "paper",
    "part",
    "party",
    "pass",
    "past",
    "pay",
    "people",
    "person",
    "phone",
    "pick",
    "picture",
    "piece",
    "place",
    "plan",
    "play",
    "please",
    "point",
    "power",
    "price",
    "pull",
    "push",
    "put",
    "question",
    "quick",
    "quite",
    "rain",
    "ran",
    "rather",
    "read",
    "ready",
    "real",
    "really",
    "reason",
    "red",
    "remember",
    "report",
    "rest",
    "right",
    "river",
    "road",
    "rock",
    "room",
    "rose",
    "round",
    "run",
    "said",
    "same",
    "saw",
    "say",
    "school",
    "sea",
    "second",
    "see",
    "seem",
    "send",
    "sent",
    "set",
    "seven",
    "several",
    "shall",
    "she",
    "ship",
    "short",
    "should",
    "show",
    "side",
    "since",
    "six",
    "sky",
    "small",
    "so",
    "some",
    "something",
    "sometimes",
    "song",
    "soon",
    "sound",
    "south",
    "space",
    "speak",
    "stand",
    "start",
    "state",
    "stay",
    "step",
    "still",
    "stop",
    "story",
    "street",
    "strong",
    "study",
    "such",
    "sun",
    "sure",
    "system",
    "table",
    "take",
    "talk",
    "task",
    "team",
    "tell",
    "ten",
    "test",
    "than",
    "thank",
    "thanks",
    "that",
    "the",
    "their",
    "them",
    "then",
    "there",
    "these",
    "they",
    "thing",
    "things",
    "think",
    "third",
    "this",
    "those",
    "though",
    "thought",
    "three",
    "through",
    "time",
    "to",
    "today",
    "together",
    "told",
    "tomorrow",
    "too",
    "took",
    "top",
    "toward",
    "town",
    "tree",
    "true",
    "try",
    "turn",
    "two",
    "under",
    "until",
    "up",
    "upon",
    "us",
    "use",
    "very",
    "voice",
    "wait",
    "walk",
    "wall",
    "want",
    "war",
    "was",
    "watch",
    "water",
    "way",
    "we",
    "week",
    "well",
    "went",
    "were",
    "west",
    "what",
    "when",
    "where",
    "which",
    "while",
    "white",
    "who",
    "whole",
    "why",
    "will",
    "wind",
    "with",
    "without",
    "woman",
    "word",
    "words",
    "work",
    "world",
    "would",
    "write",
    "year",
    "yes",
    "yet",
    "you",
    "young",
    "your",
];

#[cfg(test)]
mod tests {
    use super::*;

    fn vocab(names: &[&str]) -> Vocabulary {
        Vocabulary::parse(&names.join("\n"))
    }

    #[test]
    fn sound_keys_merge_sound_alikes() {
        let k = |s: &str| sound_key(s).into_iter().collect::<String>();
        assert_eq!(k("wixzel"), k("wixel"));
        assert_eq!(k("raspberrypi"), k("raspberrypie"));
        assert_eq!(k("philippa"), k("filipa"));
        assert_ne!(k("wixzel"), k("mixer"));
    }

    #[test]
    fn corrects_sound_alikes_and_joined_letters() {
        let v = vocab(&[
            "Wixzel",
            "GitHub",
            "Raspberry Pi",
            "capd",
            "Siobhan",
            "Dervla",
        ]);
        assert_eq!(
            v.correct("I pushed it to git hub, then Wixel booted."),
            "I pushed it to GitHub, then Wixzel booted."
        );
        assert_eq!(v.correct("A note for Durvla."), "A note for Dervla.");
        assert_eq!(
            v.correct("It runs on a Raspberry pie five."),
            "It runs on a Raspberry Pi five."
        );
        assert_eq!(v.correct("the cap d broker"), "the capd broker");
        // Already right: unchanged.
        assert_eq!(v.correct("Ask Siobhan."), "Ask Siobhan.");
    }

    #[test]
    fn common_words_and_short_names_stay() {
        let v = vocab(&["Claude", "Mark", "Will", "Ana", "Weatherby"]);
        for s in [
            "the weather is great",
            "call the bank",
            "the cloud is down",
            "mark it as done",
            "I will go",
            "an apple",
        ] {
            assert_eq!(v.correct(s), s);
        }
    }

    #[test]
    fn never_inserts_and_never_crosses_punctuation() {
        let v = vocab(&["Wixzel OS"]);
        let heard = "it's wixel. Oz is next";
        let out = v.correct(heard);
        assert_eq!(
            out.split_whitespace().count(),
            heard.split_whitespace().count()
        );
        assert!(!out.contains("Wixzel OS"), "{out}");
        // Glued into one word, it's the same sounds: no word is added.
        assert_eq!(v.correct("WixelOS runs"), "Wixzel OS runs");
        assert_eq!(v.correct(""), "");
    }

    #[test]
    fn parse_skips_comments_boosts_and_junk() {
        let v = Vocabulary::parse("# people\nSiobhan :2.0\n\nGitHub\nGitHub\na b c d e\n");
        assert_eq!(v.names(), ["Siobhan", "GitHub"]);
        let mut big = Vocabulary::default();
        for i in 0..MAX_ENTRIES + 5 {
            big.add(&format!("name{i}"));
        }
        assert_eq!(big.names().len(), MAX_ENTRIES);
    }

    #[test]
    fn the_context_store_hook_is_empty_until_it_lands() {
        assert!(from_context().is_empty());
    }
}
