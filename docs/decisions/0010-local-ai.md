# 0010. Local AI: llama.cpp engine and Gemma 4 E2B preinstalled

- **Status:** Proposed (pending the Pi 5 benchmark)
- **Date:** 2026-11-27

## Context
Wixzel OS ships local AI that works offline from first boot (architecture §4.8). It runs system jobs: intent parsing, dictation cleanup, the quarantined reader for untrusted content, summaries and the offline assistant. It must meet the Raspberry Pi 5 budgets (8 GB RAM, SD card, CPU only) without making the system stutter, and its licence must allow shipping it inside an OS image.

## Decision (proposed)
- **Engine:** `llama.cpp` server, started and stopped by the Rust AI model service. Models load on demand and unload when idle or under memory pressure. The service exposes OpenAI- and Ollama-compatible APIs, reachable from each agent's sandbox as `localhost:11434` and never on a real network port.
- **Preinstalled model:** Gemma 4 E2B, quantised. Released by Google on 2 April 2026 under Apache-2.0; designed for edge devices; native audio input.
- **Larger models** (Gemma 4 E4B and others) come from the Wixzel Store, recommended by detected hardware.

## Alternatives considered
- **Ollama as the engine:** convenient, with a large model library, but it's a Go wrapper and daemon around `llama.cpp` with its own store. It stays available in the Store.
- **Qwen small models** (Apache-2.0) and **Phi mini** (MIT): strong candidates. Benchmark them against Gemma 4 E2B.
- **Cloud only:** smaller image, but no offline use, and untrusted content would have to go to the cloud for the quarantined reader.

## Benchmark before accepting
On the Pi 5 (from the SD card) and the Surface Laptop 2, measure:
- tokens per second
- time to first token
- memory use
- quality on our system jobs: intent → plan, dictation cleanup, extraction from untrusted text
- whether Gemma 4's audio input can replace or complement the dedicated speech model (§4.9)

## Consequences
- The image grows by the quantised model's size (to be measured).
- One engine for all local models keeps the service simple and fast.
- Gemma 4's Apache-2.0 licence allows bundling. Its notice goes in About → Legal.
- If the benchmark favours another model, only the preinstalled model changes, not the architecture.
