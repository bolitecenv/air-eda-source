//! Shared application state, durable writes, and revision notifications.
use crate::{
    board, preview_candidates, project_activity, project_archive, selection, ComponentFootprint,
    LibraryPaths, ProjectDb,
};
use core_rs::Project;
use std::collections::{BTreeMap, HashMap};
use std::sync::{atomic::AtomicBool, Arc};
use tokio::sync::{broadcast, RwLock};

#[derive(Clone)]
pub(crate) struct AppState {
    pub(crate) auth: Option<Arc<crate::auth::Config>>,
    pub(crate) workspace: crate::workspace::Workspace,
    /// Request-scoped MCP capabilities. None for browser/local requests.
    pub(crate) mcp_scopes: Option<String>,
    pub(crate) projects: Arc<RwLock<HashMap<String, Project>>>,
    /// Footprint geometry lookup: keyed by footprint_ref string.
    /// Loaded from the footprint catalog at startup.
    pub(crate) footprints: Arc<RwLock<HashMap<String, ComponentFootprint>>>,
    /// Footprint geometry exactly as the footprint library stores it, keyed by
    /// "Library:Name". Answers `/footprints/geometry` and the footprint search
    /// without touching a KiCad install.
    pub(crate) footprint_geometry: Arc<RwLock<BTreeMap<String, serde_json::Value>>>,
    /// Held while a part is written, so two writers cannot each rebuild the
    /// index from its own read and drop the other's part.
    pub(crate) library_write: Arc<tokio::sync::Mutex<()>>,
    pub(crate) kicad_root_path: Arc<RwLock<String>>,
    pub(crate) analysis_dir: std::path::PathBuf,
    pub(crate) analysis_policy: crate::analysis::policy::Policy,
    pub(crate) model_assets: Option<Arc<crate::model_assets::ModelAssets>>,
    /// When true (desktop local mode without a bundled pack), resolve official
    /// STEP models from a local KiCad installation in addition to the local cache.
    pub(crate) enable_local_kicad_3d: bool,
    /// Shared 3D models and datasheet heights contributed for footprints.
    pub(crate) footprint_models: Arc<crate::footprint_models::FootprintModelStore>,
    pub(crate) paths: LibraryPaths,
    /// Durable SQLite store for projects (in-memory `projects` is the cache).
    pub(crate) project_db: Arc<ProjectDb>,
    /// Canonical JSON for the most recently opened PCB, guarded by its content digests.
    pub(crate) pcb_encoding:
        Arc<std::sync::Mutex<Option<crate::projects::board_snapshot::Encoding>>>,
    /// Per-project undo/redo history (server-side). Kept in memory for the
    /// current editing session; see `projects::ProjectHistory`.
    pub(crate) project_history: Arc<RwLock<HashMap<String, crate::projects::ProjectHistory>>>,
    /// Last announced revision hash per project, so a write that leaves the
    /// content unchanged does not wake every connected editor. A plain std lock:
    /// it is only ever held for a map lookup, never across an await.
    pub(crate) project_revisions: Arc<std::sync::Mutex<HashMap<String, u64>>>,
    /// Announces `(project_id, revision)` pairs whose content revision changed.
    /// SSE subscribers (GET /api/v1/projects/:id/events) wait on it and get
    /// pushed live updates instead of polling.
    pub(crate) revision_broadcast: broadcast::Sender<(String, u64, Option<Arc<str>>)>,
    /// Live auto-route progress per project (threads, step, elapsed) so the web
    /// editor can show running status while the router works in the background.
    pub(crate) autoroute_progress:
        Arc<std::sync::Mutex<HashMap<String, crate::auto_router::AutorouteProgress>>>,
    /// Cancel flag of each project's latest auto-route. The cancel endpoint
    /// raises only that project's flag; the search polls it and stops.
    pub(crate) autoroute_cancel: Arc<std::sync::Mutex<HashMap<String, Arc<AtomicBool>>>>,
    /// Search admission and what the process is computing; see `server_load`.
    pub(crate) server_load: Arc<crate::server_load::ServerLoad>,
    /// Circuit simulations waiting for, or computed in, a user's open editor.
    pub(crate) simulation_runs: Arc<std::sync::Mutex<crate::simulation_runs::SimulationRuns>>,
    /// Announces `(project_id, account_id, run_id)` to that user's editors.
    pub(crate) simulation_requests: broadcast::Sender<(String, String, String)>,
    /// What each project's editor has selected, for `get_selection`. Presence,
    /// not design data: in memory only and outside the revision; see `selection`.
    pub(crate) editor_selections:
        Arc<std::sync::Mutex<HashMap<String, selection::EditorSelection>>>,
    /// Board previews an agent may apply by id; see `preview_candidates`.
    pub(crate) compute_contexts:
        Arc<std::sync::Mutex<HashMap<String, crate::browser_compute::ComputeContext>>>,
    pub(crate) preview_candidates: Arc<std::sync::Mutex<preview_candidates::PreviewCandidateStore>>,
    /// Most recent interactive route per project; revision and geometry guarded.
    pub(crate) interactive_route_cache:
        Arc<std::sync::Mutex<HashMap<String, board::InteractiveRouteCacheEntry>>>,
}

impl AppState {
    pub(crate) fn new(
        paths: LibraryPaths,
        kicad_root_path: String,
        project_db: Arc<ProjectDb>,
    ) -> Self {
        Self {
            auth: None,
            workspace: Default::default(),
            mcp_scopes: None,
            projects: Arc::new(RwLock::new(HashMap::new())),
            footprints: Arc::new(RwLock::new(HashMap::new())),
            footprint_geometry: Arc::new(RwLock::new(BTreeMap::new())),
            library_write: Arc::new(tokio::sync::Mutex::new(())),
            kicad_root_path: Arc::new(RwLock::new(kicad_root_path)),
            model_assets: None,
            enable_local_kicad_3d: false,
            footprint_models: Arc::new(crate::footprint_models::FootprintModelStore::load(
                paths.root.join("footprint-models"),
            )),
            analysis_dir: paths.root.join("analysis"),
            analysis_policy: Default::default(),
            paths,
            project_db,
            pcb_encoding: Default::default(),
            project_history: Arc::new(RwLock::new(HashMap::new())),
            project_revisions: Arc::new(std::sync::Mutex::new(HashMap::new())),
            revision_broadcast: broadcast::channel(64).0,
            autoroute_progress: Arc::new(std::sync::Mutex::new(HashMap::new())),
            autoroute_cancel: Arc::new(std::sync::Mutex::new(HashMap::new())),
            server_load: Default::default(),
            simulation_runs: Default::default(),
            simulation_requests: broadcast::channel(64).0,
            editor_selections: Arc::new(std::sync::Mutex::new(HashMap::new())),
            compute_contexts: Default::default(),
            preview_candidates: Arc::new(std::sync::Mutex::new(Default::default())),
            interactive_route_cache: Arc::new(std::sync::Mutex::new(HashMap::new())),
        }
    }

    /// Persist a project to the durable store, logging on failure, and announce
    /// its new revision to any connected editor. Returns that revision, so a
    /// handler can hand it back to the caller with `REVISION_HEADER`.
    pub(crate) fn persist_project(&self, project: &mut Project) -> u64 {
        if self.store_project(project) {
            self.announce_revision(project)
        } else {
            project_revision(project)
        }
    }

    pub(crate) fn store_project(&self, project: &mut Project) -> bool {
        project_archive::pin_library(project, &self.paths.root);
        self.finish_store(project, None)
    }

    pub(crate) fn finish_store(
        &self,
        project: &mut Project,
        encoded: Option<&crate::projects::board_snapshot::EncodedBoard>,
    ) -> bool {
        if let Err(error) = self.project_db.upsert_encoded(project, encoded) {
            tracing::warn!("failed to persist project {}: {}", project.id, error);
            if let Ok(Some(saved)) = self.project_db.get(&project.id) {
                *project = saved;
            }
            project_activity::persistence_failed(self.clone(), &project.id, error);
            return false;
        }
        crate::project_folder::sync_project_to_linked_folder(self, project);
        true
    }

    /// Announce a project's content revision on the broadcast channel, and
    /// return it so a handler can hand it back to the caller that caused it.
    ///
    /// Every mutation funnels through here, so the SSE stream is driven by the
    /// writes themselves rather than by a poller re-hashing every loaded project
    /// several times a second. A write that leaves the content identical
    /// (re-saving the same layout) announces nothing.
    pub(crate) fn announce_revision(&self, project: &Project) -> u64 {
        self.announce_board_revision(project, None)
    }

    pub(crate) fn announce_board_revision(
        &self,
        project: &Project,
        partial: Option<Arc<str>>,
    ) -> u64 {
        let revision = project_revision(project);
        let changed = match self.project_revisions.lock() {
            Ok(mut revisions) => revisions.insert(project.id.clone(), revision) != Some(revision),
            Err(_) => {
                tracing::warn!("revision map poisoned; announcing {} anyway", project.id);
                true
            }
        };
        if changed {
            // No subscribers (nobody is watching) is fine — the next change just
            // broadcasts again.
            let _ = self
                .revision_broadcast
                .send((project.id.clone(), revision, partial));
        }
        revision
    }
}

/// Carries the project revision a mutation produced back to the caller that
/// made it. The editor records it, so when the same revision arrives on its SSE
/// stream a moment later it recognises its own edit and skips refetching a
/// project it already holds.
pub(crate) const REVISION_HEADER: &str = "x-project-revision";

/// The `REVISION_HEADER` pair for a mutation response.
pub(crate) fn revision_header(revision: u64) -> [(&'static str, String); 1] {
    [(REVISION_HEADER, revision.to_string())]
}

/// A content hash that changes whenever the project's schematic or board does.
/// Computed on every write (see `AppState::announce_revision`) and by the
/// `/revision` endpoint, and used as the change signal for the web editor.
pub(crate) fn project_revision(project: &Project) -> u64 {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};

    let mut hasher = DefaultHasher::new();
    if let Ok(s) = serde_json::to_string(project) {
        s.hash(&mut hasher);
    }
    hasher.finish()
}
