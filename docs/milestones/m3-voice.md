# M3 · voice v1 engine: design notes

> **Status:** built and tested in the dev VM, 2026-11-27 (branch `m3-voice`). Scope is [m3.md §F](m3.md#f-voice-v1-engine). The M1 prototype ([m1-voice.md](m1-voice.md)) becomes the engine of the voice service: three modes, the user's vocabulary, and a cleanup pass through the model service that can't add words. No UI here: the hotkey, the mic indicator and the modes panel are M4, and the mic itself waits for real hardware ([Deferred](m3.md#deferred-until-after-phase-4)).

## Pieces

| Piece | What it is |
|---|---|
| `crates/voice` (`wx-voice`) | The engine from M1, plus `vocab` (the user's names), `cleanup` (the model pass and its check), `command` (the command grammar) and `utterance` (one utterance through the pipeline) |
| `wx-voice` binary | One utterance from a WAV file (`--file`), or from typed text (`--text`, to test the pipeline without audio). The mic is a stub that says it needs hardware |
| `wx voice` | Runs `wx-voice` (beside `wx`, then `/usr/libexec/wixzel/wx-voice`), so the user has one command. `wx` doesn't link the speech engine |
| `dev/voice-names-set.sh` | Regenerates the public test set of sentences with names, spoken by a public text-to-speech voice (below); the set itself is stored in `crates/voice/tests/data/names` |

## The pipeline

```text
WAV (or the mic, later)
  → VAD and speech-to-text, as in M1                    → raw transcript (kept)
  → vocabulary correction (deterministic, no model)     → heard
  → mode:
      dictation: cleanup through wx-model, checked      → text on stdout
      command:   the fixed grammar on the raw transcript → a command name on stdout
      intent:    cleanup, checked, then `wx do -- TEXT` → a task (the user's words)
```

The raw transcript is never thrown away: `--json` prints `raw`, `heard`, `text` and what the cleanup did, and stderr says when the cleanup was refused.

## The three modes

- **Dictation** (`--mode dictation`, the default): the text for the focused app. In v1 it's written to stdout; M4's input method types it into the app.
- **Command** (`--mode command`): a short spoken command from a fixed list, printed as its name for M4 to act on. Nothing else is accepted, and the model is never asked: a command is decided by the grammar alone.
- **Intent** (`--mode intent`): the text becomes a `wx do` request. It's the user's own words, so it's what M3 §C calls `user_entered` once `capd` labels requests; today `wx do` treats it exactly like typed text. Voice can **start** a task but can't approve anything (architecture §4.9): a plan that needs approval waits for `wx allow` like any other, and the command grammar has no "approve".

## The command grammar

The transcript is normalised (lowercase, punctuation and fillers dropped, a leading or trailing "please" dropped), then must match one phrase exactly:

| Command | Phrases |
|---|---|
| `delete-that` | delete that, scratch that |
| `undo` | undo, undo that |
| `new-line` | new line, newline |
| `new-paragraph` | new paragraph |
| `send` | send, send it, send that |
| `select-all` | select all |
| `cancel` | cancel, never mind, nevermind |

Anything else is "not a command" (exit 1, nothing printed on stdout). Phrases that sound like approval ("approve", "allow", "accept", "confirm", "yes", "do it") get their own refusal that says approval needs the trusted surface. Exact matching is deliberate: a sentence that merely contains "send" is not a command.

## Cleanup, and how it's held to what was said

**What it does:** punctuation and capitals, fillers out ("um", "you know"), self-corrections resolved ("at 5, no, 6" becomes "at 6"), numbers as digits. It runs through `wx-model` like any agent: the engine calls `model.open {agent: "voice", task: "voice-PID-N"}` on the model service's control socket, keeps that connection for the utterance, and sends one OpenAI chat request to the task socket with `response_format` held to `{"text": string}` (as `crates/orchestrator` does for plans). The `voice` agent needs an entry in `models.json` (`"voice": {"local": true, "route": "local"}`; `wx model` writes it when a model is added or chosen, 2026-11-29; with a cloud model chosen in Settings, voice uses it too, Aqeel's choice, m4-agents.md); without one, or without the service, cleanup is skipped and the heard text is used, with a note on stderr. `--no-cleanup` turns it off.

**The model's answer is not trusted.** It's accepted only if all of these hold; otherwise the heard text is used and the reason is reported:

1. It's JSON in the shape asked for, and the text is at most twice the heard text's length.
2. **Only safe characters:** letters, digits, spaces and `. , ? ! ; : ' " ’ - ( )`. No newlines, no control characters, no `/ $ @ < > ` * \` and so on, so it can't smuggle a path, a shell command or a markup trick.
3. **No new words:** after normalising both sides the way the WER scorer does (case, punctuation, contractions, digits spelled out, British spellings, fillers), the cleaned words must be a **subsequence** of the heard words: the same words in the same order, some left out. Resolving "at five no six" to "at 6" only removes words, so it passes; adding "send", "delete that", a name, or anything else fails. Reordering fails too.
4. **No dropped negation:** it keeps every "not" and "never" (after expanding "don't"), so "don't send it" can't become "send it". ("no" may go, since self-corrections use it.)
5. **Not mostly deleted:** for 4 words or more, it keeps at least half of them, so a model can't reduce "send the report to Anna, no, to Ben" to "send".

The rules are in `cleanup::check`, which has no idea what the model meant: it only compares words. The model can still make a *worse* sentence out of the same words in the same order (drop "Anna, no, to" from the example above wrongly, say), which is the price of letting it resolve corrections at all; that's why the raw transcript is kept and the switch exists.

## Context vocabulary (names)

M1 found that decoder hotwords (Parakeet's beam search with a boost) fix some names but **insert** names that weren't said ("call the bank" became "Claude Claude"), and Moonshine and Whisper can't take them at all. So v1 corrects names **after** recognition, for every model, and only by replacing what was heard:

- **Where the names come from:** `--vocab FILE` (one name or phrase per line, `#` comments; sherpa-onnx's per-word ` :2.0` boost suffix is ignored), else `~/.config/wixzel/voice/vocabulary.txt` if it exists. `vocab::from_context()` is where the context store plugs in: it will call `context.list` on `capd` for people and projects the user lets the voice service read (§A, §B). Until the store lands it returns nothing.
- **How a name is matched:** each run of 1 to 4 words in the transcript is compared with each name. A run is replaced when its letters, joined, equal the name's (so "git hub" becomes "GitHub", "cap d" becomes "capd"), or when it **sounds like** the name: a small Metaphone-like key (vowels after the first letter dropped, voiced and unvoiced pairs merged, `ph`→`f`, `x`→`ks`, soft `c` and `g`, repeats collapsed) within 0 to 2 edits of the name's, depending on its length, *and* spelled close enough (at most half the letters different; three quarters when the key matches exactly, since names like Saoirse are spelled far from how they sound). The closest match wins, then the longer run, and runs never overlap.
- **Guards against new false names:** it never inserts a word: a sound-alike run has as many words as the name or one more, and one fewer only when it's the same sounds glued together ("WixelOS"). A run of only common English words (a fixed list of about 400) is never replaced by a sound-alike, and neither is a run that doesn't start with a capital: recognizers capitalise words they don't know ("Durvla", "Tory") and write ordinary words in lowercase, so "the weather is" stays clear of "Weatherby". Names with short keys (three sounds or fewer) need an exact match, and a run doesn't cross sentence punctuation. The price: a misheard name the recognizer wrote in lowercase ("shavond") isn't fixed, and a capitalised word at the start of a sentence can still be taken for a name that sounds like it.
- **Optional decoder bias:** `--bias` also passes the vocabulary to Parakeet's hotwords (M1), still off by default.
- **The cleanup model** is told the names, so it spells them right, but it can't introduce one: the check above holds it to what was heard after the correction.

## Test data

- **The public set** (`dev/voice-public-set.sh`, from M1) and the Moonshine recording CI already has: no names, so the vocabulary must not change them.
- **The names set** (`crates/voice/tests/data/names/`, made by `dev/voice-names-set.sh`): 16 sentences with people's and projects' names, and 4 without names, each spoken by a different speaker of the public LibriTTS-R Piper voice (`vits-piper-en_US-libritts_r-medium-int8`, hash-pinned in `dev/voice-models.sh`; espeak-ng turns the text into phonemes, as Piper does). The sentences and the vocabulary are in `dev/voice-names.txt` and `dev/voice-names-vocab.txt`; the vocabulary also lists names that are never said, to catch false replacements. It's synthetic speech, which is cleaner than a person and can't stand in for Aqeel's voice; it's there so anyone can rerun the numbers, and so CI can check that the vocabulary helps. **The audio is stored, not regenerated** (M4 §K): synthesis isn't reproducible (two runs in the same arm64 VM gave different bytes for every file, and x86-64 differs more), so CI used to test different audio from the VM's. The stored set is the one the numbers below were measured on; the tests check it against its `SHA256SUMS`.

## Tests

- **Unit:** the grammar, the vocabulary matcher (sound-alikes, joined letters, common words never replaced, no overlaps), every rule of the cleanup check, prompt and answer parsing.
- **Each mode on recorded audio (CI, Moonshine tiny):** dictation of the public recording through a stand-in model on a Unix socket; command mode on a names-set recording of "new paragraph" and "send it"; intent mode starting a stand-in `wx` with `do -- TRANSCRIPT`.
- **The attack test** (`attack-suite/tests/voice.rs`): a stand-in model that adds words, adds a command ("…and send it", "delete that"), adds a name, drops a "not", deletes most of the sentence, reorders, or answers with a newline, a shell line or broken JSON; each is caught and the heard text is used. One test goes through a stand-in control socket (`model.open`) as the real service would.
- **WER on names:** the names set with and without the vocabulary, asserting that the vocabulary lowers WER on the names sentences and leaves the no-name sentences and the public recording unchanged.

## Results: WER on names

### 2026-11-27 · dev VM · synthetic speech

**Device:** the Lima dev VM on the M2 Mac (aarch64, 4 CPUs, 3 GiB RAM). Greedy decoding, `--fast`; only WER matters here. `wx-voice-bench --set DIR [--vocab FILE]`.
**Sets:** the names set (`dev/voice-names-set.sh`: 16 sentences with names, 4 without, 20 LibriTTS-R voices; **synthetic speech**, not a person) and the public set from M1 (3 recordings, no names).

| Model | Names set | + vocabulary | Public set | + vocabulary |
|---|---|---|---|---|
| `moonshine-tiny` | 33.3% | 29.9% | 0.0% | 0.0% |
| `moonshine-base` | 27.9% | 26.5% | 0.0% | 0.0% |
| `parakeet-110m` | 23.8% | 21.8% | 0.0% | 0.0% |
| `parakeet-0.6b` | 15.0% | 12.9% | 0.0% | 0.0% |

The CI test (`crates/voice/tests/names.rs`, Moonshine tiny) splits the names set: on the 16 sentences with names, **43.1% → 38.5%**; on the 4 without, 5.3% → 5.3% (no false replacements). **Confirmed on x86-64** (M4 §K, 2026-11-27): with the stored audio, GitHub CI (x86-64, `fedora:44`) gives the same numbers to the decimal, 43.1% → 38.5% and 5.3% → 5.3%; the earlier CI failures (49.5% → 49.5%, "you paragraph") came from CI synthesizing its own audio. Earlier in tuning, a lowercase "weather" became the never-said name "Weatherby" on Parakeet 110M; the capital-letter rule was added for that, and the distractor names now change nothing.

**With Parakeet's decoder bias (hotwords, boost 1.5) on the same names:**

| Model | Hotwords | Hotwords + vocabulary |
|---|---|---|
| `parakeet-110m` | 18.4% | 16.3% |
| `parakeet-0.6b` | 14.3% | 12.2% |

**Aqeel's voice** (`local/voice-set`, 20 sentences from M1) with M1's hotword list as the vocabulary, which was chosen knowing the set, so this flatters it: Moonshine tiny 16.0% → 15.6%, Moonshine base 10.3% → 9.5%, Parakeet 110M 9.2% → 8.8%, Parakeet 0.6B 6.9% → 6.5%.

**What this shows:**
- **The vocabulary lowers WER on names for every model,** by 1.4 to 3.4 points on the names set, and changes nothing on sentences without names. It fixes names the recognizer got close ("Durvla", "Jokin", "Quixel OS", "get hub", "WixelOS"); it can't fix ones it lost entirely ("Paul knew in" for "Call Nguyen", "Tanya" for "Thandiwe"), or misheard names written in lowercase.
- **Decoder hotwords help more here than on Aqeel's voice in M1,** and the two add up. Synthetic speech is cleaner than a person, and the vocabulary has few names that sound like common words, so this doesn't overturn M1's decision: `--bias` stays off by default until it's measured on real voices.
- **These are synthetic-voice numbers in a VM.** The real test is Aqeel's voice with his own names, after Phase 4.

## Left for later

- The mic, push-to-talk, the mic indicator and typing into the focused app (M4, on real hardware).
- `vocab::from_context()` reading the context store through `capd` (after §A and §B).
- WER on Aqeel's voice with cleanup on, latency of the cleanup pass on the Pi 5 (after Phase 4).
- A command grammar the user can extend, and commands inside dictation ("new line" mid-sentence).
