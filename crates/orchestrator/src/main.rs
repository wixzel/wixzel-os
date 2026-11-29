//! `wx-orchestrator [--capd PATH] [--models PATH] [--model NAME] REQUEST…`:
//! plans one request and has `capd` run it. `wx do` starts it in a sandbox
//! with a plan-only task; it has no grants of its own.
//!
//! `wx-orchestrator --eval FILE [--model NAME]` proposes each request in an
//! ask-bar eval (ADR-0023) and reports how each tier did. Nothing is run.

use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "usage: wx-orchestrator [--capd PATH] [--models PATH] [--model NAME] REQUEST\n       \
wx-orchestrator --eval FILE [--capd PATH] [--models PATH] [--model NAME]";

fn main() -> ExitCode {
    let mut o = orchestrator::Options {
        capd: capd::client::default_socket(),
        models: std::env::var_os("WX_MODELS_SOCKET")
            .map_or_else(|| PathBuf::from("/run/wx/models.sock"), PathBuf::from),
        model: "default".into(),
    };
    let mut words = Vec::new();
    let mut eval: Option<PathBuf> = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let target = match arg.as_str() {
            "--capd" => &mut o.capd,
            "--models" => &mut o.models,
            "--model" => {
                o.model = args.next().unwrap_or_default();
                continue;
            }
            "--eval" => eval.insert(PathBuf::new()),
            a if a.starts_with("--") => {
                eprintln!("{USAGE}");
                return ExitCode::from(2);
            }
            _ => {
                words.push(arg);
                continue;
            }
        };
        match args.next() {
            Some(v) => *target = PathBuf::from(v),
            None => {
                eprintln!("{USAGE}");
                return ExitCode::from(2);
            }
        }
    }
    if let Some(file) = eval {
        if !words.is_empty() || o.model.is_empty() {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
        let report = std::fs::read_to_string(&file)
            .map_err(|e| format!("{}: {e}", file.display()))
            .and_then(|t| {
                serde_json::from_str::<serde_json::Value>(&t)
                    .map_err(|e| format!("{}: {e}", file.display()))
            })
            .and_then(|v| orchestrator::evaluate(&o, &v));
        return match report {
            Ok(r) => {
                print!("{r}");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("{e}");
                ExitCode::FAILURE
            }
        };
    }
    let request = words.join(" ");
    if request.trim().is_empty() || o.model.is_empty() {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }
    let waiting = |n: u64| eprintln!("Waiting for your approval (request {n})…");
    match orchestrator::orchestrate(&o, &request, waiting) {
        Ok(outcome) => {
            println!(
                "{}",
                orchestrator::describe(&outcome.results, &outcome.tools)
            );
            let failed = outcome.results["completed"] != outcome.results["of"];
            if failed {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            }
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
