//! Copper pour lifecycle, stitching, and outline validation.
use crate::auth::State;
use crate::auto_router::{build_pour_stitch_changeset, copper_layers};
use crate::common::geometry::*;
use crate::projects::{preview_board_changeset_for_project, BoardChangeSetPreviewResponse};
use crate::{AppState, ComponentFootprint, ErrorResponse};
use axum::{extract::Path, http::StatusCode, response::IntoResponse, Json};
use core_rs::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};

use super::render::build_board_render_model;

#[derive(Debug, Deserialize)]
pub(crate) struct PourRequest {
    /// Net to pour (e.g. "GND").
    pub(crate) net: String,
    /// Copper layer for the plane (default "back_copper").
    pub(crate) layer: Option<String>,
    /// Gap to foreign copper / board edge (canvas units; default 2.5 = 0.25 mm).
    pub(crate) clearance: Option<f64>,
    /// Thermal-relief spokes for same-net pads/vias (default true).
    pub(crate) thermal_relief: Option<bool>,
    /// Thermal spoke width (canvas units; default 2.5).
    pub(crate) spoke_width: Option<f64>,
    /// Gap between the pour and the board edge (canvas units; default = clearance).
    pub(crate) edge_clearance: Option<f64>,
    /// Optional custom polygon boundary for this pour. Defaults to the board outline.
    #[serde(default)]
    pub(crate) outline: Option<Vec<PourOutlinePoint>>,
    /// Add this custom-outline zone beside the net's other zones on the
    /// layer (the editor's drawn zones, as in KiCad) instead of replacing them.
    #[serde(default)]
    pub(crate) keep_existing: bool,
    /// Place the outline only: the zone is created unfilled, pouring no
    /// copper until it is filled.
    #[serde(default)]
    pub(crate) unfilled: bool,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub(crate) enum PourOutlinePoint {
    Object { x: f64, y: f64 },
    Pair([f64; 2]),
}

impl PourOutlinePoint {
    pub(super) fn coordinates(self) -> [f64; 2] {
        match self {
            Self::Object { x, y } => [x, y],
            Self::Pair(point) => point,
        }
    }
}

const POUR_OUTLINE_EPSILON: f64 = 1e-6;

fn point_on_polygon_boundary(point: [f64; 2], polygon: &[[f64; 2]]) -> bool {
    polygon.iter().enumerate().any(|(index, start)| {
        let end = polygon[(index + 1) % polygon.len()];
        crate::common::geometry::point_segment_distance(
            point[0], point[1], start[0], start[1], end[0], end[1],
        ) <= POUR_OUTLINE_EPSILON
    })
}

fn closed_segments_intersect(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2]) -> bool {
    let orientation = |p: [f64; 2], q: [f64; 2], r: [f64; 2]| {
        (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0])
    };
    let on_segment = |p: [f64; 2], q: [f64; 2], r: [f64; 2]| {
        q[0] >= p[0].min(r[0]) - POUR_OUTLINE_EPSILON
            && q[0] <= p[0].max(r[0]) + POUR_OUTLINE_EPSILON
            && q[1] >= p[1].min(r[1]) - POUR_OUTLINE_EPSILON
            && q[1] <= p[1].max(r[1]) + POUR_OUTLINE_EPSILON
    };
    let ab_c = orientation(a, b, c);
    let ab_d = orientation(a, b, d);
    let cd_a = orientation(c, d, a);
    let cd_b = orientation(c, d, b);
    if ((ab_c > POUR_OUTLINE_EPSILON && ab_d < -POUR_OUTLINE_EPSILON)
        || (ab_c < -POUR_OUTLINE_EPSILON && ab_d > POUR_OUTLINE_EPSILON))
        && ((cd_a > POUR_OUTLINE_EPSILON && cd_b < -POUR_OUTLINE_EPSILON)
            || (cd_a < -POUR_OUTLINE_EPSILON && cd_b > POUR_OUTLINE_EPSILON))
    {
        return true;
    }
    (ab_c.abs() <= POUR_OUTLINE_EPSILON && on_segment(a, c, b))
        || (ab_d.abs() <= POUR_OUTLINE_EPSILON && on_segment(a, d, b))
        || (cd_a.abs() <= POUR_OUTLINE_EPSILON && on_segment(c, a, d))
        || (cd_b.abs() <= POUR_OUTLINE_EPSILON && on_segment(c, b, d))
}

pub(super) fn validate_pour_outline(
    outline: &[[f64; 2]],
    board_outline: &[[f64; 2]],
) -> Result<(), String> {
    if outline.len() < 3 {
        return Err("pour outline requires at least 3 points".to_string());
    }
    if outline
        .iter()
        .any(|point| !point[0].is_finite() || !point[1].is_finite())
    {
        return Err("pour outline points must be finite".to_string());
    }
    let twice_area: f64 = outline
        .iter()
        .enumerate()
        .map(|(index, point)| {
            let next = outline[(index + 1) % outline.len()];
            point[0] * next[1] - next[0] * point[1]
        })
        .sum();
    if twice_area.abs() <= POUR_OUTLINE_EPSILON {
        return Err("pour outline must have non-zero area".to_string());
    }
    for (index, point) in outline.iter().enumerate() {
        let next = outline[(index + 1) % outline.len()];
        if (point[0] - next[0]).hypot(point[1] - next[1]) <= POUR_OUTLINE_EPSILON {
            return Err("pour outline has repeated adjacent points".to_string());
        }
        if !point_in_polygon(point[0], point[1], board_outline)
            && !point_on_polygon_boundary(*point, board_outline)
        {
            return Err("pour outline must be inside the board outline".to_string());
        }
    }
    for first in 0..outline.len() {
        let first_end = (first + 1) % outline.len();
        for second in (first + 1)..outline.len() {
            let second_end = (second + 1) % outline.len();
            if first == second || first_end == second || second_end == first {
                continue;
            }
            if closed_segments_intersect(
                outline[first],
                outline[first_end],
                outline[second],
                outline[second_end],
            ) {
                return Err("pour outline must not self-intersect".to_string());
            }
        }
    }
    for (index, start) in outline.iter().enumerate() {
        let end = outline[(index + 1) % outline.len()];
        let midpoint = [(start[0] + end[0]) / 2.0, (start[1] + end[1]) / 2.0];
        if !point_in_polygon(midpoint[0], midpoint[1], board_outline)
            && !point_on_polygon_boundary(midpoint, board_outline)
        {
            return Err("pour outline edge must remain inside the board outline".to_string());
        }
        for board_index in 0..board_outline.len() {
            let board_end = (board_index + 1) % board_outline.len();
            if segments_intersect(
                (start[0], start[1]),
                (end[0], end[1]),
                (board_outline[board_index][0], board_outline[board_index][1]),
                (board_outline[board_end][0], board_outline[board_end][1]),
            ) {
                return Err("pour outline edge crosses the board outline".to_string());
            }
        }
    }
    Ok(())
}

#[derive(Debug, Serialize)]
pub(crate) struct PourResponse {
    pub(crate) zone_id: String,
    pub(crate) net: String,
    pub(crate) layer: String,
    pub(crate) clearance: f64,
    pub(crate) vertices: usize,
    /// Same-net tracks removed on that layer (the plane carries the net instead).
    pub(crate) removed_traces: usize,
}

#[derive(Debug, Deserialize)]
pub(crate) struct PourStitchRequest {
    #[serde(default)]
    pub(crate) zone_ids: Option<Vec<String>>,
    /// Exact generated add-trace/add-via IDs to omit when a reviewed manual
    /// fan-in replaces one greedy stitch. Unknown or duplicate IDs are errors.
    #[serde(default)]
    pub(crate) omit_generated_ids: Vec<String>,
    /// Optional copper/zone reflow that must be evaluated and committed with
    /// the generated stitches. Keeping this in the same changeset prevents an
    /// unsafe intermediate board state while a blocking trace or zone is moved.
    #[serde(default)]
    pub(crate) extra_operations: Vec<ChangeSetOperation>,
    #[serde(default)]
    pub(crate) apply: bool,
}

#[derive(Debug, Serialize)]
pub(crate) struct PourStitchResponse {
    pub(crate) changeset: ChangeSet,
    pub(crate) trace_ids: Vec<String>,
    pub(crate) via_ids: Vec<String>,
    pub(crate) skipped: Vec<String>,
    pub(crate) preview: BoardChangeSetPreviewResponse,
}

pub(super) fn prepend_pour_stitch_extra_operations(
    plan: &mut crate::auto_router::PourStitchPlan,
    extra_operations: Vec<ChangeSetOperation>,
) {
    let has_extra_operations = !extra_operations.is_empty();

    let mut extra_trace_ids = Vec::new();
    let mut extra_via_ids = Vec::new();
    for operation in &extra_operations {
        match operation {
            ChangeSetOperation::AddTrace { trace } => extra_trace_ids.push(trace.id.clone()),
            ChangeSetOperation::AddVia { via } => extra_via_ids.push(via.id.clone()),
            _ => {}
        }
    }
    extra_trace_ids.append(&mut plan.trace_ids);
    extra_via_ids.append(&mut plan.via_ids);
    plan.trace_ids = extra_trace_ids;
    plan.via_ids = extra_via_ids;

    // Preserve caller order and put explicit removals/zones before generated copper.
    // This also gives remove/add replacement pairs their documented semantics.
    let mut operations = extra_operations;
    operations.append(&mut plan.changeset.operations);
    plan.changeset.operations = operations;
    if has_extra_operations {
        plan.changeset.rationale =
            Some("atomically reflow copper/zones and stitch selected copper pours".to_string());
    }
}

pub(super) fn validate_pour_stitch_extra_operations(
    extra_operations: &[ChangeSetOperation],
    allow_reviewed_moves: bool,
) -> Result<(), String> {
    if extra_operations.iter().any(|operation| {
        if allow_reviewed_moves && matches!(operation, ChangeSetOperation::MovePart { .. }) {
            return false;
        }
        !matches!(
            operation,
            ChangeSetOperation::AddTrace { .. }
                | ChangeSetOperation::RemoveTrace { .. }
                | ChangeSetOperation::AddVia { .. }
                | ChangeSetOperation::RemoveVia { .. }
                | ChangeSetOperation::AddBoardZone { .. }
                | ChangeSetOperation::RemoveBoardZone { .. }
        )
    }) {
        if allow_reviewed_moves {
            return Err("island stitch extra_operations accept only reviewed part moves and trace, via, or zone edits".into());
        }
        return Err(
            "pour stitch extra_operations permit only add_trace, remove_trace, add_via, remove_via, add_board_zone, and remove_board_zone"
                .to_string(),
        );
    }
    Ok(())
}

pub(super) fn omit_pour_stitch_generated_operations(
    plan: &mut crate::auto_router::PourStitchPlan,
    omit_generated_ids: &[String],
) -> Result<(), String> {
    let omitted: BTreeSet<_> = omit_generated_ids.iter().map(String::as_str).collect();
    if omitted.len() != omit_generated_ids.len() {
        return Err("omit_generated_ids must not contain duplicates".to_string());
    }
    let generated: BTreeSet<_> = plan
        .trace_ids
        .iter()
        .chain(plan.via_ids.iter())
        .map(String::as_str)
        .collect();
    if let Some(id) = omitted.iter().find(|id| !generated.contains(**id)) {
        return Err(format!(
            "omit_generated_id is not in this stitch plan: {id}"
        ));
    }
    plan.changeset.operations.retain(|operation| {
        let id = match operation {
            ChangeSetOperation::AddTrace { trace } => Some(trace.id.as_str()),
            ChangeSetOperation::AddVia { via } => Some(via.id.as_str()),
            _ => None,
        };
        id.is_none_or(|id| !omitted.contains(id))
    });
    plan.trace_ids.retain(|id| !omitted.contains(id.as_str()));
    plan.via_ids.retain(|id| !omitted.contains(id.as_str()));
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct IslandStitchRequest {
    pub(crate) zone_ids: Vec<String>,
    pub(crate) supply_net: Option<String>,
    #[serde(default)]
    pub(crate) search_inner_transitions: bool,
    #[serde(default)]
    pub(crate) extra_operations: Vec<ChangeSetOperation>,
}

/// Search on a snapshot after the supplied power reflow, then preview the
/// combined copper against the original revision. Applying uses the normal
/// guarded candidate endpoint, including its stale-revision check.
pub(crate) async fn preview_island_stitches(
    Path(id): Path<String>,
    State(state): State<AppState>,
    admission: Option<axum::Extension<crate::server_load::SearchAdmission>>,
    Json(request): Json<IslandStitchRequest>,
) -> impl IntoResponse {
    preview_pour_plan(
        Path(id),
        State(state),
        admission,
        PlanRequest::Islands(request),
    )
    .await
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NeckRepairRequest {
    max_via_travel_mm: f64,
    #[serde(default)]
    length_locked_nets: BTreeSet<String>,
}

enum PlanRequest {
    Islands(IslandStitchRequest),
    Necks(NeckRepairRequest),
}

pub(crate) async fn preview_neck_repair(
    Path(id): Path<String>,
    State(state): State<AppState>,
    admission: Option<axum::Extension<crate::server_load::SearchAdmission>>,
    Json(request): Json<NeckRepairRequest>,
) -> impl IntoResponse {
    preview_pour_plan(
        Path(id),
        State(state),
        admission,
        PlanRequest::Necks(request),
    )
    .await
}

async fn preview_pour_plan(
    Path(id): Path<String>,
    State(state): State<AppState>,
    admission: Option<axum::Extension<crate::server_load::SearchAdmission>>,
    request: PlanRequest,
) -> impl IntoResponse {
    let Some(project) = state.projects.read().await.get(&id).cloned() else {
        return (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("project not found: {id}"),
            }),
        )
            .into_response();
    };
    let library = state.project_footprints(&project).await;
    let slot = admission.and_then(|s| s.take());
    let job = tokio::task::spawn_blocking(move || -> Result<PourStitchResponse, String> {
        let _slot = slot;
        let plan = match request {
            PlanRequest::Necks(request) => {
                let after = crate::auto_router::pours::necks::plan_neck_repair(
                    &project,
                    &library,
                    request.max_via_travel_mm,
                    &request.length_locked_nets,
                )?
                .ok_or("No repairable copper necks")?;
                let operations =
                    board_engine_rs::board::candidate_diff::board_copper_diff_operations(
                        &project, &after,
                    );
                let mut trace_ids = vec![];
                let mut via_ids = vec![];
                for op in &operations {
                    match op {
                        ChangeSetOperation::AddVia { via } => via_ids.push(via.id.clone()),
                        ChangeSetOperation::AddTrace { trace } => trace_ids.push(trace.id.clone()),
                        _ => {}
                    }
                }
                crate::auto_router::PourStitchPlan {
                    changeset: ChangeSet {
                        id: "preview-neck-repair".into(),
                        author: "pcb-pour".into(),
                        rationale: Some("Restore minimum copper width across pour necks".into()),
                        created_at: "preview".into(),
                        operations,
                    },
                    trace_ids,
                    via_ids,
                    skipped: vec![],
                }
            }
            PlanRequest::Islands(request) => {
                if request.zone_ids.is_empty() {
                    return Err("select at least one copper zone to stitch".into());
                }
                if request.search_inner_transitions && request.supply_net.is_none() {
                    return Err("search_inner_transitions requires supply_net".into());
                }
                if let Some(net) = request.supply_net {
                    if !request.extra_operations.is_empty() {
                        return Err("supply_net search builds its own operations".into());
                    }
                    crate::auto_router::plan_supply_with_layer_search(
                        &project,
                        &library,
                        &net,
                        &request.zone_ids,
                        request.search_inner_transitions,
                        |baseline, link| {
                            preview_board_changeset_for_project(
                                baseline,
                                &library,
                                &state.paths.root,
                                link,
                            )
                            .is_ok_and(|p| {
                                p.safe_to_apply
                                    && p.affected_nets.iter().any(|n| {
                                        n.net_name == net
                                            && n.after.as_ref().zip(n.before.as_ref()).is_some_and(
                                                |(a, b)| {
                                                    a.connected_segments > b.connected_segments
                                                },
                                            )
                                    })
                            })
                        },
                    )?
                } else {
                    validate_pour_stitch_extra_operations(&request.extra_operations, true)?;
                    let mut scratch = project.clone();
                    let reflow = ChangeSet {
                        id: "preview-island-reflow".into(),
                        author: "pcb-pour".into(),
                        rationale: None,
                        created_at: "preview".into(),
                        operations: request.extra_operations,
                    };
                    if !reflow.operations.is_empty() {
                        apply_changeset(&mut scratch, &reflow).map_err(|e| e.to_string())?;
                    }
                    let mut plan = crate::auto_router::build_island_stitch_changeset(
                        &scratch,
                        &library,
                        Some(&request.zone_ids),
                    )?;
                    prepend_pour_stitch_extra_operations(&mut plan, reflow.operations);
                    plan
                }
            }
        };
        let mut preview = preview_board_changeset_for_project(
            &project,
            &library,
            &state.paths.root,
            &plan.changeset,
        )?;
        let (candidate, revision) = crate::preview_candidates::register(
            &state,
            &project,
            &plan.changeset,
            preview.safe_to_apply,
        );
        preview.candidate_id = Some(candidate);
        preview.base_revision = Some(revision.to_string());
        Ok(PourStitchResponse {
            changeset: plan.changeset,
            trace_ids: plan.trace_ids,
            via_ids: plan.via_ids,
            skipped: plan.skipped,
            preview,
        })
    })
    .await;
    match job {
        Ok(Ok(response)) => (StatusCode::OK, Json(response)).into_response(),
        Ok(Err(error)) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(ErrorResponse { error }),
        )
            .into_response(),
        Err(error) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse {
                error: error.to_string(),
            }),
        )
            .into_response(),
    }
}

pub(crate) async fn stitch_pour_handler(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<PourStitchRequest>,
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
    if let Err(error) = validate_pour_stitch_extra_operations(&request.extra_operations, false) {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(ErrorResponse { error }),
        )
            .into_response();
    }
    // Build against a clone after the requested reflow/zone edits, so an added
    // zone may be selected in this request while read-only preview leaves the
    // original project untouched.
    let mut stitch_project = project.clone();
    if !request.extra_operations.is_empty() {
        let planning_changeset = ChangeSet {
            id: "pour-stitch-extra-planning".to_string(),
            author: "pcb-pour".to_string(),
            rationale: None,
            created_at: String::new(),
            operations: request.extra_operations.clone(),
        };
        if let Err(error) = apply_changeset(&mut stitch_project, &planning_changeset) {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(ErrorResponse {
                    error: error.to_string(),
                }),
            )
                .into_response();
        }
    }
    let mut plan =
        match build_pour_stitch_changeset(&stitch_project, &library, request.zone_ids.as_deref()) {
            Ok(plan) => plan,
            Err(error) => {
                return (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(ErrorResponse { error }),
                )
                    .into_response()
            }
        };
    if let Err(error) =
        omit_pour_stitch_generated_operations(&mut plan, &request.omit_generated_ids)
    {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(ErrorResponse { error }),
        )
            .into_response();
    }
    prepend_pour_stitch_extra_operations(&mut plan, request.extra_operations.clone());
    let preview = match preview_board_changeset_for_project(
        project,
        &library,
        &state.paths.root,
        &plan.changeset,
    ) {
        Ok(preview) => preview,
        Err(error) => {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(ErrorResponse { error }),
            )
                .into_response()
        }
    };
    if request.apply {
        let before = project.clone();
        if let Err(error) = apply_changeset(project, &plan.changeset) {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(ErrorResponse {
                    error: error.to_string(),
                }),
            )
                .into_response();
        }
        {
            let mut histories = state.project_history.write().await;
            histories.entry(id).or_default().record(
                before,
                project.clone(),
                plan.changeset.clone(),
            );
        }
        state.persist_project(project);
    }
    (
        StatusCode::OK,
        Json(PourStitchResponse {
            changeset: plan.changeset,
            trace_ids: plan.trace_ids,
            via_ids: plan.via_ids,
            skipped: plan.skipped,
            preview,
        }),
    )
        .into_response()
}

/// Create (or replace) a copper pour for a net on a layer. Uses the board
/// outline as the plane boundary, and removes that net's now-redundant tracks on
/// the poured layer (the plane connects its pads/vias; foreign copper is knocked
/// out by `clearance` at render/Gerber time). This is how a GND plane removes the
/// power-track shorts on a dense board.
pub(crate) async fn add_pour_handler(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(body): Json<PourRequest>,
) -> impl IntoResponse {
    let layer = {
        let l = body.layer.unwrap_or_default();
        let l = l.trim();
        if l.is_empty() {
            "back_copper".to_string()
        } else {
            l.to_string()
        }
    };
    let clearance = body.clearance.filter(|c| *c > 0.0).unwrap_or(2.5);
    let net = body.net.trim().to_string();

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
    if net.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(ErrorResponse {
                error: "net is required".to_string(),
            }),
        )
            .into_response();
    }

    let Some(board_outline) = board_outline_polygon(&project.board) else {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(ErrorResponse {
                error: "no board outline; set_board_outline first".to_string(),
            }),
        )
            .into_response();
    };

    let custom_outline = body.outline.is_some();
    let add_beside = custom_outline && body.keep_existing;
    let mut drawn_outline: Option<Vec<[f64; 2]>> = None;
    let outline = match body.outline {
        Some(outline) => {
            let outline: Vec<_> = outline
                .into_iter()
                .map(PourOutlinePoint::coordinates)
                .collect();
            drawn_outline = Some(outline.clone());
            match resolve_pour_outline(outline, &board_outline) {
                Ok(outline) => outline,
                Err(error) => {
                    return (
                        StatusCode::UNPROCESSABLE_ENTITY,
                        Json(ErrorResponse { error }),
                    )
                        .into_response()
                }
            }
        }
        None => board_outline,
    };

    let vertices = outline.len();
    // A zone drawn in the editor is one of possibly several on this net and
    // layer, as in KiCad. Otherwise a pour replaces the net's pour there.
    let zone_id = if add_beside {
        let base = format!("zone-{}-{}", net, layer);
        (1..)
            .map(|n| format!("{base}-{n}"))
            .find(|candidate| {
                project
                    .board
                    .zones
                    .iter()
                    .chain(project.board.unfilled_zones.iter())
                    .all(|zone| zone.id != *candidate)
            })
            .unwrap_or(base)
    } else {
        format!("zone-{}-{}", net, layer)
    };
    let zone = BoardZone {
        id: zone_id.clone(),
        layer: layer.clone(),
        net_name: net.clone(),
        outline,
        clearance,
        edge_clearance: body
            .edge_clearance
            .filter(|c| *c > 0.0)
            .unwrap_or(clearance),
        thermal_relief: body.thermal_relief.unwrap_or(true),
        spoke_width: body.spoke_width.filter(|w| *w > 0.0).unwrap_or(2.5),
    };
    let removable_trace_ids =
        redundant_pour_trace_ids(&project.board, &net, &layer, custom_outline);
    let removed_traces = removable_trace_ids.len();
    let mut operations = project
        .board
        .zones
        .iter()
        .filter(|existing| !add_beside && existing.net_name == net && existing.layer == layer)
        .map(|existing| ChangeSetOperation::RemoveBoardZone {
            zone_id: existing.id.clone(),
        })
        .collect::<Vec<_>>();
    operations.extend(
        removable_trace_ids
            .into_iter()
            .map(|trace_id| ChangeSetOperation::RemoveTrace { trace_id }),
    );
    operations.push(ChangeSetOperation::AddBoardZone { zone });
    let before = project.clone();
    let changeset = ChangeSet {
        id: format!("add-pour-{net}-{layer}"),
        author: "pcb-pour".to_string(),
        rationale: Some(format!("pour {net} on {layer}")),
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
    project
        .board
        .zone_drawn_outlines
        .retain(|drawn| drawn.zone_id != zone_id);
    if let Some(outline) = drawn_outline {
        project
            .board
            .zone_drawn_outlines
            .push(core_rs::ZoneDrawnOutline {
                zone_id: zone_id.clone(),
                outline,
            });
    }
    if body.unfilled {
        if let Err(error) = unfill_native_zones(project, Some(std::slice::from_ref(&zone_id))) {
            *project = before;
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(ErrorResponse { error }),
            )
                .into_response();
        }
    } else {
        let library = state.project_footprints(project).await;
        refill_native_zones(project, &library, Some(std::slice::from_ref(&zone_id)));
    }

    {
        let mut histories = state.project_history.write().await;
        histories
            .entry(id.clone())
            .or_default()
            .record(before, project.clone(), changeset);
    }
    state.persist_project(project);
    (
        StatusCode::OK,
        Json(PourResponse {
            zone_id,
            net,
            layer,
            clearance,
            vertices,
            removed_traces,
        }),
    )
        .into_response()
}

pub(super) fn redundant_pour_trace_ids(
    board: &Board,
    net: &str,
    layer: &str,
    custom_outline: bool,
) -> Vec<String> {
    // A custom island does not make remote same-net copper redundant. Keep all
    // authored tracks unless the pour covers the complete board.
    if custom_outline {
        return Vec::new();
    }
    board
        .traces
        .iter()
        .filter(|trace| trace.layer == layer && trace.net_name.as_deref() == Some(net))
        .map(|trace| trace.id.clone())
        .collect()
}

#[derive(Debug, Deserialize)]
pub(crate) struct RemovePourRequest {
    /// Net whose pour to remove.
    #[serde(default)]
    pub(crate) net: String,
    /// One zone to remove by ID; takes precedence over `net`/`layer`.
    #[serde(default)]
    pub(crate) zone_id: Option<String>,
    /// Layer to remove from; omit to remove the net's pour on every layer.
    pub(crate) layer: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct RemovePourResponse {
    pub(crate) removed: usize,
}

/// Remove a copper pour (does not restore the tracks the pour replaced; re-route
/// or undo for that). Matches by net, optionally narrowed to one layer.
pub(crate) async fn remove_pour_handler(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(body): Json<RemovePourRequest>,
) -> impl IntoResponse {
    let net = body.net.trim().to_string();
    let layer = body
        .layer
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty());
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
    // An unfilled zone has no copper and no ChangeSet presence; removing it
    // only drops its outline.
    if let Some(zone_id) = body.zone_id.as_ref().filter(|zone_id| {
        project
            .board
            .unfilled_zones
            .iter()
            .any(|zone| zone.id == **zone_id)
    }) {
        let before = project.clone();
        project
            .board
            .unfilled_zones
            .retain(|zone| zone.id != *zone_id);
        project
            .board
            .zone_drawn_outlines
            .retain(|drawn| drawn.zone_id != *zone_id);
        let changeset = ChangeSet {
            id: format!("remove-unfilled-zone-{zone_id}"),
            author: "pcb-pour".to_string(),
            rationale: Some(format!("remove unfilled zone {zone_id}")),
            created_at: String::new(),
            operations: Vec::new(),
        };
        state
            .project_history
            .write()
            .await
            .entry(id.clone())
            .or_default()
            .record(before, project.clone(), changeset);
        state.persist_project(project);
        return (StatusCode::OK, Json(RemovePourResponse { removed: 1 })).into_response();
    }
    let operations = project
        .board
        .zones
        .iter()
        .filter(|zone| {
            if let Some(zone_id) = &body.zone_id {
                return zone.id == *zone_id;
            }
            zone.net_name == net
                && layer
                    .as_deref()
                    .map(|value| value == zone.layer)
                    .unwrap_or(true)
        })
        .map(|zone| ChangeSetOperation::RemoveBoardZone {
            zone_id: zone.id.clone(),
        })
        .collect::<Vec<_>>();
    let removed = operations.len();
    if removed > 0 {
        let before = project.clone();
        let changeset = ChangeSet {
            id: format!("remove-pour-{net}"),
            author: "pcb-pour".to_string(),
            rationale: Some(format!("remove pour {net}")),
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
        let live: BTreeSet<String> = project
            .board
            .zones
            .iter()
            .map(|zone| zone.id.clone())
            .collect();
        project
            .board
            .zone_fills
            .retain(|fill| live.contains(&fill.zone_id));
        project
            .board
            .zone_drawn_outlines
            .retain(|drawn| live.contains(&drawn.zone_id));
        let mut histories = state.project_history.write().await;
        histories
            .entry(id.clone())
            .or_default()
            .record(before, project.clone(), changeset);
    }
    state.persist_project(project);
    (StatusCode::OK, Json(RemovePourResponse { removed })).into_response()
}

/// Flood the named native zones (every native zone when `zone_ids` is
/// `None`) against the board as it is now, and save each fill so the editor
/// draws it until the next explicit refill. Returns how many zones it filled.
pub(crate) fn refill_native_zones(
    project: &mut Project,
    library: &HashMap<String, ComponentFootprint>,
    zone_ids: Option<&[String]>,
) -> usize {
    let imported: BTreeSet<String> = project
        .board
        .imported_zone_fills
        .as_ref()
        .map(|source| {
            source
                .zones
                .iter()
                .map(|zone| zone.zone_id.clone())
                .collect()
        })
        .unwrap_or_default();
    let wanted = |id: &str| {
        !imported.contains(id) && zone_ids.is_none_or(|ids| ids.iter().any(|want| want == id))
    };
    // A drawn outline is cut to the board as it is now, so a refill after the
    // board edge moved floods the new board, as KiCad does.
    if let Some(board_outline) = board_outline_polygon(&project.board) {
        let drawn = project.board.zone_drawn_outlines.clone();
        for zone in project
            .board
            .zones
            .iter_mut()
            .filter(|zone| wanted(&zone.id))
        {
            if let Some(entry) = drawn.iter().find(|entry| entry.zone_id == zone.id) {
                if let Ok(outline) = resolve_pour_outline(entry.outline.clone(), &board_outline) {
                    zone.outline = outline;
                }
            }
        }
    }
    let fingerprints = crate::common::imported_zones::native_zone_fill_fingerprints(project);
    let model = build_board_render_model(project, library);
    let mut filled = 0;
    for pour in model.pours.into_iter().filter(|pour| wanted(&pour.id)) {
        let Some(fingerprint) = fingerprints.get(&pour.id).cloned() else {
            continue;
        };
        let zone_id = pour.id.clone();
        let snapshot = core_rs::ZoneFillSnapshot {
            zone_id: zone_id.clone(),
            fingerprint,
            geometry: serde_json::to_value(&pour).unwrap_or_default(),
        };
        project
            .board
            .zone_fills
            .retain(|fill| fill.zone_id != zone_id);
        project.board.zone_fills.push(snapshot);
        filled += 1;
    }
    // A removed zone's fill is not copper any more. An unfilled zone keeps
    // its drawing, to be filled again later.
    let live: BTreeSet<String> = project
        .board
        .zones
        .iter()
        .map(|zone| zone.id.clone())
        .collect();
    project
        .board
        .zone_fills
        .retain(|fill| live.contains(&fill.zone_id));
    let kept: BTreeSet<String> = live
        .iter()
        .cloned()
        .chain(
            project
                .board
                .unfilled_zones
                .iter()
                .map(|zone| zone.id.clone()),
        )
        .collect();
    project
        .board
        .zone_drawn_outlines
        .retain(|drawn| kept.contains(&drawn.zone_id));
    filled
}

/// Take the named native zones' copper out, keeping each outline (KiCad's
/// unfill). Every zone when `zone_ids` is `None`. Returns how many it took out.
pub(crate) fn unfill_native_zones(
    project: &mut Project,
    zone_ids: Option<&[String]>,
) -> Result<usize, String> {
    let imported: BTreeSet<String> = project
        .board
        .imported_zone_fills
        .as_ref()
        .map(|source| {
            source
                .zones
                .iter()
                .map(|zone| zone.zone_id.clone())
                .collect()
        })
        .unwrap_or_default();
    let parked: Vec<BoardZone> = project
        .board
        .zones
        .iter()
        .filter(|zone| !imported.contains(&zone.id))
        .filter(|zone| zone_ids.is_none_or(|ids| ids.contains(&zone.id)))
        .cloned()
        .collect();
    if parked.is_empty() {
        return Ok(0);
    }
    let changeset = ChangeSet {
        id: "unfill-zones".to_string(),
        author: "pcb-pour".to_string(),
        rationale: Some(format!("unfill {} zone(s)", parked.len())),
        created_at: String::new(),
        operations: parked
            .iter()
            .map(|zone| ChangeSetOperation::RemoveBoardZone {
                zone_id: zone.id.clone(),
            })
            .collect(),
    };
    apply_changeset(project, &changeset).map_err(|error| error.to_string())?;
    let ids: BTreeSet<String> = parked.iter().map(|zone| zone.id.clone()).collect();
    project
        .board
        .zone_fills
        .retain(|fill| !ids.contains(&fill.zone_id));
    let count = parked.len();
    project
        .board
        .unfilled_zones
        .retain(|zone| !ids.contains(&zone.id));
    project.board.unfilled_zones.extend(parked);
    Ok(count)
}

/// Put unfilled zones back among the board's zones, cut to the board as it is
/// now, ready to be flooded. Returns how many came back.
pub(super) fn restore_unfilled_zones(
    project: &mut Project,
    zone_ids: Option<&[String]>,
) -> Result<usize, String> {
    let wanted: Vec<BoardZone> = project
        .board
        .unfilled_zones
        .iter()
        .filter(|zone| zone_ids.is_none_or(|ids| ids.contains(&zone.id)))
        .cloned()
        .collect();
    if wanted.is_empty() {
        return Ok(0);
    }
    let board_outline = board_outline_polygon(&project.board);
    let operations = wanted
        .iter()
        .map(|zone| {
            let mut zone = zone.clone();
            if let (Some(board), Some(drawn)) = (
                board_outline.as_ref(),
                project
                    .board
                    .zone_drawn_outlines
                    .iter()
                    .find(|drawn| drawn.zone_id == zone.id),
            ) {
                zone.outline = resolve_pour_outline(drawn.outline.clone(), board)?;
            }
            Ok(ChangeSetOperation::AddBoardZone { zone })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let changeset = ChangeSet {
        id: "fill-unfilled-zones".to_string(),
        author: "pcb-pour".to_string(),
        rationale: Some(format!("fill {} unfilled zone(s)", wanted.len())),
        created_at: String::new(),
        operations,
    };
    apply_changeset(project, &changeset).map_err(|error| error.to_string())?;
    let ids: BTreeSet<String> = wanted.iter().map(|zone| zone.id.clone()).collect();
    project
        .board
        .unfilled_zones
        .retain(|zone| !ids.contains(&zone.id));
    Ok(wanted.len())
}

/// A zone outline drawn around (or across) the board edge is cut to the
/// board, the way KiCad floods only inside Edge.Cuts. The result must be one
/// polygon: a zone that would split into islands is refused.
fn clip_pour_outline_to_board(
    outline: &[[f64; 2]],
    board_outline: &[[f64; 2]],
) -> Result<Vec<[f64; 2]>, String> {
    use i_overlay::core::{fill_rule::FillRule, overlay::Overlay, overlay_rule::OverlayRule};
    use i_overlay::i_float::int::point::IntPoint;
    const SCALE: f64 = 1000.0;
    let ring = |points: &[[f64; 2]]| -> Vec<IntPoint<i64>> {
        let mut ring: Vec<_> = points
            .iter()
            .map(|p| IntPoint::new((p[0] * SCALE).round() as i64, (p[1] * SCALE).round() as i64))
            .collect();
        if crate::common::pour_geometry::contour_area2(&ring) < 0 {
            ring.reverse();
        }
        ring
    };
    let shapes =
        Overlay::from_subj_and_clip(&vec![vec![ring(outline)]], &vec![vec![ring(board_outline)]])
            .overlay(OverlayRule::Intersect, FillRule::NonZero);
    match shapes.as_slice() {
        [] => Err("pour outline does not overlap the board".to_string()),
        [shape] if shape.len() == 1 => Ok(shape[0]
            .iter()
            .map(|p| [p.x as f64 / SCALE, p.y as f64 / SCALE])
            .collect()),
        _ => Err("pour outline would split into separate pieces on this board".to_string()),
    }
}

/// Put each corner of a cut outline exactly where the board edge is. The cut
/// is computed on a 0.001-unit grid, so a corner on a slanted board edge lands
/// a hair off it, and the outline checks would read that as outside. Board
/// corners snap to themselves and corners on an axis-aligned edge onto it; a
/// corner on a slanted edge sits 0.001 unit (0.1 µm) inside it.
fn settle_on_board_edge(points: Vec<[f64; 2]>, board: &[[f64; 2]]) -> Vec<[f64; 2]> {
    const NEAR: f64 = 0.01;
    const INSET: f64 = 0.001;
    points
        .into_iter()
        .map(|point| {
            if let Some(corner) = board
                .iter()
                .find(|corner| (corner[0] - point[0]).hypot(corner[1] - point[1]) <= NEAR)
            {
                return *corner;
            }
            let nearest = (0..board.len())
                .map(|index| (board[index], board[(index + 1) % board.len()]))
                .map(|(a, b)| {
                    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                    let length2 = dx * dx + dy * dy;
                    let t = if length2 > 0.0 {
                        (((point[0] - a[0]) * dx + (point[1] - a[1]) * dy) / length2)
                            .clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let foot = [a[0] + dx * t, a[1] + dy * t];
                    ((foot[0] - point[0]).hypot(foot[1] - point[1]), a, b, foot)
                })
                .min_by(|left, right| left.0.total_cmp(&right.0));
            let Some((distance, a, b, foot)) = nearest else {
                return point;
            };
            if distance > NEAR {
                return point;
            }
            if (a[0] - b[0]).abs() < 1e-12 {
                return [a[0], point[1]];
            }
            if (a[1] - b[1]).abs() < 1e-12 {
                return [point[0], a[1]];
            }
            let length = (b[0] - a[0]).hypot(b[1] - a[1]);
            let normal = [-(b[1] - a[1]) / length, (b[0] - a[0]) / length];
            let inward = [foot[0] + normal[0] * INSET, foot[1] + normal[1] * INSET];
            if point_in_polygon(inward[0], inward[1], board) {
                inward
            } else {
                [foot[0] - normal[0] * INSET, foot[1] - normal[1] * INSET]
            }
        })
        .collect()
}

/// Validate a drawn zone outline, cutting it to the board when it reaches
/// past the edge.
pub(super) fn resolve_pour_outline(
    outline: Vec<[f64; 2]>,
    board_outline: &[[f64; 2]],
) -> Result<Vec<[f64; 2]>, String> {
    match validate_pour_outline(&outline, board_outline) {
        Ok(()) => Ok(outline),
        Err(error) if error.contains("inside the board outline") => {
            let clipped = settle_on_board_edge(
                clip_pour_outline_to_board(&outline, board_outline)?,
                board_outline,
            );
            validate_pour_outline(&clipped, board_outline)?;
            Ok(clipped)
        }
        Err(error) => Err(error),
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct FillPoursRequest {
    /// Zones to refill; omitted refills every native zone (KiCad's B).
    /// A named unfilled zone is filled again.
    #[serde(default)]
    pub(crate) zone_ids: Option<Vec<String>>,
    /// Also fill every unfilled zone again.
    #[serde(default)]
    pub(crate) include_unfilled: bool,
}

#[derive(Debug, Deserialize)]
pub(crate) struct UnfillPoursRequest {
    /// Zones to unfill; omitted unfills every native zone.
    #[serde(default)]
    pub(crate) zone_ids: Option<Vec<String>>,
}

#[derive(Debug, Serialize)]
pub(crate) struct UnfillPoursResponse {
    pub(crate) unfilled: usize,
    pub(crate) board: Board,
}

/// Take zones' copper out while keeping their outlines (KiCad's Unfill).
pub(crate) async fn unfill_pours_handler(
    Path(id): Path<String>,
    State(state): State<AppState>,
    axum::extract::Query(guard): axum::extract::Query<crate::projects::undo::EditGuard>,
    Json(body): Json<UnfillPoursRequest>,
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
    if let Some(error) = guard.stale(project) {
        return error;
    }
    let mut draft = guard.preview_pour.then(|| project.clone());
    let project = draft.as_mut().unwrap_or(project);
    let before = project.clone();
    let unfilled = match unfill_native_zones(project, body.zone_ids.as_deref()) {
        Ok(count) => count,
        Err(error) => {
            *project = before;
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(ErrorResponse { error }),
            )
                .into_response();
        }
    };
    if !guard.preview_pour && unfilled > 0 {
        let changeset = ChangeSet {
            id: "unfill-zones".to_string(),
            author: "pcb-pour".to_string(),
            rationale: Some(format!("unfill {unfilled} zone(s)")),
            created_at: String::new(),
            operations: Vec::new(),
        };
        state
            .project_history
            .write()
            .await
            .entry(id.clone())
            .or_default()
            .record(before, project.clone(), changeset);
        state.persist_project(project);
    }
    (
        StatusCode::OK,
        Json(UnfillPoursResponse {
            unfilled,
            board: project.board.clone(),
        }),
    )
        .into_response()
}

#[derive(Debug, Serialize)]
pub(crate) struct FillPoursResponse {
    pub(crate) filled: usize,
    pub(crate) board: Board,
}

pub(crate) async fn fill_pours_handler(
    Path(id): Path<String>,
    State(state): State<AppState>,
    axum::extract::Query(guard): axum::extract::Query<crate::projects::undo::EditGuard>,
    Json(body): Json<FillPoursRequest>,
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
    if let Some(error) = guard.stale(project) {
        return error;
    }
    let mut draft = guard.preview_pour.then(|| project.clone());
    let project = draft.as_mut().unwrap_or(project);
    let library = state.project_footprints(project).await;
    let before = project.clone();
    // B fills the board's zones; an unfilled zone is only filled again when
    // it is named (or `include_unfilled` asks for all of them).
    let restore_ids = if body.include_unfilled {
        None
    } else {
        body.zone_ids.as_deref()
    };
    let restored = if body.include_unfilled || body.zone_ids.is_some() {
        match restore_unfilled_zones(project, restore_ids) {
            Ok(count) => count,
            Err(error) => {
                *project = before;
                return (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(ErrorResponse { error }),
                )
                    .into_response();
            }
        }
    } else {
        0
    };
    let filled = refill_native_zones(project, &library, body.zone_ids.as_deref());
    if !guard.preview_pour && (restored > 0 || project.board.zone_fills != before.board.zone_fills) {
        let changeset = ChangeSet {
            id: "fill-zones".to_string(),
            author: "pcb-pour".to_string(),
            rationale: Some(format!("refill {filled} zone(s)")),
            created_at: String::new(),
            operations: Vec::new(),
        };
        state
            .project_history
            .write()
            .await
            .entry(id.clone())
            .or_default()
            .record(before, project.clone(), changeset);
        state.persist_project(project);
    }
    (
        StatusCode::OK,
        Json(FillPoursResponse {
            filled,
            board: project.board.clone(),
        }),
    )
        .into_response()
}

#[derive(Debug, Deserialize)]
pub(crate) struct UpdatePourRequest {
    pub(crate) zone_id: String,
    #[serde(default)]
    pub(crate) outline: Option<Vec<PourOutlinePoint>>,
    #[serde(default)]
    pub(crate) net: Option<String>,
    #[serde(default)]
    pub(crate) layer: Option<String>,
    #[serde(default)]
    pub(crate) clearance: Option<f64>,
    #[serde(default)]
    pub(crate) edge_clearance: Option<f64>,
    #[serde(default)]
    pub(crate) thermal_relief: Option<bool>,
    #[serde(default)]
    pub(crate) spoke_width: Option<f64>,
}

#[derive(Debug, Serialize)]
pub(crate) struct UpdatePourResponse {
    pub(crate) zone: BoardZone,
    pub(crate) board: Board,
}

/// Edit one zone's outline or properties and refill it, as KiCad refills a
/// zone when its properties dialog is accepted.
pub(crate) async fn update_pour_handler(
    Path(id): Path<String>,
    State(state): State<AppState>,
    axum::extract::Query(guard): axum::extract::Query<crate::projects::undo::EditGuard>,
    Json(body): Json<UpdatePourRequest>,
) -> impl IntoResponse {
    let refuse =
        |status: StatusCode, error: String| (status, Json(ErrorResponse { error })).into_response();
    let mut projects = state.projects.write().await;
    let Some(project) = projects.get_mut(&id) else {
        return refuse(StatusCode::NOT_FOUND, format!("project not found: {id}"));
    };
    if let Some(error) = guard.stale(project) {
        return error;
    }
    let mut draft = guard.preview_pour.then(|| project.clone());
    let project = draft.as_mut().unwrap_or(project);
    let parked = project
        .board
        .unfilled_zones
        .iter()
        .any(|zone| zone.id == body.zone_id);
    let Some(existing) = project
        .board
        .zones
        .iter()
        .chain(project.board.unfilled_zones.iter())
        .find(|zone| zone.id == body.zone_id)
        .cloned()
    else {
        return refuse(
            StatusCode::NOT_FOUND,
            format!("zone not found: {}", body.zone_id),
        );
    };
    if project
        .board
        .imported_zone_fills
        .as_ref()
        .is_some_and(|source| source.zones.iter().any(|zone| zone.zone_id == existing.id))
    {
        return refuse(
            StatusCode::UNPROCESSABLE_ENTITY,
            "a KiCad-saved zone is edited in KiCad, not refilled here".to_string(),
        );
    }
    let mut zone = existing.clone();
    let mut drawn_outline: Option<Vec<[f64; 2]>> = None;
    if let Some(outline) = body.outline {
        let Some(board_outline) = board_outline_polygon(&project.board) else {
            return refuse(
                StatusCode::UNPROCESSABLE_ENTITY,
                "no board outline; set_board_outline first".to_string(),
            );
        };
        let outline: Vec<[f64; 2]> = outline
            .into_iter()
            .map(PourOutlinePoint::coordinates)
            .collect();
        match resolve_pour_outline(outline.clone(), &board_outline) {
            Ok(clipped) => {
                zone.outline = clipped;
                drawn_outline = Some(outline);
            }
            Err(error) => return refuse(StatusCode::UNPROCESSABLE_ENTITY, error),
        }
    }
    if let Some(net) = body
        .net
        .map(|net| net.trim().to_string())
        .filter(|net| !net.is_empty())
    {
        zone.net_name = net;
    }
    if let Some(layer) = body
        .layer
        .map(|layer| layer.trim().to_string())
        .filter(|layer| !layer.is_empty())
    {
        if !copper_layers(project.board.layer_count).contains(&layer) {
            return refuse(
                StatusCode::UNPROCESSABLE_ENTITY,
                format!("{layer} is not a copper layer in this board stackup"),
            );
        }
        zone.layer = layer;
    }
    if let Some(clearance) = body
        .clearance
        .filter(|value| value.is_finite() && *value > 0.0)
    {
        zone.clearance = clearance;
    }
    if let Some(edge) = body
        .edge_clearance
        .filter(|value| value.is_finite() && *value >= 0.0)
    {
        zone.edge_clearance = edge;
    }
    if let Some(thermal) = body.thermal_relief {
        zone.thermal_relief = thermal;
    }
    if let Some(width) = body
        .spoke_width
        .filter(|value| value.is_finite() && *value > 0.0)
    {
        zone.spoke_width = width;
    }
    let before = project.clone();
    if parked {
        // Outline and settings change; it stays unfilled, pouring nothing.
        if let Some(slot) = project
            .board
            .unfilled_zones
            .iter_mut()
            .find(|candidate| candidate.id == zone.id)
        {
            *slot = zone.clone();
        }
        if let Some(outline) = drawn_outline {
            project
                .board
                .zone_drawn_outlines
                .retain(|drawn| drawn.zone_id != zone.id);
            project
                .board
                .zone_drawn_outlines
                .push(core_rs::ZoneDrawnOutline {
                    zone_id: zone.id.clone(),
                    outline,
                });
        }
        let changeset = ChangeSet {
            id: format!("update-unfilled-zone-{}", zone.id),
            author: "pcb-pour".to_string(),
            rationale: Some(format!("edit unfilled zone {}", zone.id)),
            created_at: String::new(),
            operations: Vec::new(),
        };
        if !guard.preview_pour {
            state
                .project_history
                .write()
                .await
                .entry(id.clone())
                .or_default()
                .record(before, project.clone(), changeset);
            state.persist_project(project);
        }
        return (
            StatusCode::OK,
            Json(UpdatePourResponse {
                zone,
                board: project.board.clone(),
            }),
        )
            .into_response();
    }
    let changeset = ChangeSet {
        id: format!("update-pour-{}", zone.id),
        author: "pcb-pour".to_string(),
        rationale: Some(format!("edit zone {}", zone.id)),
        created_at: String::new(),
        operations: vec![
            ChangeSetOperation::RemoveBoardZone {
                zone_id: existing.id.clone(),
            },
            ChangeSetOperation::AddBoardZone { zone: zone.clone() },
        ],
    };
    if let Err(error) = apply_changeset(project, &changeset) {
        return refuse(StatusCode::UNPROCESSABLE_ENTITY, error.to_string());
    }
    // Keep the zone where it was in the list rather than moving it last.
    if let Some(index) = before
        .board
        .zones
        .iter()
        .position(|candidate| candidate.id == zone.id)
    {
        if let Some(current) = project
            .board
            .zones
            .iter()
            .position(|candidate| candidate.id == zone.id)
        {
            let moved = project.board.zones.remove(current);
            project
                .board
                .zones
                .insert(index.min(project.board.zones.len()), moved);
        }
    }
    if let Some(outline) = drawn_outline {
        project
            .board
            .zone_drawn_outlines
            .retain(|drawn| drawn.zone_id != zone.id);
        project
            .board
            .zone_drawn_outlines
            .push(core_rs::ZoneDrawnOutline {
                zone_id: zone.id.clone(),
                outline,
            });
    }
    let library = state.project_footprints(project).await;
    refill_native_zones(project, &library, Some(&[zone.id.clone()]));
    if !guard.preview_pour {
        state
            .project_history
            .write()
            .await
            .entry(id.clone())
            .or_default()
            .record(before, project.clone(), changeset);
        state.persist_project(project);
    }
    (
        StatusCode::OK,
        Json(UpdatePourResponse {
            zone,
            board: project.board.clone(),
        }),
    )
        .into_response()
}

// ── P4: compact auto-placement ───────────────────────────────────────
