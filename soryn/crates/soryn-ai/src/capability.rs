//! The real `search.query` capability, registered by its owning crate.
//!
//! This replaces the stage-0 UI stub (`core_bridge.rs`): the shell invokes
//! the capability, soryn-ai answers from its local hybrid search — the
//! BM25 lexical side, which is always present. The vector side joins the
//! merge only when an embedding model is configured; a missing model
//! degrades the answer, it never fails the query ("degradation is the
//! design", `lib.rs`).
//!
//! The registry owns permission gating: the registrar takes the scope the
//! invoking principal must hold (the shell passes its own `shell.ui`), and
//! `registry.invoke` denies typed before this code ever runs.

use std::sync::{Arc, RwLock};

use serde_json::{json, Value};
use soryn_core::{CapabilityMetadata, CapabilityRegistry, CoreError, RegisteredCapability, Scope};

use crate::bm25::Bm25Index;
pub use crate::hybrid::ScoredHit;

/// Registry name the shell drives.
pub const SEARCH_CAPABILITY: &str = "search.query";

/// The search state behind the capability: the lexical index the corpus
/// is added to, shared by `Arc` across the registry handler.
pub struct SearchService {
    index: RwLock<Bm25Index>,
    default_limit: usize,
}

impl Default for SearchService {
    fn default() -> Self {
        Self::new()
    }
}

impl SearchService {
    pub fn new() -> Self {
        Self {
            index: RwLock::new(Bm25Index::new()),
            default_limit: 10,
        }
    }

    /// Index one document. `doc_id` is what hits show as their path (or
    /// location id) — the shell opens it.
    pub fn add_document(&self, doc_id: impl Into<String>, text: &str) {
        self.index
            .write()
            .expect("search index mutex poisoned")
            .add_document(doc_id, text);
    }

    /// Query the corpus: up to `limit` hits, best first. An empty index
    /// or a query with no indexed terms answers with no hits, no error.
    pub fn query(&self, query: &str, limit: usize) -> Vec<ScoredHit> {
        self.index
            .read()
            .expect("search index mutex poisoned")
            .search(query, limit)
    }
}

/// Register the real `search.query`, requiring `scope` of its invokers.
///
/// Output shape is the contract the shell parses
/// (`parse_search_response`): `{"query": q, "hits": [{"path", "score",
/// "snippet"}]}` — the stub stood in for exactly this.
pub fn register_search_capability(
    registry: &Arc<CapabilityRegistry>,
    service: Arc<SearchService>,
    scope: Scope,
) -> Result<(), CoreError> {
    let metadata = CapabilityMetadata::new(
        SEARCH_CAPABILITY,
        "0.2.0",
        "Hybrid search over the local index (soryn-ai: BM25 lexical side; vector side degrades without a model)",
    )
    .requiring(scope);

    let capability = RegisteredCapability::new(metadata, move |input: Value| {
        let service = Arc::clone(&service);
        async move {
            let query = input["query"].as_str().unwrap_or_default().to_string();
            let limit = input["limit"]
                .as_u64()
                .map(|n| n as usize)
                .unwrap_or(service.default_limit);

            let hits: Vec<Value> = service
                .query(&query, limit)
                .into_iter()
                .map(|hit| {
                    json!({
                        "path": hit.doc_id,
                        "score": hit.score,
                        // Snippets come from extraction at index time;
                        // the lexical ranker has none to show yet.
                        "snippet": ""
                    })
                })
                .collect();

            Ok(json!({ "query": query, "hits": hits }))
        }
    });

    pollster::block_on(registry.register(capability))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use soryn_core::{CoreError, Principal};

    const TEST_SCOPE: &str = "shell.ui";

    fn service_with_corpus() -> Arc<SearchService> {
        let service = Arc::new(SearchService::new());
        service.add_document(
            "~/scans/invoice-2024-002.pdf",
            "Invoice 2024-002 from Globex, total due 900",
        );
        service.add_document(
            "~/scans/invoice-2024-001.pdf",
            "Invoice 2024-001 from Acme Corp, total due 1500",
        );
        service.add_document("~/notes/lisbon.md", "Vacation photos from Lisbon and Porto");
        service
    }

    fn registry_with_search() -> Arc<CapabilityRegistry> {
        let registry = Arc::new(CapabilityRegistry::new());
        register_search_capability(&registry, service_with_corpus(), Scope::new(TEST_SCOPE))
            .expect("search capability registers");
        registry
    }

    #[tokio::test]
    async fn search_resolves_through_the_real_index() {
        let registry = registry_with_search();
        let user = Principal::new("test.shell");
        soryn_core::grant_scope(&registry, user.clone(), Scope::new(TEST_SCOPE));

        let out = registry
            .invoke(
                SEARCH_CAPABILITY,
                &user,
                json!({ "query": "2024-002 globex" }),
            )
            .await
            .unwrap();
        assert_eq!(out["query"], json!("2024-002 globex"));
        let hits = out["hits"].as_array().expect("hits array");
        assert_eq!(hits[0]["path"], json!("~/scans/invoice-2024-002.pdf"));
        // The shape the shell parses: path, score, snippet on every hit.
        for hit in hits {
            assert!(hit["path"].is_string());
            assert!(hit["score"].is_number());
            assert!(hit["snippet"].is_string());
        }
    }

    #[tokio::test]
    async fn search_denied_without_scope() {
        let registry = registry_with_search();
        let nobody = Principal::new("test.unprivileged");

        let err = registry
            .invoke(SEARCH_CAPABILITY, &nobody, json!({ "query": "anything" }))
            .await
            .unwrap_err();
        assert_eq!(
            err,
            CoreError::PermissionDenied {
                capability: SEARCH_CAPABILITY.to_string(),
                scope: Scope::new(TEST_SCOPE),
            }
        );
    }

    #[tokio::test]
    async fn empty_index_answers_with_no_hits() {
        let registry = Arc::new(CapabilityRegistry::new());
        register_search_capability(
            &registry,
            Arc::new(SearchService::new()),
            Scope::new(TEST_SCOPE),
        )
        .unwrap();
        let user = Principal::new("test.shell");
        soryn_core::grant_scope(&registry, user.clone(), Scope::new(TEST_SCOPE));

        let out = registry
            .invoke(SEARCH_CAPABILITY, &user, json!({ "query": "anything" }))
            .await
            .unwrap();
        assert_eq!(out["hits"], json!([]));
    }

    #[tokio::test]
    async fn limit_is_honored() {
        let registry = registry_with_search();
        let user = Principal::new("test.shell");
        soryn_core::grant_scope(&registry, user.clone(), Scope::new(TEST_SCOPE));

        let out = registry
            .invoke(
                SEARCH_CAPABILITY,
                &user,
                json!({ "query": "invoice", "limit": 1 }),
            )
            .await
            .unwrap();
        assert_eq!(out["hits"].as_array().unwrap().len(), 1);
    }
}
