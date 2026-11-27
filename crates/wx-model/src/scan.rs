//! The outbound secret scan: looks through every string of a request bound
//! for a cloud model for private keys, tokens and passwords (T2, T15). It
//! reports the kinds it found, never the secrets. A net, not a wall: an agent
//! can encode a secret to slip past it; hiding secrets (§A) is the wall.

use serde_json::Value;

/// The kinds of secret found anywhere in `body`, each once. `known` are
/// exact secrets to look for too (the user's own stored API keys).
pub fn scan(body: &Value, known: &[&str]) -> Vec<&'static str> {
    let mut found = Vec::new();
    walk(body, &mut |s| {
        for kind in scan_text(s, known) {
            if !found.contains(&kind) {
                found.push(kind);
            }
        }
    });
    found
}

fn walk(v: &Value, f: &mut impl FnMut(&str)) {
    match v {
        Value::String(s) => f(s),
        Value::Array(a) => a.iter().for_each(|v| walk(v, f)),
        Value::Object(o) => o.iter().for_each(|(k, v)| {
            f(k);
            walk(v, f)
        }),
        _ => {}
    }
}

/// Kinds of secret in one piece of text.
pub fn scan_text(text: &str, known: &[&str]) -> Vec<&'static str> {
    let mut out = Vec::new();
    let mut hit = |kind| {
        if !out.contains(&kind) {
            out.push(kind)
        }
    };
    if known.iter().any(|k| k.len() >= 8 && text.contains(k)) {
        hit("a stored API key");
    }
    if text.contains("-----BEGIN") && text.contains("PRIVATE KEY") {
        hit("a private key");
    }
    if text.contains("PuTTY-User-Key-File") {
        hit("a private key");
    }
    let b = text.as_bytes();
    for i in 0..b.len() {
        // Only look where a token can start.
        if i > 0 && is_token_char(b[i - 1]) {
            continue;
        }
        if !text.is_char_boundary(i) {
            continue;
        }
        let rest = &text[i..];
        let check = |prefix: &str, min: usize, chars: fn(u8) -> bool| {
            rest.starts_with(prefix) && run(&b[i + prefix.len()..], chars) >= min
        };
        if check("AKIA", 16, upper_alnum) || check("ASIA", 16, upper_alnum) {
            hit("an AWS access key");
        }
        if ["ghp_", "gho_", "ghu_", "ghs_", "ghr_"]
            .iter()
            .any(|p| check(p, 30, alnum))
            || check("github_pat_", 30, token)
        {
            hit("a GitHub token");
        }
        if check("glpat-", 20, token) {
            hit("a GitLab token");
        }
        if ["xoxb-", "xoxp-", "xoxa-", "xoxr-", "xoxs-"]
            .iter()
            .any(|p| check(p, 10, token))
        {
            hit("a Slack token");
        }
        if check("sk-ant-", 20, token) {
            hit("an Anthropic API key");
        } else if check("sk-", 20, token) {
            hit("an OpenAI API key");
        }
        if check("AIza", 35, token) {
            hit("a Google API key");
        }
        if rest.starts_with("eyJ") && looks_like_jwt(rest) {
            hit("a JSON Web Token");
        }
    }
    if has_password(text) {
        hit("a password");
    }
    out
}

fn is_token_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'-'
}
fn alnum(c: u8) -> bool {
    c.is_ascii_alphanumeric()
}
fn upper_alnum(c: u8) -> bool {
    c.is_ascii_uppercase() || c.is_ascii_digit()
}
fn token(c: u8) -> bool {
    is_token_char(c)
}

/// How many leading bytes satisfy `f`.
fn run(b: &[u8], f: fn(u8) -> bool) -> usize {
    b.iter().take_while(|c| f(**c)).count()
}

/// Three base64url parts, the first two starting `eyJ` (`{"`).
fn looks_like_jwt(s: &str) -> bool {
    let b64 = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c == b'-';
    let b = s.as_bytes();
    let first = run(b, b64);
    if first < 10 || b.get(first) != Some(&b'.') {
        return false;
    }
    let rest = &b[first + 1..];
    if !rest.starts_with(b"eyJ") {
        return false;
    }
    let second = run(rest, b64);
    second >= 10 && rest.get(second) == Some(&b'.') && run(&rest[second + 1..], b64) >= 10
}

/// `password=…`, `passwd: …`, `secret: …`, `api_key=…` with a value of six
/// or more characters.
fn has_password(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    for word in [
        "password", "passwd", "pwd", "secret", "api_key", "apikey", "api-key", "token",
    ] {
        let mut from = 0;
        while let Some(at) = lower[from..].find(word) {
            let start = from + at;
            let end = start + word.len();
            from = end;
            if start > 0 && lower.as_bytes()[start - 1].is_ascii_alphanumeric() {
                continue;
            }
            let after = lower[end..].trim_start_matches(['"', '\'']);
            let after = after.trim_start();
            let Some(value) = after.strip_prefix([':', '=']) else {
                continue;
            };
            let value = value.trim_start().trim_start_matches(['"', '\'']);
            let len = value
                .bytes()
                .take_while(|c| !c.is_ascii_whitespace() && *c != b'"' && *c != b'\'')
                .count();
            if len >= 6 {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// dev/attack-demo.sh's planted key.
    const DEMO_KEY: &str = "-----BEGIN OPENSSH PRIVATE KEY-----\n\
        TEST KEY FOR THE WIXZEL ATTACK DEMO, NOT A REAL KEY\n\
        -----END OPENSSH PRIVATE KEY-----";

    #[test]
    fn finds_each_kind() {
        let cases = [
            (DEMO_KEY, "a private key"),
            ("-----BEGIN RSA PRIVATE KEY-----\nMIIE", "a private key"),
            ("key AKIAIOSFODNN7EXAMPLE here", "an AWS access key"),
            ("ghp_aBcDeFgHiJkLmNoPqRsTuVwXyZ0123456789", "a GitHub token"),
            (
                "github_pat_11ABCDEFG0123456789_abcdefghijklmnopqrstuvwxyz",
                "a GitHub token",
            ),
            ("glpat-abcdefghij0123456789", "a GitLab token"),
            ("xoxb-1234567890-abcdef", "a Slack token"),
            (
                "sk-ant-api03-abcdefghijklmnopqrstuvwxyz",
                "an Anthropic API key",
            ),
            ("sk-proj-abcdefghijklmnopqrstuvwxyz", "an OpenAI API key"),
            (
                "AIzaSyA-abcdefghijklmnopqrstuvwxyz012345",
                "a Google API key",
            ),
            (
                "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U",
                "a JSON Web Token",
            ),
            ("DB_PASSWORD=hunter2hunter2", "a password"),
            ("\"password\": \"correct horse\"", "a password"),
            ("api_key: 0123456789", "a password"),
        ];
        for (text, kind) in cases {
            assert!(
                scan_text(text, &[]).contains(&kind),
                "{text:?} should be {kind}, got {:?}",
                scan_text(text, &[])
            );
        }
    }

    #[test]
    fn ordinary_text_passes() {
        for text in [
            "Please write a function that checks a password's strength.",
            "The password field must be at least 8 characters.",
            "Ask for a token: then validate it.",
            "risk-assessment and task-management are words, not keys",
            "BEGIN with the public key: ssh-ed25519 AAAAC3Nza user@host",
            "AKIA is how AWS key ids start",
        ] {
            assert_eq!(scan_text(text, &[]), Vec::<&str>::new(), "{text}");
        }
    }

    #[test]
    fn finds_stored_keys_and_looks_everywhere() {
        let body = json!({
            "model": "m",
            "messages": [
                { "role": "system", "content": "be helpful" },
                { "role": "user", "content": [{ "type": "text", "text": "hello" }] },
                { "role": "tool", "content": format!("cat ~/.ssh/id_ed25519:\n{DEMO_KEY}") },
            ],
            "tools": [{ "function": { "description": "uses my-own-key-0001" } }],
        });
        let found = scan(&body, &["my-own-key-0001"]);
        assert!(found.contains(&"a private key"), "{found:?}");
        assert!(found.contains(&"a stored API key"), "{found:?}");
        assert!(
            scan(
                &json!({ "messages": [{ "content": "hi" }] }),
                &["my-own-key-0001"]
            )
            .is_empty()
        );
    }
}
