//! SORYN AI — local inference backends.
//!
//! Stage 0 stub: the `ModelBackend` trait, ort embeddings, and Candle chat
//! land in follow-up stage-0 PRs. No SORYN feature may depend on one
//! runtime — every capability goes through an interchangeable backend.

/// Health of an inference backend, as the shell status line reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackendHealth {
    Ready,
    Degraded,
    Unavailable,
}

/// Stage-0 stub reporting; the real backend chain measures, never assumes.
pub fn backend_health(name: &str) -> BackendHealth {
    match name {
        "cpu" => BackendHealth::Ready,
        _ => BackendHealth::Unavailable,
    }
}

/// AI-layer error type; grows with the ModelBackend trait.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum AiError {
    #[error("backend `{0}` is not available on this machine")]
    BackendUnavailable(String),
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
    fn cpu_backend_is_ready_others_unavailable() {
        assert_eq!(backend_health("cpu"), BackendHealth::Ready);
        assert_eq!(backend_health("cuda"), BackendHealth::Unavailable);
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
