// HTTP compatibility surface; algorithms live in board-engine-rs.
use crate::{AppState, ErrorResponse};
pub(crate) use board_engine_rs::board::placement::*;
pub(crate) use board_engine_rs::board::placement_analysis::analyze_board_placement;

use crate::auth::State;
use axum::{extract::Path, http::StatusCode, response::IntoResponse, Json};

pub(crate) async fn get_board_placement_analysis(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    let projects = state.projects.read().await;
    let Some(project) = projects.get(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("project not found: {}", id),
            }),
        )
            .into_response();
    };
    let library = state.project_footprints(project).await;
    (StatusCode::OK, Json(analyze_board_placement(project, &library))).into_response()
}

pub(crate) async fn get_pcb_territories(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    let projects = state.projects.read().await;
    let Some(project) = projects.get(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("project not found: {}", id),
            }),
        )
            .into_response();
    };
    (
        StatusCode::OK,
        Json(PcbTerritoriesResponse {
            territories: board_territories(project),
        }),
    )
        .into_response()
}

pub(crate) async fn auto_place_board(
    Path(id): Path<String>,
    State(state): State<AppState>,
    request: Option<Json<AutoPlaceRequest>>,
) -> impl IntoResponse {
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
    let library = state.project_footprints(project).await;
    match plan_auto_place(project, &library, request.map(|Json(r)| r)) {
        Ok(result) => {
            state.persist_project(project);
            Json(result).into_response()
        }
        Err(error) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(ErrorResponse { error }),
        )
            .into_response(),
    }
}
