//! In-process [`ShellBackend`] over soryn-core: the stage-0 transport.
//!
//! Search and chat are capability invocations (`search.query`,
//! `chat.respond`) — soryn-ai registers the real implementations; the UI
//! never links AI internals. Intents run the full executor loop so the
//! plan/execute/result strip shows exactly what core did, permissions
//! included.

use std::sync::Arc;

use serde_json::{json, Value};
use soryn_core::{CoreError, Intent, Planner, Principal};

use super::{
    parse_chat_response, parse_search_response, BackendError, BackendFuture, ChatResponse,
    SearchResponse, ShellBackend,
};

/// The scope a capability must require for the shell principal to invoke
/// it, and the one the shell's own session is granted at startup.
pub const SHELL_SCOPE: &str = "shell.ui";

/// Registry capability names the shell drives.
pub const SEARCH_CAPABILITY: &str = "search.query";
pub const CHAT_CAPABILITY: &str = "chat.respond";

/// In-process backend: everything through soryn-core's published API.
pub struct CoreBackend {
    registry: Arc<soryn_core::CapabilityRegistry>,
    executor: Arc<soryn_core::Executor>,
    principal: Principal,
}

impl CoreBackend {
    /// Build on top of an existing registry; the planner is swappable so
    /// the local LLM planner slots in without shell changes.
    pub fn new(
        registry: Arc<soryn_core::CapabilityRegistry>,
        planner: Arc<dyn Planner>,
        principal: Principal,
    ) -> Self {
        let executor = Arc::new(soryn_core::Executor::new(Arc::clone(&registry), planner));
        Self {
            registry,
            executor,
            principal,
        }
    }

    /// The principal this shell acts as.
    pub fn principal(&self) -> &Principal {
        &self.principal
    }

    /// Grant the shell session its scope — the user-approval shortcut for
    /// the shell's own built-ins; plugins and automations get theirs
    /// through the approval flow instead.
    pub fn grant_shell_scope(&self) {
        soryn_core::grant_scope(
            &self.registry,
            self.principal.clone(),
            soryn_core::Scope::new(SHELL_SCOPE),
        );
    }

    fn map_core_error(error: CoreError) -> BackendError {
        match error {
            CoreError::UnknownIntent => BackendError::UnknownIntent,
            CoreError::PermissionDenied { scope, .. } => BackendError::PermissionDenied {
                missing_scope: scope.to_string(),
            },
            CoreError::CapabilityFailed {
                capability,
                message,
            } => BackendError::CapabilityFailed {
                capability,
                message,
            },
            CoreError::UnknownCapability { name } => BackendError::CapabilityMissing { name },
            other => BackendError::Unavailable {
                reason: other.to_string(),
            },
        }
    }

    fn invoke_capability(&self, name: &'static str, input: Value) -> BackendFuture<Value> {
        let registry = Arc::clone(&self.registry);
        let principal = self.principal.clone();
        Box::pin(async move {
            registry
                .invoke(name, &principal, input)
                .await
                .map_err(Self::map_core_error)
        })
    }
}

impl ShellBackend for CoreBackend {
    fn search(&self, query: String) -> BackendFuture<SearchResponse> {
        let invocation = self.invoke_capability(SEARCH_CAPABILITY, json!({ "query": query }));
        Box::pin(async move {
            let payload = invocation.await?;
            let echoed_query = payload["query"].as_str().unwrap_or_default().to_string();
            parse_search_response(&echoed_query, payload)
        })
    }

    fn chat(&self, message: String) -> BackendFuture<ChatResponse> {
        let invocation = self.invoke_capability(CHAT_CAPABILITY, json!({ "message": message }));
        Box::pin(async move {
            let payload = invocation.await?;
            parse_chat_response(payload)
        })
    }

    fn submit_intent(
        &self,
        text: String,
        principal: Principal,
    ) -> BackendFuture<soryn_core::ExecutionReport> {
        // Everything the future touches is owned: clone the executor
        // handle, own the intent and principal inside the block.
        let executor = Arc::clone(&self.executor);
        Box::pin(async move {
            let intent = Intent::new(text);
            executor
                .execute(&intent, &principal)
                .await
                .map_err(Self::map_core_error)
        })
    }

    fn catalog(&self) -> BackendFuture<Vec<soryn_core::CapabilityMetadata>> {
        let registry = Arc::clone(&self.registry);
        Box::pin(async move { Ok(registry.list().await) })
    }
}

/// Stage-0 registry: the shell's own stub capabilities, standing in until
/// soryn-ai registers real search/chat implementations. Stub outputs are
/// structured exactly like the real contract, so the shell and the parsers
/// are exercised end to end.
pub fn stage0_registry() -> Arc<soryn_core::CapabilityRegistry> {
    let registry = Arc::new(soryn_core::CapabilityRegistry::new());
    let shell = soryn_core::Scope::new(SHELL_SCOPE);

    let search = soryn_core::RegisteredCapability::new(
        soryn_core::CapabilityMetadata::new(
            SEARCH_CAPABILITY,
            "0.1.0",
            "Hybrid search over the local index (stage-0 stub)",
        )
        .requiring(shell.clone()),
        |input: Value| async move {
            let query = input["query"].as_str().unwrap_or_default().to_string();
            Ok(json!({
                "query": query,
                "hits": [
                    {
                        "path": "~/scans/invoice-0012.pdf",
                        "score": 0.94,
                        "snippet": "stage-0 stub hit — local index not wired yet"
                    },
                    {
                        "path": "~/notes/quarterly-summary.md",
                        "score": 0.61,
                        "snippet": "stage-0 stub hit — local index not wired yet"
                    }
                ]
            }))
        },
    );

    let chat = soryn_core::RegisteredCapability::new(
        soryn_core::CapabilityMetadata::new(
            CHAT_CAPABILITY,
            "0.1.0",
            "Local chat with cited answers (stage-0 stub)",
        )
        .requiring(shell),
        |input: Value| async move {
            let message = input["message"].as_str().unwrap_or_default().to_string();
            Ok(json!({
                "reply": format!(
                    "Stage-0 stub answer to: {message}. The local model backends land with soryn-ai."
                ),
                "citations": ["~/scans/invoice-0012.pdf"]
            }))
        },
    );

    if let Err(error) = register_stage0_stubs(registry.clone(), search, chat) {
        panic!("stage-0 registry stubs must register: {error}");
    }
    registry
}

/// Register both stubs; duplicate names are a programming error, surfaced
/// rather than shadowed (fail-closed, matching the registry's contract).
fn register_stage0_stubs(
    registry: Arc<soryn_core::CapabilityRegistry>,
    search: soryn_core::RegisteredCapability,
    chat: soryn_core::RegisteredCapability,
) -> Result<(), CoreError> {
    pollster::block_on(async move {
        registry.register(search).await?;
        registry.register(chat).await?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use soryn_core::{CapabilityRegistry, FallbackPlanner, RegisteredCapability, Scope};

    fn backend() -> CoreBackend {
        let registry = stage0_registry();
        let backend = CoreBackend::new(
            Arc::clone(&registry),
            Arc::new(FallbackPlanner),
            Principal::new("test.shell"),
        );
        backend.grant_shell_scope();
        backend
    }

    #[test]
    fn search_returns_stub_hits() {
        let backend = backend();
        let response = pollster::block_on(backend.search("invoices".to_string())).unwrap();
        assert_eq!(response.query, "invoices");
        assert_eq!(response.hits.len(), 2);
    }

    #[test]
    fn chat_returns_cited_reply() {
        let backend = backend();
        let response = pollster::block_on(backend.chat("summarize scans".to_string())).unwrap();
        assert!(!response.reply.is_empty());
        assert!(!response.citations.is_empty());
    }

    #[test]
    fn search_denied_without_scope() {
        let registry = stage0_registry();
        let backend = CoreBackend::new(
            Arc::clone(&registry),
            Arc::new(FallbackPlanner),
            Principal::new("test.unprivileged"),
        );
        // No grant: the permission gate refuses, typed, and the
        // capability never runs.
        let error = pollster::block_on(backend.search("q".to_string())).unwrap_err();
        assert_eq!(
            error,
            BackendError::PermissionDenied {
                missing_scope: SHELL_SCOPE.to_string()
            }
        );
    }

    #[test]
    fn intent_plans_and_executes_stub_capability() {
        let backend = backend();
        let report = pollster::block_on(
            backend.submit_intent("run search.query".to_string(), backend.principal().clone()),
        )
        .unwrap();
        assert_eq!(report.status, soryn_core::RunStatus::Completed);
        assert_eq!(report.trace.len(), 1);
        assert_eq!(report.trace[0].capability, SEARCH_CAPABILITY);
    }

    #[test]
    fn unknown_intent_is_typed() {
        let backend = backend();
        let error = pollster::block_on(backend.submit_intent(
            "no capability mentioned".to_string(),
            backend.principal().clone(),
        ))
        .unwrap_err();
        assert_eq!(error, BackendError::UnknownIntent);
    }

    #[test]
    fn missing_capability_is_typed() {
        // Registry with no stubs at all: the bridge reports the gap
        // instead of crashing.
        let registry = Arc::new(CapabilityRegistry::new());
        let backend = CoreBackend::new(
            Arc::clone(&registry),
            Arc::new(FallbackPlanner),
            Principal::new("test.shell"),
        );
        let error = pollster::block_on(backend.search("q".to_string())).unwrap_err();
        assert!(matches!(error, BackendError::CapabilityMissing { .. }));
    }

    #[test]
    fn custom_capability_registers_and_runs() {
        let registry = stage0_registry();
        let metadata = soryn_core::CapabilityMetadata::new("test.pulse", "0.1.0", "echo test");
        pollster::block_on(registry.register(RegisteredCapability::new(
            metadata,
            |input: Value| async move { Ok(input) },
        )))
        .unwrap();
        let output = pollster::block_on(registry.invoke(
            "test.pulse",
            &Principal::new("anyone"),
            json!({"ok": true}),
        ))
        .unwrap();
        assert_eq!(output, json!({"ok": true}));
        // Scope independence: a capability with no requirements is open.
        assert!(Scope::new("shell.ui") != Scope::new("other"));
    }
}
