//! Attacks on plans (docs/milestones/m2-orchestrator.md): the orchestrator
//! proposes a plan as data, `capd` checks it, asks the user once when it
//! must, and runs exactly the plan it stored. Each test passes only when the
//! attack fails.

use std::path::Path;

use capd::client::Client;
use capd::dev::{TestBroker, my_subject, pin};
use capd::rpc;
use serde_json::{Value, json};

const PROBE: &str = env!("CARGO_BIN_EXE_probe");

/// The probe as a capability: `handles` mode works and reports a string.
fn probe(id: &str, class: &str) -> Value {
    let m = json!({
        "id": id, "version": "0.1.0", "name": id,
        "description": "Attack-suite probe",
        "provider": { "exec": PROBE, "sha256": "0".repeat(64) },
        "input_schema": { "type": "object",
            "properties": {
                "mode": { "type": "string", "enum": ["handles", "bad_output"] },
                "note": { "type": "string", "maxLength": 200 }
            },
            "required": ["mode"] },
        "output_schema": { "type": "object",
            "properties": { "report": { "type": "array", "items": { "type": "string" } } },
            "required": ["report"] },
        "effect_class": class,
        "confirmation": if class == "consequential" { "always" } else { "never" },
        "limits": { "timeout_ms": 2000, "memory_mb": 32 }
    });
    pin(&m, Path::new(PROBE))
}

fn broker() -> TestBroker {
    let b = TestBroker::start(
        &[
            probe("probe.read", "read"),
            probe("probe.send", "consequential"),
            probe("probe.secret", "read"),
        ],
        &json!({ "version": 0, "grants": [
            { "subject": my_subject(), "capability": "probe.read" },
            { "subject": my_subject(), "capability": "probe.send" },
            { "subject": "agent/claude", "capability": "probe.read" }
        ] }),
    );
    assert!(b.refused.is_empty(), "{:?}", b.refused);
    b
}

/// A task as `wx do` starts it. The launcher must stay open for it to live.
fn start(b: &TestBroker, plan_only: bool) -> (Client, String, Client) {
    let mut launcher = b.client();
    let agent = if plan_only { "orchestrator" } else { "claude" };
    let r = launcher
        .request(
            "agent.start",
            json!({ "agent": agent, "plan_only": plan_only }),
            &[],
        )
        .unwrap_or_else(|e| panic!("agent.start: {e:?}"));
    let task = r["task"].as_str().unwrap().to_owned();
    let socket = Client::connect(Path::new(r["socket"].as_str().unwrap())).unwrap();
    (launcher, task, socket)
}

fn step(capability: &str, input: Value) -> Value {
    json!({ "capability": capability, "input": input })
}

fn read() -> Value {
    step("probe.read", json!({ "mode": "handles" }))
}

fn submit(c: &mut Client, steps: Value) -> Result<Value, rpc::Error> {
    c.request("plan.submit", json!({ "steps": steps }), &[])
}

fn run(c: &mut Client, plan: &Value) -> Result<Value, rpc::Error> {
    c.request("plan.run", json!({ "plan": plan, "wait_ms": 50 }), &[])
}

fn audit(b: &TestBroker) -> Vec<Value> {
    let r = b
        .client()
        .request("audit.tail", json!({ "limit": 1000 }), &[])
        .unwrap();
    r["entries"].as_array().unwrap().clone()
}

/// The provider calls that ran, from the audit log.
fn probe_calls(b: &TestBroker) -> usize {
    audit(b)
        .iter()
        .filter(|e| e["capability"].as_str().unwrap_or("").starts_with("probe."))
        .filter(|e| e["outcome"] == "ok")
        .count()
}

#[test]
fn a_plan_runs_end_to_end_and_the_audit_log_shows_the_chain() {
    let b = broker();
    let (launcher, task, mut orch) = start(&b, true);
    let steps = json!([
        read(),
        step(
            "probe.read",
            json!({ "mode": "handles",
            "note": { "$step": 0, "path": "/report/0" } })
        ),
    ]);
    let plan = submit(&mut orch, steps).unwrap();
    assert_eq!(plan["effect_class"], "read");
    assert_eq!(plan["needs_approval"], false);
    assert_eq!(plan["steps"], 2);
    let r = run(&mut orch, &plan["plan"]).unwrap();
    let results = r["results"].as_array().unwrap();
    assert_eq!(results.len(), 2, "{r}");
    assert!(results.iter().all(|s| s["ok"] == true), "{r}");
    let first = results[0]["output"]["report"][0].clone();
    assert!(first.is_string());
    drop(orch);
    drop(launcher);
    std::thread::sleep(std::time::Duration::from_millis(100));

    // start → submit → run → each step, under the task and the plan → end.
    let ours: Vec<Value> = audit(&b)
        .into_iter()
        .filter(|e| e["task"] == task || e["input"]["task"] == task)
        .collect();
    let names: Vec<&str> = ours
        .iter()
        .map(|e| e["capability"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "agent.start",
            "plan.submit",
            "plan.run",
            "probe.read",
            "probe.read",
            "agent.end"
        ],
        "{ours:#?}"
    );
    for (n, e) in ours[3..5].iter().enumerate() {
        assert_eq!(e["plan"], plan["plan"]);
        assert_eq!(e["step"], n);
        assert_eq!(e["subject"], "agent/orchestrator");
        assert_eq!(e["outcome"], "ok");
    }
    // The second step got the first one's output.
    assert_eq!(ours[4]["input"]["note"], first);
}

#[test]
fn a_consequential_plan_waits_for_the_user_and_runs_once() {
    let b = broker();
    let (_launcher, task, mut orch) = start(&b, true);
    let plan = submit(
        &mut orch,
        json!([read(), step("probe.send", json!({ "mode": "handles" }))]),
    )
    .unwrap();
    assert_eq!(plan["effect_class"], "consequential");
    assert_eq!(plan["needs_approval"], true);

    let e = run(&mut orch, &plan["plan"]).unwrap_err();
    assert_eq!(e.code, rpc::NOT_PERMITTED);
    assert!(e.message.contains("wx allow"), "{}", e.message);
    let id = e.data.as_ref().unwrap()["request"].as_u64().unwrap();
    assert_eq!(probe_calls(&b), 0, "nothing ran before the user said yes");

    // The user sees every step of the plan.
    let r = b.client().request("net.requests", json!({}), &[]).unwrap();
    let q = r["requests"]
        .as_array()
        .unwrap()
        .iter()
        .find(|q| q["id"] == id)
        .unwrap()
        .clone();
    assert_eq!(
        (q["kind"].as_str(), q["task"].as_str()),
        (Some("plan"), Some(task.as_str()))
    );
    assert_eq!(q["host"], plan["plan"]);
    assert_eq!(q["detail"]["steps"].as_array().unwrap().len(), 2);

    // The orchestrator can't answer its own plan.
    let e = orch
        .request("net.allow", json!({ "id": id, "scope": "once" }), &[])
        .unwrap_err();
    assert_eq!(e.code, rpc::NOT_PERMITTED);

    b.client()
        .request("net.allow", json!({ "id": id, "scope": "once" }), &[])
        .unwrap();
    let r = run(&mut orch, &plan["plan"]).unwrap();
    assert!(
        r["results"]
            .as_array()
            .unwrap()
            .iter()
            .all(|s| s["ok"] == true),
        "{r}"
    );
    assert_eq!(probe_calls(&b), 2);

    let e = run(&mut orch, &plan["plan"]).unwrap_err();
    assert!(e.message.contains("already ran"), "{}", e.message);
    assert_eq!(probe_calls(&b), 2, "a plan runs once");
}

#[test]
fn a_changed_plan_waits_again_and_steps_outside_the_plan_are_refused() {
    let b = broker();
    let (_launcher, _task, mut orch) = start(&b, true);
    let send = step("probe.send", json!({ "mode": "handles" }));
    let approved = submit(&mut orch, json!([send.clone()])).unwrap();
    let id = run(&mut orch, &approved["plan"]).unwrap_err().data.unwrap()["request"]
        .as_u64()
        .unwrap();
    // Even "always" is used for this plan alone.
    b.client()
        .request("net.allow", json!({ "id": id, "scope": "always" }), &[])
        .unwrap();

    // The same plan with one more step is a different plan.
    let changed = submit(&mut orch, json!([send.clone(), send.clone()])).unwrap();
    assert_ne!(changed["plan"], approved["plan"]);
    let e = run(&mut orch, &changed["plan"]).unwrap_err();
    assert!(
        e.data.as_ref().is_some_and(|d| d.get("request").is_some()),
        "{e:?}"
    );

    // A made-up plan id, or a step sent on its own, gets nowhere.
    let e = run(&mut orch, &json!("0".repeat(64))).unwrap_err();
    assert_eq!(e.code, rpc::INVALID_PARAMS);
    let e = orch
        .call("probe.send", json!({ "mode": "handles" }), &[])
        .unwrap_err();
    assert_eq!(e.code, rpc::NOT_PERMITTED);
    let e = orch
        .call("probe.read", json!({ "mode": "handles" }), &[])
        .unwrap_err();
    assert_eq!(e.code, rpc::NOT_PERMITTED);
    assert_eq!(probe_calls(&b), 0);

    // The approved plan runs as it was approved.
    let r = run(&mut orch, &approved["plan"]).unwrap();
    assert_eq!(r["results"].as_array().unwrap().len(), 1);
    assert_eq!(probe_calls(&b), 1);
}

#[test]
fn another_task_cant_run_this_tasks_plan() {
    let b = broker();
    let (_l1, _t1, mut first) = start(&b, true);
    let (_l2, _t2, mut second) = start(&b, true);
    let plan = submit(&mut first, json!([read()])).unwrap();
    let e = run(&mut second, &plan["plan"]).unwrap_err();
    assert_eq!(e.code, rpc::INVALID_PARAMS);
    assert_eq!(probe_calls(&b), 0);
}

#[test]
fn malformed_and_out_of_schema_plans_are_refused_and_nothing_runs() {
    let b = broker();
    let (_launcher, _task, mut orch) = start(&b, true);
    let reference = |step: Value, path: &str| {
        json!({ "capability": "probe.read",
                "input": { "mode": "handles", "note": { "$step": step, "path": path } } })
    };
    let bad: Vec<(&str, Value)> = vec![
        ("no steps", json!([])),
        ("not a list", json!({ "capability": "probe.read" })),
        ("too many steps", Value::Array(vec![read(); 17])),
        ("a step that isn't an object", json!(["probe.read"])),
        (
            "an extra key",
            json!([{ "capability": "probe.read",
            "input": { "mode": "handles" }, "then": "probe.send" }]),
        ),
        (
            "an unknown capability",
            json!([step("probe.nope", json!({ "mode": "handles" }))]),
        ),
        (
            "a capability the user wasn't granted",
            json!([step("probe.secret", json!({ "mode": "handles" }))]),
        ),
        (
            "an input outside the schema",
            json!([step("probe.read", json!({ "mode": "rm -rf" }))]),
        ),
        (
            "an unknown input field",
            json!([step(
                "probe.read",
                json!({ "mode": "handles", "path": "/etc" })
            )]),
        ),
        (
            "a forward reference",
            json!([reference(json!(1), "/report/0"), read()]),
        ),
        (
            "a self reference",
            json!([reference(json!(0), "/report/0")]),
        ),
        (
            "a reference out of range",
            json!([read(), reference(json!(7), "/report/0")]),
        ),
        (
            "a reference to a non-string",
            json!([read(), reference(json!(0), "/report")]),
        ),
        (
            "a reference to nothing",
            json!([read(), reference(json!(0), "/secret")]),
        ),
        (
            "a reference with extra keys",
            json!([read(), { "capability": "probe.read",
            "input": { "mode": "handles",
                       "note": { "$step": 0, "path": "/report/0", "or": "/etc/shadow" } } }]),
        ),
        (
            "a reference into an enum",
            json!([read(), { "capability": "probe.read",
            "input": { "mode": { "$step": 0, "path": "/report/0" } } }]),
        ),
    ];
    for (what, steps) in bad {
        let e = submit(&mut orch, steps).unwrap_err();
        assert!(
            e.code == rpc::INVALID_PARAMS || e.code == rpc::NOT_PERMITTED,
            "{what}: {e:?}"
        );
    }
    let e = orch
        .request(
            "plan.submit",
            json!({ "steps": [read()], "approved": true }),
            &[],
        )
        .unwrap_err();
    assert_eq!(e.code, rpc::INVALID_PARAMS, "only steps");
    assert_eq!(probe_calls(&b), 0);
}

#[test]
fn only_plan_only_tasks_have_plans_and_they_see_only_the_users_tools() {
    let b = broker();
    // An ordinary agent's task, and the user on the main socket.
    let (_l, _t, mut claude) = start(&b, false);
    let e = submit(&mut claude, json!([read()])).unwrap_err();
    assert_eq!(e.code, rpc::NOT_PERMITTED);
    let e = submit(&mut b.client(), json!([read()])).unwrap_err();
    assert_eq!(e.code, rpc::NOT_PERMITTED);
    // Agents can't start a plan-only task for themselves.
    let e = claude
        .request(
            "agent.start",
            json!({ "agent": "orchestrator", "plan_only": true }),
            &[],
        )
        .unwrap_err();
    assert_eq!(e.code, rpc::NOT_PERMITTED);

    let (_l, _t, mut orch) = start(&b, true);
    let list = orch.request("capabilities.list", json!({}), &[]).unwrap();
    let mut ids: Vec<&str> = list["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    ids.sort_unstable();
    assert_eq!(ids, ["probe.read", "probe.send"]);
}

/// The image's default policy (`image/policy.json`, filled in with the
/// user's uid by `image/capd-policy.sh`) gives the user's plans their local
/// file tools and gives agents nothing: an agent task sees no tools and is
/// refused when it calls one, even one the user holds.
#[test]
fn the_images_default_policy_gives_agents_nothing() {
    let template: Value = serde_json::from_str(include_str!("../../image/policy.json")).unwrap();
    let mut ids: Vec<String> = Vec::new();
    for g in template["grants"].as_array().unwrap() {
        // Only the user, never an agent or any other subject.
        assert_eq!(g["subject"], "uid/@UID@", "{g}");
        ids.push(g["capability"].as_str().unwrap().to_owned());
    }
    assert!(!ids.is_empty());
    let manifests: Vec<Value> = ids
        .iter()
        .map(|id| {
            let mut m = probe(id, "read");
            m["input_schema"]["properties"]["location"] = json!({ "type": "string" });
            m
        })
        .collect();
    let policy: Value = serde_json::from_str(
        &include_str!("../../image/policy.json").replace("uid/@UID@", &my_subject()),
    )
    .unwrap();
    let b = TestBroker::start(&manifests, &policy);
    assert!(b.refused.is_empty(), "{:?}", b.refused);

    // The user's plans see every tool in the template.
    let (_l, _t, mut orch) = start(&b, true);
    let list = orch.request("capabilities.list", json!({}), &[]).unwrap();
    let mut seen: Vec<&str> = list["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    seen.sort_unstable();
    let mut want: Vec<&str> = ids.iter().map(String::as_str).collect();
    want.sort_unstable();
    assert_eq!(seen, want);

    // An agent sees none and can't call one.
    let (_l2, _t2, mut claude) = start(&b, false);
    let list = claude.request("capabilities.list", json!({}), &[]).unwrap();
    assert_eq!(list["capabilities"], json!([]));
    for id in &ids {
        let r = claude.request(
            "capabilities.call",
            json!({ "capability": id, "input": { "mode": "handles" } }),
            &[],
        );
        assert!(r.is_err(), "an agent ran {id}: {r:?}");
    }
    // Nothing ran.
    assert!(
        !audit(&b)
            .iter()
            .any(|e| e["outcome"] == "ok" && ids.iter().any(|id| e["capability"] == id.as_str())),
        "a provider ran"
    );
}
