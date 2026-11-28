//! One hold-to-talk span: audio in while the key is held, text out on release.
//!
//! The VAD cuts the audio at pauses, and each finished phrase is decoded on a
//! worker thread while the user keeps talking. On release only the last phrase
//! is left to decode. Audio lives only in this session's memory: `finish`
//! consumes the session and everything it held is dropped.

use std::sync::Arc;
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use sherpa_onnx::{OfflineRecognizer, SileroVadModelConfig, VadModelConfig, VoiceActivityDetector};

use crate::SAMPLE_RATE;

/// Silero VAD works on windows of this many samples at 16 kHz.
const WINDOW: usize = 512;

/// How the VAD splits speech into phrases.
#[derive(Clone, Debug)]
pub struct VadSettings {
    pub threshold: f32,
    /// Silence that ends a phrase, in seconds.
    pub min_silence: f32,
    /// Shorter bursts are ignored, in seconds.
    pub min_speech: f32,
    /// A phrase is cut here even without a pause, in seconds.
    pub max_speech: f32,
}

impl Default for VadSettings {
    fn default() -> Self {
        Self {
            threshold: 0.5,
            min_silence: 0.25,
            min_speech: 0.25,
            max_speech: 20.0,
        }
    }
}

/// What a session produced.
#[derive(Clone, Debug)]
pub struct Transcript {
    pub text: String,
    /// Phrases the VAD found.
    pub phrases: usize,
    /// Total time spent decoding, during and after the hold.
    pub decoding: Duration,
}

/// Starts sessions against one loaded speech model.
pub struct Engine {
    recognizer: Arc<OfflineRecognizer>,
    vad: VadModelConfig,
}

impl Engine {
    pub fn new(recognizer: OfflineRecognizer, vad_model: &str, settings: &VadSettings) -> Self {
        let vad = VadModelConfig {
            silero_vad: SileroVadModelConfig {
                model: Some(vad_model.to_owned()),
                threshold: settings.threshold,
                min_silence_duration: settings.min_silence,
                min_speech_duration: settings.min_speech,
                window_size: WINDOW as i32,
                max_speech_duration: settings.max_speech,
            },
            sample_rate: SAMPLE_RATE as i32,
            num_threads: 1,
            ..Default::default()
        };
        Self {
            recognizer: Arc::new(recognizer),
            vad,
        }
    }

    /// Key down. Fails if the VAD model can't be loaded.
    pub fn start(&self) -> Result<Session, String> {
        let vad = VoiceActivityDetector::create(&self.vad, 30.0)
            .ok_or_else(|| "couldn't load the VAD model".to_owned())?;
        let (phrases, inbox) = mpsc::channel::<Vec<f32>>();
        let (heard, words) = mpsc::channel::<String>();
        let recognizer = Arc::clone(&self.recognizer);
        let worker = std::thread::Builder::new()
            .name("wx-voice-decode".into())
            .spawn(move || decode_all(&recognizer, inbox, &heard))
            .map_err(|e| format!("couldn't start the decoder: {e}"))?;
        Ok(Session {
            vad,
            pending: Vec::with_capacity(WINDOW),
            phrases: Some(phrases),
            words,
            worker: Some(worker),
        })
    }
}

/// Decodes phrases in the order they arrive until the session ends. Each
/// phrase's text also goes to `heard` as soon as it's decoded.
fn decode_all(
    recognizer: &OfflineRecognizer,
    inbox: mpsc::Receiver<Vec<f32>>,
    heard: &mpsc::Sender<String>,
) -> Decoded {
    let mut out = Decoded::default();
    for samples in inbox {
        let started = Instant::now();
        let stream = recognizer.create_stream();
        stream.accept_waveform(SAMPLE_RATE as i32, &samples);
        drop(samples);
        recognizer.decode(&stream);
        if let Some(result) = stream.get_result() {
            let text = result.text.trim();
            if !text.is_empty() {
                // Nobody listening is fine: the words are only a preview.
                let _ = heard.send(text.to_owned());
                out.texts.push(text.to_owned());
            }
        }
        out.phrases += 1;
        out.decoding += started.elapsed();
    }
    out
}

#[derive(Default)]
struct Decoded {
    texts: Vec<String>,
    phrases: usize,
    decoding: Duration,
}

/// Audio in while the key is held.
pub struct Session {
    vad: VoiceActivityDetector,
    /// Samples short of a full VAD window.
    pending: Vec<f32>,
    phrases: Option<mpsc::Sender<Vec<f32>>>,
    /// Each decoded phrase's text, for showing the words while they're spoken.
    words: mpsc::Receiver<String>,
    worker: Option<JoinHandle<Decoded>>,
}

impl Session {
    /// Audio captured so far: 16 kHz mono samples in [-1, 1], any length.
    pub fn push(&mut self, mut samples: &[f32]) {
        if !self.pending.is_empty() {
            let take = (WINDOW - self.pending.len()).min(samples.len());
            self.pending.extend_from_slice(&samples[..take]);
            samples = &samples[take..];
            if self.pending.len() < WINDOW {
                return;
            }
            self.vad.accept_waveform(&self.pending);
            self.pending.clear();
        }
        let (windows, rest) = samples.as_chunks::<WINDOW>();
        for window in windows {
            self.vad.accept_waveform(window);
        }
        self.pending.extend_from_slice(rest);
        self.send_phrases();
    }

    /// Phrases decoded since the last call, in order. The final text comes
    /// from `finish`; this is for showing the words while they're spoken.
    pub fn new_words(&self) -> Vec<String> {
        self.words.try_iter().collect()
    }

    /// Key up: decode what's left and return the text.
    pub fn finish(mut self) -> Result<Transcript, String> {
        if !self.pending.is_empty() {
            self.pending.resize(WINDOW, 0.0);
            self.vad.accept_waveform(&self.pending);
            self.pending.clear();
        }
        self.vad.flush();
        self.send_phrases();
        drop(self.phrases.take());
        let decoded = self
            .worker
            .take()
            .expect("a session has its worker until finish")
            .join()
            .map_err(|_| "the decoder crashed".to_owned())?;
        Ok(Transcript {
            text: decoded.texts.join(" "),
            phrases: decoded.phrases,
            decoding: decoded.decoding,
        })
    }

    fn send_phrases(&mut self) {
        while let Some(segment) = self.vad.front() {
            if let Some(phrases) = &self.phrases {
                // Only fails if the worker is gone, which finish reports.
                let _ = phrases.send(segment.samples().to_vec());
            }
            self.vad.pop();
        }
    }
}

impl Drop for Session {
    /// A session dropped without finish (the key-up never came, or an error)
    /// still stops its worker and throws its audio away.
    fn drop(&mut self) {
        drop(self.phrases.take());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
