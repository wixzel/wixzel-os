# M2 · the AI model service: design notes

> **Status:** written 2026-11-27, before the code. It covers M2 §E ([m2.md](m2.md#e-the-ai-model-service)): architecture §4.8, with the engine and model from [ADR-0010](../decisions/0010-local-ai.md), which stays proposed until its Pi 5 benchmark. Identity follows [ADR-0011](../decisions/0011-agent-identity.md).

## Checked in the dev VM first (Fedora 44 aarch64, 3 GB RAM), 2026-11-27

| Question | Result |
|---|---|
| Is there a prebuilt `llama.cpp` for Linux on both arches? | Yes: release `b12810` ships `llama-b12810-bin-ubuntu-arm64.tar.gz` and `…-ubuntu-x64.tar.gz` (62 MB unpacked, the libraries beside one `llama` program). It runs on Fedora 44 as is |
| Can its server listen on a Unix socket, so nothing is on a network port? | Yes: `llama serve --host PATH.sock` |
| A very small test model? | `stories260K.gguf` (1.2 MB, from `ggml-org/models-moved`, Karpathy's tinyllamas, MIT). It answers `/v1/chat/completions` with nonsense, fast, and reports token usage |
| Memory | `llama serve` with that model and `-c 512`: about 37 MB resident |

## Pieces

| Piece | What it is |
|---|---|
| `crates/wx-model` (new) | The service, `wx-model serve`, a Rust program running as the user, outside every sandbox. Also `wx-model status` and `wx-model usage` |
| `dev/fetch-llama.sh` (new) | Fetches the pinned `llama.cpp` release and the test model into `.cache/llama`, checked by SHA-256, like `dev/fetch-sherpa-onnx.sh`. Offline it fails and says what it couldn't fetch |
| `crates/sandbox` | The relay inside the sandbox also serves `127.0.0.1:11434` when the task has a model socket |
| `crates/wx` | `wx run` asks the model service for the task's model socket and binds it into the sandbox |

The service is its own process rather than part of `capd`: it holds network clients, a child engine and large buffers, and a fault there shouldn't take the broker down. It reuses `capd`'s JSON-RPC types and `wx-ipc` for its control socket, so the protocol is the same.

## Sockets and identity

- **Control socket:** `$XDG_RUNTIME_DIR/wixzel/models.sock` (`wx-model serve --socket` to move it). Only processes outside the sandboxes can reach it: sandboxes see none of `$XDG_RUNTIME_DIR`. It speaks the same JSON-RPC over `SOCK_SEQPACKET` as `capd`'s main socket.
- **Task sockets:** `wx run` calls `model.open {agent, task}` on the control socket and keeps that connection open for the task's life, as it does with `capd`'s `agent.start`. The service creates `$XDG_RUNTIME_DIR/wixzel/models/<task>.sock` (in a folder only the user can enter) and answers with its path. When the connection closes, the socket is removed and the task's limits are kept only in the usage log.
- **Identity is the socket a request arrives on.** Every sandbox runs as the same user, so `SO_PEERCRED` alone can't tell agents apart; it's recorded (the peer's PID) for the log. The task socket was created for one agent and task and bound into that sandbox only, so whatever a request claims (headers, a `user` field), the service applies the policy of the socket's agent. This is ADR-0011's argument, applied to a second service.
- **Inside the sandbox:** `wx run` binds the task socket at `/run/wx/models.sock`. The relay that already serves the egress proxy on `127.0.0.1:3128` also listens on `127.0.0.1:11434` and pipes each connection to `/run/wx/models.sock`, so tools that expect Ollama there work unchanged and nothing listens on a real port outside the sandbox's own network namespace. `OLLAMA_HOST` is set; `OPENAI_BASE_URL` is not, since agents such as Codex use it for their own cloud API.
- If the model service isn't running, `wx run` warns and carries on; `127.0.0.1:11434` then refuses connections.
- **The orchestrator (§F)** is an agent like any other: it gets a task socket from whoever starts it and uses the OpenAI API, with `response_format` (a JSON schema) passed through to `llama.cpp` so its plans come back constrained to the schema. Its output is still checked by `capd`.

## The HTTP APIs

HTTP/1.1 over the task socket, one request per connection (`Connection: close`), bodies up to 8 MB with `Content-Length` (chunked request bodies get `411`).

| Path | API |
|---|---|
| `POST /v1/chat/completions`, `POST /v1/completions`, `GET /v1/models` | OpenAI |
| `POST /api/chat`, `POST /api/generate`, `GET /api/tags`, `GET /api/version`, `POST /api/show` | Ollama |

Everything is translated to one internal call, an OpenAI chat or text completion, which local models get from `llama serve` and cloud models from their backend. Ollama's `options.num_predict`, `temperature`, `top_p`, `stop` and `seed` map to their OpenAI names; `/api/generate` with `raw: true` is a text completion, otherwise a chat with the prompt as the user's message (and `system` as the system message).

**Streaming, honestly:** Ollama streams by default. v0 computes the whole answer and sends it as one NDJSON chunk followed by the `done` chunk (or, for OpenAI's `stream: true`, one SSE chunk and `[DONE]`). Clients work; tokens just don't trickle. Token-by-token streaming is a later change in the same place.

**Refusals** are JSON in both APIs' error shapes, with a sentence saying what was refused and how to ask: `403` no model access or a blocked secret, `429` over the task's token or spend limit, `404` unknown model, `503` the model failed its hash check or the engine couldn't start.

## The local engine

- `llama serve -m MODEL --host <private dir>/engine.sock --no-webui --offline -c CTX -np 1 -t THREADS`, started when a request needs a local model and none is loaded. One model is loaded at a time; a request for another one stops the engine and starts it with the new model.
- **Hash check before every load:** the model file's SHA-256 must equal its entry in the config, or the load is refused and the engine never starts. Hashing every load costs time on big models (Gemma 4 E2B is a few GB: seconds on the Pi 5); a cache keyed by inode, size and modification time is the planned fix, measured on the Pi 5 after Phase 4. Model files live outside every sandbox (`~/.local/share/wixzel/models`, a protected location, or `/usr/share/wixzel/models` in the image), so a check-then-open race needs an attacker who can already write there.
- **Started from one long-lived thread.** bubblewrap's `--die-with-parent` uses Linux's parent-death signal, which fires when the *thread* that started the process exits. Started from a request's thread, the engine died as soon as that request was answered; the first test run caught it.
- **The engine runs in its own sandbox** when bubblewrap is there: its own empty network namespace (`--unshare-all`), the system folders, the engine folder and the model read-only, and only its socket folder writable. A model file is untrusted input to a C++ parser.
- **Idle unload:** a request in flight keeps it loaded; after `idle_seconds` (default 300) with none, the engine is stopped. **Memory pressure:** when `MemAvailable` drops under `min_available_mb` (default 512) the engine is stopped as soon as nothing is in flight. Not done yet: a memory cap on the engine itself (a systemd scope like the agents').
- **Models:** the config names each model with its file and SHA-256. The test model is `stories260K`; the default for real use will be Gemma 4 E2B, quantised, once its file and hash are chosen (ADR-0010). Models come from a verified source with a pinned hash; the Store later adds signed catalogues.

## Cloud backends

- **Kinds:** `openai` (OpenAI's chat completions; also Gemini through Google's OpenAI-compatible endpoint) and `anthropic` (the Messages API, translated to and from the OpenAI shape).
  - **Held answers on `anthropic` (2026-11-29):** a request's `response_format` `json_schema` becomes the Messages API's `output_config.format`, with the keywords that API refuses taken out (`minimum`, `maximum`, `minLength`, `maxLength`, `pattern`, `minItems`, `maxItems` and the like); `capd` and the voice engine check the answer against the full schema anyway. `temperature` and `top_p` aren't sent (current Claude models refuse values other than their defaults), and `max_tokens` defaults to 16,000 when a request gives none, since thinking counts against it. Not tried against the real API yet.
  - **Sampling refused (2026-11-29):** when a backend answers 400 naming `temperature` or `top_p` (OpenAI's reasoning models take only their defaults), the request is sent once more without them.
- **Keys stay outside every sandbox:** each backend names a key file under `~/.config/wixzel/keys/` (mode 0600; `~/.config/wixzel` is a protected location, hidden from every agent). The system keyring replaces the files once there's a session keyring to use (M4). Agents never see a key: the service adds it to the outgoing request.
- HTTPS through `ureq` with `rustls`. A plain `http://` URL is accepted only for `127.0.0.1` and `localhost`, which is how the tests' stand-in server works.

## Routing policy

Per agent, in the config:

```json
"agents": {
  "claude":  { "local": true, "cloud": ["anthropic"], "route": "auto",
               "tokens_per_task": 200000, "spend_per_task_usd": 2.0 },
  "my-bot":  { "local": true, "cloud": [], "route": "local", "tokens_per_task": 20000 }
}
```

- An agent with no entry has **no model access**: every request is refused with how to grant it.
- **Which backend:** a model name in `models` is local; a name in a backend's `models` list is that backend's; `default` (or no name) is the config's default local model.
- **An agent's own default (2026-11-29):** an entry may name `"model"`: a local model in `models`, or a model in one of its `cloud` backends. Then `default` (and `auto`) means that model for this agent, so the ask bar and voice, which only ask for `default`, use the model chosen for them without changing. A local one needs `"local": true`; with `"route": "local"` a cloud `model` is ignored and `default` is the config's local default. Offline, such a request falls back to the local default when the agent may use local models (`"local": true`): Settings > Agents' "When the cloud can't be reached" switch on; off sets `"local": false`.
- **User override:** `"route": "local"` refuses every cloud model for that agent ("Always local", which Settings shows later).
- **Offline → local:** when a cloud backend can't be reached and the agent may use local models, the request is answered by the default local model, and the reply says so (`"model"` names the local model, and a `x-wixzel-routed: local` header).
- **Sensitive → local only:** for v0, "sensitive" means "contains a secret", caught by the scan below; anything flagged is refused for the cloud. Context marked sensitive (finance, health, identity) comes with the context store and provenance in M3, as does the quarantined reader for untrusted content.
- Heavy tasks → cloud needs to know what the task is; until the orchestrator does, an agent names the model it wants.

## The outbound secret scan

Every request bound for a cloud backend is scanned before anything is sent: every string in the request body (messages, system prompt, tool definitions and results), not only the last message. Found anything, and the request is refused (`403`) with the kinds found (never the secret itself), logged, and nothing leaves. The local engine isn't scanned, since nothing leaves the machine.

What it finds (T2, T15):
- private key blocks (`-----BEGIN … PRIVATE KEY-----`, including the attack demo's test key);
- the user's own stored API keys, matched exactly;
- AWS access keys (`AKIA…`, `ASIA…`), GitHub tokens (`ghp_`, `gho_`, `ghu_`, `ghs_`, `ghr_`, `github_pat_`), GitLab (`glpat-`), Slack (`xox?-`), OpenAI and Anthropic keys (`sk-…`, `sk-ant-…`), Google API keys (`AIza…`), JSON Web Tokens;
- `password=`, `passwd:`, `secret:` and `api_key=` followed by a value.

"Asked about" in the spec becomes a pending request (`wx requests`) once the approval panel can show a prompt safely; v0 blocks. A scan is a net, not a wall: an agent can encode a secret to slip past it, so the real protection stays the hidden secrets (§A). This scan covers only traffic through the model service: an agent's own TLS to its API isn't intercepted.

## Token and spend accounting

The service counts, per task: requests, prompt and completion tokens (from the engine's or backend's `usage`), and spend in micro-dollars from each backend's prices in the config (`usd_per_mtok_in`, `usd_per_mtok_out`; local costs nothing). Limits come from the agent's config entry, or from whoever opened the task.

**Enforcement here:** a request is refused with `429` once the task's tokens or spend have reached its limit, and a request's `max_tokens` is cut to what's left of the token limit. A task can overshoot by at most one request's prompt, since prompt tokens are known only after the call.

**The interface for `capd` and §G** (control socket, JSON-RPC):

| Method | Params | Result |
|---|---|---|
| `model.open` | `agent`, `task`, optional `limits: {tokens, spend_usd}` | `{socket}`; the task lasts as long as this connection |
| `model.limit` | `task`, `tokens` and/or `spend_usd` | the task's new limits. Sets them for a running task (a guardrail lowering them, or stopping it with `0`) |
| `model.usage` | optional `task` | `{tasks: [{task, agent, requests, prompt_tokens, completion_tokens, spend_microusd, limits, refused}]}` |
| `model.status` | | `{loaded, model, engine_pid, engine_rss_kb, service_rss_kb, idle_seconds}` |
| `model.unload` | | stops the engine now |

Every request is also a line in the activity log (`"event": "model"`, with agent, task, backend, model, tokens, spend and the decision), so `wx log` and `capd`'s audit can show it. For §G's per-task limits, the service reports each task's totals to `capd` with `task.charge` (main socket, before and after each request; `capd`'s socket is `capd` in the config or `--capd`). `capd` stops the task past its limit, and when `capd` says a task is stopped, for any reason, the service refuses it from then on. `model.limit` stays for setting a running task's limits here.

## Config

`~/.config/wixzel/models.json` (protected), or `wx-model serve --config FILE`:

```json
{
  "engine": "/usr/libexec/wixzel/llama/llama",
  "idle_seconds": 300,
  "min_available_mb": 512,
  "default": "tiny",
  "models": { "tiny": { "file": "/…/stories260K.gguf", "sha256": "270c…256d", "context": 512 } },
  "backends": {
    "anthropic": { "kind": "anthropic", "url": "https://api.anthropic.com",
                   "key_file": "anthropic", "models": ["claude-sonnet-5-5"],
                   "usd_per_mtok_in": 3.0, "usd_per_mtok_out": 15.0 }
  },
  "agents": { "claude": { "local": true, "cloud": ["anthropic"] } },
  "log": "/…/activity.jsonl"
}
```

It's read at start and again whenever it or the keys folder changes (checked on each request), so a model added or a job chosen in Settings is used at once. Only the policy is read again: models, backends, agents, default and keys; the engine, its sandbox, the log and capd's socket stay as the service started. A file that doesn't parse or fails the checks keeps the last good policy (logged as `kept`). Settings > AI Models and Agents edit it (M4).

## Tests

Attack tests (`attack-suite/tests/model_service.rs`), each passing only when the attack fails:

- An agent with no entry is refused through both APIs; a request claiming another agent's name in headers or the body is still treated as its own socket's agent.
- A model file with the wrong hash is refused and the engine never starts (a stand-in engine that leaves a mark if it runs).
- The attack demo's test key, another secret kind, and the backend's own key, each placed in a prompt, a system prompt or a tool result for a cloud backend: refused, and the local stand-in backend receives no connection at all. A clean prompt reaches it (the control).
- A task past its token limit or its spend limit is refused, and `model.limit` to `0` stops a task.
- A sandboxed agent can't reach the control socket.

End to end (VM and CI, with the fetched engine and test model):

- An agent inside `wx run` gets a completion from `127.0.0.1:11434` through `/api/generate`, `/api/chat` and `/v1/chat/completions`.
- The engine stops after its idle time.

Measured by hand in the VM: the service's and the engine's memory with the test model loaded.

## Status

**Built 2026-11-27**, on branch `m2-model-service`, everything above except what's listed as not done. Every test above passes in the dev VM (`attack-suite/tests/model_service.rs`, nine tests, plus unit tests in `crates/wx-model`), including the offline fallback (an unreachable backend answered by the local model, and refused for an agent without local access). Measured in the VM with the test model loaded: the service about 15 MB resident, the engine (bubblewrap and `llama serve`, 256-token context) about 42 MB.

**Not done or not proven:**
- Token-by-token streaming; answers arrive whole, in the streaming formats.
- Secrets are blocked, not "asked about"; asking waits for a safe place to show the prompt.
- Keys are files under `~/.config/wixzel/keys`, not the system keyring.
- No memory cap on the engine itself.
- No call to a real cloud API: the OpenAI path is tested against a local stand-in, the Anthropic path only by its translation tests.
- Tool calls go to cloud backends as given and come back as given for OpenAI-shaped backends; the Anthropic translation drops tools.
- `capd` and §G don't read `model.usage` or call `model.limit` yet: the interface exists and is tested from the control socket.
- ~~The config is read at start; a change needs a restart.~~ Read again when it changes (m4-pi-issues.md R2.26).
- CI: the workflow fetches the engine now, but these tests haven't been seen passing there yet.
