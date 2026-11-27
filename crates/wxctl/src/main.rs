//! `wxctl`: talk to `capd` from a shell.

use std::fs::File;
use std::os::fd::AsFd;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use capd::client::{Client, default_socket};
use serde_json::{Map, Value, json};

const USAGE: &str = "\
usage: wxctl [--socket PATH] COMMAND

commands:
  whoami                      who capd thinks you are
  list                        capabilities you can use
  call CAPABILITY key=value…  call one; file handles are opened from the path you give
  call CAPABILITY --json JSON call one with raw JSON input (no handles)
  audit [N]                   the last N audit entries (default 20)
  verify                      check the audit log's hash chain
  bench [N]                   time N round trips to capd (default 1000)";

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut socket = default_socket();
    if args.first().map(String::as_str) == Some("--socket") {
        if args.len() < 2 {
            return usage();
        }
        socket = PathBuf::from(args.remove(1));
        args.remove(0);
    }
    let Some(command) = args.first().cloned() else {
        return usage();
    };
    let rest = &args[1..];

    let mut client = match Client::connect(&socket) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("wxctl: can't reach capd at {}: {e}", socket.display());
            return ExitCode::FAILURE;
        }
    };
    let result = match command.as_str() {
        "whoami" => whoami(&mut client),
        "list" => list(&mut client),
        "call" => call(&mut client, rest),
        "audit" => audit(&mut client, rest),
        "verify" => verify(&mut client),
        "bench" => bench(&mut client, rest),
        _ => return usage(),
    };
    match result {
        Ok(code) => code,
        Err(e) => {
            eprintln!("wxctl: {e}");
            ExitCode::FAILURE
        }
    }
}

fn usage() -> ExitCode {
    eprintln!("{USAGE}");
    ExitCode::from(2)
}

type Result<T> = std::result::Result<T, String>;

fn rpc(client: &mut Client, method: &str, params: Value) -> Result<Value> {
    client
        .request(method, params, &[])
        .map_err(|e| e.to_string())
}

fn whoami(client: &mut Client) -> Result<ExitCode> {
    let hello = rpc(client, "capd.hello", json!({}))?;
    println!("subject: {}", hello["subject"].as_str().unwrap_or("?"));
    println!("task:    {}", hello["task"].as_str().unwrap_or("?"));
    println!("capd:    {}", hello["capd"].as_str().unwrap_or("?"));
    Ok(ExitCode::SUCCESS)
}

fn list(client: &mut Client) -> Result<ExitCode> {
    let caps = rpc(client, "capabilities.list", json!({}))?;
    let caps = caps["capabilities"].as_array().cloned().unwrap_or_default();
    if caps.is_empty() {
        println!("No capabilities are granted to you.");
    }
    for c in caps {
        let args: Vec<String> = c["input_schema"]["properties"]
            .as_object()
            .map(|p| p.iter().map(|(name, s)| describe_arg(name, s)).collect())
            .unwrap_or_default();
        println!(
            "{}  [{}]",
            c["id"].as_str().unwrap_or("?"),
            c["effect_class"].as_str().unwrap_or("?")
        );
        println!("    {}", c["description"].as_str().unwrap_or(""));
        println!(
            "    wxctl call {} {}",
            c["id"].as_str().unwrap_or("?"),
            args.join(" ")
        );
    }
    Ok(ExitCode::SUCCESS)
}

fn describe_arg(name: &str, schema: &Value) -> String {
    if schema.get("x-handle").is_some() {
        return format!("{name}=PATH");
    }
    match schema.get("enum").and_then(Value::as_array) {
        Some(e) => {
            let options: Vec<String> = e
                .iter()
                .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_owned))
                .collect();
            format!("{name}={}", options.join("|"))
        }
        None => format!("{name}=…"),
    }
}

fn call(client: &mut Client, rest: &[String]) -> Result<ExitCode> {
    let Some(capability) = rest.first() else {
        return Ok(usage());
    };
    let mut input = Map::new();
    let mut files = Vec::new();

    if rest.get(1).map(String::as_str) == Some("--json") {
        let text = rest.get(2).ok_or("--json needs a value")?;
        let value: Value = serde_json::from_str(text).map_err(|e| format!("--json: {e}"))?;
        input = value
            .as_object()
            .cloned()
            .ok_or("--json must be an object")?;
    } else {
        // Look up the schema so values get the right type and handles get opened.
        let caps = rpc(client, "capabilities.list", json!({}))?;
        let schema = caps["capabilities"]
            .as_array()
            .and_then(|a| a.iter().find(|c| c["id"] == capability.as_str()))
            .map(|c| c["input_schema"].clone())
            .unwrap_or(Value::Null);
        for arg in &rest[1..] {
            let (key, value) = arg
                .split_once('=')
                .ok_or_else(|| format!("expected key=value, got {arg}"))?;
            let prop = &schema["properties"][key];
            let value = if prop.get("x-handle").is_some() {
                let file = File::open(value).map_err(|e| format!("{value}: {e}"))?;
                files.push(file);
                json!({ "$handle": files.len() - 1 })
            } else {
                match prop["type"].as_str() {
                    Some("integer" | "number" | "boolean") => serde_json::from_str(value)
                        .map_err(|_| format!("{key}: expected a {}", prop["type"]))?,
                    _ => Value::String(value.to_owned()),
                }
            };
            input.insert(key.to_owned(), value);
        }
    }

    let handles: Vec<_> = files.iter().map(AsFd::as_fd).collect();
    match client.call(capability, Value::Object(input), &handles) {
        Ok(result) => {
            println!(
                "{}",
                serde_json::to_string_pretty(&result["output"]).unwrap_or_default()
            );
            Ok(ExitCode::SUCCESS)
        }
        Err(e) => {
            let detail = e
                .data
                .as_ref()
                .and_then(|d| d["code"].as_str())
                .map(|c| format!(" [{c}]"))
                .unwrap_or_default();
            eprintln!("refused: {}{detail}", e.message);
            Ok(ExitCode::FAILURE)
        }
    }
}

fn audit(client: &mut Client, rest: &[String]) -> Result<ExitCode> {
    let limit: u64 = rest
        .first()
        .map_or(Ok(20), |n| n.parse().map_err(|_| "N must be a number"))?;
    let tail = rpc(client, "audit.tail", json!({ "limit": limit }))?;
    for e in tail["entries"].as_array().cloned().unwrap_or_default() {
        let when = utc(e["ts"].as_u64().unwrap_or(0));
        let reason = e["reason"]
            .as_str()
            .map(|r| format!(": {r}"))
            .unwrap_or_default();
        println!(
            "#{:<5} {when}  {} → {}  {}{reason}",
            e["seq"].as_u64().unwrap_or(0),
            e["subject"].as_str().unwrap_or("?"),
            e["capability"].as_str().unwrap_or("?"),
            e["outcome"].as_str().unwrap_or("?"),
        );
    }
    Ok(ExitCode::SUCCESS)
}

fn verify(client: &mut Client) -> Result<ExitCode> {
    let v = rpc(client, "audit.verify", json!({}))?;
    if v["ok"] == true {
        println!("Audit log intact: {} entries.", v["entries"]);
        Ok(ExitCode::SUCCESS)
    } else {
        println!(
            "Audit log FAILED verification: {}",
            v["error"].as_str().unwrap_or("?")
        );
        Ok(ExitCode::FAILURE)
    }
}

/// Times round trips that go through the broker but never start a provider:
/// `capd.hello`, and a call that's refused (so it's validated, decided and audited).
fn bench(client: &mut Client, rest: &[String]) -> Result<ExitCode> {
    let n: usize = rest
        .first()
        .map_or(Ok(1000), |n| n.parse().map_err(|_| "N must be a number"))?;
    let n = n.max(10);
    let mut run = |label: &str, f: &mut dyn FnMut(&mut Client)| {
        let mut times: Vec<u128> = (0..n)
            .map(|_| {
                let start = Instant::now();
                f(client);
                start.elapsed().as_micros()
            })
            .collect();
        times.sort_unstable();
        println!(
            "{label:<28} p50 {:>5} µs   p99 {:>5} µs   max {:>6} µs",
            times[n / 2],
            times[n * 99 / 100],
            times[n - 1]
        );
    };
    run("hello (round trip)", &mut |c| {
        let _ = c.request("capd.hello", json!({}), &[]);
    });
    run("refused call (+ audit write)", &mut |c| {
        let _ = c.call("bench.not_granted", json!({}), &[]);
    });
    println!("Budget: ≤ 1000 µs of broker overhead per call (architecture §4.14).");
    Ok(ExitCode::SUCCESS)
}

/// `YYYY-MM-DD HH:MM:SS` in UTC, from a Unix time.
fn utc(ts: u64) -> String {
    let (days, secs) = (ts / 86_400, ts % 86_400);
    // Civil-from-days (Howard Hinnant's algorithm).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}",
        secs / 3600,
        secs / 60 % 60,
        secs % 60
    )
}

#[cfg(test)]
mod tests {
    use super::utc;

    #[test]
    fn formats_utc() {
        assert_eq!(utc(0), "1970-01-01 00:00:00");
        assert_eq!(utc(1_795_600_000), "2026-11-25 09:46:40");
    }
}
