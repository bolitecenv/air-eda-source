// HTTP compatibility surface; algorithms live in board-engine-rs.
use crate::projects::apply_changeset_to_project;
use crate::{AppState, ErrorResponse};
pub(crate) use board_engine_rs::board::placement::*;
pub(crate) use board_engine_rs::board::placement_analysis::analyze_board_placement;
use board_engine_rs::board::placement_tools::{
    plan_align_parts, plan_move_parts, plan_place_near_pin, plan_reflow_into_outline,
    plan_snap_to_edge, AlignPartsRequest, MovePartSpec, PlaceNearPinRequest,
    ReflowIntoOutlineRequest, SnapToEdgeRequest,
};

use crate::auth::State;
use axum::{extract::Path, http::StatusCode, response::IntoResponse, Json};
use core_rs::{ChangeSet, ChangeSetOperation};
use serde::Deserialize;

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

#[derive(Debug, Deserialize)]
pub(crate) struct MovePartsRequest {
    parts: Vec<MovePartSpec>,
    #[serde(default)]
    preview: bool,
    rationale: Option<String>,
}

async fn apply_or_preview_move_ops(
    state: &AppState,
    id: &str,
    operations: Vec<ChangeSetOperation>,
    preview: bool,
    rationale: String,
    extra: serde_json::Value,
) -> axum::response::Response {
    let mut projects = state.projects.write().await;
    let Some(project) = projects.get_mut(id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("project not found: {id}"),
            }),
        )
            .into_response();
    };
    let library = state.project_footprints(project).await;
    let before = analyze_board_placement(project, &library);
    let mut candidate = project.clone();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let cs = ChangeSet {
        id: format!("cs-place-{stamp}"),
        author: "ai-placement".into(),
        rationale: Some(rationale),
        created_at: String::new(),
        operations,
    };
    if let Err(err) = core_rs::apply_changeset(&mut candidate, &cs) {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(ErrorResponse {
                error: err.to_string(),
            }),
        )
            .into_response();
    }
    let after = analyze_board_placement(&candidate, &library);
    let placement_delta = serde_json::json!({
        "total_hpwl_mm": {
            "before": before.summary.total_hpwl_mm,
            "after": after.summary.total_hpwl_mm,
            "delta": ((after.summary.total_hpwl_mm - before.summary.total_hpwl_mm) * 10.0).round() / 10.0,
        },
        "signal_hpwl_mm": {
            "before": before.summary.signal_hpwl_mm,
            "after": after.summary.signal_hpwl_mm,
            "delta": ((after.summary.signal_hpwl_mm - before.summary.signal_hpwl_mm) * 10.0).round() / 10.0,
        },
        "ratsnest_crossings": {
            "before": before.summary.ratsnest_crossings,
            "after": after.summary.ratsnest_crossings,
            "delta": after.summary.ratsnest_crossings as i64 - before.summary.ratsnest_crossings as i64,
        },
        "tight_courtyard_pairs": after.tight_courtyard_pairs,
        "edge_clearances": after.edge_clearances,
    });

    let (applied, revision, changeset_id) = if preview || cs.operations.is_empty() {
        (0usize, None, None)
    } else {
        match apply_changeset_to_project(state, id, project, &cs).await {
            Ok(rev) => (cs.operations.len(), Some(rev.to_string()), Some(cs.id.clone())),
            Err(error) => {
                return (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(ErrorResponse { error }),
                )
                    .into_response();
            }
        }
    };

    let mut body = extra;
    if let Some(map) = body.as_object_mut() {
        map.insert("preview".into(), serde_json::json!(preview));
        map.insert("applied".into(), serde_json::json!(applied));
        if let Some(rev) = revision {
            map.insert("revision".into(), serde_json::json!(rev));
        }
        if let Some(cid) = changeset_id {
            map.insert("changeset_id".into(), serde_json::json!(cid));
        }
        map.insert("placement_delta".into(), placement_delta);
    }
    (StatusCode::OK, Json(body)).into_response()
}

pub(crate) async fn move_parts(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(req): Json<MovePartsRequest>,
) -> impl IntoResponse {
    let (plan, rationale) = {
        let projects = state.projects.read().await;
        let Some(project) = projects.get(&id) else {
            return (
                StatusCode::NOT_FOUND,
                Json(ErrorResponse {
                    error: format!("project not found: {id}"),
                }),
            )
                .into_response();
        };
        let library = state.project_footprints(project).await;
        match plan_move_parts(project, &library, &req.parts) {
            Ok(plan) => (
                plan,
                req.rationale
                    .unwrap_or_else(|| format!("Move {} part(s)", req.parts.len())),
            ),
            Err(error) => {
                return (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(ErrorResponse { error }),
                )
                    .into_response();
            }
        }
    };
    let moved = plan.moved;
    apply_or_preview_move_ops(
        &state,
        &id,
        plan.operations,
        req.preview,
        rationale,
        serde_json::json!({ "moved": moved }),
    )
    .await
}

pub(crate) async fn place_near_pin(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(req): Json<PlaceNearPinRequest>,
) -> impl IntoResponse {
    let result = {
        let projects = state.projects.read().await;
        let Some(project) = projects.get(&id) else {
            return (
                StatusCode::NOT_FOUND,
                Json(ErrorResponse {
                    error: format!("project not found: {id}"),
                }),
            )
                .into_response();
        };
        let library = state.project_footprints(project).await;
        match plan_place_near_pin(project, &library, &req) {
            Ok(r) => r,
            Err(error) => {
                return (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(ErrorResponse { error }),
                )
                    .into_response();
            }
        }
    };
    let ops = result.plan.operations.clone();
    let extra = serde_json::to_value(&result).unwrap_or_else(|_| serde_json::json!({}));
    apply_or_preview_move_ops(
        &state,
        &id,
        ops,
        req.preview,
        format!(
            "Place {} near {}.{}",
            req.part_id, req.target_part_id, req.target_pin
        ),
        extra,
    )
    .await
}

pub(crate) async fn align_parts(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(req): Json<AlignPartsRequest>,
) -> impl IntoResponse {
    let plan = {
        let projects = state.projects.read().await;
        let Some(project) = projects.get(&id) else {
            return (
                StatusCode::NOT_FOUND,
                Json(ErrorResponse {
                    error: format!("project not found: {id}"),
                }),
            )
                .into_response();
        };
        let library = state.project_footprints(project).await;
        match plan_align_parts(project, &library, &req) {
            Ok(p) => p,
            Err(error) => {
                return (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(ErrorResponse { error }),
                )
                    .into_response();
            }
        }
    };
    let moved = plan.moved;
    apply_or_preview_move_ops(
        &state,
        &id,
        plan.operations,
        req.preview,
        format!("Align {} parts on {}", moved.len(), req.axis),
        serde_json::json!({ "moved": moved }),
    )
    .await
}

pub(crate) async fn snap_to_edge(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(req): Json<SnapToEdgeRequest>,
) -> impl IntoResponse {
    let plan = {
        let projects = state.projects.read().await;
        let Some(project) = projects.get(&id) else {
            return (
                StatusCode::NOT_FOUND,
                Json(ErrorResponse {
                    error: format!("project not found: {id}"),
                }),
            )
                .into_response();
        };
        let library = state.project_footprints(project).await;
        match plan_snap_to_edge(project, &library, &req) {
            Ok(p) => p,
            Err(error) => {
                return (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(ErrorResponse { error }),
                )
                    .into_response();
            }
        }
    };
    let moved = plan.moved;
    apply_or_preview_move_ops(
        &state,
        &id,
        plan.operations,
        req.preview,
        format!("Snap {} to {} edge", req.part_id, req.edge),
        serde_json::json!({ "moved": moved }),
    )
    .await
}

pub(crate) async fn reflow_parts_into_outline(
    Path(id): Path<String>,
    State(state): State<AppState>,
    req: Option<Json<ReflowIntoOutlineRequest>>,
) -> impl IntoResponse {
    let req = req.map(|Json(r)| r).unwrap_or(ReflowIntoOutlineRequest {
        margin_mm: 0.5,
        include_edge_connectors: false,
        preview: true,
    });
    let result = {
        let projects = state.projects.read().await;
        let Some(project) = projects.get(&id) else {
            return (
                StatusCode::NOT_FOUND,
                Json(ErrorResponse {
                    error: format!("project not found: {id}"),
                }),
            )
                .into_response();
        };
        let library = state.project_footprints(project).await;
        match plan_reflow_into_outline(project, &library, &req) {
            Ok(r) => r,
            Err(error) => {
                return (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(ErrorResponse { error }),
                )
                    .into_response();
            }
        }
    };
    let ops = result.plan.operations.clone();
    let extra = serde_json::to_value(&result).unwrap_or_else(|_| serde_json::json!({}));
    apply_or_preview_move_ops(
        &state,
        &id,
        ops,
        req.preview,
        format!("Reflow {} parts inside outline", result.moved.len()),
        extra,
    )
    .await
}
