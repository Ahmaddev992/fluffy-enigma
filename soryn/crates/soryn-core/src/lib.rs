//! SORYN core — orchestrator spine.
//!
//! Stage 0 stub: the capability registry, planner, and permission model
//! land in follow-up stage-0 PRs. This crate is the hub of the four-beat
//! loop (intent → plan → execute → learn).

use serde::Serialize;

/// Identity card for a SORYN component, as the shell status line reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ComponentInfo {
    pub name: &'static str,
    pub version: &'static str,
}

/// This orchestrator's identity card.
pub fn info() -> ComponentInfo {
    ComponentInfo {
        name: "soryn-core",
        version: env!("CARGO_PKG_VERSION"),
    }
}

/// Crate version, reported by the shell status line.
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Core-layer error type; grows with the planner and permission model.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum CoreError {
    #[error("intent could not be parsed")]
    UnknownIntent,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_is_set() {
        assert!(!version().is_empty());
        assert_eq!(info().name, "soryn-core");
    }

    #[tokio::test]
    async fn async_smoke() {
        // The orchestrator runs on tokio; prove the runtime links cleanly.
        tokio::time::timeout(std::time::Duration::from_secs(1), async {
            tokio::time::sleep(std::time::Duration::from_millis(1)).await
        })
        .await
        .expect("runtime responsive");
    }
}
