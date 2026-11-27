# M1 voice benchmark results

How these were made: [m1-voice.md](m1-voice.md#benchmark). Every table names its device and its recording set. Re-run with `wx-voice-bench --set DIR` (release build).

## 2026-11-27 · dev VM · Aqeel's voice

**Device:** the Lima dev VM on the M2 Mac (aarch64, 4 CPUs, 3 GiB RAM), 4 threads. The Pi 5 will be slower.
**Set:** `local/voice-set`: Aqeel reading the 20 sentences in `dev/voice-prompts.txt` on the MacBook Air's built-in microphone, 107 s in all. Load, memory, latency and RTF are from the run at real-time pace; WER is from re-scoring the same transcripts with the final scorer, which treats numbers, contractions and fillers as equal (raw WER, before that, in brackets).

| Model | Load | Peak memory | Release → text p50 | p95 | RTF | WER |
|---|---|---|---|---|---|---|
| `parakeet-0.6b` | 24.6 s | 1988 MB | 330 ms | 582 ms | 0.079 | 6.9% (12.5%) |
| `parakeet-110m` | 2.2 s | 522 MB | 107 ms | 137 ms | 0.023 | 9.2% (10.9%) |
| `moonshine-base` | 1.6 s | 374 MB | 119 ms | 229 ms | 0.029 | 10.3% (15.2%) |
| `moonshine-tiny` | 0.5 s | 157 MB | 80 ms | 112 ms | 0.017 | 16.0% (18.3%) |
| `whisper-turbo` | 8.1 s | 1975 MB | 3605 ms | 6205 ms | 0.860 | 3.8% (8.9%) |

**What this shows:**
- **Every model except Whisper meets the 0.5 s release-to-text budget here,** at the median; Parakeet 0.6B's p95 (582 ms) misses it. These are M2 numbers: the Pi 5 budget is 0.7 s on a much slower CPU, so the Pi decides.
- **Whisper turbo is the most accurate (3.8%) but unusable for dictation:** 3.6 s from release to text.
- **Parakeet 110M is the best balance so far:** 107 ms, 522 MB and 9.2%. Parakeet 0.6B is more accurate (6.9%) for 4× the memory and 3× the latency.
- **Moonshine tiny is the fastest and lightest, but too inaccurate for Aqeel's voice** (16%: "Clark brought the card and I rewrote every change").
- **Names are the main gap.** No model got "Wixzel": "Vixel always", "Mixell Oil's", "Wixel Oys". "Claude" became "Clark" twice, "GitHub" became "gigab" or "did help", and "Pi" became "pie", "bike" or "buy". This is what the planned personal vocabulary is for (hotwords, architecture §4.9); Parakeet's transducer models support hotwords in sherpa-onnx.
- **Some sound-alike errors repeat across all models:** "contrast" heard as "context", "release" as "really", "can start a task" as "gets started to ask". These may be how the words were spoken, so check them by ear before reading them as model faults.
- **"…the files in it" lost "it" in every model,** which points at the recording (cut before the last word) rather than the models.

### Hotwords (personal vocabulary)

Same set and device; Parakeet only, since Moonshine and Whisper don't support hotwords in sherpa-onnx. Hotwords need beam search, so beam search alone is measured too. The list is [`dev/voice-hotwords.txt`](../../dev/voice-hotwords.txt): Wixzel, Wixzel OS, Claude, GitHub, Raspberry Pi, Surface Laptop, SSH, capd. It was chosen knowing which names this set contains, so it flatters hotwords; a fair test needs recordings it wasn't tuned on.

| Model | Decoding | Release → text p50 | p95 | WER |
|---|---|---|---|---|
| `parakeet-0.6b` | greedy | 330 ms | 582 ms | 6.9% |
| | beam | 382 ms | 790 ms | 7.3% |
| | hotwords, boost 1.5 | 396 ms | 587 ms | 7.3% |
| | hotwords, boost 2.5 | 385 ms | 678 ms | 7.3% |
| `parakeet-110m` | greedy | 107 ms | 137 ms | 9.2% |
| | beam | 161 ms | 288 ms | 11.1% |
| | hotwords, boost 1.5 | 159 ms | 284 ms | 10.7% |
| | hotwords, boost 2.5 | 174 ms | 205 ms | 13.7% |

**What this shows:**
- **Hotwords fix the names they target:** "GitHub" (was "gigab"), "Claude wrote the code" (was "Clark"), "Surface Laptop", "Raspberry Pi". "Wixzel" gets closer ("Vixel" → "Wixel") but never exactly right, and "OS" stays "always".
- **But they also insert names that weren't said,** and "Claude" is the worst: "call the bank" became "Claude Claude", and "Hey, can we" became "Claude we". So overall WER doesn't improve, and gets worse at the higher boost.
- **A boost of 5 is unusable:** the model printed strings of hotwords that were never spoken. On the public set (no hotword names in it) boost 2.5 still inserted one word for `parakeet-110m`.
- **Beam search alone doesn't help,** and adds 50–150 ms.

**Decision for now:** greedy decoding stays the default and hotwords stay an option (`--hotwords FILE`), off by default. Names are better fixed after recognition, by the cleanup pass with the user's vocabulary (architecture §4.9), where a wrong guess can be checked against context instead of forced into the audio. Two cheaper things to try first: per-word boosts (sherpa-onnx accepts `Claude :0.5` per line), and recordings that weren't used to pick the list.

**Next:** repeat this on the Surface and the Pi 5.

## 2026-11-27 · dev VM · public set

**Device:** the Lima dev VM on the M2 Mac (aarch64, 4 CPUs, 3 GiB RAM), 4 threads. The M2 is much faster than the Pi 5, so read these as an upper bound, not as the Pi's numbers.
**Set:** 3 public recordings shipped with the models (two LibriSpeech readings and a famous speech clip), 27 s in all, fed at real-time pace.

| Model | Load | Peak memory | Release → text p50 | p95 | RTF | WER |
|---|---|---|---|---|---|---|
| `parakeet-0.6b` | 13.0 s | 2104 MB | 459 ms | 2638 ms | 0.149 | 0.0% |
| `parakeet-110m` | 2.5 s | 592 MB | 126 ms | 694 ms | 0.042 | 0.0% |
| `moonshine-base` | 1.0 s | 360 MB | 149 ms | 513 ms | 0.038 | 0.0% |
| `moonshine-tiny` | 0.6 s | 172 MB | 89 ms | 367 ms | 0.024 | 0.0% |
| `whisper-turbo` | 6.5 s | 2144 MB | 5598 ms | 13006 ms | 1.064 | 0.0% |

**What this shows:**
- **Every model is accurate on clean read speech.** 0% WER after treating British and American spellings as the same word (before that change the same outputs scored 1.5–4.5%, all on "dishonoured", "for ever" and "blest"). This set is too small and too clean to rank accuracy; Aqeel's own recordings will.
- **Whisper turbo is out for dictation on this class of hardware.** It decodes slower than real time (RTF 1.06) even on the M2, because it pads every phrase to 30 s. It stays a reference for accuracy only.
- **Parakeet 0.6B is heavy:** 13 s to load and 2.1 GB at peak. It could stay loaded on an 8 GB Pi, but it costs a quarter of the memory.
- **The small models are fast:** Moonshine tiny and base, and Parakeet 110M, all return text in under 0.15 s at the median.
- **p95 is about phrase length.** The worst case is a 16 s recording with one 10 s phrase at the end: only the last phrase is left at release, but here it's long. Dictation phrases are usually shorter. If not, the next step is to cut long phrases earlier (a shorter `max_speech`, or decoding the open phrase in pieces).

**Not measured yet:** Aqeel's voice (record with `dev/voice-record.sh`), the Surface Laptop 2, the Pi 5, and a live microphone.
