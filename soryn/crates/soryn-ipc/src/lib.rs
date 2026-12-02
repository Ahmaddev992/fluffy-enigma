//! SORYN IPC — the interop layer itself.
//!
//! Stage 0 stub: C ABI v1 headers, tonic control-plane services, and the
//! shared-memory ring library land in follow-up stage-0 PRs. One job per
//! channel: C ABI in-process, gRPC control plane, shm behind the handshake.

/// ABI version stamp carried at the head of every public struct.
pub const ABI_VERSION: u32 = 1;

/// Error codes crossing the C ABI boundary; no panic ever crosses it.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum IpcError {
    #[error("abi version mismatch: expected {expected}, got {actual}")]
    VersionMismatch { expected: u32, actual: u32 },
}

/// Returns true when a peer advertising `actual` can talk to this build.
pub fn abi_compatible(actual: u32) -> Result<bool, IpcError> {
    if actual > ABI_VERSION {
        return Err(IpcError::VersionMismatch {
            expected: ABI_VERSION,
            actual,
        });
    }
    Ok(true)
}

/// Crate version, reported by the shell status line.
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_is_set() {
        assert!(!version().is_empty());
    }

    #[test]
    fn abi_accepts_same_version_and_rejects_newer() {
        assert_eq!(abi_compatible(ABI_VERSION), Ok(true));
        assert!(abi_compatible(ABI_VERSION + 1).is_err());
    }

    #[tokio::test]
    async fn async_smoke() {
        tokio::time::timeout(std::time::Duration::from_secs(1), async {
            tokio::time::sleep(std::time::Duration::from_millis(1)).await
        })
        .await
        .expect("runtime responsive");
    }
}
