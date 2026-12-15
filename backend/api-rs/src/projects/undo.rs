use super::{refresh_geometric_nets_for_project, ChangeSetApplyResponse};
use crate::auth::State;
use crate::{AppState, ErrorResponse};
use axum::extract::Path;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::Json;
use core_rs::{ChangeSet, Project};
use std::sync::Arc;

/// Every project edit records the exact before/after server states. ChangeSet
/// metadata remains useful for audit and labels, but replaying inverse edits is
/// not a sound undo mechanism: normalization and derived connectivity can make
/// a once-valid inverse fail against the later project. Snapshot restoration is
/// deterministic for every operation the Rust server accepted.
#[derive(Clone, Default)]
pub(crate) struct ProjectHistory {
    undo: Vec<HistoryEntry>,
    redo: Vec<HistoryEntry>,
}

const HISTORY_DEPTH: usize = 50;

#[derive(Clone)]
struct HistoryEntry {
    /// Project state immediately before this edit.
    before: Arc<Project>,
    /// Project state after the accepted edit and server-side normalization.
    after: Arc<Project>,
    changeset: Arc<ChangeSet>,
    /// Coalescing key (e.g. a layout/board gesture token). A later write of
    /// the same gesture replaces the earlier entry (keeping its `before`), so
    /// one drag = one undo step instead of one per 600ms write-back.
    merge_key: Option<String>,
}

impl ProjectHistory {
    pub(crate) fn record(&mut self, before: Project, after: Project, changeset: ChangeSet) {
        self.record_with_merge_key(before, after, changeset, None);
    }

    pub(crate) fn record_with_merge_key(
        &mut self,
        before: Project,
        after: Project,
        changeset: ChangeSet,
        merge_key: Option<String>,
    ) {
        crate::project_activity::remember_history(&before.id, self);
        if let Some(key) = &merge_key {
            if let Some(top) = self.undo.last_mut() {
                if top.merge_key.as_deref() == Some(key.as_str()) {
                    top.changeset = Arc::new(changeset);
                    top.after = Arc::new(after);
                    self.redo.clear();
                    return;
                }
            }
        }
        self.undo.push(HistoryEntry {
            before: Arc::new(before),
            after: Arc::new(after),
            changeset: Arc::new(changeset),
            merge_key,
        });
        if self.undo.len() > HISTORY_DEPTH {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    pub(crate) fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }
}

#[derive(Default, serde::Deserialize)]
pub(crate) struct EditGuard {
    expected_revision: Option<String>,
    #[serde(default)]
    pub(crate) preview_pour: bool,
}
impl EditGuard {
    pub(crate) fn stale(&self, project: &Project) -> Option<axum::response::Response> {
        self.expected_revision
            .as_ref()
            .filter(|r| **r != crate::project_revision(project).to_string())
            .map(|_| conflict())
    }
}

fn conflict() -> axum::response::Response {
    (
        StatusCode::CONFLICT,
        Json(ErrorResponse {
            error: "Project or history changed. Read and preview again.".into(),
        }),
    )
        .into_response()
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Direction {
    Undo,
    Redo,
}

#[derive(serde::Deserialize)]
pub(crate) struct HistoryRequest {
    direction: Direction,
    expected_revision: String,
    expected_changeset_id: String,
}

pub(crate) async fn edit_history(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    let projects = state.projects.read().await;
    let Some(project) = projects.get(&id) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let histories = state.project_history.read().await;
    let h = histories.get(&id);
    let revision = crate::project_revision(project);
    let describe = |entry: &HistoryEntry, current: &Project| {
        serde_json::json!({
            "changeset_id":entry.changeset.id,"author":entry.changeset.author,
            "rationale":entry.changeset.rationale,"available":crate::project_revision(current)==revision
        })
    };
    Json(serde_json::json!({
        "revision":revision.to_string(),
        "undo":h.and_then(|h|h.undo.last()).map(|e|describe(e,&e.after)),
        "redo":h.and_then(|h|h.redo.last()).map(|e|describe(e,&e.before))
    }))
    .into_response()
}

pub(crate) async fn guarded_history(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(req): Json<HistoryRequest>,
) -> impl IntoResponse {
    change_history(
        id,
        state,
        matches!(req.direction, Direction::Undo),
        Some(req),
    )
    .await
}
pub(crate) async fn undo_project(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    change_history(id, state, true, None).await
}
pub(crate) async fn redo_project(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    change_history(id, state, false, None).await
}
async fn change_history(
    id: String,
    state: AppState,
    undo: bool,
    guard: Option<HistoryRequest>,
) -> axum::response::Response {
    let mut projects = state.projects.write().await;
    let Some(project) = projects.get_mut(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("project not found: {id}"),
            }),
        )
            .into_response();
    };
    let mut histories = state.project_history.write().await;
    let history = histories.get_mut(&id);
    if let Some(req) = &guard {
        let Some(top) =
            history
                .as_deref()
                .and_then(|h| if undo { h.undo.last() } else { h.redo.last() })
        else {
            return conflict();
        };
        let revision = crate::project_revision(project);
        let saved = if undo { &top.after } else { &top.before };
        if req.expected_changeset_id != top.changeset.id
            || req.expected_revision != revision.to_string()
            || crate::project_revision(saved) != revision
        {
            return conflict();
        }
    }
    let mut applied_changeset_id = String::new();
    let mut revision = None;
    if let Some(history) = history {
        crate::project_activity::remember_history(&id, history);
        let (from, to) = if undo {
            (&mut history.undo, &mut history.redo)
        } else {
            (&mut history.redo, &mut history.undo)
        };
        if let Some(entry) = from.pop() {
            applied_changeset_id = entry.changeset.id.clone();
            *project = if undo {
                (*entry.before).clone()
            } else {
                (*entry.after).clone()
            };
            refresh_geometric_nets_for_project(&state, project);
            to.push(entry);
            revision = Some(state.persist_project(project));
        }
    }
    if guard.is_some() {
        return Json(serde_json::json!({"revision":revision.unwrap().to_string(),"applied_changeset_id":applied_changeset_id})).into_response();
    }
    let body = Json(ChangeSetApplyResponse {
        project: project.clone(),
        applied_changeset_id,
    });
    match revision {
        Some(r) => (crate::revision_header(r), body).into_response(),
        None => body.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn changeset(id: &str) -> ChangeSet {
        ChangeSet {
            id: id.to_string(),
            author: "test".to_string(),
            operations: Vec::new(),
            rationale: None,
            created_at: String::new(),
        }
    }

    #[test]
    fn coalesced_history_keeps_first_before_and_latest_after_snapshot() {
        let mut before = Project::new("history-test");
        before.name = "before drag".to_string();
        let mut intermediate = before.clone();
        intermediate.name = "middle of drag".to_string();
        let mut after = intermediate.clone();
        after.name = "after drag".to_string();

        let mut history = ProjectHistory::default();
        history.record_with_merge_key(
            before.clone(),
            intermediate.clone(),
            changeset("drag-1"),
            Some("drag-token".to_string()),
        );
        history.record_with_merge_key(
            intermediate,
            after,
            changeset("drag-2"),
            Some("drag-token".to_string()),
        );

        assert_eq!(history.undo.len(), 1);
        let entry = history.undo.last().unwrap();
        assert_eq!(entry.before.name, "before drag");
        assert_eq!(entry.after.name, "after drag");
        assert_eq!(entry.changeset.id, "drag-2");
    }
}
