//! A strict subset of JSON Schema for capability inputs and outputs.
//!
//! Manifests may use only the keywords listed in `KEYWORDS`; anything else is
//! refused when the manifest loads, so a schema can never be silently weaker
//! than it looks. Objects are always closed: unknown properties are rejected.

use serde_json::{Map, Value};

const KEYWORDS: &[&str] = &[
    "type",
    "title",
    "description",
    "properties",
    "required",
    "additionalProperties",
    "items",
    "enum",
    "minLength",
    "maxLength",
    "minimum",
    "maximum",
    "maxItems",
    "x-handle",
    "x-filename",
    "x-format",
];

/// Formats `x-format` can name, each checked by code rather than a pattern.
const FORMATS: &[&str] = &["ssh-url", "git-branch", "desktop-id"];

const TYPES: &[&str] = &["object", "array", "string", "integer", "number", "boolean"];

/// Handle kinds a schema may ask for.
pub const HANDLE_KINDS: &[&str] = &["file:read"];

/// Checks that `schema` uses only the supported subset.
pub fn check(schema: &Value) -> Result<(), String> {
    check_at(schema, "")
}

fn check_at(schema: &Value, at: &str) -> Result<(), String> {
    let s = schema
        .as_object()
        .ok_or_else(|| format!("schema{at}: must be an object"))?;
    for key in s.keys() {
        if !KEYWORDS.contains(&key.as_str()) {
            return Err(format!("schema{at}: unsupported keyword `{key}`"));
        }
    }
    if let Some(kind) = s.get("x-handle") {
        let ok = kind.as_str().is_some_and(|k| HANDLE_KINDS.contains(&k));
        if !ok {
            return Err(format!("schema{at}: unknown x-handle kind"));
        }
        if s.len() > 3
            || s.keys()
                .any(|k| !["x-handle", "title", "description"].contains(&k.as_str()))
        {
            return Err(format!(
                "schema{at}: x-handle can't be combined with other keywords"
            ));
        }
        return Ok(());
    }
    let ty = s
        .get("type")
        .and_then(Value::as_str)
        .filter(|t| TYPES.contains(t))
        .ok_or_else(|| format!("schema{at}: `type` must be one of {}", TYPES.join(", ")))?;

    for key in ["minLength", "maxLength", "maxItems"] {
        if let Some(v) = s.get(key)
            && v.as_u64().is_none()
        {
            return Err(format!(
                "schema{at}: `{key}` must be a non-negative integer"
            ));
        }
    }
    for key in ["minimum", "maximum"] {
        if let Some(v) = s.get(key)
            && !v.is_number()
        {
            return Err(format!("schema{at}: `{key}` must be a number"));
        }
    }
    if let Some(e) = s.get("enum")
        && e.as_array().is_none_or(Vec::is_empty)
    {
        return Err(format!("schema{at}: `enum` must be a non-empty array"));
    }
    if let Some(f) = s.get("x-filename")
        && (f != &Value::Bool(true) || ty != "string")
    {
        return Err(format!(
            "schema{at}: `x-filename` must be `true`, on a string"
        ));
    }
    if let Some(f) = s.get("x-format")
        && (f.as_str().is_none_or(|f| !FORMATS.contains(&f)) || ty != "string")
    {
        return Err(format!(
            "schema{at}: `x-format` must be one of {}, on a string",
            FORMATS.join(", ")
        ));
    }
    if let Some(extra) = s.get("additionalProperties")
        && extra != &Value::Bool(false)
    {
        return Err(format!(
            "schema{at}: `additionalProperties` may only be false"
        ));
    }

    match ty {
        "object" => {
            let empty = Map::new();
            let props = match s.get("properties") {
                None => &empty,
                Some(p) => p
                    .as_object()
                    .ok_or_else(|| format!("schema{at}: `properties` must be an object"))?,
            };
            for (name, sub) in props {
                check_at(sub, &format!("{at}/{name}"))?;
            }
            if let Some(req) = s.get("required") {
                let req = req
                    .as_array()
                    .ok_or_else(|| format!("schema{at}: `required` must be an array"))?;
                for r in req {
                    let name = r
                        .as_str()
                        .ok_or_else(|| format!("schema{at}: `required` must list names"))?;
                    if !props.contains_key(name) {
                        return Err(format!("schema{at}: required `{name}` isn't a property"));
                    }
                }
            }
        }
        "array" => {
            let items = s
                .get("items")
                .ok_or_else(|| format!("schema{at}: arrays need `items`"))?;
            check_at(items, &format!("{at}/items"))?;
        }
        _ => {}
    }
    Ok(())
}

/// The handle index in a handle reference `{"$handle": n}`.
pub fn handle_ref(value: &Value) -> Option<usize> {
    let o = value.as_object()?;
    if o.len() != 1 {
        return None;
    }
    usize::try_from(o.get("$handle")?.as_u64()?).ok()
}

/// Whether `name` is a single, ordinary file name.
pub fn is_filename(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && name != "."
        && name != ".."
        && !name.contains(['/', '\0'])
}

/// Validates `value` against a schema that has passed `check`.
pub fn validate(schema: &Value, value: &Value) -> Result<(), String> {
    validate_at(schema, value, "")
}

fn validate_at(schema: &Value, value: &Value, at: &str) -> Result<(), String> {
    let s = schema.as_object().expect("schema checked at load");
    let here = if at.is_empty() { "input" } else { at };

    if s.contains_key("x-handle") {
        return match handle_ref(value) {
            Some(_) => Ok(()),
            None => Err(format!("{here}: expected a handle {{\"$handle\": n}}")),
        };
    }
    if let Some(allowed) = s.get("enum").and_then(Value::as_array)
        && !allowed.contains(value)
    {
        let list: Vec<String> = allowed.iter().map(short).collect();
        return Err(format!("{here}: must be one of {}", list.join(", ")));
    }

    match s["type"].as_str().expect("schema checked at load") {
        "object" => {
            let o = value
                .as_object()
                .ok_or_else(|| format!("{here}: expected an object"))?;
            let empty = Map::new();
            let props = s
                .get("properties")
                .and_then(Value::as_object)
                .unwrap_or(&empty);
            if let Some(req) = s.get("required").and_then(Value::as_array) {
                for name in req.iter().filter_map(Value::as_str) {
                    if !o.contains_key(name) {
                        return Err(format!("{at}/{name}: required"));
                    }
                }
            }
            for (name, v) in o {
                let sub = props
                    .get(name)
                    .ok_or_else(|| format!("{at}/{}: unexpected property", clip(name)))?;
                validate_at(sub, v, &format!("{at}/{name}"))?;
            }
        }
        "array" => {
            let a = value
                .as_array()
                .ok_or_else(|| format!("{here}: expected an array"))?;
            if let Some(max) = s.get("maxItems").and_then(Value::as_u64)
                && a.len() as u64 > max
            {
                return Err(format!("{here}: at most {max} items"));
            }
            for (i, v) in a.iter().enumerate() {
                validate_at(&s["items"], v, &format!("{at}/{i}"))?;
            }
        }
        "string" => {
            let text = value
                .as_str()
                .ok_or_else(|| format!("{here}: expected a string"))?;
            let len = text.chars().count() as u64;
            if let Some(min) = s.get("minLength").and_then(Value::as_u64)
                && len < min
            {
                return Err(format!("{here}: at least {min} characters"));
            }
            if let Some(max) = s.get("maxLength").and_then(Value::as_u64)
                && len > max
            {
                return Err(format!("{here}: at most {max} characters"));
            }
            if s.contains_key("x-filename") && !is_filename(text) {
                return Err(format!(
                    "{here}: must be a single name, without `/`, `.` or `..`"
                ));
            }
            match s.get("x-format").and_then(Value::as_str) {
                Some("ssh-url") if !is_ssh_url(text) => {
                    return Err(format!(
                        "{here}: must be an SSH URL (ssh://host/path or user@host:path)"
                    ));
                }
                Some("git-branch") if !is_git_branch(text) => {
                    return Err(format!("{here}: not a usable branch name"));
                }
                Some("desktop-id") if !is_desktop_id(text) => {
                    return Err(format!(
                        "{here}: must be an app's desktop id, such as firefox.desktop"
                    ));
                }
                _ => {}
            }
        }
        "integer" => {
            if value.as_i64().is_none() && value.as_u64().is_none() {
                return Err(format!("{here}: expected an integer"));
            }
            check_range(s, value, here)?;
        }
        "number" => {
            if !value.is_number() {
                return Err(format!("{here}: expected a number"));
            }
            check_range(s, value, here)?;
        }
        "boolean" => {
            if !value.is_boolean() {
                return Err(format!("{here}: expected true or false"));
            }
        }
        _ => unreachable!("schema checked at load"),
    }
    Ok(())
}

fn check_range(s: &Map<String, Value>, value: &Value, here: &str) -> Result<(), String> {
    let n = value.as_f64().unwrap_or(f64::NAN);
    if let Some(min) = s.get("minimum").and_then(Value::as_f64)
        && n < min
    {
        return Err(format!("{here}: at least {min}"));
    }
    if let Some(max) = s.get("maximum").and_then(Value::as_f64)
        && n > max
    {
        return Err(format!("{here}: at most {max}"));
    }
    Ok(())
}

/// A value shortened for an error message, so errors never echo large input.
fn short(v: &Value) -> String {
    clip(&v.to_string()).to_owned()
}

fn clip(text: &str) -> &str {
    match text.char_indices().nth(40) {
        Some((i, _)) => &text[..i],
        None => text,
    }
}

/// An SSH URL git can push to: `ssh://[user@]host[:port]/path` or
/// `user@host:path`. Nothing that git or ssh could read as an option, another
/// transport (`ext::`, `file://`) or a local path.
pub fn is_ssh_url(url: &str) -> bool {
    fn word(s: &str) -> bool {
        !s.is_empty()
            && !s.starts_with(['-', '.'])
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    }
    fn host(s: &str) -> bool {
        word(s) && !s.contains("..") && !s.contains('_')
    }
    fn path(s: &str) -> bool {
        !s.is_empty()
            && !s.starts_with('-')
            && s.chars().all(|c| {
                c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/' | '~' | '+')
            })
    }
    if url.len() > 300 {
        return false;
    }
    if let Some(rest) = url.strip_prefix("ssh://") {
        let Some((authority, p)) = rest.split_once('/') else {
            return false;
        };
        let (user, hostport) = match authority.split_once('@') {
            Some((u, h)) => (Some(u), h),
            None => (None, authority),
        };
        let (h, port) = match hostport.split_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (hostport, None),
        };
        let port_ok = port
            .is_none_or(|p| (1..=5).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()));
        return user.is_none_or(word) && host(h) && port_ok && path(p);
    }
    let Some((user, rest)) = url.split_once('@') else {
        return false;
    };
    let Some((h, p)) = rest.split_once(':') else {
        return false;
    };
    word(user) && host(h) && path(p)
}

/// An app's desktop id, as its `.desktop` file is named: `firefox.desktop`,
/// `org.wixzel.Files.desktop`. Letters, digits, `.`, `_` and `-` only, so
/// nothing a program could read as a path, an option or a shell word
/// (ADR-0020).
pub fn is_desktop_id(id: &str) -> bool {
    id.len() > ".desktop".len()
        && id.len() <= 255
        && id.ends_with(".desktop")
        && id.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// A branch name git accepts and nothing reads as an option or a range.
pub fn is_git_branch(name: &str) -> bool {
    (1..=200).contains(&name.len())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/'))
        && !name.starts_with('-')
        && !name.contains("..")
        && name.split('/').all(|part| {
            !part.is_empty()
                && !part.starts_with('.')
                && !part.ends_with('.')
                && !part.ends_with(".lock")
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_urls_and_branches_are_checked_by_code() {
        for good in [
            "git@github.com:wixzel/wixzel-os.git",
            "ssh://git@github.com/wixzel/wixzel-os.git",
            "ssh://me@127.0.0.1:2222/tmp/remote.git",
        ] {
            assert!(is_ssh_url(good), "{good}");
        }
        for bad in [
            "-oProxyCommand=touch /tmp/x",
            "ext::sh -c touch% /tmp/x",
            "file:///tmp/x",
            "/tmp/x",
            "https://github.com/a/b",
            "git@github.com:-u x",
            "ssh://-oProxyCommand=x/y",
            "ssh://git@host:22x/y",
            "git@host:a b",
            "git@ho..st:x",
        ] {
            assert!(!is_ssh_url(bad), "{bad}");
        }
        for good in ["main", "feature/x-1", "v1.2"] {
            assert!(is_git_branch(good), "{good}");
        }
        for bad in [
            "", "--force", "a..b", "x.lock", ".hidden", "a//b", "a/", "+main", "a b", "HEAD@{1}",
        ] {
            assert!(!is_git_branch(bad), "{bad}");
        }
    }

    #[test]
    fn desktop_ids_are_checked_by_code() {
        for good in [
            "firefox.desktop",
            "org.wixzel.Files.desktop",
            "_x-y.desktop",
        ] {
            assert!(is_desktop_id(good), "{good}");
        }
        for bad in [
            "",
            ".desktop",
            "firefox",
            "-x.desktop",
            ".x.desktop",
            "../x.desktop",
            "a/b.desktop",
            "x;rm -rf ~.desktop",
            "$(id).desktop",
            "a b.desktop",
        ] {
            assert!(!is_desktop_id(bad), "{bad}");
        }
        let s = json!({"type": "string", "x-format": "desktop-id", "maxLength": 255});
        check(&s).unwrap();
        validate(&s, &json!("firefox.desktop")).unwrap();
        assert!(validate(&s, &json!("$(id).desktop")).is_err());
    }
    use serde_json::json;

    fn folder_schema() -> Value {
        json!({
            "type": "object",
            "properties": {
                "location": { "type": "string", "enum": ["desktop", "documents"] },
                "name": { "type": "string", "x-filename": true, "maxLength": 255 }
            },
            "required": ["location", "name"]
        })
    }

    #[test]
    fn accepts_valid_input() {
        let s = folder_schema();
        check(&s).unwrap();
        validate(&s, &json!({"location": "desktop", "name": "Aqeel"})).unwrap();
    }

    #[test]
    fn rejects_unknown_keywords() {
        let err = check(&json!({"type": "string", "pattern": ".*"})).unwrap_err();
        assert!(err.contains("pattern"), "{err}");
        assert!(check(&json!({"type": "object", "additionalProperties": true})).is_err());
    }

    #[test]
    fn objects_are_closed() {
        let s = folder_schema();
        let err = validate(
            &s,
            &json!({"location": "desktop", "name": "a", "path": "/etc"}),
        )
        .unwrap_err();
        assert!(err.contains("unexpected property"), "{err}");
    }

    #[test]
    fn enforces_enum_required_and_types() {
        let s = folder_schema();
        assert!(validate(&s, &json!({"location": "root", "name": "a"})).is_err());
        assert!(validate(&s, &json!({"location": "desktop"})).is_err());
        assert!(validate(&s, &json!({"location": "desktop", "name": 5})).is_err());
    }

    #[test]
    fn filenames_cant_traverse() {
        let s = folder_schema();
        for bad in ["..", ".", "../x", "a/b", "", "a\0b"] {
            assert!(
                validate(&s, &json!({"location": "desktop", "name": bad})).is_err(),
                "{bad:?} was accepted"
            );
        }
        validate(&s, &json!({"location": "desktop", "name": ".notes"})).unwrap();
    }

    #[test]
    fn handles_are_references_not_paths() {
        let s = json!({"type": "object", "properties": {"file": {"x-handle": "file:read"}}});
        check(&s).unwrap();
        validate(&s, &json!({"file": {"$handle": 0}})).unwrap();
        assert!(validate(&s, &json!({"file": "/home/aqeel/.ssh/id_ed25519"})).is_err());
        assert!(validate(&s, &json!({"file": {"$handle": 0, "path": "x"}})).is_err());
    }

    #[test]
    fn errors_dont_echo_long_input() {
        let s = folder_schema();
        let long = "x".repeat(10_000);
        let err = validate(
            &s,
            &json!({"location": "desktop", "name": "a", long.clone(): 1}),
        )
        .unwrap_err();
        assert!(err.len() < 200);
    }
}
