// HTTP compatibility surface; algorithms live in board-engine-rs.
use crate::projects::preview_board_changeset_for_project;
pub(crate) use board_engine_rs::move_assist::*;
use core_rs::*;
use serde_json::{json, Value};

use crate::AppState;

use crate::auth::State;
use axum::{
    extract::Path,
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};

pub(crate) async fn preview_part_move(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<MovePreviewRequest>,
) -> Response {
    let Some(before) = state.projects.read().await.get(&id).cloned() else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"error":format!("project not found: {id}")})),
        )
            .into_response();
    };
    let library = state.project_footprints(&before).await;
    let register = |project: &Project, set: &ChangeSet| -> Result<Value, String> {
        let mut preview =
            preview_board_changeset_for_project(project, &library, &state.paths.root, set)?;
        let fingerprint = crate::preview_candidates::geometry_fingerprint(project, set, &library)?;
        let (candidate_id, base_revision) = crate::preview_candidates::register_with_geometry(
            &state,
            project,
            set,
            preview.safe_to_apply,
            Some(fingerprint),
        );
        preview.candidate_id = Some(candidate_id);
        preview.base_revision = Some(base_revision.to_string());
        Ok(serde_json::to_value(preview).unwrap())
    };
    match plan_part_move(
        &before,
        &library,
        request,
        register,
        &crate::auto_router::ProgressReporter::new(None, id),
    ) {
        Ok(value) => Json(value).into_response(),
        Err(error) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({"error":error})),
        )
            .into_response(),
    }
}

