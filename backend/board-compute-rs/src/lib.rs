//! Browser ABI and snapshot compatibility for the shared board engine.
pub const ENGINE_BUILD: &str = env!("BOARD_COMPUTE_BUILD");

use board_engine_rs::{auto_router, compute_jobs};

use serde::{Deserialize, Serialize};
#[derive(Serialize, Deserialize)]
pub struct Snapshot {
    pub engine_build: String,
    pub project: core_rs::Project,
    pub library: serde_json::Value,
}
pub fn compute(
    snapshot: &Snapshot,
    request: serde_json::Value,
) -> Result<serde_json::Value, String> {
    if snapshot.engine_build != ENGINE_BUILD {
        return Err("computation engine mismatch".into());
    }
    let library = serde_json::from_value(snapshot.library.clone()).map_err(|e| e.to_string())?;
    let request = serde_json::from_value(request).map_err(|e| e.to_string())?;
    let shared = std::sync::Arc::new(std::sync::Mutex::new(std::collections::HashMap::from([(
        snapshot.project.id.clone(),
        auto_router::AutorouteProgress::idle(),
    )])));
    let reporter = auto_router::ProgressReporter::new(Some(shared), snapshot.project.id.clone());
    compute_jobs::compute_job(&snapshot.project, &library, &request, &reporter)
        .map(|r| serde_json::to_value(r).unwrap())
}
#[cfg(target_arch = "wasm32")]
mod wasm;
