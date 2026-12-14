//! Paired routing, constraints, and signal/power integrity endpoints.
use crate::auth::State;
use crate::auto_router::copper_layers;
use crate::common::diff_pair_route::{offset_pair, DiffPairPolylines, Point as DiffPairPoint};
use crate::common::signal_power::{
    analyze_power_integrity, analyze_usb_signal_integrity_with_library, PowerIntegrityConfig,
    PowerIntegrityReport, SignalIntegrityReport,
};
use crate::projects::{
    guard_preview_board_ids, preview_board_changeset_for_project, BoardChangeSetPreviewResponse,
};
use crate::{AppState, ErrorResponse};
use axum::{extract::Path, http::StatusCode, response::IntoResponse, Json};
use core_rs::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};

#[derive(Debug, Deserialize)]
pub(crate) struct DiffPairConstraintRequest {
    pub(crate) constraint: BoardDiffPairConstraint,
}

#[derive(Debug, Deserialize)]
pub(crate) struct BoardIntegrityRequest {
    #[serde(default)]
    pub(crate) power_configs: Vec<PowerIntegrityConfig>,
}

#[derive(Debug, Serialize)]
pub(crate) struct BoardIntegrityResponse {
    pub(crate) signal: SignalIntegrityReport,
    pub(crate) power: PowerIntegrityReport,
    pub(crate) issues: Vec<ValidationIssue>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct DiffPairRoutePoint {
    pub(crate) x: f64,
    pub(crate) y: f64,
}

#[derive(Debug, Deserialize)]
pub(crate) struct DiffPairLayeredBranch {
    pub(crate) layer: String,
    pub(crate) points: Vec<DiffPairRoutePoint>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct DiffPairRouteVia {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) diameter: f64,
    pub(crate) drill: f64,
}

#[derive(Debug, Deserialize)]
pub(crate) struct DiffPairRouteRequest {
    pub(crate) centerline: Vec<DiffPairRoutePoint>,
    #[serde(default)]
    pub(crate) plus_branches: Vec<Vec<DiffPairRoutePoint>>,
    #[serde(default)]
    pub(crate) minus_branches: Vec<Vec<DiffPairRoutePoint>>,
    #[serde(default)]
    pub(crate) plus_layered_branches: Vec<DiffPairLayeredBranch>,
    #[serde(default)]
    pub(crate) minus_layered_branches: Vec<DiffPairLayeredBranch>,
    #[serde(default)]
    pub(crate) plus_vias: Vec<DiffPairRouteVia>,
    #[serde(default)]
    pub(crate) minus_vias: Vec<DiffPairRouteVia>,
    pub(crate) layer: String,
    pub(crate) width: f64,
    #[serde(default)]
    pub(crate) replace_existing: bool,
    #[serde(default)]
    pub(crate) remove_trace_ids: Vec<String>,
    #[serde(default)]
    pub(crate) remove_via_ids: Vec<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct DiffPairRouteResponse {
    pub(crate) changeset_id: String,
    pub(crate) constraint_id: String,
    pub(crate) removed_trace_ids: Vec<String>,
    pub(crate) removed_via_ids: Vec<String>,
    pub(crate) plus_trace_ids: Vec<String>,
    pub(crate) minus_trace_ids: Vec<String>,
    pub(crate) plus_via_ids: Vec<String>,
    pub(crate) minus_via_ids: Vec<String>,
    pub(crate) plus_length: f64,
    pub(crate) minus_length: f64,
    pub(crate) skew: f64,
    pub(crate) edge_spacing: f64,
}

#[derive(Debug, Serialize)]
pub(crate) struct DiffPairRoutePreviewResponse {
    #[serde(flatten)]
    pub(crate) route: DiffPairRouteResponse,
    #[serde(flatten)]
    pub(crate) preview: BoardChangeSetPreviewResponse,
}

fn route_polyline_length(points: &[DiffPairPoint]) -> f64 {
    points
        .windows(2)
        .map(|pair| (pair[1].x - pair[0].x).hypot(pair[1].y - pair[0].y))
        .sum()
}

fn branch_points(branch: &[DiffPairRoutePoint]) -> Result<Vec<DiffPairPoint>, String> {
    if branch.len() < 2 {
        return Err("each differential-pair branch requires at least two points".to_string());
    }
    let points: Vec<_> = branch
        .iter()
        .map(|point| DiffPairPoint {
            x: point.x,
            y: point.y,
        })
        .collect();
    if points
        .iter()
        .any(|point| !point.x.is_finite() || !point.y.is_finite())
    {
        return Err("differential-pair branch points must be finite".to_string());
    }
    if points
        .windows(2)
        .any(|pair| pair[0].x == pair[1].x && pair[0].y == pair[1].y)
    {
        return Err(
            "differential-pair branch must not contain consecutive duplicate points".to_string(),
        );
    }
    Ok(points)
}

fn safe_route_id(value: &str) -> String {
    value
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '-' || character == '_' {
                character
            } else {
                '-'
            }
        })
        .collect()
}

fn next_branch_index(project: &Project, route_id: &str, side: &str) -> usize {
    let prefix = format!("diff-{route_id}-{side}-branch-");
    project
        .board
        .traces
        .iter()
        .filter_map(|trace| trace.id.strip_prefix(&prefix))
        .filter_map(|suffix| {
            suffix
                .split_once('-')
                .and_then(|(index, _)| index.parse::<usize>().ok())
        })
        .max()
        .map_or(0, |index| index + 1)
}

fn next_via_index(project: &Project, route_id: &str, side: &str) -> usize {
    let prefix = format!("diff-{route_id}-{side}-via-");
    project
        .board
        .vias
        .iter()
        .filter_map(|via| via.id.strip_prefix(&prefix))
        .filter_map(|suffix| suffix.parse::<usize>().ok())
        .max()
        .map_or(0, |index| index + 1)
}

fn validate_route_via(via: &DiffPairRouteVia) -> Result<(), String> {
    if !via.x.is_finite()
        || !via.y.is_finite()
        || !via.diameter.is_finite()
        || !via.drill.is_finite()
        || via.diameter <= 0.0
        || via.drill <= 0.0
        || via.drill >= via.diameter
    {
        return Err("differential-pair via requires finite coordinates, finite positive diameter and drill, with drill < diameter".into());
    }
    Ok(())
}

pub(crate) fn build_diff_pair_route_changeset(
    project: &Project,
    constraint: &BoardDiffPairConstraint,
    request: &DiffPairRouteRequest,
) -> Result<(ChangeSet, DiffPairRouteResponse), String> {
    if !request.width.is_finite() || request.width <= 0.0 {
        return Err("width must be finite and greater than zero".to_string());
    }
    if !copper_layers(project.board.layer_count).contains(&request.layer) {
        return Err(format!(
            "layer {} is not present in this {}-layer stackup",
            request.layer, project.board.layer_count
        ));
    }
    if request.replace_existing
        && (!request.remove_trace_ids.is_empty() || !request.remove_via_ids.is_empty())
    {
        return Err("replace_existing cannot be combined with selective removals".to_string());
    }
    let mut removed_trace_ids = BTreeSet::new();
    for trace_id in &request.remove_trace_ids {
        if !removed_trace_ids.insert(trace_id.as_str()) {
            return Err(format!("duplicate remove_trace_id: {trace_id}"));
        }
        let Some(trace) = project
            .board
            .traces
            .iter()
            .find(|trace| trace.id == *trace_id)
        else {
            return Err(format!("remove_trace_id not found: {trace_id}"));
        };
        if !matches!(trace.net_name.as_deref(), Some(net) if net == constraint.plus_net || net == constraint.minus_net)
        {
            return Err(format!(
                "remove_trace_id is not a trace on this constraint: {trace_id}"
            ));
        }
    }
    let mut removed_via_ids = BTreeSet::new();
    for via_id in &request.remove_via_ids {
        if !removed_via_ids.insert(via_id.as_str()) {
            return Err(format!("duplicate remove_via_id: {via_id}"));
        }
        let Some(via) = project.board.vias.iter().find(|via| via.id == *via_id) else {
            return Err(format!("remove_via_id not found: {via_id}"));
        };
        if !matches!(via.net_name.as_deref(), Some(net) if net == constraint.plus_net || net == constraint.minus_net)
        {
            return Err(format!(
                "remove_via_id is not a via on this constraint: {via_id}"
            ));
        }
    }
    let mut requested_via_positions: HashMap<(u64, u64), &str> = HashMap::new();
    for (net, via) in request
        .plus_vias
        .iter()
        .map(|via| (constraint.plus_net.as_str(), via))
        .chain(
            request
                .minus_vias
                .iter()
                .map(|via| (constraint.minus_net.as_str(), via)),
        )
    {
        let point = (via.x.to_bits(), via.y.to_bits());
        if project.board.vias.iter().any(|existing| {
            !removed_via_ids.contains(existing.id.as_str())
                && existing.x.to_bits() == point.0
                && existing.y.to_bits() == point.1
                && existing.net_name.as_deref() != Some(net)
        }) {
            return Err("differential-pair via coordinate is occupied by another net; remove it in the same changeset before replacement".into());
        }
        if let Some(existing_net) = requested_via_positions.get(&point) {
            if *existing_net != net {
                return Err("plus and minus vias cannot share a coordinate".into());
            }
        } else {
            requested_via_positions.insert(point, net);
        }
    }

    let centerline = request
        .centerline
        .iter()
        .map(|point| DiffPairPoint {
            x: point.x,
            y: point.y,
        })
        .collect::<Vec<_>>();
    let pair = if centerline.is_empty() {
        if request.replace_existing
            || (request.plus_branches.is_empty() && request.plus_layered_branches.is_empty())
            || (request.minus_branches.is_empty() && request.minus_layered_branches.is_empty())
        {
            return Err("an empty centerline requires nonempty branches for both members and replace_existing=false".to_string());
        }
        DiffPairPolylines {
            plus: Vec::new(),
            minus: Vec::new(),
        }
    } else {
        offset_pair(&centerline, constraint.spacing, request.width).map_err(ToString::to_string)?
    };
    let route_id = safe_route_id(&constraint.id);
    let changeset_id = format!("route-diff-pair-{route_id}");
    let mut operations = Vec::new();
    if request.replace_existing {
        operations.extend(
            project
                .board
                .traces
                .iter()
                .filter(|trace| {
                    trace.net_name.as_deref() == Some(constraint.plus_net.as_str())
                        || trace.net_name.as_deref() == Some(constraint.minus_net.as_str())
                })
                .map(|trace| ChangeSetOperation::RemoveTrace {
                    trace_id: trace.id.clone(),
                }),
        );
    } else {
        operations.extend(
            request
                .remove_trace_ids
                .iter()
                .cloned()
                .map(|trace_id| ChangeSetOperation::RemoveTrace { trace_id }),
        );
        operations.extend(
            request
                .remove_via_ids
                .iter()
                .cloned()
                .map(|via_id| ChangeSetOperation::RemoveVia { via_id }),
        );
    }

    let mut plus_trace_ids = Vec::new();
    let mut minus_trace_ids = Vec::new();
    let mut plus_via_ids = Vec::new();
    let mut minus_via_ids = Vec::new();
    for (side, net_name, points, ids) in [
        (
            "p",
            constraint.plus_net.as_str(),
            pair.plus.as_slice(),
            &mut plus_trace_ids,
        ),
        (
            "n",
            constraint.minus_net.as_str(),
            pair.minus.as_slice(),
            &mut minus_trace_ids,
        ),
    ] {
        for (index, segment) in points.windows(2).enumerate() {
            let trace_id = format!("diff-{route_id}-{side}-{index}");
            ids.push(trace_id.clone());
            operations.push(ChangeSetOperation::AddTrace {
                trace: BoardTrace {
                    bulge: 0.0,
                    id: trace_id,
                    layer: request.layer.clone(),
                    width: request.width,
                    net_name: Some(net_name.to_string()),
                    x1: segment[0].x,
                    y1: segment[0].y,
                    x2: segment[1].x,
                    y2: segment[1].y,
                },
            });
        }
    }

    let mut plus_length = route_polyline_length(&pair.plus);
    let mut minus_length = route_polyline_length(&pair.minus);
    for (side, net_name, branches, layered_branches, ids, length) in [
        (
            "p",
            constraint.plus_net.as_str(),
            &request.plus_branches,
            &request.plus_layered_branches,
            &mut plus_trace_ids,
            &mut plus_length,
        ),
        (
            "n",
            constraint.minus_net.as_str(),
            &request.minus_branches,
            &request.minus_layered_branches,
            &mut minus_trace_ids,
            &mut minus_length,
        ),
    ] {
        let first_branch_index = if request.replace_existing {
            0
        } else {
            next_branch_index(project, &route_id, side)
        };
        for (branch_offset, branch) in branches.iter().enumerate() {
            let branch_index = first_branch_index + branch_offset;
            let points = branch_points(branch)?;
            *length += route_polyline_length(&points);
            for (segment_index, segment) in points.windows(2).enumerate() {
                let trace_id =
                    format!("diff-{route_id}-{side}-branch-{branch_index}-{segment_index}");
                ids.push(trace_id.clone());
                operations.push(ChangeSetOperation::AddTrace {
                    trace: BoardTrace {
                        bulge: 0.0,
                        id: trace_id,
                        layer: request.layer.clone(),
                        width: request.width,
                        net_name: Some(net_name.to_string()),
                        x1: segment[0].x,
                        y1: segment[0].y,
                        x2: segment[1].x,
                        y2: segment[1].y,
                    },
                });
            }
        }
        for (layered_offset, branch) in layered_branches.iter().enumerate() {
            if !copper_layers(project.board.layer_count).contains(&branch.layer) {
                return Err(format!(
                    "layer {} is not present in this {}-layer stackup",
                    branch.layer, project.board.layer_count
                ));
            }
            let branch_index = first_branch_index + branches.len() + layered_offset;
            let points = branch_points(&branch.points)?;
            *length += route_polyline_length(&points);
            for (segment_index, segment) in points.windows(2).enumerate() {
                let trace_id =
                    format!("diff-{route_id}-{side}-branch-{branch_index}-{segment_index}");
                ids.push(trace_id.clone());
                operations.push(ChangeSetOperation::AddTrace {
                    trace: BoardTrace {
                        bulge: 0.0,
                        id: trace_id,
                        layer: branch.layer.clone(),
                        width: request.width,
                        net_name: Some(net_name.to_string()),
                        x1: segment[0].x,
                        y1: segment[0].y,
                        x2: segment[1].x,
                        y2: segment[1].y,
                    },
                });
            }
        }
    }

    for (side, net_name, vias, ids) in [
        (
            "p",
            constraint.plus_net.as_str(),
            &request.plus_vias,
            &mut plus_via_ids,
        ),
        (
            "n",
            constraint.minus_net.as_str(),
            &request.minus_vias,
            &mut minus_via_ids,
        ),
    ] {
        let first_via_index = next_via_index(project, &route_id, side);
        for (via_offset, via) in vias.iter().enumerate() {
            validate_route_via(via)?;
            let via_id = format!(
                "diff-{route_id}-{side}-via-{}",
                first_via_index + via_offset
            );
            ids.push(via_id.clone());
            operations.push(ChangeSetOperation::AddVia {
                via: BoardVia {
                    id: via_id,
                    x: via.x,
                    y: via.y,
                    diameter: via.diameter,
                    drill: via.drill,
                    net_name: Some(net_name.to_string()),
                    stack: None,
                },
            });
        }
    }

    Ok((
        ChangeSet {
            id: changeset_id.clone(),
            author: "api".into(),
            operations,
            rationale: Some(format!(
                "route differential pair {} / {} atomically",
                constraint.plus_net, constraint.minus_net
            )),
            created_at: String::new(),
        },
        DiffPairRouteResponse {
            changeset_id,
            constraint_id: constraint.id.clone(),
            removed_trace_ids: request.remove_trace_ids.clone(),
            removed_via_ids: request.remove_via_ids.clone(),
            plus_trace_ids,
            minus_trace_ids,
            plus_via_ids,
            minus_via_ids,
            plus_length,
            minus_length,
            skew: (plus_length - minus_length).abs(),
            edge_spacing: constraint.spacing,
        },
    ))
}

pub(crate) async fn route_diff_pair(
    Path((id, constraint_id)): Path<(String, String)>,
    State(state): State<AppState>,
    Json(request): Json<DiffPairRouteRequest>,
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
    let Some(constraint) = project
        .board
        .diff_pair_constraints
        .iter()
        .find(|constraint| constraint.id == constraint_id)
        .cloned()
    else {
        return (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("differential-pair constraint not found: {constraint_id}"),
            }),
        )
            .into_response();
    };
    let (changeset, response) =
        match build_diff_pair_route_changeset(project, &constraint, &request) {
            Ok(result) => result,
            Err(error) => {
                return (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(ErrorResponse { error }),
                )
                    .into_response()
            }
        };
    if let Err(error) = guard_preview_board_ids(project, &changeset) {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(ErrorResponse { error }),
        )
            .into_response();
    }
    if let Err(error) = apply_changeset(project, &changeset) {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(ErrorResponse {
                error: error.to_string(),
            }),
        )
            .into_response();
    }
    state.persist_project(project);
    (StatusCode::OK, Json(response)).into_response()
}

/// Dry-run the exact changeset that `route_diff_pair` would apply.  This is
/// intentionally read-only: no project mutation, history record, or
/// persistence occurs here.
pub(crate) async fn preview_diff_pair_route(
    Path((id, constraint_id)): Path<(String, String)>,
    State(state): State<AppState>,
    Json(request): Json<DiffPairRouteRequest>,
) -> impl IntoResponse {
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
    let Some(constraint) = project
        .board
        .diff_pair_constraints
        .iter()
        .find(|constraint| constraint.id == constraint_id)
        .cloned()
    else {
        return (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("differential-pair constraint not found: {constraint_id}"),
            }),
        )
            .into_response();
    };
    let (changeset, route) = match build_diff_pair_route_changeset(project, &constraint, &request) {
        Ok(result) => result,
        Err(error) => {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(ErrorResponse { error }),
            )
                .into_response()
        }
    };
    let library = state.project_footprints(project).await;
    match preview_board_changeset_for_project(project, &library, &state.paths.root, &changeset) {
        Ok(preview) => (
            StatusCode::OK,
            Json(DiffPairRoutePreviewResponse { route, preview }),
        )
            .into_response(),
        Err(error) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(ErrorResponse { error }),
        )
            .into_response(),
    }
}

pub(crate) async fn run_board_integrity_check(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<BoardIntegrityRequest>,
) -> impl IntoResponse {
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
    let connectivity = crate::common::connectivity::board_connectivity(project, &library);
    let signal = analyze_usb_signal_integrity_with_library(project, &connectivity, &library);
    let power = analyze_power_integrity(project, &request.power_configs);
    let mut issues = signal.issues.clone();
    issues.extend(power.issues.clone());
    (
        StatusCode::OK,
        Json(BoardIntegrityResponse {
            signal,
            power,
            issues,
        }),
    )
        .into_response()
}

pub(crate) async fn list_diff_pair_constraints(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    let projects = state.projects.read().await;
    match projects.get(&id) {
        Some(project) => (
            StatusCode::OK,
            Json(project.board.diff_pair_constraints.clone()),
        )
            .into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("project not found: {id}"),
            }),
        )
            .into_response(),
    }
}
pub(crate) async fn upsert_diff_pair_constraint(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(body): Json<DiffPairConstraintRequest>,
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
    let changeset = ChangeSet {
        id: format!("diff-pair-{}", body.constraint.id),
        author: "api".into(),
        operations: vec![ChangeSetOperation::SetDiffPairConstraint {
            constraint: body.constraint,
        }],
        rationale: Some("set differential pair constraint".into()),
        created_at: String::new(),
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
    state.persist_project(project);
    (
        StatusCode::OK,
        Json(project.board.diff_pair_constraints.clone()),
    )
        .into_response()
}
pub(crate) async fn remove_diff_pair_constraint(
    Path((id, constraint_id)): Path<(String, String)>,
    State(state): State<AppState>,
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
    let before = project.board.diff_pair_constraints.len();
    project
        .board
        .diff_pair_constraints
        .retain(|item| item.id != constraint_id);
    if before == project.board.diff_pair_constraints.len() {
        return (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("constraint not found: {constraint_id}"),
            }),
        )
            .into_response();
    }
    state.persist_project(project);
    (
        StatusCode::OK,
        Json(project.board.diff_pair_constraints.clone()),
    )
        .into_response()
}
