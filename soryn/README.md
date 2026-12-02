# SORYN

A fully local, cinematic desktop AI environment for Windows — one program,
six languages, three transport tiers. All AI inference and all user data
processing happen on the device: no cloud service, no telemetry of file
content, and no feature that requires a network connection after
installation.

This directory is a self-contained Cargo workspace for the SORYN stage-0
spine. It lives inside the `fluffy-enigma` repository temporarily; the
existing root project (`majlisna-bot`) is independent of it.

## Stage-0 crates

| Crate              | Responsibility                                                                                     |
| ------------------ | -------------------------------------------------------------------------------------------------- |
| `soryn-core`       | Orchestrator: intent parsing, planner, capability registry, permission model, scheduling            |
| `soryn-ipc`        | The interop layer: C ABI v1 definitions, tonic control plane, shared-memory ring library            |
| `soryn-ai`         | Local inference: ort/ONNX encoders (embeddings, Whisper, vision) and Candle chat generation         |
| `soryn-automation` | Trusted user automation: LuaJIT watch rules, hotkeys, schedules, hot-reload                         |
| `soryn-ui`         | iced shell + cinematic wgpu scene renderer; plan/execute/result visualization                        |

Stage-0 work later adds the binary/packaging crate (`soryn-app`), C ABI
headers under `native/include/`, proto files under `proto/`, and
FlatBuffers schemas under `schemas/`.

## Transport tiers (one job per channel)

1. **C ABI** — in-process calls between core, native kernels, and the
   automation host. No cross-process calls, nothing that can block.
2. **gRPC (tonic)** — the control plane: lifecycle, capability
   negotiation, permissions, config, health, and the shm handshake.
3. **Shared memory** — bulk data (index shards, embedding batches, frames)
   behind the gRPC `OpenChannel` handshake, profiler-gated.

## Build & test

```sh
cargo build
cargo test
cargo fmt --check
cargo clippy --workspace -- -D warnings
```

CI (`.github/workflows/soryn.yml`) runs fmt, clippy, and tests on every PR
and push that touches `soryn/**`. Development targets Windows for
production; CI on Linux keeps the pure-Rust spine honest.
