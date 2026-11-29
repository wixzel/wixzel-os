//! The everyday settings provider (ADR-0020), built in this package with a
//! stand-in for the programs it runs, so the attack suite's tests can pin it
//! and see exactly what it would have run. Reads get canned answers (with
//! hostile network names); every other `nmcli` call succeeds and does
//! nothing. Each call is recorded, one JSON argv a line, in the voice folder
//! (the one folder a writing session provider may write to), where the test
//! reads it back.

use std::io::Write;

use wx_provider::{Error, serve};
use wx_settings_core::Run;
use wx_settings_core::everyday::handle;

/// Saved and nearby networks whose names are shell, for the injection tests.
const ANSWERS: &[(&str, &str)] = &[
    ("nmcli -t radio wifi", "enabled\n"),
    (
        "nmcli -t -f NAME,TYPE connection show",
        "Home; rm -rf ~:802-11-wireless\nWired:802-3-ethernet\n",
    ),
    (
        "nmcli -t -f IN-USE,SSID,SIGNAL,SECURITY device wifi list --rescan no",
        "*:Home; rm -rf ~:80:WPA2\n :Cafe $(touch /tmp/x):70:\n :Locked:60:WPA2\n",
    ),
];

struct Stand;

impl Run for Stand {
    fn run(&self, program: &str, args: &[&str]) -> Result<String, String> {
        let mut argv = vec![program.to_owned()];
        argv.extend(args.iter().map(|a| (*a).to_owned()));
        if let Some(home) = std::env::var_os("HOME") {
            let log = std::path::Path::new(&home).join(".config/wixzel/voice/ran.jsonl");
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(log)
            {
                let _ = writeln!(f, "{}", serde_json::Value::from(argv.clone()));
            }
        }
        let joined = argv.join(" ");
        if let Some((_, out)) = ANSWERS.iter().find(|(prefix, _)| joined == *prefix) {
            return Ok((*out).to_owned());
        }
        if program == "nmcli" {
            return Ok(String::new());
        }
        Err(format!("no {program} here"))
    }
}

fn main() -> std::process::ExitCode {
    serve(|request| handle(&request.input, &Stand).map_err(|f| Error::new(f.code, f.message)))
}
