//! Whole-board edits and reconciliation from schematic parts.
#[path = "board_edits.rs"]
mod board_edits;
use crate::auth::State;
use crate::board_sync::{board_sync_operations, reconcile_unchanged_territories};
use crate::{AppState, ErrorResponse};
use axum::{
    extract::{Path, Query},
    http::StatusCode,
    response::IntoResponse,
    Json,
};
use core_rs::*;
use serde::{Deserialize, Serialize};

/// Synchronize a project's PCB board from the web editor. The browser sends its
/// editable board mirror, but this endpoint turns the delta into a ChangeSet so
/// it follows the same validation and undo path as an incremental MCP edit.
pub(crate) async fn set_project_board(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Query(query): Query<BoardSyncQuery>,
    method: axum::http::Method,
    headers: axum::http::HeaderMap,
    Json(payload): Json<serde_json::Value>,
) -> impl IntoResponse {
    let mut projects = state.projects.write().await;
    let Some(project) = projects.get_mut(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("project not found: {}", id),
            }),
        )
            .into_response();
    };

    // Absence means this client does not edit text. In particular, legacy
    // board saves must never erase retained imported artwork.
    let guarded = method == axum::http::Method::PATCH;
    let incoming = if guarded {
        serde_json::from_value::<board_edits::BoardEdits>(payload)
            .map_err(|e| (StatusCode::UNPROCESSABLE_ENTITY, e.to_string()))
            .and_then(|edits| edits.apply(&project.board))
    } else {
        let edits_text = payload.get("texts").is_some();
        let edits_territories = payload.get("territories").is_some();
        serde_json::from_value::<Board>(payload)
            .map(|mut board| {
                if !edits_text {
                    board.texts = project.board.texts.clone();
                }
                if !edits_territories {
                    board.territories = project.board.territories.clone();
                }
                board.outline = project.board.outline.clone();
                board
            })
            .map_err(|e| (StatusCode::UNPROCESSABLE_ENTITY, e.to_string()))
    };
    let mut board = match incoming {
        Ok(board) => board,
        Err((status, error)) => return (status, Json(ErrorResponse { error })).into_response(),
    };
    let before = project.clone();
    let mut schematic = project.schematic.clone();
    schematic.synchronize_top_module_from_legacy_view();
    reconcile_unchanged_territories(&schematic, &project.board, &mut board);
    if let Err(error) = validate_pcb_territories(&schematic, &board) {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(ErrorResponse {
                error: error.to_string(),
            }),
        )
            .into_response();
    }

    // Every editable board property goes through the ChangeSet engine, so an
    // edit made in the browser is applied by the same code — and held to the
    // same rules — as one made over MCP.
    let operations = board_sync_operations(&project.board, &board);
    let changeset = if !operations.is_empty() {
        let changeset = ChangeSet {
            id: format!("board-sync-{}", operations.len()),
            author: "pcb-editor".to_string(),
            rationale: Some("sync board layout from the editor".to_string()),
            created_at: String::new(),
            operations,
        };
        if let Err(error) = apply_changeset(project, &changeset) {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(ErrorResponse {
                    error: error.to_string(),
                }),
            )
                .into_response();
        }
        Some(changeset)
    } else {
        None
    };

    // `footprints` is an obsolete compatibility field. It has no editor-owned
    // geometry and is deliberately preserved instead of accepting a blind
    // replacement from the board mirror.
    if !state.store_project(project) {
        return (
            StatusCode::CONFLICT,
            Json(ErrorResponse {
                error: "PCB save failed".into(),
            }),
        )
            .into_response();
    }
    if let Some(changeset) = changeset {
        state
            .project_history
            .write()
            .await
            .entry(id.clone())
            .or_default()
            .record_with_merge_key(before, project.clone(), changeset, query.history_token);
    }
    let snapshot = super::board_snapshot::Snapshot::new(project);
    let fields = snapshot.fields_since(project, &headers);
    // Keep the shared broadcast queue bounded. Larger geometry changes use
    // the normal revision event and a conditional project read.
    let notice = fields.as_ref().and_then(|fields| {
        let message =
            serde_json::to_string(&serde_json::json!({"tag": snapshot.tag(), "fields": fields}))
                .ok()?;
        (message.len() <= 65536).then(|| std::sync::Arc::from(message))
    });
    let revision = state.announce_board_revision(project, notice);
    let mut response = match fields {
        Some(fields) => snapshot.partial(fields),
        None => snapshot.full(project),
    };
    response
        .headers_mut()
        .insert(crate::app_state::REVISION_HEADER, revision.into());
    response
}

/// Bring the board's parts in line with the schematic. The reconciliation —
/// which components become parts, which placement survives, what copper is left
/// dangling — is a design decision, so it lives here rather than in whichever
/// client asked: the editor's button and an MCP agent get the same result.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct BoardSyncFromSchematicRequest {
    /// "replace" (default): the board ends up with exactly the schematic's
    /// parts, and copper left dangling by a removed part goes with it.
    /// "merge": parts the schematic no longer implies stay put.
    #[serde(default)]
    pub(crate) strategy: Option<String>,
    /// Write the result to the project (default true). `false` returns the
    /// reconciled board without touching the project, which is how the editor
    /// shows parts that are on the sheet but not yet on the board.
    #[serde(default)]
    pub(crate) apply: Option<bool>,
}

#[derive(Debug, Serialize)]
pub(crate) struct BoardSyncFromSchematicResponse {
    /// Parts the board did not have.
    pub(crate) added: usize,
    /// Parts already placed, whose placement was kept.
    pub(crate) kept: usize,
    /// Placed parts the schematic no longer implies (0 when merging).
    pub(crate) removed: usize,
    /// Copper dropped because the part it reached is gone.
    pub(crate) traces_pruned: usize,
    pub(crate) applied: bool,
    pub(crate) board: Board,
}

pub(crate) async fn sync_board_from_schematic(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Query(query): Query<BoardSyncQuery>,
    Json(request): Json<BoardSyncFromSchematicRequest>,
) -> impl IntoResponse {
    let strategy = match request.strategy.as_deref() {
        None | Some("replace") => crate::board::PartSyncStrategy::Replace,
        Some("merge") => crate::board::PartSyncStrategy::Merge,
        Some(other) => {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(ErrorResponse {
                    error: format!("unknown sync strategy: {}", other),
                }),
            )
                .into_response();
        }
    };
    let apply = request.apply.unwrap_or(true);

    let mut projects = state.projects.write().await;
    let Some(project) = projects.get_mut(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("project not found: {}", id),
            }),
        )
            .into_response();
    };
    let library = state.project_footprints(project).await;

    let candidates = crate::board::schematic_part_candidates(project, &library);
    let outcome = crate::board::reconcile_board_parts(&project.board.parts, &candidates, strategy);
    let pads = crate::common::footprint::resolve_board_pads(project, &library);
    let traces =
        crate::board::traces_without_removed_parts(&project.board, &pads, &outcome.removed);
    let traces_pruned = project.board.traces.len() - traces.len();

    let mut board = project.board.clone();
    board.parts = outcome.parts;
    board.traces = traces;

    if !apply {
        return (
            StatusCode::OK,
            Json(BoardSyncFromSchematicResponse {
                added: outcome.added,
                kept: outcome.kept,
                removed: outcome.removed.len(),
                traces_pruned,
                applied: false,
                board,
            }),
        )
            .into_response();
    }

    // Same road as an editor board write: the ChangeSet engine applies it, so
    // the rules, the undo history and the revision announcement are identical.
    let before = project.clone();
    let operations = board_sync_operations(&project.board, &board);
    if !operations.is_empty() {
        let changeset = ChangeSet {
            id: format!("schematic-part-sync-{}", operations.len()),
            author: "pcb-editor".to_string(),
            rationale: Some("sync board parts from the schematic".to_string()),
            created_at: String::new(),
            operations,
        };
        if let Err(error) = apply_changeset(project, &changeset) {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(ErrorResponse {
                    error: error.to_string(),
                }),
            )
                .into_response();
        }
        let mut histories = state.project_history.write().await;
        histories
            .entry(id.clone())
            .or_default()
            .record_with_merge_key(
                before,
                project.clone(),
                changeset,
                query.history_token.clone(),
            );
    }
    state.persist_project(project);

    (
        StatusCode::OK,
        Json(BoardSyncFromSchematicResponse {
            added: outcome.added,
            kept: outcome.kept,
            removed: outcome.removed.len(),
            traces_pruned,
            applied: true,
            board: project.board.clone(),
        }),
    )
        .into_response()
}

#[derive(Debug, Deserialize)]
pub(crate) struct BoardSyncQuery {
    /// Coalescing token for server-side undo (same semantics as the layout
    /// patch's `history_token`): consecutive board writes of one gesture become
    /// a single undo step.
    #[serde(default)]
    pub(crate) history_token: Option<String>,
}
