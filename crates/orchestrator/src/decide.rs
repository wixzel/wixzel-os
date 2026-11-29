//! Decide (ADR-0023, tier 2): a decision model, asked through the model
//! service's `/v1/decisions` in Jev's shape, picks the one action a request
//! asks for and then each of its inputs from a fixed list. It never writes
//! text: a capability with an input that isn't a choice (a name, a path,
//! free text) isn't offered, and anything it isn't sure of goes to the plan.

use serde_json::{Map, Value, json};

/// Below this confidence an answer goes to the plan. A first guess: the
/// eval sets it, and Jev's and Laya's confidences aren't the same measure.
pub const CONFIDENT: f64 = 0.7;
pub const SEVERAL: &str = "several steps";
pub const NONE: &str = "none of these";
pub const LEAVE: &str = "leave it";

/// Whether a decision model can fill the capability: every input is a fixed
/// choice or a yes or no, apart from optional numbers, which it leaves out.
pub fn decidable(cap: &Value) -> bool {
    let schema = &cap["input_schema"];
    let required: Vec<&str> = schema["required"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let Some(props) = schema["properties"].as_object() else {
        return schema["properties"].is_null();
    };
    props.iter().all(|(k, f)| {
        f["enum"].is_array()
            || f["type"] == "boolean"
            || (f["type"] == "integer" && !required.contains(&k.as_str()))
    })
}

fn about(cap: &Value) -> String {
    let name = cap["name"].as_str().unwrap_or("");
    let description = cap["description"].as_str().unwrap_or("");
    format!("{name}. {description}").trim().to_owned()
}

/// The first question: which of `tools` (all decidable) the request asks for.
pub fn action_question(tools: &[Value]) -> Value {
    let mut criteria = Map::new();
    for t in tools {
        if let Some(id) = t["id"].as_str() {
            criteria.insert(id.to_owned(), about(t).into());
        }
    }
    criteria.insert(
        SEVERAL.into(),
        "The request needs more than one action, one after another, or the same action \
         more than once."
            .into(),
    );
    criteria.insert(
        NONE.into(),
        "None of these actions does what the request asks.".into(),
    );
    json!({ "action": { "type": "choice",
        "instructions": "Which one action does this request ask the computer to do?",
        "criteria": criteria } })
}

/// The choices for one input: each label with the value it stands for.
type Options = Vec<(String, Value)>;

/// The questions for the capability's inputs, and the options behind them.
pub fn input_questions(cap: &Value) -> (Value, Vec<(String, Options)>) {
    let schema = &cap["input_schema"];
    let required: Vec<&str> = schema["required"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let mut questions = Map::new();
    let mut fields = Vec::new();
    for (k, f) in schema["properties"].as_object().into_iter().flatten() {
        let what = f["description"].as_str().unwrap_or(k);
        let mut options: Options = match f["enum"].as_array() {
            Some(values) => values
                .iter()
                .map(|v| {
                    (
                        v.as_str().map_or_else(|| v.to_string(), str::to_owned),
                        v.clone(),
                    )
                })
                .collect(),
            None if f["type"] == "boolean" => {
                vec![("yes".into(), true.into()), ("no".into(), false.into())]
            }
            None => continue,
        };
        let mut criteria = Map::new();
        for (label, _) in &options {
            criteria.insert(label.clone(), format!("{what}: {label}").into());
        }
        if !required.contains(&k.as_str()) {
            criteria.insert(
                LEAVE.into(),
                "The request doesn't ask to change this; leave it as it is.".into(),
            );
            options.push((LEAVE.into(), Value::Null));
        }
        questions.insert(
            k.clone(),
            json!({ "type": "choice",
                "instructions": format!("For this request, which should this be? {what}"),
                "criteria": criteria }),
        );
        fields.push((k.clone(), options));
    }
    (Value::Object(questions), fields)
}

/// One answer's choice, when it's confident enough.
fn confident<'a>(answers: &'a Value, key: &str) -> Option<&'a str> {
    let a = &answers[key];
    let confidence = a["confidence"].as_f64().unwrap_or(0.0);
    a["choice"].as_str().filter(|_| confidence >= CONFIDENT)
}

/// The one step a decision model gives for the request, when it gives one
/// confidently. `ask` sends questions and returns the answers object, or
/// `None` when there's no decision model. Anything else: `None`, for the plan.
pub fn decide(
    tools: &[Value],
    mut ask: impl FnMut(&Value) -> Option<Value>,
) -> Option<(String, Value)> {
    let offered: Vec<Value> = tools.iter().filter(|t| decidable(t)).cloned().collect();
    if offered.is_empty() {
        return None;
    }
    let answers = ask(&action_question(&offered))?;
    let pick = confident(&answers, "action")?;
    let cap = offered.iter().find(|t| t["id"] == pick)?;
    let (questions, fields) = input_questions(cap);
    let mut input = Map::new();
    if !fields.is_empty() {
        let answers = ask(&questions)?;
        for (k, options) in &fields {
            let label = confident(&answers, k)?;
            let (_, value) = options.iter().find(|(l, _)| l == label)?;
            if !value.is_null() {
                input.insert(k.clone(), value.clone());
            }
        }
        // Every input left as it is: the request asked for something the
        // choices don't cover ("brightness 60").
        if input.is_empty() {
            return None;
        }
    }
    Some((pick.to_owned(), Value::Object(input)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(id: &str) -> Value {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../providers/manifests");
        serde_json::from_str(&std::fs::read_to_string(format!("{dir}/{id}.json")).unwrap()).unwrap()
    }

    #[test]
    fn only_choices_are_offered() {
        for (id, yes) in [
            ("settings.appearance.set", true),
            ("settings.bluetooth.set", true),
            ("settings.read", true),
            ("settings.voice.set", true),
            ("os.system.info", true),
            ("settings.sound.set", false),
            ("settings.wifi.set", false),
            ("fs.create_directory", false),
            ("fs.list_directory", false),
            ("fs.delete", false),
        ] {
            assert_eq!(decidable(&manifest(id)), yes, "{id}");
        }
    }

    #[test]
    fn optional_inputs_may_be_left_and_numbers_are_not_asked() {
        let (q, fields) = input_questions(&manifest("settings.appearance.set"));
        assert!(q.get("brightness").is_none());
        let theme = &q["theme"]["criteria"];
        assert!(theme["dark"].is_string() && theme[LEAVE].is_string());
        let scale = fields.iter().find(|f| f.0 == "display_scale").unwrap();
        assert!(scale.1.contains(&("125".into(), json!(125))));
        let (q, _) = input_questions(&manifest("settings.read"));
        assert!(
            q["area"]["criteria"].get(LEAVE).is_none(),
            "area is required"
        );
    }

    fn answer(choice: &str, confidence: f64) -> Value {
        json!({ "type": "choice", "choice": choice, "confidence": confidence })
    }

    #[test]
    fn a_confident_choice_becomes_one_step() {
        let tools = [manifest("settings.appearance.set"), manifest("fs.delete")];
        let mut asked = Vec::new();
        let step = decide(&tools, |q| {
            asked.push(q.clone());
            Some(if q.get("action").is_some() {
                json!({ "action": answer("settings.appearance.set", 0.95) })
            } else {
                json!({ "theme": answer("dark", 0.9), "wallpaper": answer(LEAVE, 0.8),
                        "display_scale": answer(LEAVE, 0.99) })
            })
        });
        assert_eq!(
            step,
            Some(("settings.appearance.set".into(), json!({ "theme": "dark" })))
        );
        let actions = &asked[0]["action"]["criteria"];
        assert!(actions.get("fs.delete").is_none(), "it can't name a file");
        assert!(actions[SEVERAL].is_string() && actions[NONE].is_string());
    }

    #[test]
    fn unsure_several_none_or_nothing_to_change_goes_to_the_plan() {
        let tools = [
            manifest("settings.appearance.set"),
            manifest("os.system.info"),
        ];
        let with = |action: Value, inputs: Value| {
            decide(&tools, |q| {
                Some(if q.get("action").is_some() {
                    json!({ "action": action.clone() })
                } else {
                    inputs.clone()
                })
            })
        };
        let all_left = json!({ "theme": answer(LEAVE, 0.9), "wallpaper": answer(LEAVE, 0.9),
                               "display_scale": answer(LEAVE, 0.9) });
        assert!(with(answer("settings.appearance.set", 0.5), all_left.clone()).is_none());
        assert!(with(answer(SEVERAL, 0.99), all_left.clone()).is_none());
        assert!(with(answer(NONE, 0.99), all_left.clone()).is_none());
        assert!(with(answer("fs.delete", 0.99), all_left.clone()).is_none());
        assert!(with(answer("settings.appearance.set", 0.9), all_left).is_none());
        let unsure = json!({ "theme": answer("dark", 0.4), "wallpaper": answer(LEAVE, 0.9),
                             "display_scale": answer(LEAVE, 0.9) });
        assert!(with(answer("settings.appearance.set", 0.9), unsure).is_none());
        assert_eq!(
            with(answer("os.system.info", 0.9), json!({})),
            Some(("os.system.info".into(), json!({}))),
            "no inputs: nothing more to ask"
        );
        assert!(decide(&tools, |_| None).is_none(), "no decision model");
    }
}
