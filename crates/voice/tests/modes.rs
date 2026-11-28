//! Each mode on recorded audio, through the `wx-voice` binary, with a
//! stand-in for the model (docs/milestones/m3-voice.md#tests). Needs
//! dev/voice-models.sh vad moonshine-tiny; the names set is in tests/data/names.

mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Output};

use capd::dev::temp_dir;
use serde_json::Value;

const BIN: &str = env!("CARGO_BIN_EXE_wx-voice");

fn voice(args: &[&str]) -> Output {
    Command::new(BIN)
        .args(["--model", common::MODEL, "--threads", "2"])
        .args(args)
        .output()
        .unwrap()
}

fn json(out: &Output) -> Value {
    let stdout = String::from_utf8_lossy(&out.stdout);
    serde_json::from_str(stdout.trim()).unwrap_or_else(|_| {
        panic!(
            "not JSON: {stdout}\n{}",
            String::from_utf8_lossy(&out.stderr)
        )
    })
}

fn wav(dir: &Path, name: &str) -> String {
    dir.join(name).to_string_lossy().into_owned()
}

#[test]
fn dictation_cleans_up_through_the_model_and_keeps_the_raw_text() {
    let Some(models) = common::models() else {
        return;
    };
    let dir = temp_dir("voice-dictation");
    let (socket, asked) = common::stand_in(&dir, common::honest);
    let file = wav(&models.join(common::MODEL), "test_wavs/0.wav");
    let out = voice(&[
        "--file",
        &file,
        "--model-socket",
        socket.to_str().unwrap(),
        "--json",
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v = json(&out);
    assert_eq!(v["mode"], "dictation");
    assert_eq!(v["cleanup"], "cleaned");
    let raw = v["raw"].as_str().unwrap();
    assert!(
        raw.to_lowercase().contains("ask not what your country"),
        "{v}"
    );
    assert!(v["text"].as_str().unwrap().ends_with('.'), "{v}");
    // The model was asked with the heard text, held to a schema.
    let request = asked.try_recv().unwrap();
    assert_eq!(request["messages"][1]["content"], v["heard"]);
    assert!(request["response_format"]["json_schema"]["schema"].is_object());

    // Plain output is just the text; --no-cleanup gives what was heard.
    let plain = voice(&["--file", &file, "--no-cleanup"]);
    assert_eq!(String::from_utf8_lossy(&plain.stdout).trim(), raw);
}

#[test]
fn command_mode_recognises_commands_and_nothing_else() {
    let (Some(_), Some(set)) = (common::models(), common::names_set()) else {
        return;
    };
    let commands = set.join("commands");
    for (file, name) in [
        ("cmd-new-paragraph.wav", "new-paragraph"),
        ("cmd-send.wav", "send"),
    ] {
        let out = voice(&["--mode", "command", "--file", &wav(&commands, file)]);
        assert!(
            out.status.success(),
            "{file}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), name);
    }
    // A sentence is not a command, even with a model and a vocabulary.
    let out = voice(&["--mode", "command", "--file", &wav(&set, "n01.wav")]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("isn't a command"));
    // And voice can't approve.
    let out = voice(&["--mode", "command", "--text", "Approve it."]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("can't approve"));
}

#[test]
fn intent_mode_starts_wx_do_with_the_transcript() {
    let (Some(_), Some(set)) = (common::models(), common::names_set()) else {
        return;
    };
    let dir = temp_dir("voice-intent");
    // A stand-in wx that records its arguments, one per line.
    let fake = dir.join("wx");
    let got = dir.join("args");
    std::fs::write(
        &fake,
        format!("#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\n", got.display()),
    )
    .unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let vocab = dir.join("vocab.txt");
    std::fs::write(&vocab, "Tauri\n").unwrap();
    let out = voice(&[
        "--mode",
        "intent",
        "--file",
        &wav(&set, "n15.wav"),
        "--no-cleanup",
        "--vocab",
        vocab.to_str().unwrap(),
        "--wx",
        fake.to_str().unwrap(),
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let args = std::fs::read_to_string(&got).unwrap();
    let args: Vec<&str> = args.lines().collect();
    assert_eq!(&args[..2], ["do", "--"], "{args:?}");
    assert_eq!(args.len(), 3, "the request is one argument: {args:?}");
    assert!(args[2].contains("project in the editor"), "{args:?}");
}

#[test]
fn without_the_service_dictation_still_works() {
    let Some(models) = common::models() else {
        return;
    };
    let file = wav(&models.join(common::MODEL), "test_wavs/0.wav");
    let out = voice(&[
        "--file",
        &file,
        "--models",
        "/nonexistent/models.sock",
        "--json",
    ]);
    assert!(out.status.success());
    let v = json(&out);
    assert_eq!(v["cleanup"], "unavailable");
    assert_eq!(v["text"], v["heard"]);
    assert!(String::from_utf8_lossy(&out.stderr).contains("using what was heard"));
}

#[test]
fn the_microphone_says_it_needs_hardware() {
    let out = Command::new(BIN).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("needs real hardware"));
}
