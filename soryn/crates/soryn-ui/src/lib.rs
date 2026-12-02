//! SORYN UI — iced shell + cinematic wgpu scene renderer.
//!
//! Stage 0 stub: the two-renderer split (shell widgets on iced, scene layer
//! on wgpu) lands in follow-up stage-0 PRs. Scene rendering never blocks
//! input handling; one monotonic clock drives all animation.

/// Render-layer identity for the two-renderer split.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Layer {
    Shell,
    Scene,
}

/// Which layer owns a frame stage; the scene never blocks shell input.
pub fn layer_owner(stage: &str) -> Result<Layer, UiError> {
    match stage {
        "input" | "layout" | "text" => Ok(Layer::Shell),
        "ambient" | "transition" | "particles" => Ok(Layer::Scene),
        _ => Err(UiError::UnknownFrameStage),
    }
}

/// UI-layer error type; grows with the two-renderer split.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum UiError {
    #[error("unknown frame stage")]
    UnknownFrameStage,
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
    fn input_is_shell_ambient_is_scene() {
        assert_eq!(layer_owner("input"), Ok(Layer::Shell));
        assert_eq!(layer_owner("ambient"), Ok(Layer::Scene));
        assert!(layer_owner("nonsense").is_err());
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
