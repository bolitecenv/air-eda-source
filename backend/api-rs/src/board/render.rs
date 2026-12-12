// HTTP compatibility surface; algorithms live in board-engine-rs.
use crate::{AppState, ErrorResponse};
pub(crate) use board_engine_rs::board::render::*;

use crate::auth::State;
use axum::{
    extract::{Path, Query},
    http::StatusCode,
    response::IntoResponse,
    Json,
};
use serde::Deserialize;

#[derive(Debug, Default, Deserialize)]
pub(crate) struct BoardRenderQuery {
    #[serde(default)]
    show_ratsnest: bool,
    #[serde(default)]
    show_courtyards: bool,
    #[serde(default)]
    exclude_power_ratsnest: bool,
}

pub(crate) async fn get_board_render_model(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    // Resolving pours takes long enough on a large board that holding the
    // project lock through it would queue every edit behind this read. Work
    // from a snapshot, off the async workers.
    let Some(project) = state.projects.read().await.get(&id).cloned() else {
        return (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("project not found: {}", id),
            }),
        )
            .into_response();
    };
    let library = state.project_footprints(&project).await;
    let built = tokio::task::spawn_blocking(move || {
        let mut model = build_board_display_model(&project, &library);
        model.pour_entries =
            crate::common::assembly_dfm::pour_entries(&project, &library, &model.pours);
        model
    })
    .await;
    match built {
        Ok(model) => (StatusCode::OK, Json(model)).into_response(),
        Err(error) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse {
                error: format!("render model failed: {error}"),
            }),
        )
            .into_response(),
    }
}

pub(crate) async fn render_board(
    Path(id): Path<String>,
    Query(query): Query<BoardRenderQuery>,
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
    (
        StatusCode::OK,
        Json(render_board_svg_with_options(
            project,
            &library,
            BoardRenderOptions {
                show_ratsnest: query.show_ratsnest,
                show_courtyards: query.show_courtyards,
                exclude_power_ratsnest: query.exclude_power_ratsnest,
            },
        )),
    )
        .into_response()
}
