//! Plans (docs/milestones/m2-orchestrator.md): a list of capability calls,
//! where a later step's input may take an earlier step's output. This module
//! checks a plan's shape and its references and fills them in; the broker
//! checks capabilities, schemas and policy, asks the user and runs it.

use serde_json::{Map, Value};

use crate::manifest::EffectClass;

/// Most steps in one plan.
pub const MAX_STEPS: usize = 16;
/// Most plans one task keeps.
pub const MAX_PLANS: usize = 8;
/// What stands in for a reference while the input is checked at submit.
const PLACEHOLDER: &str = "x";

#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub capability: String,
    pub input: Value,
}

/// A plan a task submitted.
#[derive(Debug, Clone)]
pub struct Plan {
    pub steps: Vec<Step>,
    pub class: EffectClass,
    pub needs_approval: bool,
    pub ran: bool,
}

/// The steps of `plan.submit`'s params, which must be exactly `{steps}`.
pub fn parse(params: &Value) -> Result<Vec<Step>, String> {
    let shape = "params are {steps: [{capability, input}, …]}";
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
                .filter(|o| o.keys().all(|k| k == "capability" || k == "input"))
                .ok_or(format!("step {n}: a step is {{capability, input}}"))?;
            let capability = o
                .get("capability")
                .and_then(Value::as_str)
                .filter(|c| !c.is_empty() && c.len() <= 128)
                .ok_or(format!("step {n}: capability is missing"))?;
            Ok(Step {
                capability: capability.to_owned(),
                input: o.get("input").cloned().unwrap_or(Value::Null),
            })
        })
        .collect()
}

/// The plan's id: the SHA-256 of its steps' JSON. Object keys are sorted,
/// so the same plan always has the same id.
pub fn id(steps: &[Step]) -> String {
    let list: Vec<Value> = steps
        .iter()
        .map(|s| serde_json::json!({ "capability": s.capability, "input": s.input }))
        .collect();
    crate::sha256_hex(Value::Array(list).to_string().as_bytes())
}

/// A reference `{"$step": N, "path": "/pointer"}`, exactly those keys.
/// `Some(Err)` is something that looks like one but isn't well formed.
fn reference(v: &Value) -> Option<Result<(usize, &str), String>> {
    let o = v.as_object()?;
    if !o.contains_key("$step") {
        return None;
    }
    let bad = || Err("a reference is exactly {\"$step\": N, \"path\": \"/pointer\"}".into());
    if o.len() != 2 {
        return Some(bad());
    }
    let (Some(step), Some(path)) = (
        o.get("$step").and_then(Value::as_u64),
        o.get("path").and_then(Value::as_str),
    ) else {
        return Some(bad());
    };
    if !(path.is_empty() || path.starts_with('/')) || path.len() > 256 {
        return Some(bad());
    }
    Some(Ok((usize::try_from(step).unwrap_or(usize::MAX), path)))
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

/// Checks step `n`'s references, given the earlier steps' output schemas,
/// and returns its input with each one replaced by a placeholder string,
/// ready for the input schema. A reference must point back, to a string.
pub fn check_references(input: &Value, n: usize, outputs: &[&Value]) -> Result<Value, String> {
    if let Some(r) = reference(input) {
        let (step, path) = r.map_err(|e| format!("step {n}: {e}"))?;
        if step >= n {
            return Err(format!("step {n}: a reference must name an earlier step"));
        }
        let ty = schema_at(outputs[step], path).and_then(|s| s.get("type"));
        if ty.and_then(Value::as_str) != Some("string") {
            return Err(format!(
                "step {n}: step {step}'s output has no string at {path}"
            ));
        }
        return Ok(PLACEHOLDER.into());
    }
    Ok(match input {
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, v)| Ok((k.clone(), check_references(v, n, outputs)?)))
                .collect::<Result<Map<String, Value>, String>>()?,
        ),
        Value::Array(a) => Value::Array(
            a.iter()
                .map(|v| check_references(v, n, outputs))
                .collect::<Result<_, _>>()?,
        ),
        other => other.clone(),
    })
}

/// `input` with every reference replaced by what it names in `outputs`.
pub fn fill(input: &Value, outputs: &[Value]) -> Result<Value, String> {
    if let Some(r) = reference(input) {
        let (step, path) = r?;
        return outputs
            .get(step)
            .and_then(|o| o.pointer(path))
            .filter(|v| v.is_string())
            .cloned()
            .ok_or(format!("step {step}'s output has no string at {path}"));
    }
    Ok(match input {
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, v)| Ok((k.clone(), fill(v, outputs)?)))
                .collect::<Result<Map<String, Value>, String>>()?,
        ),
        Value::Array(a) => Value::Array(
            a.iter()
                .map(|v| fill(v, outputs))
                .collect::<Result<_, _>>()?,
        ),
        other => other.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_only_the_plan_shape() {
        let ok = json!({ "steps": [{ "capability": "a.b", "input": {} }] });
        assert_eq!(parse(&ok).unwrap().len(), 1);
        for bad in [
            json!({}),
            json!({ "steps": [] }),
            json!({ "steps": [{ "capability": "a.b" }], "x": 1 }),
            json!({ "steps": [{ "capability": "", "input": {} }] }),
            json!({ "steps": [{ "capability": "a.b", "input": {}, "z": 1 }] }),
            json!({ "steps": vec![json!({ "capability": "a" }); MAX_STEPS + 1] }),
        ] {
            assert!(parse(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_same_plan_has_the_same_id() {
        let a = parse(&json!({ "steps": [{ "capability": "a", "input": { "x": 1, "y": 2 } }] }));
        let b = parse(&json!({ "steps": [{ "input": { "y": 2, "x": 1 }, "capability": "a" }] }));
        assert_eq!(id(&a.unwrap()), id(&b.unwrap()));
    }

    #[test]
    fn references_point_back_to_strings_and_are_filled() {
        let out = json!({ "type": "object", "properties": {
            "name": { "type": "string" },
            "list": { "type": "array", "items": { "type": "string" } },
            "n": { "type": "integer" } } });
        let r = |s: usize, p: &str| json!({ "x": { "$step": s, "path": p } });
        assert_eq!(
            check_references(&r(0, "/name"), 1, &[&out]).unwrap(),
            json!({ "x": "x" })
        );
        assert!(check_references(&r(0, "/list/0"), 1, &[&out]).is_ok());
        for (input, n) in [
            (r(0, "/name"), 0),
            (r(1, "/name"), 1),
            (r(0, "/n"), 1),
            (r(0, "/list"), 1),
            (r(0, "/nope"), 1),
            (r(0, "name"), 1),
            (json!({ "$step": 0, "path": "/name", "more": 1 }), 1),
        ] {
            assert!(check_references(&input, n, &[&out]).is_err(), "{input}");
        }
        let outputs = [json!({ "name": "Aqeel", "n": 3 })];
        assert_eq!(
            fill(&r(0, "/name"), &outputs).unwrap(),
            json!({ "x": "Aqeel" })
        );
        assert!(fill(&r(0, "/n"), &outputs).is_err());
    }
}
