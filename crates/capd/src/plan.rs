//! Plans (docs/milestones/m2-orchestrator.md): a list of capability calls,
//! where a later step's input may take an earlier step's output, mix it with
//! literal text (`$concat`), or repeat over a list an earlier step found
//! (`for_each` and `$item`). This module checks a plan's shape and its
//! references and fills them in; the broker checks capabilities, schemas and
//! policy, asks the user and runs it.

use serde_json::{Map, Value, json};

use crate::manifest::EffectClass;

/// Most steps in one plan.
pub const MAX_STEPS: usize = 16;
/// Most plans one task keeps.
pub const MAX_PLANS: usize = 8;
/// Most times one step repeats.
pub const MAX_EACH: usize = 50;
/// Most calls one plan makes, repetitions included.
pub const MAX_CALLS: usize = 100;
/// Most parts in one `$concat`.
pub const MAX_PARTS: usize = 16;
/// Most conditions in one `for_each`'s `where`.
pub const MAX_WHERE: usize = 4;
/// Longest string a `$concat` makes, in bytes.
pub const MAX_FILLED: usize = 32 * 1024;
/// Most bytes of step outputs `plan.run` sends back; past it, the reply
/// leaves the outputs out so it still fits in one message.
pub const REPLY_BUDGET: usize = 48 * 1024;
/// Longest text a condition compares with.
const MAX_WHERE_TEXT: usize = 100;
/// Longest JSON pointer in a reference.
const MAX_POINTER: usize = 256;
/// What stands in for a reference while the input is checked at submit.
const PLACEHOLDER: &str = "x";

#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub capability: String,
    pub input: Value,
    pub for_each: Option<ForEach>,
}

/// A step's `for_each`: repeat once per element of the array at `path` in
/// step `step`'s output, keeping the elements every condition holds for.
#[derive(Debug, Clone, PartialEq)]
pub struct ForEach {
    pub step: usize,
    pub path: String,
    pub conditions: Vec<Condition>,
    /// As the plan gave it: hashed and shown.
    pub raw: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Condition {
    pub path: String,
    pub test: Test,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Test {
    Equals,
    EndsWith,
    Contains,
}

impl Test {
    const ALL: [(&'static str, Test); 3] = [
        ("equals", Test::Equals),
        ("ends_with", Test::EndsWith),
        ("contains", Test::Contains),
    ];

    /// Whether `value` passes, ignoring case and a trailing `/` on either
    /// side: listings show a folder as "New Folder/" (R2.61), so a model
    /// copying that must still match the entry's name.
    fn holds(self, value: &str, text: &str) -> bool {
        let fold = |s: &str| s.trim_end_matches('/').to_lowercase();
        let (v, t) = (fold(value), fold(text));
        match self {
            Test::Equals => v == t,
            Test::EndsWith => v.ends_with(&t),
            Test::Contains => v.contains(&t),
        }
    }

    fn words(self) -> &'static str {
        match self {
            Test::Equals => "is",
            Test::EndsWith => "ends with",
            Test::Contains => "contains",
        }
    }
}

/// A plan a task submitted.
#[derive(Debug, Clone)]
pub struct Plan {
    pub steps: Vec<Step>,
    pub class: EffectClass,
    pub needs_approval: bool,
    pub ran: bool,
    /// Sink values the user didn't vouch for (m3-provenance.md).
    pub flags: Vec<Value>,
}

fn pointer_ok(p: &str) -> bool {
    (p.is_empty() || p.starts_with('/')) && p.len() <= MAX_POINTER
}

/// The steps of `plan.submit`'s params, which must be exactly `{steps}`.
pub fn parse(params: &Value) -> Result<Vec<Step>, String> {
    let shape = "params are {steps: [{capability, input, for_each?}, …]}";
    let p = params.as_object().ok_or(shape)?;
    if p.keys().any(|k| k != "steps") {
        return Err(shape.into());
    }
    let list = p.get("steps").and_then(Value::as_array).ok_or(shape)?;
    if list.is_empty() || list.len() > MAX_STEPS {
        return Err(format!("a plan has 1 to {MAX_STEPS} steps"));
    }
    list.iter()
        .enumerate()
        .map(|(n, s)| {
            let o = s
                .as_object()
                .filter(|o| {
                    o.keys()
                        .all(|k| k == "capability" || k == "input" || k == "for_each")
                })
                .ok_or(format!(
                    "step {n}: a step is {{capability, input}}, with for_each if it repeats"
                ))?;
            let capability = o
                .get("capability")
                .and_then(Value::as_str)
                .filter(|c| !c.is_empty() && c.len() <= 128)
                .ok_or(format!("step {n}: capability is missing"))?;
            let for_each = o
                .get("for_each")
                .map(parse_for_each)
                .transpose()
                .map_err(|e| format!("step {n}: {e}"))?;
            Ok(Step {
                capability: capability.to_owned(),
                input: o.get("input").cloned().unwrap_or(Value::Null),
                for_each,
            })
        })
        .collect()
}

/// `{"$step": N, "path": "/pointer", "where": [{path, equals|ends_with|contains}]}`.
fn parse_for_each(v: &Value) -> Result<ForEach, String> {
    let bad = || {
        "for_each is {\"$step\": N, \"path\": \"/pointer\", \"where\": [{\"path\", \
         \"equals\" | \"ends_with\" | \"contains\": text}]} (where is optional)"
            .to_owned()
    };
    let o = v.as_object().ok_or_else(bad)?;
    if o.keys()
        .any(|k| k != "$step" && k != "path" && k != "where")
    {
        return Err(bad());
    }
    let step = o.get("$step").and_then(Value::as_u64).ok_or_else(bad)?;
    let path = o
        .get("path")
        .and_then(Value::as_str)
        .filter(|p| pointer_ok(p))
        .ok_or_else(bad)?;
    let list = match o.get("where") {
        None => Vec::new(),
        Some(w) => w.as_array().ok_or_else(bad)?.clone(),
    };
    if list.len() > MAX_WHERE {
        return Err(format!("for_each has at most {MAX_WHERE} conditions"));
    }
    let conditions = list
        .iter()
        .map(|c| {
            let c = c.as_object().filter(|c| c.len() == 2).ok_or_else(bad)?;
            let path = c
                .get("path")
                .and_then(Value::as_str)
                .filter(|p| pointer_ok(p))
                .ok_or_else(bad)?;
            let (test, text) = Test::ALL
                .iter()
                .find_map(|(name, t)| c.get(*name).map(|v| (*t, v)))
                .ok_or_else(bad)?;
            let text = text
                .as_str()
                .filter(|t| t.chars().count() <= MAX_WHERE_TEXT)
                .ok_or(format!(
                    "a condition's text is a string of up to {MAX_WHERE_TEXT} characters"
                ))?;
            Ok(Condition {
                path: path.to_owned(),
                test,
                text: text.to_owned(),
            })
        })
        .collect::<Result<_, String>>()?;
    Ok(ForEach {
        step: usize::try_from(step).unwrap_or(usize::MAX),
        path: path.to_owned(),
        conditions,
        raw: v.clone(),
    })
}

/// A step as JSON: what the plan's id covers.
fn step_json(s: &Step) -> Value {
    let mut v = json!({ "capability": s.capability, "input": s.input });
    if let Some(f) = &s.for_each {
        v["for_each"] = f.raw.clone();
    }
    v
}

/// A step as the user sees it: with `repeats`, capd's own words for its
/// `for_each`.
pub fn shown(s: &Step) -> Value {
    let mut v = step_json(s);
    if let Some(f) = &s.for_each {
        v["repeats"] = describe_each(f).into();
    }
    v
}

/// "Repeats for each item in step 1's /entries where /name ends with ".pdf"
/// (at most 50 times)": steps counted from 1, as the user sees them.
pub fn describe_each(f: &ForEach) -> String {
    let at = |p: &str| {
        if p.is_empty() {
            "the item".to_owned()
        } else {
            p.to_owned()
        }
    };
    let list = if f.path.is_empty() {
        format!("step {}'s output", f.step + 1)
    } else {
        format!("step {}'s {}", f.step + 1, f.path)
    };
    let mut text = format!("Repeats for each item in {list}");
    for (i, c) in f.conditions.iter().enumerate() {
        text.push_str(if i == 0 { " where " } else { " and " });
        text.push_str(&format!(
            "{} {} {}",
            at(&c.path),
            c.test.words(),
            Value::from(c.text.as_str())
        ));
    }
    text.push_str(&format!(" (at most {MAX_EACH} times)"));
    text
}

/// The plan's id: the SHA-256 of its steps' JSON. Object keys are sorted,
/// so the same plan always has the same id.
pub fn id(steps: &[Step]) -> String {
    let list: Vec<Value> = steps.iter().map(step_json).collect();
    crate::sha256_hex(Value::Array(list).to_string().as_bytes())
}

/// The value forms a plan's input may hold.
enum Form<'a> {
    /// `{"$step": N, "path": "/pointer"}`
    Step(usize, &'a str),
    /// `{"$context": "ctx_…", "path": "/pointer"}` (m3-provenance.md)
    Context(&'a str, &'a str),
    /// `{"$item": "/pointer"}`: the element a repeated step acts on.
    Item(&'a str),
    /// `{"$concat": [part, …]}`
    Concat(&'a [Value]),
}

/// The form `v` is, if it's one. `Some(Err)` is an object that names a form
/// (a key starting with `$`) but isn't a well-formed one.
fn form(v: &Value) -> Option<Result<Form<'_>, String>> {
    let o = v.as_object()?;
    if !o.keys().any(|k| k.starts_with('$')) {
        return None;
    }
    if o.contains_key("$step") {
        let (Some(step), Some(path), 2) = (
            o.get("$step").and_then(Value::as_u64),
            o.get("path").and_then(Value::as_str),
            o.len(),
        ) else {
            return malformed("a reference");
        };
        if !pointer_ok(path) {
            return malformed("a reference");
        }
        return Some(Ok(Form::Step(
            usize::try_from(step).unwrap_or(usize::MAX),
            path,
        )));
    }
    if o.contains_key("$context") {
        let (Some(id), Some(path), 2) = (
            o.get("$context").and_then(Value::as_str),
            o.get("path").and_then(Value::as_str),
            o.len(),
        ) else {
            return malformed("a context reference");
        };
        if id.is_empty() || id.len() > 64 || !path.starts_with('/') || path.len() > MAX_POINTER {
            return malformed("a context reference");
        }
        return Some(Ok(Form::Context(id, path)));
    }
    if o.contains_key("$item") {
        return match (o.get("$item").and_then(Value::as_str), o.len()) {
            (Some(p), 1) if pointer_ok(p) => Some(Ok(Form::Item(p))),
            _ => malformed("an item value"),
        };
    }
    if o.contains_key("$concat") {
        return match (o.get("$concat").and_then(Value::as_array), o.len()) {
            (Some(parts), 1) if (1..=MAX_PARTS).contains(&parts.len()) => {
                Some(Ok(Form::Concat(parts)))
            }
            _ => malformed("a $concat"),
        };
    }
    Some(Err(
        "an object whose key starts with $ must be a $step, $context, $item or $concat value"
            .into(),
    ))
}

fn malformed<'a>(what: &str) -> Option<Result<Form<'a>, String>> {
    Some(Err(format!("{what} is exactly {}", shape_of(what))))
}

fn shape_of(what: &str) -> &'static str {
    match what {
        "a reference" => "{\"$step\": N, \"path\": \"/pointer\"}",
        "a context reference" => "{\"$context\": ID, \"path\": \"/pointer\"}",
        "an item value" => "{\"$item\": \"/pointer\"}, in a step with for_each",
        _ => "{\"$concat\": [text or reference, …]} with 1 to 16 parts",
    }
}

/// Checks a context reference at submit: readable, and a string there.
pub type ContextCheck<'a> = &'a dyn Fn(&str, &str) -> Result<(), String>;
/// Reads a context reference's value at run time.
pub type ContextValue<'a> = &'a dyn Fn(&str, &str) -> Result<Value, String>;
/// A context item's trust label, by id.
pub type ContextTrust<'a> = &'a dyn Fn(&str) -> String;

/// Every reference in `input`, step, item or context.
enum Ref<'a> {
    Step(usize),
    Context(&'a str),
    Item,
}

fn refs<'a>(input: &'a Value, out: &mut Vec<Ref<'a>>) {
    match form(input) {
        Some(Ok(Form::Step(step, _))) => out.push(Ref::Step(step)),
        Some(Ok(Form::Context(id, _))) => out.push(Ref::Context(id)),
        Some(Ok(Form::Item(_))) => out.push(Ref::Item),
        Some(Ok(Form::Concat(parts))) => parts.iter().for_each(|v| refs(v, out)),
        Some(Err(_)) => {}
        None => match input {
            Value::Object(o) => o.values().for_each(|v| refs(v, out)),
            Value::Array(a) => a.iter().for_each(|v| refs(v, out)),
            _ => {}
        },
    }
}

/// Whether a step's output is untrusted: its capability says so, anything
/// untrusted flows into its input, or it repeats over an untrusted list.
pub fn output_untrusted(
    step: &Step,
    capability_untrusted: bool,
    untrusted: &[bool],
    trust: ContextTrust,
) -> bool {
    let each = step.for_each.as_ref().map(|f| f.step);
    let step_untrusted = |n: usize| untrusted.get(n).copied().unwrap_or(true);
    let mut all = Vec::new();
    refs(&step.input, &mut all);
    capability_untrusted
        || each.is_some_and(step_untrusted)
        || all.iter().any(|r| match r {
            Ref::Step(n) => step_untrusted(*n),
            Ref::Context(id) => trust(id) != "user_entered",
            Ref::Item => each.is_none_or(step_untrusted),
        })
}

/// What `sink_flags` needs to judge one value.
struct Judge<'a> {
    request: String,
    untrusted: &'a [bool],
    names: &'a [&'a str],
    each: Option<usize>,
    trust: ContextTrust<'a>,
}

impl Judge<'_> {
    /// Flags for `v` at a sink: (source, why, value shown).
    fn judge(&self, v: &Value, out: &mut Vec<(String, String, Value)>) {
        let from_step = |step: usize, shown: String, out: &mut Vec<(String, String, Value)>| {
            if self.untrusted.get(step).copied().unwrap_or(true) {
                let name = self.names.get(step).copied().unwrap_or("?");
                out.push((
                    format!("step:{step}:untrusted"),
                    format!("comes from {name}'s output, which carries outside content"),
                    json!(shown),
                ));
            }
        };
        match form(v) {
            Some(Ok(Form::Step(step, path))) => {
                from_step(step, format!("(step {step}'s {path})"), out);
            }
            Some(Ok(Form::Item(path))) => {
                let step = self.each.unwrap_or(usize::MAX);
                from_step(step, format!("(each item's {path} from step {step})"), out);
            }
            Some(Ok(Form::Context(id, path))) => {
                let t = (self.trust)(id);
                if t != "user_entered" {
                    out.push((
                        format!("context:{t}"),
                        "comes from a context item an agent wrote, not you".into(),
                        json!(format!("({id}'s {path})")),
                    ));
                }
            }
            Some(Ok(Form::Concat(parts))) => parts.iter().for_each(|p| self.judge(p, out)),
            // Refused at submit before flags matter; flag it regardless.
            Some(Err(_)) => out.push((
                "model".into(),
                "the model wrote it; it isn't in your request".into(),
                v.clone(),
            )),
            None => {
                let text = match v {
                    Value::String(s) if s.is_empty() => return,
                    Value::String(s) => s.to_lowercase(),
                    Value::Number(x) => x.to_string(),
                    Value::Null => return,
                    other => other.to_string(),
                };
                if !self.request.contains(&text) {
                    out.push((
                        "model".into(),
                        "the model wrote it; it isn't in your request".into(),
                        v.clone(),
                    ));
                }
            }
        }
    }
}

/// The flags for step `n`'s sink values: each one that the user didn't
/// vouch for, by writing it in the request or entering it in context.
pub fn sink_flags(
    n: usize,
    step: &Step,
    sinks: &[String],
    request: &str,
    untrusted: &[bool],
    names: &[&str],
    trust: ContextTrust,
) -> Vec<Value> {
    let judge = Judge {
        request: request.to_lowercase(),
        untrusted,
        names,
        each: step.for_each.as_ref().map(|f| f.step),
        trust,
    };
    let mut flags = Vec::new();
    let mut check = |v: &Value, sink: String| {
        let mut found = Vec::new();
        judge.judge(v, &mut found);
        for (source, why, value) in found {
            flags.push(
                json!({ "step": n, "sink": sink, "value": value, "source": source, "why": why }),
            );
        }
    };
    for sink in sinks {
        let Some(v) = step.input.pointer(sink) else {
            continue;
        };
        match v {
            Value::Array(list) => {
                for (i, item) in list.iter().enumerate() {
                    check(item, format!("{sink}/{i}"));
                }
            }
            v => check(v, sink.clone()),
        }
    }
    flags
}

/// The schema for what's at `pointer` in a value of `schema`, following
/// `properties` and `items`.
pub fn schema_at<'a>(schema: &'a Value, pointer: &str) -> Option<&'a Value> {
    if pointer.is_empty() {
        return Some(schema);
    }
    let mut s = schema;
    for token in pointer.strip_prefix('/')?.split('/') {
        let token = token.replace("~1", "/").replace("~0", "~");
        s = match s.get("type").and_then(Value::as_str) {
            Some("object") => s.get("properties")?.get(&token)?,
            Some("array") => {
                token.parse::<usize>().ok()?;
                s.get("items")?
            }
            _ => return None,
        };
    }
    Some(s)
}

fn is_string_schema(s: Option<&Value>) -> bool {
    s.and_then(|s| s.get("type")).and_then(Value::as_str) == Some("string")
}

/// What a step gives later steps, by schema: its own output, or for a
/// repeated step `{"items": [output, …]}`.
pub fn output_schema(step: &Step, output: &Value) -> Value {
    match step.for_each {
        None => output.clone(),
        Some(_) => json!({ "type": "object",
            "properties": { "items": { "type": "array", "maxItems": MAX_EACH, "items": output } },
            "required": ["items"] }),
    }
}

/// What submit knows while checking step `n`.
struct Checker<'a> {
    n: usize,
    outputs: &'a [Value],
    item: Option<&'a Value>,
    context: ContextCheck<'a>,
}

impl Checker<'_> {
    /// `v` with every form replaced by a placeholder string; `positions`
    /// gets the pointer of each one.
    fn value(&self, v: &Value, at: &str, positions: &mut Vec<String>) -> Result<Value, String> {
        match form(v) {
            Some(f) => {
                let f = f?;
                positions.push(at.to_owned());
                Ok(Value::String(self.form(&f, true)?))
            }
            None => Ok(match v {
                Value::Object(o) => Value::Object(
                    o.iter()
                        .map(|(k, v)| {
                            let key = k.replace('~', "~0").replace('/', "~1");
                            Ok((k.clone(), self.value(v, &format!("{at}/{key}"), positions)?))
                        })
                        .collect::<Result<Map<String, Value>, String>>()?,
                ),
                Value::Array(a) => Value::Array(
                    a.iter()
                        .enumerate()
                        .map(|(i, v)| self.value(v, &format!("{at}/{i}"), positions))
                        .collect::<Result<_, _>>()?,
                ),
                other => other.clone(),
            }),
        }
    }

    /// Checks one form; its placeholder text. A `$concat` may hold only
    /// literal text and references (`outer`), never another `$concat`.
    fn form(&self, f: &Form, outer: bool) -> Result<String, String> {
        let n = self.n;
        match *f {
            Form::Context(id, path) => {
                (self.context)(id, path)?;
                Ok(PLACEHOLDER.into())
            }
            Form::Step(step, path) => {
                if step >= n {
                    return Err("a reference must name an earlier step".into());
                }
                if !is_string_schema(schema_at(&self.outputs[step], path)) {
                    return Err(format!("step {step}'s output has no string at {path}"));
                }
                Ok(PLACEHOLDER.into())
            }
            Form::Item(path) => {
                let item = self
                    .item
                    .ok_or("an $item value is only for a step with for_each")?;
                if !is_string_schema(schema_at(item, path)) {
                    return Err(format!(
                        "the repeated list's items have no string at {path}"
                    ));
                }
                Ok(PLACEHOLDER.into())
            }
            Form::Concat(parts) => {
                if !outer {
                    return Err("a $concat can't hold another $concat".into());
                }
                let mut text = String::new();
                for p in parts {
                    match (p, form(p)) {
                        (Value::String(s), _) => text.push_str(s),
                        (_, Some(Ok(inner))) => text.push_str(&self.form(&inner, false)?),
                        (_, Some(Err(e))) => return Err(e),
                        (_, None) => {
                            return Err("a $concat's parts are text or references".into());
                        }
                    }
                }
                Ok(text)
            }
        }
    }
}

/// Checks step `n` against the earlier steps' output schemas (as
/// `output_schema` gives them) and its own input schema, and returns its
/// input with each form replaced by a placeholder string, ready for the
/// input schema. References point back, to strings; `for_each` points back,
/// to an array; every form stands where the schema takes a free string.
pub fn check_step(
    step: &Step,
    n: usize,
    outputs: &[Value],
    input_schema: &Value,
    context: ContextCheck,
) -> Result<Value, String> {
    let at = |e: String| format!("step {n}: {e}");
    let item = match &step.for_each {
        None => None,
        Some(f) => {
            if f.step >= n {
                return Err(at("for_each must name an earlier step".into()));
            }
            let list = schema_at(&outputs[f.step], &f.path)
                .filter(|s| s.get("type").and_then(Value::as_str) == Some("array"))
                .and_then(|s| s.get("items"))
                .ok_or_else(|| {
                    at(format!(
                        "step {}'s output has no list at {}",
                        f.step, f.path
                    ))
                })?;
            for c in &f.conditions {
                if !is_string_schema(schema_at(list, &c.path)) {
                    return Err(at(format!(
                        "the list's items have no string at {} to test",
                        c.path
                    )));
                }
            }
            Some(list)
        }
    };
    let checker = Checker {
        n,
        outputs,
        item,
        context,
    };
    let mut positions = Vec::new();
    let checked = checker.value(&step.input, "", &mut positions).map_err(at)?;
    for p in &positions {
        let s = schema_at(input_schema, p);
        if !is_string_schema(s) || s.is_some_and(|s| s.get("enum").is_some()) {
            return Err(at(format!(
                "{p} isn't a free text field, so it can't take a reference or $concat"
            )));
        }
    }
    Ok(checked)
}

/// `input` with every form replaced by what it names: `outputs` are the
/// earlier steps' (a repeated step's as `{"items": […]}`), `item` the
/// element a repeated step is acting on.
pub fn fill(
    input: &Value,
    outputs: &[Value],
    item: Option<&Value>,
    context: ContextValue,
) -> Result<Value, String> {
    match form(input) {
        Some(f) => fill_form(&f?, outputs, item, context, true),
        None => Ok(match input {
            Value::Object(o) => Value::Object(
                o.iter()
                    .map(|(k, v)| Ok((k.clone(), fill(v, outputs, item, context)?)))
                    .collect::<Result<Map<String, Value>, String>>()?,
            ),
            Value::Array(a) => Value::Array(
                a.iter()
                    .map(|v| fill(v, outputs, item, context))
                    .collect::<Result<_, _>>()?,
            ),
            other => other.clone(),
        }),
    }
}

fn fill_form(
    f: &Form,
    outputs: &[Value],
    item: Option<&Value>,
    context: ContextValue,
    outer: bool,
) -> Result<Value, String> {
    match *f {
        Form::Context(id, path) => context(id, path),
        Form::Step(step, path) => outputs
            .get(step)
            .and_then(|o| o.pointer(path))
            .filter(|v| v.is_string())
            .cloned()
            .ok_or(format!("step {step}'s output has no string at {path}")),
        Form::Item(path) => item
            .and_then(|i| i.pointer(path))
            .filter(|v| v.is_string())
            .cloned()
            .ok_or(format!("the item has no string at {path}")),
        Form::Concat(parts) => {
            if !outer {
                return Err("a $concat can't hold another $concat".into());
            }
            let mut text = String::new();
            for p in parts {
                match (p, form(p)) {
                    (Value::String(s), _) => text.push_str(s),
                    (_, Some(Ok(inner))) => {
                        let v = fill_form(&inner, outputs, item, context, false)?;
                        text.push_str(v.as_str().unwrap_or_default());
                    }
                    (_, Some(Err(e))) => return Err(e),
                    (_, None) => return Err("a $concat's parts are text or references".into()),
                }
                if text.len() > MAX_FILLED {
                    return Err(format!(
                        "a $concat makes at most {MAX_FILLED} bytes of text"
                    ));
                }
            }
            Ok(Value::String(text))
        }
    }
}

/// A `/kind` condition in the words people use: listings say "directory",
/// and "folder" or "dir" mean the same (R2.61). Anything else is as written.
fn kind_word<'a>(path: &str, text: &'a str) -> &'a str {
    let folder = ["folder", "folders", "dir", "directories"];
    if path == "/kind" && folder.iter().any(|w| text.eq_ignore_ascii_case(w)) {
        "directory"
    } else {
        text
    }
}

/// The elements a repeated step acts on: the list in `outputs`, filtered by
/// its conditions, refused when longer than `MAX_EACH`.
pub fn each_items(f: &ForEach, outputs: &[Value]) -> Result<Vec<Value>, String> {
    let list = outputs
        .get(f.step)
        .and_then(|o| o.pointer(&f.path))
        .and_then(Value::as_array)
        .ok_or(format!(
            "step {}'s output has no list at {}",
            f.step, f.path
        ))?;
    let items: Vec<Value> = list
        .iter()
        .filter(|item| {
            f.conditions.iter().all(|c| {
                item.pointer(&c.path)
                    .and_then(Value::as_str)
                    .is_some_and(|v| c.test.holds(v, kind_word(&c.path, &c.text)))
            })
        })
        .cloned()
        .collect();
    if items.len() > MAX_EACH {
        return Err(format!(
            "it would repeat {} times, and a step repeats at most {MAX_EACH} times; none of it ran",
            items.len()
        ));
    }
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn no_ctx(_: &str, _: &str) -> Result<(), String> {
        Err("no context".into())
    }
    fn no_val(_: &str, _: &str) -> Result<Value, String> {
        Err("no context".into())
    }

    fn one(step: Value) -> Step {
        parse(&json!({ "steps": [step] })).unwrap().remove(0)
    }

    #[test]
    fn parses_only_the_plan_shape() {
        let ok = json!({ "steps": [{ "capability": "a.b", "input": {} }] });
        assert_eq!(parse(&ok).unwrap().len(), 1);
        let each = json!({ "steps": [{ "capability": "a.b", "input": {},
            "for_each": { "$step": 0, "path": "/list",
                          "where": [{ "path": "/name", "ends_with": ".pdf" }] } }] });
        let f = parse(&each).unwrap().remove(0).for_each.unwrap();
        assert_eq!((f.step, f.path.as_str()), (0, "/list"));
        assert_eq!(f.conditions[0].test, Test::EndsWith);
        for bad in [
            json!({}),
            json!({ "steps": [] }),
            json!({ "steps": [{ "capability": "a.b" }], "x": 1 }),
            json!({ "steps": [{ "capability": "", "input": {} }] }),
            json!({ "steps": [{ "capability": "a.b", "input": {}, "z": 1 }] }),
            json!({ "steps": vec![json!({ "capability": "a" }); MAX_STEPS + 1] }),
            json!({ "steps": [{ "capability": "a", "for_each": { "$step": 0 } }] }),
            json!({ "steps": [{ "capability": "a", "for_each": { "$step": 0, "path": "x" } }] }),
            json!({ "steps": [{ "capability": "a",
                "for_each": { "$step": 0, "path": "/l", "where": [{ "path": "/n" }] } }] }),
            json!({ "steps": [{ "capability": "a",
                "for_each": { "$step": 0, "path": "/l",
                              "where": vec![json!({ "path": "", "equals": "a" }); 5] } }] }),
        ] {
            assert!(parse(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_same_plan_has_the_same_id_and_for_each_is_part_of_it() {
        let a = parse(&json!({ "steps": [{ "capability": "a", "input": { "x": 1, "y": 2 } }] }));
        let b = parse(&json!({ "steps": [{ "input": { "y": 2, "x": 1 }, "capability": "a" }] }));
        assert_eq!(id(&a.unwrap()), id(&b.unwrap()));
        let plain = parse(&json!({ "steps": [{ "capability": "a", "input": {} }] })).unwrap();
        let each = parse(&json!({ "steps": [{ "capability": "a", "input": {},
            "for_each": { "$step": 0, "path": "/l" } }] }))
        .unwrap();
        let narrower = parse(&json!({ "steps": [{ "capability": "a", "input": {},
            "for_each": { "$step": 0, "path": "/l", "where": [{ "path": "", "equals": "x" }] } }] }))
        .unwrap();
        assert_ne!(id(&plain), id(&each));
        assert_ne!(id(&each), id(&narrower));
    }

    fn out() -> Value {
        json!({ "type": "object", "properties": {
            "name": { "type": "string" },
            "list": { "type": "array", "items": { "type": "string" } },
            "entries": { "type": "array", "items": { "type": "object",
                "properties": { "name": { "type": "string" }, "size": { "type": "integer" } } } },
            "n": { "type": "integer" } } })
    }

    fn input_schema() -> Value {
        json!({ "type": "object", "properties": {
            "x": { "type": "string" },
            "mode": { "type": "string", "enum": ["a", "b"] },
            "n": { "type": "integer" } } })
    }

    fn check(step: Value, n: usize) -> Result<Value, String> {
        let outputs = vec![out(); n];
        check_step(&one(step), n, &outputs, &input_schema(), &no_ctx)
    }

    #[test]
    fn references_point_back_to_strings_and_are_filled() {
        let r = |s: usize, p: &str| json!({ "capability": "c", "input": { "x": { "$step": s, "path": p } } });
        assert_eq!(check(r(0, "/name"), 1).unwrap(), json!({ "x": "x" }));
        assert!(check(r(0, "/list/0"), 1).is_ok());
        for (step, n) in [
            (r(0, "/name"), 0),
            (r(1, "/name"), 1),
            (r(0, "/n"), 1),
            (r(0, "/list"), 1),
            (r(0, "/nope"), 1),
            (r(0, "name"), 1),
            (
                json!({ "capability": "c", "input": { "x": { "$step": 0, "path": "/name", "more": 1 } } }),
                1,
            ),
            (
                json!({ "capability": "c", "input": { "mode": { "$step": 0, "path": "/name" } } }),
                1,
            ),
            (
                json!({ "capability": "c", "input": { "n": { "$step": 0, "path": "/name" } } }),
                1,
            ),
            (
                json!({ "capability": "c", "input": { "y": { "$step": 0, "path": "/name" } } }),
                1,
            ),
        ] {
            assert!(check(step.clone(), n).is_err(), "{step}");
        }
        let outputs = [json!({ "name": "Aqeel", "n": 3 })];
        let input = json!({ "x": { "$step": 0, "path": "/name" } });
        assert_eq!(
            fill(&input, &outputs, None, &no_val).unwrap(),
            json!({ "x": "Aqeel" })
        );
        let bad = json!({ "x": { "$step": 0, "path": "/n" } });
        assert!(fill(&bad, &outputs, None, &no_val).is_err());
    }

    #[test]
    fn concat_joins_text_and_references_without_nesting() {
        let c = |parts: Value| json!({ "capability": "c", "input": { "x": { "$concat": parts } } });
        assert_eq!(
            check(
                c(json!(["Title\n", { "$step": 0, "path": "/name" }, "."])),
                1
            )
            .unwrap(),
            json!({ "x": "Title\nx." })
        );
        for bad in [
            json!([]),
            json!(vec![json!("a"); MAX_PARTS + 1]),
            json!(["a", 1]),
            json!(["a", { "$concat": ["b"] }]),
            json!(["a", { "$step": 1, "path": "/name" }]),
            json!(["a", { "$item": "" }]),
            json!(["a", { "$nope": 1 }]),
        ] {
            assert!(check(c(bad.clone()), 1).is_err(), "{bad}");
        }
        let in_enum = json!({ "capability": "c", "input": { "mode": { "$concat": ["a"] } } });
        assert!(check(in_enum, 1).is_err(), "never in a fixed choice");
        let unknown = json!({ "capability": "c", "input": { "x": { "$each": [] } } });
        assert!(check(unknown, 1).is_err(), "invented forms are refused");

        let outputs = [json!({ "name": "Ada" })];
        let input = json!({ "x": { "$concat": ["Hi ", { "$step": 0, "path": "/name" }, "!"] } });
        assert_eq!(
            fill(&input, &outputs, None, &no_val).unwrap(),
            json!({ "x": "Hi Ada!" })
        );
        let big = [json!({ "name": "x".repeat(MAX_FILLED / 4) })];
        let r = json!({ "$step": 0, "path": "/name" });
        let input = json!({ "x": { "$concat": vec![r; 5] } });
        assert!(fill(&input, &big, None, &no_val).is_err(), "too long");
    }

    #[test]
    fn for_each_points_back_to_a_list_and_items_name_its_strings() {
        let e = |over: Value, x: Value| json!({ "capability": "c", "for_each": over, "input": { "x": x } });
        let over = json!({ "$step": 0, "path": "/entries",
                           "where": [{ "path": "/name", "ends_with": ".pdf" }] });
        assert!(check(e(over.clone(), json!({ "$item": "/name" })), 1).is_ok());
        assert!(
            check(
                e(
                    json!({ "$step": 0, "path": "/list" }),
                    json!({ "$concat": ["a ", { "$item": "" }] })
                ),
                1
            )
            .is_ok()
        );
        for (over, x) in [
            (
                json!({ "$step": 1, "path": "/entries" }),
                json!({ "$item": "/name" }),
            ),
            (
                json!({ "$step": 0, "path": "/name" }),
                json!({ "$item": "" }),
            ),
            (
                json!({ "$step": 0, "path": "/nope" }),
                json!({ "$item": "" }),
            ),
            (over.clone(), json!({ "$item": "/size" })),
            (over.clone(), json!({ "$item": "/nope" })),
            (over.clone(), json!({ "$item": "/name", "x": 1 })),
            (
                json!({ "$step": 0, "path": "/entries", "where": [{ "path": "/size", "equals": "1" }] }),
                json!({ "$item": "/name" }),
            ),
        ] {
            assert!(check(e(over.clone(), x.clone()), 1).is_err(), "{over} {x}");
        }
        let lone = json!({ "capability": "c", "input": { "x": { "$item": "" } } });
        assert!(check(lone, 1).is_err(), "$item needs for_each");

        // A repeated step gives later steps {"items": [...]}.
        let s = one(e(over, json!({ "$item": "/name" })));
        let schema = output_schema(&s, &out());
        assert!(is_string_schema(schema_at(&schema, "/items/0/name")));
    }

    #[test]
    fn each_items_filters_ignoring_case_and_refuses_too_many() {
        let f = one(json!({ "capability": "c", "input": {},
            "for_each": { "$step": 0, "path": "/entries",
                "where": [{ "path": "/kind", "equals": "FILE" },
                          { "path": "/name", "ends_with": ".pdf" }] } }))
        .for_each
        .unwrap();
        let outputs = [json!({ "entries": [
            { "name": "a.pdf", "kind": "file" },
            { "name": "B.PDF", "kind": "file" },
            { "name": "c.pdf", "kind": "directory" },
            { "name": "d.txt", "kind": "file" },
            { "name": 7, "kind": "file" } ] })];
        let items = each_items(&f, &outputs).unwrap();
        let names: Vec<&str> = items.iter().map(|i| i["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["a.pdf", "B.PDF"]);
        assert_eq!(
            fill(
                &json!({ "x": { "$item": "/name" } }),
                &outputs,
                Some(&items[1]),
                &no_val
            )
            .unwrap(),
            json!({ "x": "B.PDF" })
        );

        let all = one(json!({ "capability": "c", "input": {},
            "for_each": { "$step": 0, "path": "/list" } }))
        .for_each
        .unwrap();
        let fifty = [json!({ "list": vec!["a"; MAX_EACH] })];
        assert_eq!(each_items(&all, &fifty).unwrap().len(), MAX_EACH);
        let more = [json!({ "list": vec!["a"; MAX_EACH + 1] })];
        let e = each_items(&all, &more).unwrap_err();
        assert!(e.contains("51") && e.contains("50"), "{e}");
        assert!(each_items(&all, &[json!({ "list": "a" })]).is_err());
    }

    #[test]
    fn a_folder_matches_with_its_slash_and_in_plain_words() {
        // R2.61: "delete the new folder from desktop" trashed nothing.
        let outputs = [json!({ "entries": [
            { "name": "New Folder", "kind": "directory" },
            { "name": "New Folder.txt", "kind": "file" },
            { "name": "notes", "kind": "file" } ] })];
        let names = |where_: Value| -> Vec<String> {
            let f = one(json!({ "capability": "c", "input": {},
                "for_each": { "$step": 0, "path": "/entries", "where": where_ } }))
            .for_each
            .unwrap();
            each_items(&f, &outputs)
                .unwrap()
                .iter()
                .map(|i| i["name"].as_str().unwrap().to_owned())
                .collect()
        };
        assert_eq!(
            names(json!([{ "path": "/name", "equals": "New Folder/" }])),
            ["New Folder"]
        );
        assert_eq!(
            names(json!([{ "path": "/name", "equals": "new folder" }])),
            ["New Folder"]
        );
        for word in ["folder", "Folder", "dir", "directory"] {
            assert_eq!(
                names(json!([{ "path": "/kind", "equals": word }])),
                ["New Folder"],
                "{word}"
            );
        }
        // Only /kind gets the plain words; a name is still matched as written.
        assert!(names(json!([{ "path": "/name", "equals": "directory" }])).is_empty());
        // Still exact apart from case and the slash: no loose matches.
        assert!(names(json!([{ "path": "/name", "equals": "New" }])).is_empty());
    }

    #[test]
    fn the_user_sees_what_a_step_repeats_over() {
        let s = one(json!({ "capability": "fs.rename", "input": {},
            "for_each": { "$step": 0, "path": "/entries",
                "where": [{ "path": "/kind", "equals": "file" },
                          { "path": "/name", "ends_with": ".pdf" }] } }));
        let v = shown(&s);
        assert_eq!(v["for_each"]["path"], "/entries");
        assert_eq!(
            v["repeats"],
            "Repeats for each item in step 1's /entries where /kind is \"file\" and /name ends with \".pdf\" (at most 50 times)"
        );
        let plain = one(json!({ "capability": "a", "input": {} }));
        assert!(shown(&plain).get("repeats").is_none());
    }

    #[test]
    fn untrusted_lists_make_repeated_steps_and_their_items_untrusted() {
        let trust = |_: &str| "user_entered".to_owned();
        let s = one(
            json!({ "capability": "c", "input": { "x": { "$item": "" } },
            "for_each": { "$step": 0, "path": "/list" } }),
        );
        assert!(output_untrusted(&s, false, &[true], &trust));
        assert!(!output_untrusted(&s, false, &[false], &trust));
        let flags = sink_flags(1, &s, &["/x".into()], "", &[true], &["mail.read"], &trust);
        assert_eq!(flags[0]["source"], "step:0:untrusted");
        let c = one(json!({ "capability": "c",
            "input": { "x": { "$concat": ["hi ", { "$step": 0, "path": "/name" }] } } }));
        let flags = sink_flags(
            1,
            &c,
            &["/x".into()],
            "say hi there",
            &[false],
            &["a"],
            &trust,
        );
        assert!(flags.is_empty(), "{flags:?}");
        let flags = sink_flags(1, &c, &["/x".into()], "nothing", &[true], &["a"], &trust);
        let sources: Vec<&str> = flags
            .iter()
            .map(|f| f["source"].as_str().unwrap())
            .collect();
        assert_eq!(sources, ["model", "step:0:untrusted"]);
    }
}
