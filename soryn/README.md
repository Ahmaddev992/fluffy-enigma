# SORYN

A fully local, cinematic desktop AI environment for Windows — one program,
six languages, three transport tiers. All AI inference and all user data
processing happen on the device: no cloud service, no telemetry of file
content, and no feature that requires a network connection after
installation.

This directory is a self-contained Cargo workspace for the SORYN spine
(stage 0) plus its stage-1 performance layer: native SIMD kernels and
shared-memory rings. It lives inside the `fluffy-enigma` repository
temporarily; the existing root project (`majlisna-bot`) is independent
of it.

## Crates and trees

| Crate              | Responsibility                                                                                     |
| ------------------ | -------------------------------------------------------------------------------------------------- |
| `soryn-core`       | Orchestrator: intent parsing, planner, capability registry, permission model, scheduling            |
| `soryn-ipc`        | The interop layer: C ABI v1 definitions, tonic control plane, shared-memory ring library            |
| `soryn-ai`         | Local inference: ort/ONNX encoders (embeddings, Whisper, vision) and Candle chat generation         |
| `soryn-automation` | Trusted user automation: LuaJIT watch rules, hotkeys, schedules, hot-reload                         |
| `soryn-ui`         | iced shell + cinematic wgpu scene renderer; plan/execute/result visualization                        |
| `soryn-native`     | Native kernels (stage 1): scalar oracles, NASM/AVX2 dispatch, benchmark gates, kernel capabilities  |

Workspace siblings: `native/include/` (the C ABI kernel header, single
source of truth), `native/kernels/` (C++/NASM sources, compiled by
`build.rs` behind the `simd-nasm` feature with a pure-Rust scalar
fallback so `cargo build --workspace` never requires NASM), `proto/`
(the control-plane `.proto`), and `schemas/` (FlatBuffers ring payload
schemas).

## Transport tiers (one job per channel)

1. **C ABI** — in-process calls between core, native kernels, and the
   automation host. No cross-process calls, nothing that can block.
   Stage 1: kernel channels (`native.<kernel>`) dispatch through
   `soryn_call` to handlers the owning crate registers at startup —
   every kernel capability invocation crosses this boundary, panic
   contained, output released through the paired `soryn_free`.
2. **gRPC (tonic)** — the control plane: lifecycle, capability
   negotiation, permissions, config, health, and the shm handshake.
3. **Shared memory** — bulk data behind the gRPC `OpenChannel`
   handshake, profiler-gated. Stage 1: hand-rolled cross-process SPSC
   rings with epoch/generation stamps, a producer heartbeat, and
   per-stream backpressure; payloads are FlatBuffers-framed records.

## Stage 1 kernels — shipped under a gate

Three kernel families each pair a scalar oracle (pure Rust, in-tree)
with a NASM/AVX2 implementation. A kernel ships only if a differential
harness proves it bitwise-identical to its oracle across a proptest
fuzz corpus *and* it wins the instruction-count gate (retired Ir via
callgrind — shared-runner wall clock varies more than 2.5× run to run):

- `scan_tokens` — ships (16.7× fewer Ir than scalar).
- `dot_f32` — ships (6.5× fewer Ir).
- `chunk_hash64` — **not shipped as SIMD**: AVX2 cannot beat the
  auto-vectorized scalar loop on 64-bit lane multiplies; production
  dispatch stays scalar (decision + reopening conditions in
  `crates/soryn-native/benches/BENCHMARKS.md`).

Payload transport per kernel follows the copy-path measurements: the
~6 µs copy is noise for `scan_tokens` (plain FFI), but a third of
end-to-end latency for `dot_f32`, which consumes its ring frame in
place (zero-copy) via the `{"ring": name}` input.

## Build & test

```sh
cargo build
cargo test
cargo fmt --check
cargo clippy --workspace -- -D warnings
```

CI (`.github/workflows/soryn.yml`) runs fmt, clippy, build, and tests on
every PR and push that touches `soryn/**`: a Linux job guards the
pure-Rust spine, and Windows jobs (`msvc` + `mingw`) build both ABI
families with NASM/MSYS2 and verify that a mixed-object link fails the
build as designed. The toolchain is pinned in `rust-toolchain.toml`.
