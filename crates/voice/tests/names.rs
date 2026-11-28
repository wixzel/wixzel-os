//! The vocabulary lowers WER on names, and changes nothing else
//! (docs/milestones/m3-voice.md#test-data). Moonshine tiny on the names set
//! (tests/data/names, made by dev/voice-names-set.sh) and the public
//! recording CI has. Prints the numbers for docs/milestones/m3-voice.md.

mod common;

use std::path::{Path, PathBuf};

use wx_voice::vocab::Vocabulary;
use wx_voice::wer::Tally;
use wx_voice::{Engine, VadSettings, dictate, models, read_wav};

fn engine(dir: &Path) -> Engine {
    let recognizer = models::load(dir, common::MODEL, &models::Options::new(2)).unwrap();
    let vad = dir.join(models::VAD);
    Engine::new(recognizer, &vad.to_string_lossy(), &VadSettings::default())
}

fn vocabulary() -> Vocabulary {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../dev/voice-names-vocab.txt");
    Vocabulary::load(&file).unwrap()
}

/// WER without and with the vocabulary over the recordings whose names
/// start with `prefix`.
fn tallies(engine: &Engine, set: &Path, prefix: &str, vocab: &Vocabulary) -> (Tally, Tally) {
    let mut wavs: Vec<PathBuf> = std::fs::read_dir(set)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.extension().is_some_and(|x| x == "wav")
                && p.file_name().unwrap().to_string_lossy().starts_with(prefix)
        })
        .collect();
    wavs.sort();
    assert!(
        !wavs.is_empty(),
        "no {prefix}* recordings in {}",
        set.display()
    );
    let (mut without, mut with) = (Tally::default(), Tally::default());
    for wav in wavs {
        let said = std::fs::read_to_string(wav.with_extension("txt")).unwrap();
        let heard = dictate(engine, &read_wav(&wav).unwrap(), false)
            .unwrap()
            .transcript
            .text;
        without.add(&said, &heard);
        with.add(&said, &vocab.correct(&heard));
    }
    (without, with)
}

#[test]
fn the_names_set_is_the_stored_one() {
    common::check_hashes(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/names"));
}

#[test]
fn the_vocabulary_lowers_wer_on_names_and_nowhere_else() {
    let (Some(dir), Some(set)) = (common::models(), common::names_set()) else {
        return;
    };
    let engine = engine(&dir);
    let vocab = vocabulary();

    let (names, names_vocab) = tallies(&engine, &set, "n", &vocab);
    let (plain, plain_vocab) = tallies(&engine, &set, "p", &vocab);
    eprintln!(
        "{}: names {:.1}% -> {:.1}% with the vocabulary ({} words); plain {:.1}% -> {:.1}%",
        common::MODEL,
        names.rate() * 100.0,
        names_vocab.rate() * 100.0,
        names.words,
        plain.rate() * 100.0,
        plain_vocab.rate() * 100.0,
    );
    assert!(
        names_vocab.errors < names.errors,
        "{names:?} -> {names_vocab:?}"
    );
    assert_eq!(plain_vocab.errors, plain.errors, "a plain sentence changed");

    // The public recording has no names: nothing changes.
    let public = dir.join(common::MODEL).join("test_wavs");
    let heard = dictate(&engine, &read_wav(&public.join("0.wav")).unwrap(), false)
        .unwrap()
        .transcript
        .text;
    assert_eq!(vocab.correct(&heard), heard);
}
