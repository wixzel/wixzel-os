//! Builds the names test set (docs/milestones/m3-voice.md#test-data): each
//! line of `LIST` (`ID SPEAKER TEXT`) spoken by the Piper LibriTTS-R voice in
//! `TTS_DIR`, written to `OUT/ID.wav` (16 kHz mono) and `OUT/ID.txt`; `cmd-*`
//! lines go to `OUT/commands/`. espeak-ng turns the text into phonemes, as
//! Piper does. A dev tool: run it with dev/voice-names-set.sh.

use std::path::Path;
use std::process::Command;

use sherpa_onnx::{GenerationConfig, LinearResampler, OfflineTts, OfflineTtsConfig};
use wx_voice::SAMPLE_RATE;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [list, tts_dir, out] = args.as_slice() else {
        eprintln!("usage: voice-names-set LIST TTS_DIR OUT");
        std::process::exit(2);
    };
    if let Err(e) = build(Path::new(list), Path::new(tts_dir), Path::new(out)) {
        eprintln!("voice-names-set: {e}");
        std::process::exit(1);
    }
}

fn build(list: &Path, tts_dir: &Path, out: &Path) -> Result<(), String> {
    let text = std::fs::read_to_string(list).map_err(|e| format!("{}: {e}", list.display()))?;
    let mut config = OfflineTtsConfig::default();
    let vits = &mut config.model.vits;
    vits.model = Some(path(&tts_dir.join("en_US-libritts_r-medium.onnx"))?);
    vits.tokens = Some(path(&tts_dir.join("tokens.txt"))?);
    // No sampling noise, so the same text always gives the same audio.
    vits.noise_scale = 0.0;
    vits.noise_scale_w = 0.0;
    config.model.num_threads = 2;
    let tts = OfflineTts::create(&config).ok_or("the voice failed to load")?;
    let resampler = LinearResampler::create(tts.sample_rate(), SAMPLE_RATE as i32)
        .ok_or("can't resample to 16 kHz")?;
    std::fs::create_dir_all(out.join("commands")).map_err(|e| e.to_string())?;

    for line in text
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
    {
        let mut parts = line.splitn(3, ' ');
        let (Some(id), Some(speaker), Some(said)) = (parts.next(), parts.next(), parts.next())
        else {
            return Err(format!("not ID SPEAKER TEXT: {line}"));
        };
        let sid: i32 = speaker
            .parse()
            .map_err(|_| format!("bad speaker: {line}"))?;
        let ipa = phonemes(said)?;
        let generation = GenerationConfig {
            sid,
            phoneme_codepoints: Some(vec![ipa.chars().map(|c| c as i32).collect()]),
            ..Default::default()
        };
        let audio = tts
            .generate_with_config::<fn(&[f32], f32) -> bool>(said, &generation, None)
            .ok_or_else(|| format!("couldn't speak {id}"))?;
        let samples = resampler.resample(audio.samples(), true);
        resampler.reset();
        let dir = if id.starts_with("cmd") {
            out.join("commands")
        } else {
            out.to_path_buf()
        };
        write_wav(&dir.join(format!("{id}.wav")), &samples)?;
        std::fs::write(dir.join(format!("{id}.txt")), format!("{said}\n"))
            .map_err(|e| e.to_string())?;
        println!("{id}: {said}");
    }
    Ok(())
}

fn path(p: &Path) -> Result<String, String> {
    if p.is_file() {
        Ok(p.to_string_lossy().into_owned())
    } else {
        Err(format!(
            "missing {}; run dev/voice-models.sh tts-libritts",
            p.display()
        ))
    }
}

/// IPA phonemes for `text`, from espeak-ng (US English).
fn phonemes(text: &str) -> Result<String, String> {
    let out = Command::new("espeak-ng")
        .args(["-q", "--ipa", "-v", "en-us", "--", text])
        .output()
        .map_err(|e| format!("espeak-ng: {e} (install espeak-ng)"))?;
    if !out.status.success() {
        return Err(format!("espeak-ng failed on {text:?}"));
    }
    let ipa = String::from_utf8_lossy(&out.stdout);
    Ok(ipa.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// A 16-bit PCM mono WAV at 16 kHz.
fn write_wav(path: &Path, samples: &[f32]) -> Result<(), String> {
    let data_len = (samples.len() * 2) as u32;
    let rate = SAMPLE_RATE as u32;
    let mut b = Vec::with_capacity(44 + samples.len() * 2);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 2).to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        let v = (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
        b.extend_from_slice(&v.to_le_bytes());
    }
    std::fs::write(path, b).map_err(|e| format!("{}: {e}", path.display()))
}
