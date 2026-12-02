//! Backend contracts: no SORYN feature may depend on one runtime.
//!
//! Every AI capability goes through a [`Backend`] trait so runtimes swap
//! without touching callers (blueprint: `ModelBackend` trait throughout).
//! A backend that cannot run — model file absent, runtime not compiled in,
//! hardware missing — reports `unavailable` instead of failing the caller;
//! the hybrid search path keeps working on the lexical scorer alone.

use std::path::Path;

/// Where a backend stands, as the shell status line reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackendStatus {
    /// Loaded and ready to serve.
    Ready,
    /// Loaded but operating below full capacity (e.g. degraded hardware path).
    Degraded(String),
    /// Cannot serve — reason is always reported, never swallowed.
    Unavailable(String),
}

impl BackendStatus {
    pub fn is_ready(&self) -> bool {
        matches!(self, BackendStatus::Ready)
    }

    pub fn is_unavailable(&self) -> bool {
        matches!(self, BackendStatus::Unavailable(_))
    }
}

/// Every backend identifies itself this way, for the status line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackendInfo {
    pub name: &'static str,
    /// Which runtime family actually serves this backend ("ort", "candle", …).
    pub runtime: &'static str,
    /// Model file or identifier the backend was configured with.
    pub model: String,
}

/// A vector-embedding encoder over local model files.
pub trait EmbeddingBackend: Send + Sync {
    fn info(&self) -> BackendInfo;
    fn status(&self) -> BackendStatus;

    /// Embed one text into the model's vector space; normalized vectors
    /// when the model prescribes it. Unavailable backends return a typed
    /// error — callers fall back, they never retry blindly.
    fn embed(&self, text: &str) -> Result<Vec<f32>, super::AiError>;

    /// The vector width this backend produces, for index allocation.
    fn dimensions(&self) -> Result<usize, super::AiError>;
}

/// One chat completion delta from a streaming generation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatDelta {
    pub token: String,
}

/// A local chat-generation backend (Candle at stage 0).
pub trait ChatBackend: Send + Sync {
    fn info(&self) -> BackendInfo;
    fn status(&self) -> BackendStatus;

    /// Generate a completion for `prompt`, invoking `on_delta` per token.
    /// Streaming keeps the shell responsive; nothing here touches a network.
    fn generate(
        &self,
        prompt: &str,
        on_delta: &mut dyn FnMut(ChatDelta),
    ) -> Result<String, super::AiError>;
}

/// Shared helper: does a model path exist on disk?
pub(crate) fn model_exists(path: &Path) -> bool {
    path.is_file()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn status_predicates() {
        assert!(BackendStatus::Ready.is_ready());
        assert!(!BackendStatus::Degraded("slow ep".into()).is_ready());
        assert!(BackendStatus::Unavailable("no model".into()).is_unavailable());
        assert!(!BackendStatus::Ready.is_unavailable());
    }

    #[test]
    fn model_exists_rejects_directories_and_missing() {
        assert!(!model_exists(&PathBuf::from(
            "/definitely/not/a/model/file"
        )));
        assert!(!model_exists(&PathBuf::from("/")));
    }
}
