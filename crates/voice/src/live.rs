//! One utterance as it's spoken, for the voice overlay (`wx voice --events`,
//! m4-toolkit.md "The voice overlay"): audio arrives in 100 ms chunks from a
//! recording fed at the pace of speech or from a recorder, the loudness and
//! the words so far are reported as they come, and a release ends it.

use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use crate::session::{Engine, Transcript};
use crate::{SAMPLE_RATE, read_wav};

/// Samples in one chunk: 100 ms.
pub const CHUNK: usize = SAMPLE_RATE / 10;

/// The recorder used when `WX_VOICE_RECORDER` isn't set: 16 kHz mono 16-bit
/// samples on stdout, from the default ALSA device (PipeWire's, on the OS).
pub const DEFAULT_RECORDER: &str = "arecord -q -t raw -f S16_LE -r 16000 -c 1";

/// What the audio side sends to the listener.
pub enum Audio {
    Chunk(Vec<f32>),
    /// The key was let go, or the recording ran out.
    End,
}

/// How loud a chunk is, 0 to 1, for the waveform: its RMS on a log scale,
/// with -55 dBFS (room noise) as 0 and -15 dBFS (close speech) as 1.
pub fn level(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let mean = samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32;
    let db = 10.0 * mean.max(1e-12).log10();
    ((db + 55.0) / 40.0).clamp(0.0, 1.0)
}

/// Little-endian signed 16-bit samples to [-1, 1]. An odd trailing byte is
/// dropped.
pub fn s16le(bytes: &[u8]) -> Vec<f32> {
    let (pairs, _) = bytes.as_chunks::<2>();
    pairs
        .iter()
        .map(|b| f32::from(i16::from_le_bytes(*b)) / 32768.0)
        .collect()
}

/// Feeds a recording in chunks at the pace of speech, then ends: what a
/// person holding the key while saying it would produce. An `End` sent on
/// the same channel first (a release) cuts it short.
pub fn play_file(path: &Path, tx: Sender<Audio>) -> Result<(), String> {
    let samples = read_wav(path)?;
    std::thread::spawn(move || {
        let started = Instant::now();
        for (i, chunk) in samples.chunks(CHUNK).enumerate() {
            let due = Duration::from_millis(100 * i as u64);
            if let Some(wait) = due.checked_sub(started.elapsed()) {
                std::thread::sleep(wait);
            }
            if tx.send(Audio::Chunk(chunk.to_vec())).is_err() {
                return;
            }
        }
        let _ = tx.send(Audio::End);
    });
    Ok(())
}

/// Starts the recorder (`WX_VOICE_RECORDER`, else [`DEFAULT_RECORDER`]) and
/// sends its audio in chunks until it stops. Kill the child to stop it.
pub fn record(tx: Sender<Audio>) -> Result<Child, String> {
    let line = std::env::var("WX_VOICE_RECORDER").unwrap_or_else(|_| DEFAULT_RECORDER.into());
    let mut words = line.split_whitespace();
    let program = words.next().ok_or("WX_VOICE_RECORDER is empty")?;
    let mut child = Command::new(program)
        .args(words)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| format!("couldn't start the recorder ({program}): {e}"))?;
    let mut out = child.stdout.take().ok_or("the recorder has no output")?;
    std::thread::spawn(move || {
        let mut buf = vec![0u8; CHUNK * 2];
        while out.read_exact(&mut buf).is_ok() {
            if tx.send(Audio::Chunk(s16le(&buf))).is_err() {
                return;
            }
        }
        let _ = tx.send(Audio::End);
    });
    Ok(child)
}

/// Runs one utterance: audio from `rx` into a session until [`Audio::End`],
/// calling `on_level` for each chunk and `on_words` with all the words so far
/// whenever a phrase is decoded. Returns the transcript once the last phrase
/// is decoded; `on_release` is called first, when the audio has ended.
pub fn listen(
    engine: &Engine,
    rx: &Receiver<Audio>,
    mut on_level: impl FnMut(f32),
    mut on_words: impl FnMut(&str),
    on_release: impl FnOnce(),
) -> Result<Transcript, String> {
    let mut session = engine.start()?;
    let mut words: Vec<String> = Vec::new();
    let mut show = |session: &crate::Session, words: &mut Vec<String>| {
        let new = session.new_words();
        if !new.is_empty() {
            words.extend(new);
            on_words(&words.join(" "));
        }
    };
    // A sender that's gone without End counts as the end too.
    while let Ok(Audio::Chunk(chunk)) = rx.recv() {
        on_level(level(&chunk));
        session.push(&chunk);
        show(&session, &mut words);
    }
    on_release();
    session.finish()
}

/// A channel for [`Audio`].
pub fn channel() -> (Sender<Audio>, Receiver<Audio>) {
    mpsc::channel()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_is_zero_and_loud_speech_is_one() {
        assert_eq!(level(&[]), 0.0);
        assert_eq!(level(&[0.0; 1600]), 0.0);
        assert_eq!(level(&[0.5; 1600]), 1.0);
        let quiet = level(&[0.01; 1600]); // -40 dBFS
        assert!(quiet > 0.3 && quiet < 0.45, "{quiet}");
    }

    #[test]
    fn s16_samples_scale_to_unit_range() {
        let bytes = [0x00, 0x80, 0xff, 0x7f, 0x00, 0x00, 0x01];
        let s = s16le(&bytes);
        assert_eq!(s.len(), 3, "the odd byte is dropped");
        assert_eq!(s[0], -1.0);
        assert!((s[1] - 1.0).abs() < 1e-4);
        assert_eq!(s[2], 0.0);
    }
}
