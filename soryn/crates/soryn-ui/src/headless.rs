//! Headless session runner: the full SORYN loop with no window.
//!
//! This is what the smoke-run exercises — backend bridge, view-models, and
//! the scene frame loop — under software rendering or with no GPU at all.

use std::sync::Arc;

use crate::backend::{
    core_bridge::{self, CoreBackend},
    ShellBackend,
};
use crate::scene::model::{AuroraScene, MotionPolicy};
use crate::scene::renderer::SceneLoop;
use crate::view::plan_strip::PlanStrip;

/// What one headless session did; printed by the binary.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionSummary {
    pub catalog: Vec<String>,
    pub search_hits: usize,
    pub chat_citations: usize,
    pub strip: PlanStrip,
    pub scene_frames: usize,
    pub scene_frames_rendered: bool,
}

/// Drive one scripted session: catalog → search → chat → intent, with the
/// scene loop ticking alongside. Returns the summary or a typed failure.
pub async fn run_session(particles: usize, scene_frames: usize) -> Result<SessionSummary, String> {
    // A small seeded corpus, so the scripted loop exercises the real
    // soryn-ai search rather than an empty index.
    let search_service = Arc::new(soryn_ai::SearchService::new());
    search_service.add_document(
        "~/scans/invoice-0012.pdf",
        "Invoice 0012 from Acme Corp, total due 1500, due March 3",
    );
    search_service.add_document(
        "~/scans/invoice-0013.pdf",
        "Invoice 0013 from Globex, total due 900, due April 11",
    );
    let registry = core_bridge::stage1_registry(search_service);
    let backend = CoreBackend::new(
        Arc::clone(&registry),
        Arc::new(soryn_core::FallbackPlanner),
        soryn_core::Principal::new("soryn.shell"),
    );
    backend.grant_shell_scope();

    // The scene loop blocks on `Instant` pacing — keep it off the async
    // runtime's threads.
    let scene_handle = tokio::task::spawn_blocking(move || {
        let renderer = crate::scene::SceneRenderer::try_new(320, 180);
        let mut scene_loop = SceneLoop::new(
            AuroraScene::new(particles, 42, MotionPolicy::Animated),
            renderer,
        );
        let rendered = scene_loop.renderer().is_some();
        scene_loop
            .run(scene_frames)
            .map_err(|error| error.to_string())?;
        Ok::<bool, String>(rendered)
    });

    let catalog = backend
        .catalog()
        .await
        .map_err(|error| error.to_string())?
        .iter()
        .map(|card| card.name.clone())
        .collect();

    let search = backend
        .search("invoice".to_string())
        .await
        .map_err(|error| error.to_string())?;

    let chat = backend
        .chat("summarize my scans".to_string())
        .await
        .map_err(|error| error.to_string())?;

    let report = backend
        .submit_intent(
            "run search.query on the scans folder".to_string(),
            backend.principal().clone(),
        )
        .await
        .map_err(|error| error.to_string())?;
    let strip = PlanStrip::from_report(&report);

    let scene_frames_rendered = scene_handle
        .await
        .map_err(|error| format!("scene loop panicked: {error}"))?
        .map_err(|error| format!("scene loop failed: {error}"))?;

    Ok(SessionSummary {
        catalog,
        search_hits: search.hits.len(),
        chat_citations: chat.citations.len(),
        strip,
        scene_frames,
        scene_frames_rendered,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn headless_session_completes_end_to_end() {
        let summary = run_session(16, 3).await.unwrap();
        // Stage-1 registry: search from soryn-ai, kernels from
        // soryn-native, chat still the flagged shell stub. The registry
        // lists capabilities sorted by name.
        assert_eq!(
            summary.catalog,
            vec![
                "chat.respond",
                soryn_native::CHUNK_HASH_CAPABILITY,
                soryn_native::DOT_F32_CAPABILITY,
                soryn_native::SCAN_TOKENS_CAPABILITY,
                "search.query",
            ]
        );
        // Both seeded invoices contain "invoice"; BM25 is lexical —
        // no stemming — so the query uses the singular form.
        assert_eq!(summary.search_hits, 2);
        assert_eq!(summary.chat_citations, 1);
        assert_eq!(summary.strip.steps.len(), 1);
        assert_eq!(
            summary.strip.status,
            crate::view::plan_strip::StripStatus::Completed
        );
        // Frames always ticked; rendering depends on adapter availability.
        assert_eq!(summary.scene_frames, 3);
    }
}
