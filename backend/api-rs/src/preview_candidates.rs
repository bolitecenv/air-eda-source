//! Board previews remembered as candidates, so the change that is applied is
//! the change that was reviewed.
//!
//! Every successful board-changeset preview is stored under a candidate id
//! derived from the project revision it was computed against and its exact
//! operations. Applying by that id sends the stored operations — the caller
//! never rebuilds them — and refuses when the project has changed since the
//! preview, or when the preview was not `safe_to_apply`, except for explicit
//! trace/via removal. Like the editor
//! selection this is session state: in memory only, never persisted.
use crate::auth::State;
use crate::projects::{apply_changeset_to_project, ChangeSetApplyResponse};
use crate::{project_revision, AppState};
use axum::{
    extract::Path,
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use core_rs::{ChangeSet, Project};
use serde_json::json;
use std::collections::{HashMap, VecDeque};

/// Enough for a long review loop across a few projects; the oldest goes first.
const MAX_CANDIDATES: usize = 256;

#[derive(Debug, Clone)]
pub(crate) struct PreviewCandidate {
    project_id: String,
    base_revision: u64,
    changeset: ChangeSet,
    safe_to_apply: bool,
    geometry_fingerprint: Option<String>,
}

#[derive(Debug, Default)]
pub(crate) struct PreviewCandidateStore {
    entries: HashMap<String, PreviewCandidate>,
    order: VecDeque<String>,
}

impl PreviewCandidateStore {
    fn insert(&mut self, id: String, candidate: PreviewCandidate) {
        if self.entries.insert(id.clone(), candidate).is_none() {
            self.order.push_back(id);
        }
        while self.order.len() > MAX_CANDIDATES {
            if let Some(oldest) = self.order.pop_front() {
                self.entries.remove(&oldest);
            }
        }
    }

    fn take(&mut self, id: &str) -> Option<PreviewCandidate> {
        self.order.retain(|entry| entry != id);
        self.entries.remove(id)
    }
}

/// Identity of a preview: the project, the revision it saw, and its operations.
/// The changeset id, author and rationale are labels, not content, so the same
/// operations previewed twice on the same revision are the same candidate.
fn candidate_id(project_id: &str, base_revision: u64, changeset: &ChangeSet) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    project_id.hash(&mut hasher);
    base_revision.hash(&mut hasher);
    serde_json::to_string(&changeset.operations)
        .unwrap_or_default()
        .hash(&mut hasher);
    format!("bcand-{:016x}", hasher.finish())
}

/// Remember a preview just computed against `project`, returning its id and
/// base revision for the preview response.
pub(crate) fn register(
    state: &AppState,
    project: &Project,
    changeset: &ChangeSet,
    safe_to_apply: bool,
) -> (String, u64) {
    register_with_geometry(state, project, changeset, safe_to_apply, None)
}

pub(crate) fn register_with_geometry(
    state: &AppState,
    project: &Project,
    changeset: &ChangeSet,
    safe_to_apply: bool,
    geometry_fingerprint: Option<String>,
) -> (String, u64) {
    let base_revision = project_revision(project);
    let id = candidate_id(&project.id, base_revision, changeset);
    if let Ok(mut store) = state.preview_candidates.lock() {
        store.insert(
            id.clone(),
            PreviewCandidate {
                project_id: project.id.clone(),
                base_revision,
                changeset: changeset.clone(),
                safe_to_apply,
                geometry_fingerprint,
            },
        );
    }
    (id, base_revision)
}

/// Include newly selected footprint models, not only the old placed shapes.
pub(crate) fn geometry_fingerprint(
    project: &Project,
    changeset: &ChangeSet,
    library: &HashMap<String, crate::ComponentFootprint>,
) -> Result<String, String> {
    use std::hash::{Hash, Hasher};
    let mut names: std::collections::BTreeSet<_> = project
        .board
        .parts
        .iter()
        .map(|p| p.footprint_ref.clone())
        .collect();
    for op in &changeset.operations {
        if let core_rs::ChangeSetOperation::PlacePart { part } = op {
            names.insert(part.footprint_ref.clone());
        }
    }
    let mut models = std::collections::BTreeMap::new();
    for name in names {
        let model = library
            .get(&name)
            .and_then(|f| f.footprint_model.as_ref())
            .ok_or_else(|| format!("unresolved footprint: {name}"))?;
        models.insert(
            name,
            serde_json::to_value(model).map_err(|e| e.to_string())?,
        );
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    serde_json::to_string(&models)
        .map_err(|e| e.to_string())?
        .hash(&mut h);
    Ok(format!("footprints-{:016x}", h.finish()))
}

pub(crate) fn matches_operations(
    state: &AppState,
    project: &Project,
    id: &str,
    changeset: &ChangeSet,
) -> bool {
    state
        .preview_candidates
        .lock()
        .ok()
        .and_then(|s| s.entries.get(id).cloned())
        .is_some_and(|c| {
            c.project_id == project.id
                && c.base_revision == project_revision(project)
                && c.safe_to_apply
                && c.geometry_fingerprint.is_some()
                && serde_json::to_value(&c.changeset.operations).ok()
                    == serde_json::to_value(&changeset.operations).ok()
        })
}

fn refusal(status: StatusCode, body: serde_json::Value) -> Response {
    (status, Json(body)).into_response()
}

/// POST /api/v1/projects/:id/board/candidates/:candidate_id/apply
pub(crate) async fn apply_preview_candidate(
    Path((id, candidate_id)): Path<(String, String)>,
    State(state): State<AppState>,
) -> Response {
    let candidate = state
        .preview_candidates
        .lock()
        .ok()
        .and_then(|store| store.entries.get(&candidate_id).cloned());
    let Some(candidate) = candidate.filter(|candidate| candidate.project_id == id) else {
        return refusal(
            StatusCode::NOT_FOUND,
            json!({
                "error": format!("unknown or expired preview candidate {candidate_id} for project {id}; preview the changeset again"),
            }),
        );
    };
    // Removing copper deliberately makes nets incomplete. Keep that impact in
    // the preview, but do not prevent the user from undoing routing work.
    let removal_only = !candidate.changeset.operations.is_empty()
        && candidate.changeset.operations.iter().all(|op| {
            matches!(
                op,
                core_rs::ChangeSetOperation::RemoveTrace { .. }
                    | core_rs::ChangeSetOperation::RemoveVia { .. }
            )
        });
    if !candidate.safe_to_apply && !removal_only {
        return refusal(
            StatusCode::CONFLICT,
            json!({
                "error": format!("preview candidate {candidate_id} was not safe_to_apply; revise the changeset and preview it again"),
                "candidate_id": candidate_id,
            }),
        );
    }

    let mut projects = state.projects.write().await;
    let Some(project) = projects.get_mut(&id) else {
        return refusal(
            StatusCode::NOT_FOUND,
            json!({ "error": format!("project not found: {id}") }),
        );
    };
    let current = project_revision(project);
    if current != candidate.base_revision {
        return refusal(
            StatusCode::CONFLICT,
            json!({
                "error": format!("project changed since preview candidate {candidate_id} was computed; preview it again against the current board"),
                "candidate_id": candidate_id,
                "base_revision": candidate.base_revision.to_string(),
                "current_revision": current.to_string(),
            }),
        );
    }
    if let Some(expected) = &candidate.geometry_fingerprint {
        let library = state.project_footprints(project).await;
        match geometry_fingerprint(project, &candidate.changeset, &library) {
            Ok(actual) if &actual == expected => {}
            _ => {
                return refusal(
                    StatusCode::CONFLICT,
                    json!({"error":"footprint geometry changed since preview; preview again", "candidate_id":candidate_id}),
                )
            }
        }
    }
    match apply_changeset_to_project(&state, &id, project, &candidate.changeset).await {
        Ok(revision) => {
            // Single use: the board it was computed for no longer exists.
            if let Ok(mut store) = state.preview_candidates.lock() {
                store.take(&candidate_id);
            }
            (
                StatusCode::OK,
                crate::revision_header(revision),
                Json(json!({
                    "candidate_id": candidate_id,
                    "revision": revision.to_string(),
                    "result": ChangeSetApplyResponse {
                        project: project.clone(),
                        applied_changeset_id: candidate.changeset.id.clone(),
                    },
                })),
            )
                .into_response()
        }
        Err(error) => refusal(
            StatusCode::UNPROCESSABLE_ENTITY,
            json!({ "error": error, "candidate_id": candidate_id }),
        ),
    }
}

