//! SORYN automation — trusted user automation host.
//!
//! Stage 0 stub: the mlua/LuaJIT host, watch rules, and hot-reload land in
//! follow-up stage-0 PRs. Scripts are cooperative code: every capability
//! goes through the registered host API, never the bare environment.

/// A granted automation capability. Grants are explicit and per-script;
/// the host API exposes nothing a script has not been granted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Capability {
    Files,
    Events,
    Timers,
    Ui,
    Ai,
}

/// Whether an automation may run a capability in this stage-0 stub host.
pub fn capability_granted(cap: Capability) -> Result<bool, AutomationError> {
    match cap {
        Capability::Ai => Err(AutomationError::CapabilityNotGranted),
        _ => Ok(true),
    }
}

/// Automation-layer error type; grows with the mlua host.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum AutomationError {
    #[error("capability not granted for this automation")]
    CapabilityNotGranted,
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
    fn timers_granted_ai_denied() {
        assert_eq!(capability_granted(Capability::Timers), Ok(true));
        assert!(capability_granted(Capability::Ai).is_err());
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
