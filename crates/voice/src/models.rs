//! The speech models we benchmark, and where their files live. Each is
//! downloaded and hash-checked by `dev/voice-models.sh`.

use std::path::{Path, PathBuf};

use sherpa_onnx::{
    OfflineMoonshineModelConfig, OfflineRecognizer, OfflineRecognizerConfig,
    OfflineTransducerModelConfig, OfflineWhisperModelConfig,
};

/// Speech-to-text models, in the order the benchmark table lists them.
pub const MODELS: &[&str] = &[
    "parakeet-0.6b",
    "parakeet-110m",
    "moonshine-base",
    "moonshine-tiny",
    "whisper-turbo",
];

/// The model `wx-dictate` uses when none is named: the best balance of
/// latency, memory and accuracy in docs/milestones/m1-voice-results.md.
pub const DEFAULT_MODEL: &str = "parakeet-110m";

/// The VAD model's file name inside the models folder.
pub const VAD: &str = "vad";

/// `$WX_VOICE_MODELS`, else `$XDG_DATA_HOME/wixzel/voice/models`, else
/// `~/.local/share/wixzel/voice/models`.
pub fn models_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("WX_VOICE_MODELS") {
        return dir.into();
    }
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/share")
        });
    data.join("wixzel/voice/models")
}

enum Family {
    Transducer,
    Moonshine,
    Whisper,
}

fn family(name: &str) -> Option<Family> {
    match name {
        "parakeet-0.6b" | "parakeet-110m" => Some(Family::Transducer),
        "moonshine-base" | "moonshine-tiny" => Some(Family::Moonshine),
        "whisper-turbo" => Some(Family::Whisper),
        _ => None,
    }
}

/// How a model turns sound into tokens.
#[derive(Clone, Debug, Default)]
pub enum Decoding {
    /// The single most likely token at each step: the fastest.
    #[default]
    Greedy,
    /// Keeps a few candidate transcripts and picks the best (Parakeet only).
    Beam,
    /// Beam search that favours the phrases in a file, one per line, such as
    /// names the user says often (Parakeet only).
    Hotwords { file: PathBuf, score: f32 },
}

/// How to load a model.
#[derive(Clone, Debug)]
pub struct Options {
    pub threads: usize,
    pub decoding: Decoding,
}

impl Options {
    pub fn new(threads: usize) -> Self {
        Self {
            threads,
            decoding: Decoding::Greedy,
        }
    }
}

/// Default boost for hotwords, as in sherpa-onnx's examples.
pub const HOTWORDS_SCORE: f32 = 1.5;

/// Applies one of the CLI flags `--beam`, `--hotwords FILE` and
/// `--hotwords-score N` (which must follow `--hotwords`).
pub fn parse_decoding(
    flag: &str,
    args: &mut impl Iterator<Item = String>,
    decoding: &mut Decoding,
) -> Result<(), String> {
    match flag {
        "--beam" => {
            if matches!(decoding, Decoding::Greedy) {
                *decoding = Decoding::Beam;
            }
        }
        "--hotwords" => {
            let file = args.next().ok_or("--hotwords needs a file")?.into();
            *decoding = Decoding::Hotwords {
                file,
                score: HOTWORDS_SCORE,
            };
        }
        "--hotwords-score" => {
            let n = args
                .next()
                .and_then(|n| n.parse().ok())
                .ok_or("--hotwords-score needs a number")?;
            match decoding {
                Decoding::Hotwords { score, .. } => *score = n,
                _ => return Err("--hotwords-score goes after --hotwords FILE".into()),
            }
        }
        _ => return Err(format!("not a decoding flag: {flag}")),
    }
    Ok(())
}

impl Decoding {
    /// The CLI flags that select this decoding, to pass it on.
    pub fn flags(&self) -> Vec<String> {
        match self {
            Decoding::Greedy => vec![],
            Decoding::Beam => vec!["--beam".into()],
            Decoding::Hotwords { file, score } => vec![
                "--hotwords".into(),
                file.to_string_lossy().into_owned(),
                "--hotwords-score".into(),
                score.to_string(),
            ],
        }
    }

    /// How the benchmark table labels it.
    pub fn label(&self) -> String {
        match self {
            Decoding::Greedy => String::new(),
            Decoding::Beam => " + beam".into(),
            Decoding::Hotwords { score, .. } => format!(" + hotwords ({score})"),
        }
    }
}

/// Loads a model by name from `dir`.
pub fn load(dir: &Path, name: &str, options: &Options) -> Result<OfflineRecognizer, String> {
    let family = family(name)
        .ok_or_else(|| format!("unknown model {name}; known models: {}", MODELS.join(", ")))?;
    if !matches!(family, Family::Transducer) && !matches!(options.decoding, Decoding::Greedy) {
        return Err(format!(
            "{name} only supports greedy decoding; beam search and hotwords are for Parakeet"
        ));
    }
    let root = dir.join(name);
    if !root.is_dir() {
        return Err(format!(
            "{name} isn't downloaded; run dev/voice-models.sh {name}"
        ));
    }
    let file = |f: &str| -> Result<Option<String>, String> {
        let path = root.join(f);
        if path.is_file() {
            Ok(Some(path.to_string_lossy().into_owned()))
        } else {
            Err(format!("{name} is missing {f}"))
        }
    };

    let mut config = OfflineRecognizerConfig::default();
    let model = &mut config.model_config;
    model.num_threads = options.threads.clamp(1, 64) as i32;
    model.provider = Some("cpu".into());
    match family {
        Family::Transducer => {
            model.transducer = OfflineTransducerModelConfig {
                encoder: file("encoder.int8.onnx")?,
                decoder: file("decoder.int8.onnx")?,
                joiner: file("joiner.int8.onnx")?,
            };
            model.tokens = file("tokens.txt")?;
            match &options.decoding {
                Decoding::Greedy => {}
                Decoding::Beam => config.decoding_method = Some("modified_beam_search".into()),
                Decoding::Hotwords {
                    file: hotwords,
                    score,
                } => {
                    if !hotwords.is_file() {
                        return Err(format!("no hotwords file at {}", hotwords.display()));
                    }
                    config.decoding_method = Some("modified_beam_search".into());
                    config.hotwords_file = Some(hotwords.to_string_lossy().into_owned());
                    config.hotwords_score = *score;
                    // Hotwords are split into the model's word pieces.
                    config.model_config.modeling_unit = Some("bpe".into());
                    config.model_config.bpe_vocab = Some(bpe_vocab(&root)?);
                }
            }
        }
        Family::Moonshine => {
            model.moonshine = OfflineMoonshineModelConfig {
                encoder: file("encoder_model.ort")?,
                merged_decoder: file("decoder_model_merged.ort")?,
                ..Default::default()
            };
            model.tokens = file("tokens.txt")?;
        }
        Family::Whisper => {
            model.whisper = OfflineWhisperModelConfig {
                encoder: file("turbo-encoder.int8.onnx")?,
                decoder: file("turbo-decoder.int8.onnx")?,
                language: Some("en".into()),
                task: Some("transcribe".into()),
                tail_paddings: -1,
                ..Default::default()
            };
            model.tokens = file("turbo-tokens.txt")?;
        }
    }
    OfflineRecognizer::create(&config).ok_or_else(|| format!("{name} failed to load"))
}

/// The path of the model's `bpe.vocab`, written from `tokens.txt` the first
/// time. sherpa-onnx's Parakeet packages don't ship one.
fn bpe_vocab(root: &Path) -> Result<String, String> {
    let path = root.join("bpe.vocab");
    if !path.is_file() {
        let tokens = std::fs::read_to_string(root.join("tokens.txt"))
            .map_err(|e| format!("can't read tokens.txt: {e}"))?;
        let part = root.join(".bpe.vocab.part");
        std::fs::write(&part, vocab_from_tokens(&tokens))
            .and_then(|()| std::fs::rename(&part, &path))
            .map_err(|e| format!("can't write {}: {e}", path.display()))?;
    }
    Ok(path.to_string_lossy().into_owned())
}

/// A SentencePiece vocabulary rebuilt from a token table. NeMo's BPE
/// tokenizers number pieces in merge order and score each piece minus its
/// number, so `-id` restores the original scores. The decoder's blank token
/// isn't a word piece and is left out.
fn vocab_from_tokens(tokens: &str) -> String {
    let mut out = String::new();
    for line in tokens.lines() {
        let Some((piece, id)) = line.rsplit_once(' ') else {
            continue;
        };
        let Ok(id) = id.parse::<i64>() else { continue };
        if piece == "<blk>" {
            continue;
        }
        let score = if piece == "<unk>" { 0 } else { -id };
        out.push_str(&format!("{piece}\t{score}\n"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_listed_model_has_a_family() {
        for m in MODELS {
            assert!(family(m).is_some(), "{m}");
        }
        assert!(MODELS.contains(&DEFAULT_MODEL));
    }

    #[test]
    fn missing_or_unknown_models_say_what_to_do() {
        let dir = Path::new("/nonexistent");
        let e = load(dir, "parakeet-110m", &Options::new(1)).err().unwrap();
        assert!(e.contains("dev/voice-models.sh parakeet-110m"), "{e}");
        let e = load(dir, "nope", &Options::new(1)).err().unwrap();
        assert!(e.contains("unknown model nope"), "{e}");
    }

    #[test]
    fn decoding_flags_round_trip() {
        let parse = |flags: &[&str]| {
            let mut d = Decoding::Greedy;
            let mut args = flags.iter().map(|s| s.to_string());
            while let Some(flag) = args.next() {
                parse_decoding(&flag, &mut args, &mut d)?;
            }
            Ok::<_, String>(d)
        };
        let d = parse(&["--hotwords", "h.txt", "--hotwords-score", "2.5"]).unwrap();
        assert_eq!(d.label(), " + hotwords (2.5)");
        let again = parse(&d.flags().iter().map(String::as_str).collect::<Vec<_>>()).unwrap();
        assert_eq!(again.flags(), d.flags());
        // --beam doesn't undo hotwords, which already use beam search.
        assert_eq!(
            parse(&["--hotwords", "h", "--beam"]).unwrap().label(),
            " + hotwords (1.5)"
        );
        assert!(parse(&["--hotwords-score", "2"]).is_err());
        assert!(parse(&["--hotwords"]).is_err());
    }

    #[test]
    fn only_parakeet_takes_beam_search() {
        let dir = Path::new("/nonexistent");
        let options = Options {
            threads: 1,
            decoding: Decoding::Beam,
        };
        let e = load(dir, "moonshine-tiny", &options).err().unwrap();
        assert!(e.contains("only supports greedy"), "{e}");
    }

    #[test]
    fn vocab_scores_follow_merge_order() {
        let tokens = "<unk> 0\n▁t 1\n▁th 2\nin 3\nZ 4\n<blk> 5\n";
        assert_eq!(
            vocab_from_tokens(tokens),
            "<unk>\t0\n▁t\t-1\n▁th\t-2\nin\t-3\nZ\t-4\n"
        );
    }
}
