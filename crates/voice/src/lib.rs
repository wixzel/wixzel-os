//! Wixzel OS voice engine: voice activity detection, local speech-to-text
//! through sherpa-onnx and the hold-to-talk session (M1), plus the user's
//! vocabulary, the three modes and the checked cleanup pass (M3 §F).
//! Design notes: docs/milestones/m1-voice.md, docs/milestones/m3-voice.md.

pub mod cleanup;
pub mod command;
pub mod live;
pub mod models;
pub mod session;
pub mod settings;
pub mod utterance;
pub mod vocab;
pub mod wer;

use std::path::Path;
use std::time::{Duration, Instant};

pub use session::{Engine, Session, Transcript, VadSettings};

/// Every model here takes 16 kHz mono audio.
pub const SAMPLE_RATE: usize = 16_000;

/// Reads a mono WAV file into 16 kHz samples in [-1, 1], resampling if needed.
pub fn read_wav(path: &Path) -> Result<Vec<f32>, String> {
    let shown = path.display();
    let wave = sherpa_onnx::Wave::read(&path.to_string_lossy())
        .ok_or_else(|| format!("{shown}: not a readable WAV file"))?;
    let rate = wave.sample_rate();
    if rate as usize == SAMPLE_RATE {
        return Ok(wave.samples().to_vec());
    }
    let resampler = sherpa_onnx::LinearResampler::create(rate, SAMPLE_RATE as i32)
        .ok_or_else(|| format!("{shown}: can't resample from {rate} Hz"))?;
    Ok(resampler.resample(wave.samples(), true))
}

/// How long `samples` lasts.
pub fn duration(samples: &[f32]) -> Duration {
    Duration::from_secs_f64(samples.len() as f64 / SAMPLE_RATE as f64)
}

/// One dictation of recorded audio, as if spoken with the key held.
#[derive(Clone, Debug)]
pub struct Dictation {
    pub transcript: Transcript,
    /// Key release to text: from the last audio to the final text.
    pub release_to_text: Duration,
}

/// Feeds `samples` to a new session in 100 ms chunks, then releases the key.
/// With `real_time`, chunks arrive at the pace of speech, so phrases decode
/// while later audio is still "being spoken"; without it, as fast as possible.
pub fn dictate(engine: &Engine, samples: &[f32], real_time: bool) -> Result<Dictation, String> {
    const CHUNK: usize = SAMPLE_RATE / 10;
    let mut session = engine.start()?;
    let started = Instant::now();
    for (i, chunk) in samples.chunks(CHUNK).enumerate() {
        if real_time {
            let due = duration(&samples[..i * CHUNK]);
            if let Some(wait) = due.checked_sub(started.elapsed()) {
                std::thread::sleep(wait);
            }
        }
        session.push(chunk);
    }
    if real_time && let Some(wait) = duration(samples).checked_sub(started.elapsed()) {
        std::thread::sleep(wait);
    }
    let released = Instant::now();
    let transcript = session.finish()?;
    Ok(Dictation {
        transcript,
        release_to_text: released.elapsed(),
    })
}
