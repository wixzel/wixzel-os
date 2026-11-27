# Wixzel OS

A Linux-based OS with its own Wixzel-designed interface. You speak or type what you want, AI agents act on it safely, and the system, not the AI, decides what each agent may touch. Claude writes most of the code; Aqeel steers, reviews and tests.

## Read first

- [docs/vision.md](docs/vision.md): what the OS is, and its principles
- [docs/architecture.md](docs/architecture.md): components, guardrails (§4.15), budgets (§4.14), build plan (§6)
- [docs/threat-model.md](docs/threat-model.md): what we defend against
- [docs/decisions/](docs/decisions/): ADRs. Follow accepted ones; don't silently contradict proposed ones
- The current milestone spec in [docs/milestones/](docs/milestones/)

## Rules

- **System layer in Rust.** POSIX `sh` for glue. No Python or Node in system services (vision principle 13).
- **Enforcement lives in `capd` and the sandbox,** never in prompts or in trusting a model's output. Model output is never executed without validation.
- **No guardrail counts as done without an attack-suite test** that tries to break it and fails.
- **Budgets are requirements,** measured on the Raspberry Pi 5 (§4.14). A change that breaks a budget isn't done.
- **The UI must not look like Linux** (§4.10). No GNOME/KDE apps or styling in anything users see.
- **Terminology** follows architecture §1: capability, provider, grant, handle. "Capability" never means a Linux `CAP_*` bit.
- **Honest claims.** Mark what's proven, proposed and hoped for. Don't fake demos.
- **Design changes go in the docs first:** update the architecture doc or write an ADR, then the code.

## How to work

- Small, focused changes, each with tests. Run the tests and attack suite before calling anything done.
- Write tests before features for `capd`, `os-mcp` and the sandbox.
- Ask Aqeel before changing an accepted ADR, the thesis, or anything user-visible in the design.
- Development happens in a headless Fedora VM in Lima on an M2 Mac (8 GB RAM). Keep builds light, and use CI for heavy ones.
- From the Mac, `dev/vm-cargo.sh test --workspace` runs cargo in the VM (from the main checkout or a worktree under `.claude/worktrees/`, each with its own build folder in the VM) (it first fetches the hash-checked sherpa-onnx library that `crates/voice` links and the model service's `llama.cpp` and test model; elsewhere run `dev/fetch-sherpa-onnx.sh` and `dev/fetch-llama.sh`). Inside the VM, `dev/capd-dev.sh` runs `capd` with the in-repo providers, and `dev/attack-demo.sh` runs the attack demo.

## Layout

```text
crates/capd/        capability broker (and its client library)
crates/wx-ipc/      socket transport shared by capd, clients and providers
crates/wxctl/       command-line client for capd
crates/os-mcp/      MCP bridge for agents (v0: stdio, tools only)
crates/sandbox/     agent sandbox library and egress filter; wx-sandbox CLI (providers use capd/src/sandbox.rs)
crates/wx/          wx: run, ps and stop agents (M2 launcher)
crates/wx-sys/      wx-sys: applies approved system changes under sudo, and their manifests
crates/orchestrator/ wx-orchestrator: turns a request into a plan that capd runs (wx do)
crates/wx-model/    wx-model: the AI model service (llama.cpp and cloud models behind per-task sockets)
profiles/           one profile per known agent
selinux/            wixzel_agent policy module (dev/selinux.sh loads it in the VM)
crates/voice/       voice engine (wx-voice, behind wx voice): modes, vocabulary, checked cleanup; benchmark
providers/          capability providers
attack-suite/       adversarial tests, run in CI
docs/               vision, architecture, threat model, ADRs, milestones
```
