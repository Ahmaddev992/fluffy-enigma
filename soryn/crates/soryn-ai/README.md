# soryn-ai

Local AI backends for SORYN: hybrid search (BM25 + embeddings) and chat
generation. Everything here runs **fully on-device** — no cloud calls, no
network at inference time, no model downloads in the default build.

## Modules

| Module        | What it provides                                                                             |
| ------------- | -------------------------------------------------------------------------------------------- |
| `bm25`        | In-memory Okapi BM25 lexical index with incremental add/remove and scored queries             |
| `embeddings`  | `VectorIndex` (cosine similarity) plus the deterministic stage-0 `StubEmbeddingBackend`       |
| `backend`     | `EmbeddingBackend` / `ChatBackend` traits and the `BackendStatus` degradation contract        |
| `hybrid`      | `HybridSearch` fusing scorer outputs (reciprocal-rank or weighted) with per-scorer weights    |
| `chat`        | Candle chat generation (`chat` feature only)                                                 |

## Feature flags

| Feature      | Pulls in                              | What it enables                                                                 |
| ------------ | ------------------------------------- | ------------------------------------------------------------------------------- |
| *(default)*  | nothing beyond `thiserror`            | BM25, `VectorIndex`, stub embedding backend, hybrid fusion — offline-safe       |
| `embeddings` | `ort` (ONNX Runtime)                  | Real ONNX embedding encoder; model path configurable, degrades if file absent   |
| `chat`       | `candle-core`, `candle-transformers`  | Candle chat generation from local safetensors; degrades if model dir absent     |

### Default features (CI / offline-safe)

```sh
cargo build -p soryn-ai
cargo test -p soryn-ai
```

Zero model downloads, zero native runtime dependencies. CI runs exactly
this. The stub embedding backend is deterministic (hashed character
n-grams, FNV-1a into a fixed-width normalized vector) so tests never need
a model file or network.

### Feature-gated tests

Tests under `chat` and real-encoder paths need local model files and are
**not** part of CI. They compile and run only when you opt in:

```sh
# embeddings via ONNX Runtime — set ORT shared-library path if needed:
cargo test -p soryn-ai --features embeddings

# Candle chat — needs a local model dir (default models/chat):
cargo test -p soryn-ai --features chat
```

Both features compile independently; a machine without the corresponding
model simply sees the backend report `BackendStatus::Unavailable` with the
reason. No test asserts a real model's output — only the degradation
paths, which run on default features in CI.

## Degradation contract

Backends never panic or silently no-op when hardware or model files are
missing — they return `BackendStatus::Unavailable(reason)` and typed
`AiError`s. Hybrid search degrades: a failing scorer is skipped and its
reason surfaces in `HybridOutcome.skipped`, while the remaining side
still answers. All scorers failing is a returned error, never silence.
