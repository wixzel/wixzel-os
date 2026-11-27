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
  --no-cleanup         don't clean up with the local model
  --models SOCKET      the model service (default $XDG_RUNTIME_DIR/wixzel/models.sock)
  --model-socket SOCKET  an open model task socket instead of the service
  --cleanup-model NAME the model the cleanup asks for (default: the service's default)
  --wx PATH            the wx that intent mode runs (default: beside this program, then PATH)
  --json               print everything: raw, heard, text, what the cleanup did";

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

    let raw = match (&a.file, &a.text) {
        (_, Some(text)) => text.clone(),
        (Some(file), None) => transcribe(&a, file, &vocabulary)?,
        (None, None) => {
            return Err(
                "the microphone needs real hardware and push-to-talk (M4); use --file WAV".into(),
            );
        }
    };

    let cleanup = (!a.no_cleanup).then(|| cleanup::Options {
        models: match &a.model_socket {
            Some(s) => Models::Task(s.clone()),
            None => Models::Service(a.models.clone().unwrap_or_else(cleanup::default_service)),
        },
        model: a.cleanup_model.clone().unwrap_or_else(|| "default".into()),
    });
    let u = utterance::process(mode, &raw, &vocabulary, cleanup.as_ref());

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
    if let Some(p) = hotwords {
        let _ = std::fs::remove_file(p);
    }
    let vad = dir.join(models::VAD);
    let engine = Engine::new(recognizer?, &vad.to_string_lossy(), &VadSettings::default());
    Ok(dictate(&engine, &samples, false)?.transcript.text)
}

/// `wx` beside this program, else the one on PATH.
fn find_wx() -> PathBuf {
    std::env::current_exe()
        .ok()
        .map(|e| e.with_file_name("wx"))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from("wx"))
}
