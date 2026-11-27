# M1 voice prototype: design notes

> **Status:** engine and benchmark working in the dev VM, 2026-11-27 ([results](m1-voice-results.md)). Scope is [m1.md §C](m1.md#c-voice-dictation-prototype). This page covers the engine and the benchmark, which run in the dev VM on recorded audio. The hotkey, microphone and typing into apps come next, on the Surface or the Pi 5 with a Linux desktop.

## Pieces

| Piece | What it is |
|---|---|
| `crates/voice` (`wx-voice`) | The dictation engine: VAD, speech-to-text, the hold-to-talk session, word error rate |
| `wx-dictate` | Transcribes a WAV file the way a held key would, and prints the text and the release-to-text time |
| `wx-voice-bench` | Runs every model over a fixed set of recordings and prints the benchmark table |
| `dev/voice-models.sh` | Downloads the models, each checked against a pinned SHA-256 |
| `dev/voice-record.sh` | Records Aqeel's benchmark set on the Mac (16 kHz mono WAV plus the text read), from `dev/voice-prompts.txt` |
| `dev/voice-public-set.sh` | Builds the public set from recordings shipped with the models |
| `dev/voice-hotwords.txt` | Names to favour with `--hotwords` (Parakeet only; off by default, see results) |
| `dev/fetch-sherpa-onnx.sh` | Downloads the prebuilt sherpa-onnx library, checked against a pinned SHA-256 |

## Engine

[sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx) through its official Rust crate (`sherpa-onnx` 2.0.1), statically linked. One library covers the VAD and every candidate model, on ARM64 and x86-64 Linux.

**Supply chain:** the crate's build script would download the native library from GitHub without checking it. `.cargo/config.toml` points it at `.cache/sherpa-onnx/` instead, which `dev/fetch-sherpa-onnx.sh` fills after checking the hash; if the archive is missing the build fails instead of fetching it. Models are pinned the same way. Hashes come from GitHub's published asset digests, except Whisper turbo, whose asset has none: its hash was taken on first download.

## How a session works

The key-down to key-up span is one `Session`:

1. Audio arrives in small chunks (in the prototype, read from a file at real-time pace).
2. Silero VAD cuts it into speech segments at pauses (0.25 s of silence by default).
3. Each finished segment goes to a decoder thread straight away, **while the user keeps speaking**.
4. On key release, the VAD flushes the last segment, the decoder finishes it, and the segment texts are joined in order.

So release-to-text is roughly the time to decode the last phrase, not the whole utterance. That's the number the budget applies to (≤ 0.5 s on the Surface, ≤ 0.7 s on the Pi 5).

**Privacy:** audio exists only in memory, inside the session. `Session::finish` consumes the session, and its buffers are dropped when it returns. Nothing in the crate writes audio or text to disk; the CLIs print the text and exit. (Recordings for the benchmark are made on purpose, by `dev/voice-record.sh`, and stay out of git.)

## Candidates

| Name | Model | Download | Notes |
|---|---|---|---|
| `parakeet-0.6b` | NVIDIA Parakeet TDT 0.6B v2, int8 | 460 MB | English, the accuracy leader among small models |
| `parakeet-110m` | Parakeet TDT 110M, int8 | 103 MB | A small, fast option for the Pi |
| `moonshine-base` | Moonshine v2 base, English, quantized | 106 MB | Built for low-latency edge use |
| `moonshine-tiny` | Moonshine v2 tiny, English, quantized | 28 MB | The smallest; also used for the CI test |
| `whisper-turbo` | Whisper large-v3-turbo | 538 MB | Multilingual; the usual reference |

**Decoding:** greedy by default. Parakeet also takes `--beam` and `--hotwords FILE [--hotwords-score N]`. sherpa-onnx's Parakeet packages don't ship the `bpe.vocab` hotwords need, so it's rebuilt from `tokens.txt` on first use: NeMo numbers BPE pieces in merge order, so a score of minus the id restores the original.

**Not in this round:** Gemma 4 E2B's audio input (architecture §4.8). sherpa-onnx doesn't run it; it waits for the AI model service, which serves Gemma anyway. The cleanup pass with the local model waits for the same reason.

## Benchmark

`wx-voice-bench --set DIR` reads `DIR/*.wav` (16 kHz mono) with a matching `.txt` holding the words read. For each model it reports:

- **Load:** time to load the model.
- **Peak memory:** the most the model's process used, loading and decoding included. Each model runs in its own process.
- **Release → text, p50 and p95:** each file is fed at real-time pace, as if spoken, and the clock runs from the last chunk to the final text.
- **RTF:** decoding time divided by audio length (lower is faster).
- **WER:** word error rate over the whole set, after normalising both sides so only recognition mistakes count: case and punctuation dropped, British and American spellings equal, digits spelled out ("7.30" is "seven thirty"), contractions expanded, and fillers ("uh", "um") dropped.

Two sets:
- **Aqeel's voice:** about 20 sentences read on the Mac with `dev/voice-record.sh`: dictation-style prose, names, numbers and project terms (Wixzel, capd, Raspberry Pi). Kept in `local/voice-set/`, which git ignores.
- **Public:** three recordings shipped inside the model archives (`dev/voice-public-set.sh` copies them to `local/voice-public/`), so anyone can reproduce the numbers. It's a smoke test, too small and clean to rank accuracy.

Results go in [m1-voice-results.md](m1-voice-results.md), each table labelled with its device. VM numbers are only a guide; the budget is checked on the Surface and the Pi 5.

## What this round leaves out

- The hotkey, the microphone and typing into the focused app (next, on real hardware with Wayland).
- The mic indicator and the rule that only the voice service opens the mic (architecture §4.9).
- Per-file model hashes checked at load time; v0 checks the archive once, at download.
