//! `wx-voice`: one utterance through the voice engine
//! (docs/milestones/m3-voice.md). `wx voice` runs it.
//!
//! Dictation prints the text; command mode prints a command's name; intent
//! mode starts `wx do` with the text. The raw transcript is kept: `--json`
//! shows it next to what was delivered.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use wx_voice::cleanup::{self, Models};
use wx_voice::utterance::{self, Mode};
use wx_voice::vocab::{self, Vocabulary};
use wx_voice::{Engine, VadSettings, dictate, models, read_wav};

const USAGE: &str = "\
usage: wx voice [--mode dictation|command|intent] (--file WAV | --text TEXT) [OPTIONS]

  --file WAV           one utterance from a recording (16 kHz mono is best)
  --text TEXT          skip speech-to-text: TEXT is the transcript
                       (without either, the microphone, which needs the M4 hardware)
  --model NAME         speech model (default parakeet-110m)
  --threads N          speech decoding threads
  --vocab FILE         names to recognise, one per line
                       (default ~/.config/wixzel/voice/vocabulary.txt if it exists)
  --bias               also bias Parakeet's decoder toward the names (hotwords)
  --no-cleanup         don't clean up with the local model (also off when
                       ~/.config/wixzel/voice/settings says cleanup=off)
  --models SOCKET      the model service (default $XDG_RUNTIME_DIR/wixzel/models.sock)
  --model-socket SOCKET  an open model task socket instead of the service
  --cleanup-model NAME the model the cleanup asks for (default: the service's default)
  --wx PATH            the wx that intent mode runs (default: beside this program, then PATH)
  --json               print everything: raw, heard, text, what the cleanup did
  --events             for the voice overlay: report the level, the words so far
                       and the result as JSON lines; a line \"send\" on stdin (or
                       stdin closing) ends the utterance. A --file is played at
                       the pace of speech; without one, the recorder in
                       WX_VOICE_RECORDER (default: arecord) is the microphone.
                       Intent mode reports the request instead of running wx do";

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(e) => {
            eprintln!("wx voice: {e}");
            ExitCode::from(2)
        }
    }
}

#[derive(Default)]
struct Args {
    mode: Option<Mode>,
    file: Option<PathBuf>,
    text: Option<String>,
    model: Option<String>,
    threads: Option<usize>,
    vocab: Option<PathBuf>,
    bias: bool,
    no_cleanup: bool,
    models: Option<PathBuf>,
    model_socket: Option<PathBuf>,
    cleanup_model: Option<String>,
    wx: Option<PathBuf>,
    json: bool,
    events: bool,
}

fn parse_args() -> Result<Args, String> {
    let mut a = Args::default();
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut value = || it.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--mode" => {
                let m = value()?;
                a.mode = Some(Mode::parse(&m).ok_or(format!("no mode {m}\n{USAGE}"))?);
            }
            "--file" => a.file = Some(value()?.into()),
            "--text" => a.text = Some(value()?),
            "--model" => a.model = Some(value()?),
            "--threads" => {
                a.threads = Some(value()?.parse().map_err(|_| "--threads needs a number")?)
            }
            "--vocab" => a.vocab = Some(value()?.into()),
            "--bias" => a.bias = true,
            "--no-cleanup" => a.no_cleanup = true,
            "--models" => a.models = Some(value()?.into()),
            "--model-socket" => a.model_socket = Some(value()?.into()),
            "--cleanup-model" => a.cleanup_model = Some(value()?),
            "--wx" => a.wx = Some(value()?.into()),
            "--json" => a.json = true,
            "--events" => a.events = true,
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            _ => return Err(USAGE.into()),
        }
    }
    if a.file.is_some() && a.text.is_some() {
        return Err("--file or --text, not both".into());
    }
    Ok(a)
}

fn run() -> Result<ExitCode, String> {
    let a = parse_args()?;
    let mode = a.mode.unwrap_or(Mode::Dictation);

    let mut vocabulary = vocab::from_context();
    let vocab_file = a.vocab.clone().or_else(|| {
        let f = vocab::default_file();
        f.is_file().then_some(f)
    });
    if let Some(f) = &vocab_file {
        vocabulary.extend(&Vocabulary::load(f)?);
    }

    if a.events {
        return events(&a, mode, &vocabulary);
    }

    let raw = match (&a.file, &a.text) {
        (_, Some(text)) => text.clone(),
        (Some(file), None) => transcribe(&a, file, &vocabulary)?,
        (None, None) => {
            return Err(
                "the microphone needs real hardware and push-to-talk (M4); use --file WAV".into(),
            );
        }
    };

    let u = utterance::process(mode, &raw, &vocabulary, cleanup_options(&a).as_ref());

    if let Some(why) = u.cleanup.reason() {
        eprintln!(
            "wx voice: cleanup {}: {why}; using what was heard",
            u.cleanup.kind()
        );
    }
    match mode {
        Mode::Dictation => {
            print(&a, &u, &u.text);
            Ok(ExitCode::SUCCESS)
        }
        Mode::Command => match u.command.clone().expect("command mode parses") {
            Ok(c) => {
                print(&a, &u, c.name());
                Ok(ExitCode::SUCCESS)
            }
            Err(e) => {
                if a.json {
                    println!("{}", u.to_json());
                }
                eprintln!("wx voice: {e}");
                Ok(ExitCode::FAILURE)
            }
        },
        Mode::Intent => {
            let args = u.intent_args()?;
            if a.json {
                println!("{}", u.to_json());
            }
            let wx = a.wx.clone().unwrap_or_else(find_wx);
            eprintln!("wx voice: asking: {}", u.text);
            let status = Command::new(&wx)
                .args(&args)
                .status()
                .map_err(|e| format!("couldn't run {}: {e}", wx.display()))?;
            Ok(ExitCode::from(
                status.code().unwrap_or(1).clamp(0, 255) as u8
            ))
        }
    }
}

/// No cleanup with `--no-cleanup`, or when "Clean up what I say" is off in
/// Settings (`cleanup=off` in ~/.config/wixzel/voice/settings).
fn cleanup_options(a: &Args) -> Option<cleanup::Options> {
    (!a.no_cleanup && wx_voice::settings::cleanup_on_here()).then(|| cleanup::Options {
        models: match &a.model_socket {
            Some(s) => Models::Task(s.clone()),
            None => Models::Service(a.models.clone().unwrap_or_else(cleanup::default_service)),
        },
        model: a.cleanup_model.clone().unwrap_or_else(|| "default".into()),
    })
}

/// One JSON line on stdout. If the overlay is gone there's no one to tell,
/// so a write that fails ends the utterance, and its audio with it.
fn emit(v: &serde_json::Value) {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    if writeln!(out, "{v}").and_then(|()| out.flush()).is_err() {
        std::process::exit(1);
    }
}

/// `--events`: one utterance as it's spoken, for the voice overlay
/// (m4-toolkit.md, "The voice overlay").
fn events(a: &Args, mode: Mode, vocabulary: &Vocabulary) -> Result<ExitCode, String> {
    use serde_json::json;
    use std::io::BufRead;
    use wx_voice::live::{self, Audio};

    if a.text.is_some() {
        return Err("--events takes --file or the microphone, not --text".into());
    }
    // The microphone starts first, so nothing said while the model loads is
    // lost. A recording plays once the model is ready, as it would be heard.
    let (tx, rx) = live::channel();
    let mut recorder = match &a.file {
        Some(_) => None,
        None => Some(live::record(tx.clone())?),
    };
    let player = tx.clone();
    // The release: "send" on stdin, or stdin closing.
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            match line {
                Ok(l) if l.trim() == "send" => break,
                Ok(_) => {}
                Err(_) => break,
            }
        }
        let _ = tx.send(Audio::End);
    });

    let engine = load_engine(a, vocabulary)?;
    if let Some(file) = &a.file {
        live::play_file(file, player)?;
    } else {
        drop(player);
    }
    let transcript = live::listen(
        &engine,
        &rx,
        |level| emit(&json!({ "event": "level", "level": (level * 100.0).round() / 100.0 })),
        |words| emit(&json!({ "event": "words", "text": words })),
        || {
            if let Some(child) = recorder.as_mut() {
                let _ = child.kill();
                let _ = child.wait();
            }
            emit(&json!({ "event": "released" }));
        },
    );
    let raw = transcript?.text;

    let u = utterance::process(mode, &raw, vocabulary, cleanup_options(a).as_ref());
    if let Some(why) = u.cleanup.reason() {
        eprintln!(
            "wx voice: cleanup {}: {why}; using what was heard",
            u.cleanup.kind()
        );
    }
    let mut heard = u.to_json();
    heard["event"] = json!("heard");
    emit(&heard);
    match mode {
        Mode::Intent => match u.intent_args() {
            Ok(args) => {
                let request = &args[2];
                emit(&json!({ "event": "intent", "request": request }));
                Ok(ExitCode::SUCCESS)
            }
            Err(e) => {
                eprintln!("wx voice: {e}");
                Ok(ExitCode::FAILURE)
            }
        },
        Mode::Command if !matches!(u.command, Some(Ok(_))) => Ok(ExitCode::FAILURE),
        _ => Ok(ExitCode::SUCCESS),
    }
}

fn print(a: &Args, u: &utterance::Utterance, line: &str) {
    if a.json {
        println!("{}", u.to_json());
    } else {
        println!("{line}");
    }
}

/// Speech to text, one utterance from a file, fed as fast as it decodes.
fn transcribe(a: &Args, file: &Path, vocabulary: &Vocabulary) -> Result<String, String> {
    let samples = read_wav(file)?;
    let engine = load_engine(a, vocabulary)?;
    Ok(dictate(&engine, &samples, false)?.transcript.text)
}

/// The speech model and VAD, biased toward the names with `--bias`.
fn load_engine(a: &Args, vocabulary: &Vocabulary) -> Result<Engine, String> {
    let dir = models::models_dir();
    let mut options = models::Options::new(
        a.threads
            .unwrap_or_else(|| std::thread::available_parallelism().map_or(2, |n| n.get().min(4))),
    );
    let name = a.model.as_deref().unwrap_or(models::DEFAULT_MODEL);
    // The decoder takes hotwords from a file; a private copy holds only names.
    let mut hotwords = None;
    if a.bias && !vocabulary.is_empty() {
        let path = std::env::temp_dir().join(format!("wx-voice-hotwords-{}", std::process::id()));
        std::fs::write(&path, vocabulary.names().join("\n") + "\n")
            .map_err(|e| format!("{}: {e}", path.display()))?;
        options.decoding = models::Decoding::Hotwords {
            file: path.clone(),
            score: models::HOTWORDS_SCORE,
        };
        hotwords = Some(path);
    }
    let recognizer = models::load(&dir, name, &options);
    if let Some(p) = &hotwords {
        // Loaded (or failed): the decoder has read it.
        let _ = std::fs::remove_file(p);
    }
    let vad = dir.join(models::VAD);
    Ok(Engine::new(
        recognizer?,
        &vad.to_string_lossy(),
        &VadSettings::default(),
    ))
}

/// `wx` beside this program, else the one on PATH.
fn find_wx() -> PathBuf {
    std::env::current_exe()
        .ok()
        .map(|e| e.with_file_name("wx"))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from("wx"))
}
