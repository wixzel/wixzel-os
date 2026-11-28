# The names test set

Synthetic speech for `crates/voice/tests/names.rs` and `modes.rs`: 16 sentences with people's and projects' names (`n*`), 4 without (`p*`), and two spoken commands (`commands/`). Each `.wav` (16 kHz mono) has its text in the `.txt` beside it. Design and results: [docs/milestones/m3-voice.md](../../../../../docs/milestones/m3-voice.md#test-data).

- **Made by** `dev/voice-names-set.sh` from `dev/voice-names.txt`, with the public Piper voice `vits-piper-en_US-libritts_r-medium-int8` (trained on LibriTTS-R, CC BY 4.0) through sherpa-onnx, and espeak-ng for phonemes. Generated once on 2026-11-27 in the arm64 dev VM.
- **Stored, not regenerated per run,** because synthesis isn't reproducible: two runs on the same machine give slightly different audio, and x86-64 and arm64 differ more, which made CI's results differ from the VM's.
- **Checked:** the tests refuse the set unless every file matches `SHA256SUMS` and nothing is missing from it.
