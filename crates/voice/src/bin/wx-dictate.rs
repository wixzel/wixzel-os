//! `wx-dictate [--model NAME] [--threads N] [--beam] [--hotwords FILE [--hotwords-score N]] [--fast] FILE.wav`
//!
//! Transcribes a recording the way a held key would: the audio is fed at the
//! pace of speech, and the text is printed on "release". Timings go to stderr.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use wx_voice::{Engine, VadSettings, dictate, duration, models, read_wav};

const USAGE: &str = "usage: wx-dictate [--model NAME] [--threads N] [--beam] [--hotwords FILE [--hotwords-score N]] [--fast] FILE.wav";

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("wx-dictate: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let mut model = models::DEFAULT_MODEL.to_owned();
    let mut options = models::Options::new(default_threads());
    let mut real_time = true;
    let mut file = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--model" => model = args.next().ok_or(USAGE)?,
            "--threads" => {
                options.threads = args
                    .next()
                    .and_then(|n| n.parse().ok())
                    .ok_or("--threads needs a number")?
            }
            "--beam" | "--hotwords" | "--hotwords-score" => {
                models::parse_decoding(&arg, &mut args, &mut options.decoding)?
            }
            "--fast" => real_time = false,
            "-h" | "--help" => {
                println!("{USAGE}\nmodels: {}", models::MODELS.join(", "));
                return Ok(());
            }
            _ if file.is_none() && !arg.starts_with('-') => file = Some(PathBuf::from(arg)),
            _ => return Err(USAGE.into()),
        }
    }
    let file = file.ok_or(USAGE)?;

    let samples = read_wav(&file)?;
    let dir = models::models_dir();
    let loading = Instant::now();
    let recognizer = models::load(&dir, &model, &options)?;
    let vad = dir.join(models::VAD);
    let engine = Engine::new(recognizer, &vad.to_string_lossy(), &VadSettings::default());
    let loaded = loading.elapsed();

    let d = dictate(&engine, &samples, real_time)?;
    println!("{}", d.transcript.text);
    eprintln!(
        "{model}: release to text {:.0} ms · {:.1} s of audio · {} phrases · decoding {:.0} ms · load {:.0} ms",
        d.release_to_text.as_secs_f64() * 1e3,
        duration(&samples).as_secs_f64(),
        d.transcript.phrases,
        d.transcript.decoding.as_secs_f64() * 1e3,
        loaded.as_secs_f64() * 1e3,
    );
    Ok(())
}

fn default_threads() -> usize {
    std::thread::available_parallelism().map_or(2, |n| n.get().min(4))
}
