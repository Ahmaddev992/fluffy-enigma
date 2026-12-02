//! Kernel capabilities: the shipped kernels registered as plannable work
//! in soryn-core's registry.
//!
//! Owning-crate registration (stage-1 locked decision): a kernel's
//! `RegisteredCapability` is built here, next to the kernel it wraps —
//! never in the UI bridge, whose stage-0 stub pattern this replaces.
//!
//! Payload transport per kernel follows the D4 copy-path measurements
//! (`benches/BENCHMARKS.md`, "D4: copy-path measurement"): the ~6 µs copy
//! is noise for `scan_tokens` (~2%, keep plain FFI) but a third of
//! end-to-end latency for `chunk_hash64` and `dot_f32` (~31-32%, consume
//! zero-copy from a shm ring via `{"ring": name}`). Every capability
//! additionally accepts its payload inline so plans can pass literal data.
//!
//! Permission gating is the registry's, not ours: each capability
//! requires its own `native.<kernel>` scope and `registry.invoke` denies
//! with typed `PermissionDenied` before the kernel ever runs.

use std::sync::Arc;

use serde_json::{json, Value};
use soryn_core::{CapabilityMetadata, CapabilityRegistry, CoreError, RegisteredCapability, Scope};
use soryn_ipc::shm::RingCore;

use crate::{chunk_hash64, dot_f32, scan_tokens};

pub const SCAN_TOKENS_CAPABILITY: &str = "native.scan_tokens";
pub const DOT_F32_CAPABILITY: &str = "native.dot_f32";
pub const CHUNK_HASH_CAPABILITY: &str = "native.chunk_hash64";

/// Register every shipped kernel capability. Duplicate names are a
/// programming error, surfaced rather than shadowed (the registry's
/// fail-closed contract).
pub fn register_kernel_capabilities(registry: &Arc<CapabilityRegistry>) -> Result<(), CoreError> {
    pollster::block_on(async {
        registry.register(scan_tokens_capability()).await?;
        registry.register(dot_f32_capability()).await?;
        registry.register(chunk_hash_capability()).await?;
        Ok(())
    })
}

/// `native.scan_tokens` — token-start offsets for a byte payload.
///
/// Input: `{"bytes": [u8, ...]}` or `{"ring": "<mapping name>"}` (the
/// measured copy-out path). Output: `{"count": n, "offsets": [u32, ...]}`.
fn scan_tokens_capability() -> RegisteredCapability {
    let metadata = CapabilityMetadata::new(
        SCAN_TOKENS_CAPABILITY,
        "0.1.0",
        "Whitespace token scan over bytes (native kernel)",
    )
    .requiring(Scope::new(SCAN_TOKENS_CAPABILITY));

    RegisteredCapability::new(metadata, |input: Value| async move {
        let bytes = payload_bytes(&input)?;
        // A token starts at most every other byte; data.len() is the
        // safe upper bound the kernel caps at.
        let mut offsets = vec![0u32; bytes.len()];
        let count = scan_tokens(&bytes, &mut offsets);
        offsets.truncate(count);
        Ok(json!({ "count": count, "offsets": offsets }))
    })
}

/// `native.dot_f32` — dot product of two f32 vectors.
///
/// Input (the adopted, zero-copy transport): `{"ring": "<mapping name>"}`
/// whose next record carries the two vectors packed back to back as
/// little-endian f32 (equal halves). Input (inline convenience):
/// `{"a": [f32, ...], "b": [f32, ...]}`. Output: `{"dot": f32}`. NaN/Inf
/// inputs are outside the bitwise contract (see `search.rs`); serde_json
/// serializes a non-finite result as `null`.
fn dot_f32_capability() -> RegisteredCapability {
    let metadata = CapabilityMetadata::new(
        DOT_F32_CAPABILITY,
        "0.1.0",
        "f32 dot product, zero-copy from a shm ring (native kernel)",
    )
    .requiring(Scope::new(DOT_F32_CAPABILITY));

    RegisteredCapability::new(metadata, |input: Value| async move {
        // Adopted path (per measurement): payload stays in the mapping —
        // the kernel reads borrowed bytes, nothing is copied out.
        if let Some(name) = input["ring"].as_str() {
            let dot = dot_from_ring(name)?;
            return Ok(json!({ "dot": dot, "transport": "shm-ring" }));
        }

        let a = inline_floats(&input, "a")?;
        let b = inline_floats(&input, "b")?;
        if a.len() != b.len() {
            return Err(format!(
                "dot_f32 vectors differ in length: {} vs {}",
                a.len(),
                b.len()
            ));
        }
        Ok(json!({ "dot": dot_f32(&a, &b), "transport": "inline" }))
    })
}

/// `native.chunk_hash64` — chunked 64-bit hash of a byte payload.
///
/// Input: `{"bytes": [u8, ...]}` or `{"ring": "<mapping name>"}`. Output:
/// `{"hash": u64}`. Production dispatch is the scalar path by measurement
/// (D2, BENCHMARKS.md) — the capability wraps the shipped dispatch, not
/// the unshipped AVX2 reference.
fn chunk_hash_capability() -> RegisteredCapability {
    let metadata = CapabilityMetadata::new(
        CHUNK_HASH_CAPABILITY,
        "0.1.0",
        "Chunked 64-bit hash of bytes (native kernel, scalar dispatch)",
    )
    .requiring(Scope::new(CHUNK_HASH_CAPABILITY));

    RegisteredCapability::new(metadata, |input: Value| async move {
        let bytes = payload_bytes(&input)?;
        Ok(json!({ "hash": chunk_hash64(&bytes) }))
    })
}

// --- payload plumbing ----------------------------------------------------

/// Payload bytes for the plain-FFI kernels: inline `bytes` array, or the
/// next record off a ring by mapping name. The ring path here is the
/// measured copy-out (`RingConsumer::read`): for these workloads the copy
/// is not the bottleneck, so the simpler owned-buffer call wins.
fn payload_bytes(input: &Value) -> Result<Vec<u8>, String> {
    if let Some(name) = input["ring"].as_str() {
        let record = ring_record(name)?;
        return Ok(record.1);
    }
    if let Some(bytes) = input["bytes"].as_array() {
        let parsed: Option<Vec<u8>> = bytes.iter().map(|v| v.as_u64().map(|n| n as u8)).collect();
        return parsed.ok_or_else(|| "bytes array holds non-integer values".to_string());
    }
    Err("missing payload: expected 'bytes' array or 'ring' name".to_string())
}

/// The next record off a ring: `(schema_id, payload)`.
fn ring_record(name: &str) -> Result<(u32, Vec<u8>), String> {
    let ring = RingCore::open(name).map_err(|e| e.to_string())?;
    let consumer = ring.create_consumer();
    let record = consumer
        .read()
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("ring '{name}' holds no record"))?;
    Ok((record.schema_id, record.payload))
}

/// The dot product of the packed f32 halves in the next record of a ring,
/// read zero-copy: the kernel consumes borrowed mapping bytes and the
/// frame is committed after the computation.
fn dot_from_ring(name: &str) -> Result<f32, String> {
    let ring = RingCore::open(name).map_err(|e| e.to_string())?;
    let consumer = ring.create_consumer();
    let frame = consumer
        .read_in_place()
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("ring '{name}' holds no record"))?;

    let payload = frame.payload();
    // Two equal halves of little-endian f32.
    if payload.len() % 8 != 0 || payload.is_empty() {
        return Err(format!(
            "ring payload of {} bytes is not two equal f32 halves",
            payload.len()
        ));
    }
    let floats = host_f32s(payload)?;
    let (a, b) = floats.split_at(floats.len() / 2);

    let dot = dot_f32(a, b);
    frame.commit();
    Ok(dot)
}

/// The payload as an `f32` view — zero-copy on little-endian hosts (every
/// stage-1 target). The frame's payload offset is 4-aligned by the ring
/// layout (page base + 128-byte header + 8-byte-aligned frames), so the
/// cast always succeeds on a live frame; a big-endian host is refused
/// rather than silently paying the copy the adoption measured away.
fn host_f32s(payload: &[u8]) -> Result<&[f32], String> {
    #[cfg(target_endian = "little")]
    {
        bytemuck::try_cast_slice(payload).map_err(|e| format!("payload not f32-castable: {e}"))
    }
    #[cfg(not(target_endian = "little"))]
    {
        let _ = payload;
        Err("shm ring f32 transport requires a little-endian host".to_string())
    }
}

/// Inline f32 array from `input[key]`.
fn inline_floats(input: &Value, key: &str) -> Result<Vec<f32>, String> {
    let values = input[key]
        .as_array()
        .ok_or_else(|| format!("missing '{key}' float array"))?;
    values
        .iter()
        .map(|v| {
            v.as_f64()
                .map(|f| f as f32)
                .ok_or_else(|| format!("'{key}' holds a non-numeric value"))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use soryn_core::{CoreError, Principal};
    use soryn_ipc::shm::{next_generation, schema_id, RingOptions, RingPolicy};

    fn registry_with_kernels() -> Arc<CapabilityRegistry> {
        let registry = Arc::new(CapabilityRegistry::new());
        register_kernel_capabilities(&registry).expect("kernel capabilities register");
        registry
    }

    fn grant(registry: &CapabilityRegistry, scope: &str) -> Principal {
        let principal = Principal::new("test.user");
        soryn_core::grant_scope(registry, principal.clone(), Scope::new(scope));
        principal
    }

    /// Without the scope the typed denial fires and the kernel never
    /// runs: the input is deliberately malformed, so a run would surface
    /// `CapabilityFailed`, not the permission denial.
    #[tokio::test]
    async fn kernel_denied_without_scope_never_runs() {
        let registry = registry_with_kernels();
        let nobody = Principal::new("test.unprivileged");

        for name in [
            SCAN_TOKENS_CAPABILITY,
            DOT_F32_CAPABILITY,
            CHUNK_HASH_CAPABILITY,
        ] {
            let err = registry
                .invoke(name, &nobody, json!({ "deliberately": "malformed" }))
                .await
                .unwrap_err();
            assert_eq!(
                err,
                CoreError::PermissionDenied {
                    capability: name.to_string(),
                    scope: Scope::new(name),
                },
                "{name} must be denied before its handler runs"
            );
        }
    }

    #[tokio::test]
    async fn scan_tokens_capability_round_trip() {
        let registry = registry_with_kernels();
        let user = grant(&registry, SCAN_TOKENS_CAPABILITY);

        let out = registry
            .invoke(
                SCAN_TOKENS_CAPABILITY,
                &user,
                json!({ "bytes": b"hello world".to_vec() }),
            )
            .await
            .unwrap();
        assert_eq!(out["count"], json!(2));
        assert_eq!(out["offsets"], json!([0, 6]));
    }

    #[tokio::test]
    async fn chunk_hash_capability_matches_the_kernel() {
        let registry = registry_with_kernels();
        let user = grant(&registry, CHUNK_HASH_CAPABILITY);

        let bytes = b"chunk-hash capability payload".to_vec();
        let out = registry
            .invoke(
                CHUNK_HASH_CAPABILITY,
                &user,
                json!({ "bytes": bytes.clone() }),
            )
            .await
            .unwrap();
        assert_eq!(out["hash"], json!(chunk_hash64(&bytes)));
    }

    #[tokio::test]
    async fn dot_f32_consumes_a_shm_ring_zero_copy() {
        let registry = registry_with_kernels();
        let user = grant(&registry, DOT_F32_CAPABILITY);

        // Pack two equal f32 vectors back to back and ship them through a
        // real shm ring — the capability must find them in the mapping.
        let n = 1024usize;
        let a: Vec<f32> = (0..n).map(|i| i as f32 * 0.25).collect();
        let b: Vec<f32> = (0..n).map(|i| 1.5 - i as f32 * 0.5).collect();
        let mut payload = Vec::with_capacity(n * 8);
        for v in a.iter().chain(b.iter()) {
            payload.extend_from_slice(&v.to_le_bytes());
        }

        let name = format!("soryn::test::dot-cap:{}", std::process::id());
        let ring = RingCore::create(
            &name,
            &RingOptions {
                capacity: 16 * 1024,
                slot_size: 16 * 1024,
                policy: RingPolicy::RejectNewest,
                generation: next_generation(),
            },
        )
        .expect("create ring");
        ring.create_producer()
            .push(schema_id::SEARCH, &payload)
            .unwrap();

        let out = registry
            .invoke(DOT_F32_CAPABILITY, &user, json!({ "ring": name }))
            .await
            .unwrap();
        assert_eq!(out["transport"], json!("shm-ring"));
        assert_eq!(out["dot"], json!(dot_f32(&a, &b)));

        // Committed after the kernel ran: the ring drains.
        let consumer = ring.create_consumer();
        assert!(consumer.read().expect("drained").is_none());
    }

    #[tokio::test]
    async fn dot_f32_inline_round_trip() {
        let registry = registry_with_kernels();
        let user = grant(&registry, DOT_F32_CAPABILITY);

        let out = registry
            .invoke(
                DOT_F32_CAPABILITY,
                &user,
                json!({ "a": [1.0, 2.0, 3.0], "b": [4.0, 5.0, 6.0] }),
            )
            .await
            .unwrap();
        assert_eq!(out["dot"], json!(32.0));
    }

    #[tokio::test]
    async fn scan_tokens_consumes_a_ring_payload_via_the_copy_path() {
        let registry = registry_with_kernels();
        let user = grant(&registry, SCAN_TOKENS_CAPABILITY);

        let name = format!("soryn::test::scan-cap:{}", std::process::id());
        let ring = RingCore::create(
            &name,
            &RingOptions {
                capacity: 256,
                slot_size: 256,
                policy: RingPolicy::RejectNewest,
                generation: next_generation(),
            },
        )
        .expect("create ring");
        ring.create_producer()
            .push(schema_id::ENVELOPE, b"ring fed scan")
            .unwrap();

        let out = registry
            .invoke(SCAN_TOKENS_CAPABILITY, &user, json!({ "ring": name }))
            .await
            .unwrap();
        assert_eq!(out["count"], json!(3));
        assert_eq!(out["offsets"], json!([0, 5, 9]));
    }

    #[tokio::test]
    async fn duplicate_kernel_registration_is_an_error() {
        let registry = registry_with_kernels();
        assert!(register_kernel_capabilities(&registry).is_err());
    }
}
