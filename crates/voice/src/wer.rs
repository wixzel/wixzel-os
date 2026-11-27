//! Word error rate: word-level edit distance against what was actually said,
//! after normalising both sides so that only recognition mistakes count.

/// Normalised words. Only differences in what was recognised count, not in
/// how it's written:
/// - case and punctuation are dropped; hyphens split words;
/// - British and American spellings are the same word;
/// - digits are spelled out ("7.30" is "seven thirty");
/// - contractions are expanded ("I'll" is "I will");
/// - fillers ("uh", "um") are dropped, from both sides.
pub fn words(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let text = text.to_lowercase().replace('’', "'");
    for w in text
        .split(|c: char| !(c.is_alphanumeric() || c == '\''))
        .map(|w| w.trim_matches('\''))
        .filter(|w| !w.is_empty())
    {
        // "for ever" and "forever" are one word either way.
        if w == "ever" && out.last().is_some_and(|p| p == "for") {
            out.pop();
            out.push("forever".into());
            continue;
        }
        if FILLERS.contains(&w) {
            continue;
        }
        if let Ok(n) = w.parse::<u32>() {
            out.extend(number(n).split(' ').map(str::to_owned));
            continue;
        }
        out.extend(expand(american(w)).split(' ').map(str::to_owned));
    }
    out
}

const FILLERS: &[&str] = &["uh", "um", "er", "erm", "ah", "hmm", "mm"];

/// Expands a contraction, or returns the word as it is.
fn expand(word: &str) -> std::borrow::Cow<'_, str> {
    let whole = match word {
        "won't" => Some("will not"),
        "can't" | "cannot" => Some("can not"),
        "shan't" => Some("shall not"),
        "let's" => Some("let us"),
        "it's" | "that's" | "what's" | "there's" | "here's" | "he's" | "she's" | "who's" => {
            return format!("{} is", &word[..word.len() - 2]).into();
        }
        _ => None,
    };
    if let Some(w) = whole {
        return w.into();
    }
    for (end, full) in [
        ("n't", " not"),
        ("'ll", " will"),
        ("'re", " are"),
        ("'ve", " have"),
        ("'m", " am"),
    ] {
        if let Some(stem) = word.strip_suffix(end) {
            return format!("{stem}{full}").into();
        }
    }
    word.into()
}

/// A number in words, the way it's usually said ("2026" is "two thousand
/// twenty six"). Large enough for dictation; bigger numbers stay digits.
fn number(n: u32) -> String {
    const ONES: [&str; 20] = [
        "zero",
        "one",
        "two",
        "three",
        "four",
        "five",
        "six",
        "seven",
        "eight",
        "nine",
        "ten",
        "eleven",
        "twelve",
        "thirteen",
        "fourteen",
        "fifteen",
        "sixteen",
        "seventeen",
        "eighteen",
        "nineteen",
    ];
    const TENS: [&str; 10] = [
        "", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
    ];
    match n {
        0..20 => ONES[n as usize].to_owned(),
        20..100 if n.is_multiple_of(10) => TENS[n as usize / 10].to_owned(),
        20..100 => format!("{} {}", TENS[n as usize / 10], ONES[n as usize % 10]),
        100..1000 if n.is_multiple_of(100) => format!("{} hundred", ONES[n as usize / 100]),
        100..1000 => format!("{} hundred {}", ONES[n as usize / 100], number(n % 100)),
        1000..1_000_000 if n.is_multiple_of(1000) => format!("{} thousand", number(n / 1000)),
        1000..1_000_000 => format!("{} thousand {}", number(n / 1000), number(n % 1000)),
        _ => n.to_string(),
    }
}

/// The American spelling of a few British words common in dictation.
fn american(word: &str) -> &str {
    match word {
        "colour" => "color",
        "colours" => "colors",
        "favourite" => "favorite",
        "honour" => "honor",
        "dishonoured" => "dishonored",
        "summarise" => "summarize",
        "organise" => "organize",
        "realise" => "realize",
        "apologise" => "apologize",
        "centre" => "center",
        "licence" => "license",
        "programme" => "program",
        "travelling" => "traveling",
        "cancelled" => "canceled",
        "blest" => "blessed",
        w => w,
    }
}

/// Substitutions, insertions and deletions needed to turn `reference` into
/// `hypothesis`.
pub fn errors(reference: &[String], hypothesis: &[String]) -> usize {
    let mut row: Vec<usize> = (0..=hypothesis.len()).collect();
    for (i, r) in reference.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, h) in hypothesis.iter().enumerate() {
            let substitute = diagonal + usize::from(r != h);
            diagonal = row[j + 1];
            row[j + 1] = substitute.min(row[j] + 1).min(row[j + 1] + 1);
        }
    }
    row[hypothesis.len()]
}

/// Errors and reference words summed over a set of recordings.
#[derive(Clone, Copy, Debug, Default)]
pub struct Tally {
    pub errors: usize,
    pub words: usize,
}

impl Tally {
    /// Adds one recording and returns its own error count.
    pub fn add(&mut self, reference: &str, hypothesis: &str) -> usize {
        let reference = words(reference);
        let e = errors(&reference, &words(hypothesis));
        self.errors += e;
        self.words += reference.len();
        e
    }

    /// Word error rate as a fraction (0.05 is 5%).
    pub fn rate(&self) -> f64 {
        if self.words == 0 {
            0.0
        } else {
            self.errors as f64 / self.words as f64
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(s: &str) -> Vec<String> {
        words(s)
    }

    #[test]
    fn normalises_case_and_punctuation() {
        assert_eq!(
            w("Hello, World! Don't push-to-talk."),
            ["hello", "world", "do", "not", "push", "to", "talk"]
        );
        assert_eq!(w("  'quoted'  "), ["quoted"]);
        assert_eq!(
            w("Summarise the colours, for ever"),
            w("summarize the colors forever")
        );
        assert!(w("...").is_empty());
    }

    #[test]
    fn writing_differences_are_not_errors() {
        let same = |a: &str, b: &str| assert_eq!(w(a), w(b), "{a} / {b}");
        same("at 7.30 on Saturday", "at seven thirty on saturday");
        same("lands at 6:15", "lands at six fifteen");
        same("10 minutes, 4 people", "ten minutes four people");
        same("in 2026", "in two thousand twenty six");
        same("I'll send it, I’m late", "I will send it I am late");
        same(
            "don't, can't, won't, it's, let's",
            "do not can not will not it is let us",
        );
        same("Uh, remind me um now", "remind me now");
        // Possessives stay as they are.
        assert_eq!(w("Sarah's"), ["sarah's"]);
        assert_eq!(number(115), "one hundred fifteen");
        assert_eq!(number(5_000_000), "5000000");
    }

    #[test]
    fn counts_each_kind_of_error() {
        let r = w("the cat sat on the mat");
        assert_eq!(errors(&r, &r), 0);
        assert_eq!(errors(&r, &w("the cat sat on a mat")), 1);
        assert_eq!(errors(&r, &w("the cat sat on the")), 1);
        assert_eq!(errors(&r, &w("the big cat sat on the mat")), 1);
        assert_eq!(errors(&r, &w("")), 6);
        assert_eq!(errors(&[], &w("noise")), 1);
    }

    #[test]
    fn tally_is_over_all_reference_words() {
        let mut t = Tally::default();
        assert_eq!(t.add("one two three four", "one two three for"), 1);
        assert_eq!(t.add("five six", "five six"), 0);
        assert_eq!((t.errors, t.words), (1, 6));
        assert!((t.rate() - 1.0 / 6.0).abs() < 1e-9);
    }
}
