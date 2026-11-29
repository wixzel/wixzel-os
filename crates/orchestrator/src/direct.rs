//! Direct commands (ADR-0023, tier 1): a fixed table of requests that are
//! one capability with nothing to fill in, matched against the whole request
//! with no model. "dark mode" switches the theme; "make a note about dark
//! mode" matches nothing here and goes on to the next tier.

use serde_json::{Value, json};

/// Polite words before a request, taken off one at a time.
const LEADING: &[&str] = &[
    "please",
    "can you",
    "could you",
    "would you",
    "will you",
    "kindly",
    "hey",
    "ok",
    "okay",
    "just",
    "i want to",
    "i would like to",
    "i'd like to",
    "id like to",
    "i need to",
    "let's",
    "lets",
];
/// And after it.
const TRAILING: &[&str] = &["please", "now", "for me", "thanks", "thank you"];
/// What may come before a setting's name: "dark mode", "switch to dark mode".
const TO: &[&str] = &[
    "",
    "turn on ",
    "switch to ",
    "change to ",
    "use ",
    "enable ",
    "set ",
    "go to ",
    "put on ",
    "switch on ",
];
const LOCATIONS: &[&str] = &["desktop", "documents", "downloads"];

/// The request lowercased, with punctuation gone, "wi-fi" as "wifi", and
/// polite words off the ends.
pub fn normalize(request: &str) -> String {
    let lower = request.to_lowercase().replace(['\'', '’'], "");
    let spaced: String = lower
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    let mut s = spaced.split_whitespace().collect::<Vec<_>>().join(" ");
    s = s.replace("wi fi", "wifi");
    loop {
        let before = s.clone();
        for w in LEADING {
            let w = w.replace('\'', "");
            if let Some(rest) = s.strip_prefix(&format!("{w} ")) {
                s = rest.to_owned();
            }
        }
        for w in TRAILING {
            if let Some(rest) = s.strip_suffix(&format!(" {w}")) {
                s = rest.to_owned();
            }
        }
        if s == before {
            return s;
        }
    }
}

/// Every phrase the table knows, with its capability and input.
fn table() -> Vec<(String, &'static str, Value)> {
    let mut t = Vec::new();
    let mut add = |phrases: Vec<String>, cap: &'static str, input: Value| {
        for p in phrases {
            t.push((p, cap, input.clone()));
        }
    };
    let with_to = |names: &[&str]| -> Vec<String> {
        TO.iter()
            .flat_map(|v| names.iter().map(move |n| format!("{v}{n}")))
            .collect()
    };
    for theme in ["dark", "light"] {
        let names = [
            format!("{theme} mode"),
            format!("{theme} theme"),
            format!("the {theme} theme"),
            format!("the {theme} mode"),
            format!("{theme} appearance"),
        ];
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        add(
            with_to(&names),
            "settings.appearance.set",
            json!({ "theme": theme }),
        );
    }
    let sound = [
        "",
        " sound",
        " the sound",
        " audio",
        " volume",
        " the volume",
        " speakers",
    ];
    add(
        sound
            .iter()
            .map(|s| format!("mute{s}"))
            .chain(
                [
                    "sound off",
                    "turn off sound",
                    "turn off the sound",
                    "turn sound off",
                ]
                .map(String::from),
            )
            .collect(),
        "settings.sound.set",
        json!({ "output_muted": true }),
    );
    add(
        sound
            .iter()
            .map(|s| format!("unmute{s}"))
            .chain(
                [
                    "sound on",
                    "turn on sound",
                    "turn on the sound",
                    "turn sound on",
                ]
                .map(String::from),
            )
            .collect(),
        "settings.sound.set",
        json!({ "output_muted": false }),
    );
    for (radio, cap, field) in [
        ("wifi", "settings.wifi.set", "wifi_on"),
        ("bluetooth", "settings.bluetooth.set", "bluetooth_on"),
    ] {
        for (on, verbs) in [
            (true, ["turn on", "enable", "switch on"]),
            (false, ["turn off", "disable", "switch off"]),
        ] {
            let word = if on { "on" } else { "off" };
            let mut p = vec![format!("{radio} {word}"), format!("the {radio} {word}")];
            for v in verbs {
                p.push(format!("{v} {radio}"));
                p.push(format!("{v} the {radio}"));
            }
            p.push(format!("turn {radio} {word}"));
            p.push(format!("turn the {radio} {word}"));
            let mut input = serde_json::Map::new();
            input.insert(field.to_owned(), on.into());
            add(p, cap, Value::Object(input));
        }
    }
    add(
        [
            "system info",
            "system information",
            "show system info",
            "show system information",
            "show me system info",
            "system details",
            "about this computer",
            "about this device",
            "battery",
            "battery level",
            "how much battery",
            "how much battery is left",
            "whats my battery",
            "whats the battery level",
        ]
        .map(String::from)
        .to_vec(),
        "os.system.info",
        json!({}),
    );
    for l in LOCATIONS {
        let mut p = Vec::new();
        for f in ["", " folder"] {
            for what in [
                "whats on my",
                "what is on my",
                "whats in my",
                "what is in my",
                "whats on the",
                "whats in the",
                "list my",
                "list the",
                "list",
                "show my",
                "show me my",
                "list files on my",
                "list files in my",
                "show files on my",
                "show files in my",
                "show me the files in my",
                "show me whats in my",
            ] {
                p.push(format!("{what} {l}{f}"));
            }
        }
        add(p, "fs.list_directory", json!({ "location": l }));
    }
    t
}

/// Settings set to a number said at the end ("volume 40", "set the
/// brightness to 60 percent"): the phrases before it, the capability, the
/// field and the range it takes (the manifests' own).
const NUMBERED: &[(&[&str], &str, &str, u64, u64)] = &[
    (
        &[
            "volume",
            "volume to",
            "set volume",
            "set volume to",
            "set the volume to",
            "change volume to",
            "change the volume to",
            "turn volume to",
            "turn the volume to",
            "sound to",
            "set sound to",
            "set the sound to",
        ],
        "settings.sound.set",
        "output_volume",
        0,
        100,
    ),
    (
        &[
            "mic volume",
            "microphone volume",
            "set mic volume to",
            "set the mic volume to",
            "set microphone volume to",
            "set the microphone volume to",
        ],
        "settings.sound.set",
        "input_volume",
        0,
        100,
    ),
    (
        &[
            "brightness",
            "brightness to",
            "screen brightness",
            "set brightness",
            "set brightness to",
            "set the brightness to",
            "set screen brightness to",
            "set the screen brightness to",
            "change brightness to",
            "change the brightness to",
        ],
        "settings.appearance.set",
        "brightness",
        1,
        100,
    ),
];

/// A numbered setting, when the request is one of those phrases and a
/// number in range. Out of range, it's left for the plan (and capd refuses).
fn numbered(asked: &str) -> Option<(&'static str, Value)> {
    let asked = asked.strip_suffix(" percent").unwrap_or(asked);
    let (before, n) = asked.rsplit_once(' ')?;
    let n: u64 = n.parse().ok()?;
    NUMBERED
        .iter()
        .find(|(phrases, ..)| phrases.contains(&before))
        .filter(|(.., min, max)| (*min..=*max).contains(&n))
        .map(|(_, cap, field, ..)| {
            let mut input = serde_json::Map::new();
            input.insert((*field).to_owned(), n.into());
            (*cap, Value::Object(input))
        })
}

/// The one step a request asks for, when it's a whole command in the table.
pub fn find(request: &str) -> Option<(&'static str, Value)> {
    let asked = normalize(request);
    table()
        .into_iter()
        .find(|(p, _, _)| *p == asked)
        .map(|(_, cap, input)| (cap, input))
        .or_else(|| numbered(&asked))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polite_words_and_punctuation_go() {
        assert_eq!(normalize("Can you, please, turn on Wi-Fi?"), "turn on wifi");
        assert_eq!(normalize("What's on my Desktop"), "whats on my desktop");
        assert_eq!(normalize("  mute   please  "), "mute");
        assert_eq!(
            normalize("I'd like to use dark mode, thanks"),
            "use dark mode"
        );
    }

    #[test]
    fn only_a_whole_request_matches() {
        assert!(find("dark mode").is_some());
        assert!(find("make a note about dark mode").is_none());
        assert!(find("dark mode and mute").is_none());
        assert!(find("mute the sound in an hour").is_none());
        assert!(find("").is_none());
    }

    #[test]
    fn no_phrase_means_two_things() {
        let mut seen = std::collections::BTreeMap::new();
        for (p, cap, input) in table() {
            let was = seen.insert(p.clone(), (cap, input.clone()));
            assert!(
                was.is_none_or(|w| w == (cap, input)),
                "{p} is in the table twice, differently"
            );
            assert_eq!(normalize(&p), p, "{p} wouldn't survive normalizing");
        }
    }

    /// The eval's direct requests all match as it says; no other request
    /// matches at all (ADR-0023).
    #[test]
    fn the_eval_agrees_with_the_table() {
        let eval: Value = serde_json::from_str(include_str!("../eval/ask.json")).unwrap();
        let cases = eval["cases"].as_array().unwrap();
        assert!(cases.len() > 20);
        for c in cases {
            let request = c["request"].as_str().unwrap();
            let got = find(request);
            if c["tier"] == "direct" {
                let (cap, input) = got.unwrap_or_else(|| panic!("{request} isn't direct"));
                assert_eq!(cap, c["capability"], "{request}");
                assert_eq!(input, c["input"], "{request}");
            } else {
                assert!(got.is_none(), "{request} shouldn't be direct: {got:?}");
            }
        }
    }

    #[test]
    fn a_number_at_the_end_sets_it_when_in_range() {
        assert_eq!(
            find("Set the volume to 40%"),
            Some(("settings.sound.set", json!({ "output_volume": 40 })))
        );
        assert_eq!(
            find("brightness 60 percent"),
            Some(("settings.appearance.set", json!({ "brightness": 60 })))
        );
        assert_eq!(
            find("mic volume 0"),
            Some(("settings.sound.set", json!({ "input_volume": 0 })))
        );
        assert!(find("brightness 0").is_none(), "below its range");
        assert!(find("volume 400").is_none());
        assert!(find("volume up").is_none());
        assert!(find("volume 40 and brightness 60").is_none());
    }

    /// Each numbered setting's field and range are the manifest's own.
    #[test]
    fn numbered_settings_match_the_manifests() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../providers/manifests");
        for (_, cap, field, min, max) in NUMBERED {
            let text = std::fs::read_to_string(format!("{dir}/{cap}.json")).unwrap();
            let m: Value = serde_json::from_str(&text).unwrap();
            let f = &m["input_schema"]["properties"][*field];
            assert_eq!(f["type"], "integer", "{cap} {field}");
            assert_eq!(f["minimum"], json!(min), "{cap} {field}");
            assert_eq!(f["maximum"], json!(max), "{cap} {field}");
        }
    }

    /// Every capability and field the table uses is in the shipped manifests,
    /// so a renamed field can't turn a direct command into a refused one.
    #[test]
    fn the_table_matches_the_manifests() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../providers/manifests");
        for (p, cap, input) in table() {
            let text = std::fs::read_to_string(format!("{dir}/{cap}.json"))
                .unwrap_or_else(|_| panic!("{p}: no manifest for {cap}"));
            let m: Value = serde_json::from_str(&text).unwrap();
            let props = &m["input_schema"]["properties"];
            for (k, v) in input.as_object().unwrap() {
                let field = &props[k];
                assert!(field.is_object(), "{p}: {cap} has no {k}");
                if let Some(values) = field["enum"].as_array() {
                    assert!(values.contains(v), "{p}: {v} isn't one of {cap}'s {k}");
                }
            }
            for r in m["input_schema"]["required"]
                .as_array()
                .into_iter()
                .flatten()
            {
                assert!(
                    input.get(r.as_str().unwrap()).is_some(),
                    "{p}: {cap} needs {r}"
                );
            }
        }
    }
}
