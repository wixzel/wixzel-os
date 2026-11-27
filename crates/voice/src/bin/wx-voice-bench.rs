//! `wx-voice-bench --set DIR [--models a,b] [--threads N] [--beam] [--hotwords FILE [--hotwords-score N]] [--vocab FILE] [--fast] [--verbose]`
//!
//! Runs each model over every `DIR/*.wav` (16 kHz mono) with a matching
//! `.txt` of the words said, and prints a Markdown table: load time, memory,
//! release-to-text latency, real-time factor and word error rate. Each model
//! runs in its own process, so load time and memory aren't skewed by the
//! model before it. `--vocab FILE` applies the vocabulary correction (M3
//! §F) to each transcript before it's scored.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use wx_voice::vocab::Vocabulary;
use wx_voice::wer::Tally;
use wx_voice::{Engine, VadSettings, dictate, duration, models, read_wav};

const USAGE: &str = "usage: wx-voice-bench --set DIR [--models a,b] [--threads N] [--beam] [--hotwords FILE [--hotwords-score N]] [--vocab FILE] [--fast] [--verbose]";

struct Recording {
    name: String,
    samples: Vec<f32>,
    text: String,
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("wx-voice-bench: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let mut set = None;
    let mut names: Vec<String> = models::MODELS.iter().map(|m| m.to_string()).collect();
    let mut threads = std::thread::available_parallelism().map_or(2, |n| n.get().min(4));
    let mut real_time = true;
    let mut verbose = false;
    let mut decoding = models::Decoding::Greedy;
    let mut vocab: Option<PathBuf> = None;
    // Internal: run one model and print its row.
    let mut row_for = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--set" => set = Some(PathBuf::from(args.next().ok_or(USAGE)?)),
            "--models" => {
                names = args
                    .next()
                    .ok_or(USAGE)?
                    .split(',')
                    .map(str::to_owned)
                    .collect()
            }
            "--threads" => {
                threads = args
                    .next()
                    .and_then(|n| n.parse().ok())
                    .ok_or("--threads needs a number")?
            }
            "--fast" => real_time = false,
            "--verbose" => verbose = true,
            "--beam" | "--hotwords" | "--hotwords-score" => {
                models::parse_decoding(&arg, &mut args, &mut decoding)?
            }
            "--vocab" => vocab = Some(PathBuf::from(args.next().ok_or(USAGE)?)),
            "--row" => row_for = Some(args.next().ok_or(USAGE)?),
            _ => return Err(USAGE.into()),
        }
    }
    let set = set.ok_or(USAGE)?;
    let recordings = load_set(&set)?;
    let audio: Duration = recordings.iter().map(|r| duration(&r.samples)).sum();
    if let Some(name) = row_for {
        let options = models::Options { threads, decoding };
        let vocab = match &vocab {
            Some(f) => Some(Vocabulary::load(f)?),
            None => None,
        };
        return row(
            &name,
            &recordings,
            audio,
            &options,
            vocab.as_ref(),
            real_time,
            verbose,
        );
    }

    println!(
        "Set `{}`: {} recordings, {:.0} s of audio. {}, {threads} threads{}.\n",
        set.display(),
        recordings.len(),
        audio.as_secs_f64(),
        device(),
        if real_time {
            ", audio fed at real-time pace"
        } else {
            ", --fast (no latency figures)"
        },
    );
    println!("| Model | Load | Peak memory | Release → text p50 | p95 | RTF | WER |");
    println!("|---|---|---|---|---|---|---|");

    let me = std::env::current_exe().map_err(|e| format!("can't find myself: {e}"))?;
    for name in &names {
        let mut child = std::process::Command::new(&me);
        child
            .arg("--set")
            .arg(&set)
            .arg("--threads")
            .arg(threads.to_string());
        child.arg("--row").arg(name).args(decoding.flags());
        if let Some(f) = &vocab {
            child.arg("--vocab").arg(f);
        }
        if !real_time {
            child.arg("--fast");
        }
        if verbose {
            child.arg("--verbose");
        }
        let status = child
            .status()
            .map_err(|e| format!("couldn't run {name}: {e}"))?;
        if !status.success() {
            println!(
                "| `{name}`{} | failed ({status}) | | | | | |",
                decoding.label()
            );
        }
    }
    Ok(())
}

/// One model's row of the table.
fn row(
    name: &str,
    recordings: &[Recording],
    audio: Duration,
    options: &models::Options,
    vocab: Option<&Vocabulary>,
    real_time: bool,
    verbose: bool,
) -> Result<(), String> {
    let dir = models::models_dir();
    let vad = dir.join(models::VAD).to_string_lossy().into_owned();
    let before = memory_mb("VmRSS");
    let loading = Instant::now();
    let label = options.decoding.label() + if vocab.is_some() { " + vocab" } else { "" };
    let recognizer = match models::load(&dir, name, options) {
        Ok(r) => r,
        Err(e) => {
            println!("| `{name}`{label} | {e} | | | | | |");
            return Ok(());
        }
    };
    let engine = Engine::new(recognizer, &vad, &VadSettings::default());
    let load = loading.elapsed();

    let mut latencies = Vec::new();
    let mut decoding = Duration::ZERO;
    let mut tally = Tally::default();
    for r in recordings {
        let mut d = dictate(&engine, &r.samples, real_time)?;
        if let Some(v) = vocab {
            d.transcript.text = v.correct(&d.transcript.text);
        }
        let errors = tally.add(&r.text, &d.transcript.text);
        if verbose && errors > 0 {
            eprintln!(
                "{name} {}: {errors} errors\n  said:  {}\n  heard: {}",
                r.name, r.text, d.transcript.text
            );
        }
        latencies.push(d.release_to_text);
        decoding += d.transcript.decoding;
    }

    // Peak memory, loading and decoding included, above what the set took.
    let memory = memory_mb("VmHWM").saturating_sub(before);
    latencies.sort();
    let ms = |d: Duration| format!("{:.0} ms", d.as_secs_f64() * 1e3);
    let (p50, p95) = if real_time {
        (
            ms(percentile(&latencies, 50)),
            ms(percentile(&latencies, 95)),
        )
    } else {
        ("–".into(), "–".into())
    };
    println!(
        "| `{name}`{label} | {:.1} s | {memory} MB | {p50} | {p95} | {:.3} | {:.1}% |",
        load.as_secs_f64(),
        decoding.as_secs_f64() / audio.as_secs_f64(),
        tally.rate() * 100.0,
    );
    Ok(())
}

fn load_set(dir: &Path) -> Result<Vec<Recording>, String> {
    let entries = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut wavs: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "wav"))
        .collect();
    wavs.sort();
    let mut out = Vec::new();
    for wav in wavs {
        let txt = wav.with_extension("txt");
        let text = std::fs::read_to_string(&txt)
            .map_err(|e| format!("{}: {e} (each .wav needs a .txt)", txt.display()))?;
        out.push(Recording {
            name: wav.file_stem().unwrap_or_default().to_string_lossy().into(),
            samples: read_wav(&wav)?,
            text: text.trim().to_owned(),
        });
    }
    if out.is_empty() {
        return Err(format!("no .wav files in {}", dir.display()));
    }
    Ok(out)
}

/// Nearest-rank percentile of sorted values.
fn percentile(sorted: &[Duration], p: usize) -> Duration {
    let rank = (p * sorted.len()).div_ceil(100).max(1);
    sorted[rank - 1]
}

/// A memory figure from /proc/self/status in MB: VmRSS is resident now,
/// VmHWM the peak (0 where there's no /proc).
fn memory_mb(field: &str) -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    status
        .lines()
        .find_map(|l| l.strip_prefix(field)?.strip_prefix(':'))
        .and_then(|v| v.trim().trim_end_matches("kB").trim().parse::<u64>().ok())
        .map_or(0, |kb| kb / 1024)
}

/// "aarch64, 4 CPUs (model name)" for the table's caption.
fn device() -> String {
    let cpus = std::thread::available_parallelism().map_or(0, |n| n.get());
    let info = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    let model = info
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            matches!(k.trim(), "model name" | "Model").then(|| v.trim().to_owned())
        })
        .map(|m| format!(" ({m})"))
        .unwrap_or_default();
    format!("{}, {cpus} CPUs{model}", std::env::consts::ARCH)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_rank_percentiles() {
        let v: Vec<Duration> = (1..=20).map(Duration::from_millis).collect();
        assert_eq!(percentile(&v, 50), Duration::from_millis(10));
        assert_eq!(percentile(&v, 95), Duration::from_millis(19));
        assert_eq!(percentile(&v[..1], 95), Duration::from_millis(1));
    }
}
