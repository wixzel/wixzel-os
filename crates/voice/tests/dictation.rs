//! End-to-end dictation with a real model (Moonshine tiny, the smallest) on a
//! recording shipped with it. Skipped when the model isn't downloaded, unless
//! WX_VOICE_REQUIRE_MODELS is set, as in CI: dev/voice-models.sh vad moonshine-tiny

use wx_voice::wer::Tally;
use wx_voice::{Engine, SAMPLE_RATE, VadSettings, dictate, models, read_wav};

const MODEL: &str = "moonshine-tiny";
const SAID: &str = "ask not what your country can do for you ask what you can do for your country";

fn engine() -> Option<(Engine, Vec<f32>)> {
    let dir = models::models_dir();
    let wav = dir.join(MODEL).join("test_wavs/0.wav");
    if !wav.is_file() || !dir.join(models::VAD).is_file() {
        assert!(
            std::env::var_os("WX_VOICE_REQUIRE_MODELS").is_none(),
            "models missing from {}",
            dir.display()
        );
        eprintln!("skipped: run dev/voice-models.sh vad {MODEL}");
        return None;
    }
    let recognizer = models::load(&dir, MODEL, &models::Options::new(2)).unwrap();
    let vad = dir.join(models::VAD);
    let engine = Engine::new(recognizer, &vad.to_string_lossy(), &VadSettings::default());
    Some((engine, read_wav(&wav).unwrap()))
}

fn wer(heard: &str) -> f64 {
    let mut t = Tally::default();
    t.add(SAID, heard);
    t.rate()
}

#[test]
fn transcribes_a_recording() {
    let Some((engine, samples)) = engine() else {
        return;
    };
    let d = dictate(&engine, &samples, false).unwrap();
    assert!(wer(&d.transcript.text) <= 0.1, "{}", d.transcript.text);
    assert!(d.transcript.phrases >= 1);
}

#[test]
fn chunk_size_does_not_change_the_text() {
    let Some((engine, samples)) = engine() else {
        return;
    };
    let whole = dictate(&engine, &samples, false).unwrap().transcript.text;
    // Odd sizes that never line up with the VAD's 512-sample window.
    let mut session = engine.start().unwrap();
    for chunk in samples.chunks(37) {
        session.push(chunk);
    }
    assert_eq!(session.finish().unwrap().text, whole);
}

#[test]
fn phrases_split_at_pauses_and_join_in_order() {
    let Some((engine, samples)) = engine() else {
        return;
    };
    let mut twice = samples.clone();
    twice.extend(std::iter::repeat_n(0.0, SAMPLE_RATE));
    twice.extend_from_slice(&samples);
    let d = dictate(&engine, &twice, false).unwrap();
    assert!(d.transcript.phrases >= 2, "{d:?}");
    let mut t = Tally::default();
    t.add(&format!("{SAID} {SAID}"), &d.transcript.text);
    assert!(t.rate() <= 0.1, "{}", d.transcript.text);
}

#[test]
fn silence_gives_no_text() {
    let Some((engine, _)) = engine() else { return };
    let d = dictate(&engine, &vec![0.0; 2 * SAMPLE_RATE], false).unwrap();
    assert_eq!((d.transcript.text.as_str(), d.transcript.phrases), ("", 0));
}

#[test]
fn a_session_dropped_without_release_stops_cleanly() {
    let Some((engine, samples)) = engine() else {
        return;
    };
    let mut session = engine.start().unwrap();
    session.push(&samples);
    drop(session);
    // The engine still works afterwards.
    assert!(
        !dictate(&engine, &samples, false)
            .unwrap()
            .transcript
            .text
            .is_empty()
    );
}

#[test]
fn real_time_pacing_decodes_while_speaking() {
    let Some((engine, samples)) = engine() else {
        return;
    };
    let mut long = samples.clone();
    long.extend(std::iter::repeat_n(0.0, SAMPLE_RATE / 2));
    long.extend_from_slice(&samples);
    let d = dictate(&engine, &long, true).unwrap();
    // Only the last phrase is left at release, so the wait is well under the
    // total decoding time.
    assert!(d.transcript.phrases >= 2);
    assert!(d.release_to_text < d.transcript.decoding, "{d:?}");
}
