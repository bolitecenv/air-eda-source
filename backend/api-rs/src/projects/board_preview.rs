//! Read-only board and placement previews, guards, and regression metrics.
use crate::auth::State;
use crate::common::connectivity::{board_connectivity, BoardConnectivity};
use crate::common::drc::*;
use crate::common::footprint::{
    courtyard_bounds, resolve_board_pads, resolve_part_geometry, resolved_courtyard_corners,
};
use crate::common::geometry::{board_outline_polygon, point_in_polygon, point_segment_distance};
use crate::common::signal_power::{analyze_usb_signal_integrity_with_library, DiffPairMeasurement};
use crate::{AppState, ComponentFootprint, ErrorResponse};
use axum::{extract::Path, http::StatusCode, response::IntoResponse, Json};
use core_rs::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Dry-run a bounded manual-copper/placement ChangeSet.  This deliberately works on a
/// clone: it must not create history, persist, or otherwise change editor state.
pub(crate) async fn preview_board_changeset(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(changeset): Json<ChangeSet>,
) -> impl IntoResponse {
    let Some(snapshot) = state.projects.read().await.get(&id).cloned() else {
        return (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("project not found: {id}"),
            }),
        )
            .into_response();
    };
    let project = &snapshot;
    let library = state.project_footprints(project).await;
    match preview_board_changeset_for_project(project, &library, &state.paths.root, &changeset) {
        Ok(mut response) => {
            let (candidate_id, base_revision) = crate::preview_candidates::register(
                &state,
                project,
                &changeset,
                response.safe_to_apply,
            );
            response.candidate_id = Some(candidate_id);
            response.base_revision = Some(base_revision.to_string());
            (StatusCode::OK, Json(response)).into_response()
        }
        Err(error) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(ErrorResponse { error }),
        )
            .into_response(),
    }
}

/// Preview placement and negotiated routing as one clone-only candidate. This
/// is intentionally separate from `auto_route`: a client can review the exact
/// moves and generated copper against the original board before applying the
/// returned ChangeSet through the ordinary preview/apply gates.
#[derive(Debug, Deserialize)]
pub(crate) struct PreviewPlacementAutorouteRequest {
    pub(crate) operations: Vec<ChangeSetOperation>,
    #[serde(default)]
    pub(crate) nets: Option<Vec<String>>,
    /// Route these nets one at a time, in this order, retaining each successful
    /// result as an obstacle for the next route. This is useful when the
    /// global rip-up ordering repeatedly fails to converge on dense boards.
    #[serde(default)]
    pub(crate) net_order: Option<Vec<String>>,
    #[serde(default)]
    pub(crate) max_iterations: Option<usize>,
}

#[derive(Debug)]
pub(crate) enum PreviewWorkerError {
    TimedOut,
    Failed(tokio::task::JoinError),
}

/// Runs each clone-only routing preview away from async workers. The drop
/// guard signals only this preview if the handler is cancelled or times out.
pub(crate) async fn run_preview_worker<T, F>(
    deadline: std::time::Duration,
    work: F,
) -> Result<T, PreviewWorkerError>
where
    T: Send + 'static,
    F: FnOnce(std::sync::Arc<std::sync::atomic::AtomicBool>) -> T + Send + 'static,
{
    struct CancelOnDrop(std::sync::Arc<std::sync::atomic::AtomicBool>);
    impl Drop for CancelOnDrop {
        fn drop(&mut self) {
            self.0.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let _cancel_on_drop = CancelOnDrop(cancel.clone());
    let task = tokio::task::spawn_blocking(move || work(cancel));
    match tokio::time::timeout(deadline, task).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(error)) => Err(PreviewWorkerError::Failed(error)),
        Err(_) => Err(PreviewWorkerError::TimedOut),
    }
}

pub(crate) async fn preview_placement_autoroute(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<PreviewPlacementAutorouteRequest>,
) -> impl IntoResponse {
    if request.operations.is_empty()
        || request
            .operations
            .iter()
            .any(|op| !matches!(op, ChangeSetOperation::MovePart { .. }))
    {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(ErrorResponse {
                error: "placement autoroute preview accepts one or more move_part operations only"
                    .into(),
            }),
        )
            .into_response();
    }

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
    let before = project.clone();
    drop(projects);
    let library = state.project_footprints(&before).await;
    let mut candidate = before.clone();
    let placement = ChangeSet {
        id: format!("preview-placement-{id}"),
        author: "preview".into(),
        operations: request.operations.clone(),
        rationale: Some("clone-only placement plus autoroute preview".into()),
        created_at: "preview".into(),
    };
    if let Err(error) = apply_changeset(&mut candidate, &placement) {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(ErrorResponse {
                error: error.to_string(),
            }),
        )
            .into_response();
    }

    let route_library = library.clone();
    let route_project_id = id.clone();
    let ordered_net_names = request.net_order.clone();
    let route_order = request.net_order.clone();
    let route_nets = request.nets.clone();
    let route_iterations = request.max_iterations.unwrap_or(1).clamp(1, 8);
    let routing = run_preview_worker(std::time::Duration::from_secs(120), move |route_cancel| {
        let mut candidate = candidate;
        let library = route_library;
        let layer_count = candidate.board.layer_count;
        let reporter = crate::auto_router::ProgressReporter::new(None, route_project_id)
            .with_cancel(route_cancel);
        let route = if let Some(net_order) = route_order {
            let mut total = serde_json::json!({
                "nets_routed": 0,
                "traces_created": 0,
                "vias_created": 0,
                "wirelength": 0.0,
                "remaining_shorts": 0,
                "unrouted_connections": [],
                "unresolved_pins": [],
                "skipped_parts": [],
            });
            let mut unique = BTreeSet::new();
            for net_name in net_order
                .into_iter()
                .filter(|name| unique.insert(name.clone()))
            {
                if reporter.is_cancelled() {
                    break;
                }
                let net_filter = BTreeSet::from([net_name]);
                let result = crate::auto_router::autoroute_project(
                    &mut candidate,
                    &library,
                    Some(&net_filter),
                    "front_copper",
                    crate::auto_router::RouteMode::Astar,
                    true,
                    true,
                    1,
                    Some(layer_count),
                    None,
                    &reporter,
                );
                total["nets_routed"] = serde_json::json!(
                    total["nets_routed"].as_u64().unwrap_or(0) + result.nets_routed as u64
                );
                total["traces_created"] = serde_json::json!(
                    total["traces_created"].as_u64().unwrap_or(0) + result.traces_created as u64
                );
                total["vias_created"] = serde_json::json!(
                    total["vias_created"].as_u64().unwrap_or(0) + result.vias_created as u64
                );
                total["wirelength"] = serde_json::json!(
                    total["wirelength"].as_f64().unwrap_or(0.0) + result.wirelength
                );
                total["remaining_shorts"] = serde_json::json!(result.remaining_shorts);
                if let Some(unrouted) = total["unrouted_connections"].as_array_mut() {
                    unrouted.extend(
                        serde_json::to_value(result.unrouted_connections)
                            .unwrap_or_default()
                            .as_array()
                            .cloned()
                            .unwrap_or_default(),
                    );
                }
                total["unresolved_pins"] = serde_json::json!(result.unresolved_pins);
                total["skipped_parts"] = serde_json::json!(result.skipped_parts);
            }
            total
        } else {
            let net_filter = route_nets.map(|names| names.into_iter().collect::<BTreeSet<_>>());
            let route = crate::auto_router::autoroute_project(
                &mut candidate,
                &library,
                net_filter.as_ref(),
                "front_copper",
                crate::auto_router::RouteMode::Astar,
                true,
                true,
                route_iterations,
                Some(layer_count),
                None,
                &reporter,
            );
            serde_json::json!({
                "nets_routed": route.nets_routed,
                "traces_created": route.traces_created,
                "vias_created": route.vias_created,
                "wirelength": route.wirelength,
                "remaining_shorts": route.remaining_shorts,
                "unrouted_connections": route.unrouted_connections,
                "unresolved_pins": route.unresolved_pins,
                "skipped_parts": route.skipped_parts,
            })
        };

        (candidate, route)
    });
    let (candidate, mut route) = match routing.await {
        Ok(result) => result,
        Err(PreviewWorkerError::Failed(error)) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse {
                    error: format!("placement autoroute worker failed: {error}"),
                }),
            )
                .into_response();
        }
        Err(PreviewWorkerError::TimedOut) => {
            return (StatusCode::REQUEST_TIMEOUT, Json(ErrorResponse {
                error: "placement autoroute preview exceeded 120 seconds; cancellation requested, no candidate was registered".into(),
            })).into_response();
        }
    };

    if let Some(net_order) = ordered_net_names {
        let selected: BTreeSet<_> = net_order.into_iter().collect();
        let connectivity = crate::common::connectivity::board_connectivity(&candidate, &library);
        route["nets_routed"] = serde_json::json!(connectivity
            .nets
            .iter()
            .filter(|net| selected.contains(&net.net_name)
                && net.required_segments > 0
                && net.connected_segments == net.required_segments)
            .count());
        route["traces_created"] = serde_json::json!(candidate
            .board
            .traces
            .iter()
            .filter(|trace| !before.board.traces.iter().any(|old| old.id == trace.id))
            .count());
        route["vias_created"] = serde_json::json!(candidate
            .board
            .vias
            .iter()
            .filter(|via| !before.board.vias.iter().any(|old| old.id == via.id))
            .count());
        route["wirelength"] = serde_json::json!(candidate
            .board
            .traces
            .iter()
            .filter(|trace| !before.board.traces.iter().any(|old| old.id == trace.id))
            .map(|trace| (trace.x2 - trace.x1).hypot(trace.y2 - trace.y1))
            .sum::<f64>());
        // The exact changeset preview is the authority for clearance/shorts;
        // individual router passes cannot safely aggregate that board-wide value.
        route["remaining_shorts"] = serde_json::Value::Null;
        route["unrouted_connections"] = serde_json::json!(connectivity
            .open_connections
            .iter()
            .filter(|connection| selected.contains(&connection.net_name))
            .collect::<Vec<_>>());
    }

    let mut operations = request.operations;
    operations.extend(board_copper_diff_operations(&before, &candidate));

    let changeset = ChangeSet {
        id: format!("preview-placement-route-{id}"),
        author: "preview".into(),
        operations: operations.clone(),
        rationale: Some("exact clone-only placement and autoroute candidate".into()),
        created_at: "preview".into(),
    };
    let operation_values = operations
        .iter()
        .map(|operation| {
            let mut value = serde_json::to_value(operation).unwrap_or_default();
            if let Some(fields) = value.as_object_mut() {
                fields.retain(|_, field| !field.is_null());
            }
            value
        })
        .collect::<Vec<_>>();
    match preview_board_changeset_for_project(&before, &library, &state.paths.root, &changeset) {
        Ok(mut preview) => {
            let (candidate_id, base_revision) = crate::preview_candidates::register(
                &state,
                &before,
                &changeset,
                preview.safe_to_apply,
            );
            preview.candidate_id = Some(candidate_id);
            preview.base_revision = Some(base_revision.to_string());
            (
                StatusCode::OK,
                Json(serde_json::json!({
                    "preview": preview,
                    "operations": operation_values,
                    "route": route
                })),
            )
                .into_response()
        }
        Err(error) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(serde_json::json!({
                "error": error,
                "operations": operation_values,
                "route": route,
            })),
        )
            .into_response(),
    }
}

/// Explicit remove-first operations that turn `before`'s traces and vias into
/// `after`'s: every changed or vanished object is removed, every new or changed
/// one added. Placement operations are the caller's to prepend.
pub(crate) use crate::board::candidate_diff::board_copper_diff_operations;

/// Shared clone-only implementation for manual copper/placement previews.  Route
/// previews use this too, so they receive the exact same DRC and connectivity
/// delta without creating history or persisting a project.
pub(crate) fn preview_board_changeset_for_project(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    root: &std::path::Path,
    changeset: &ChangeSet,
) -> Result<BoardChangeSetPreviewResponse, String> {
    preview_board_changeset_impl(project, library, root, changeset, false)
}
/// Only the computation adapter calls this after checking every placement
/// against the expanded schematic. All DRC and progress gates remain shared.
#[allow(dead_code)]
pub(crate) fn preview_board_computation_for_project(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    root: &std::path::Path,
    changeset: &ChangeSet,
    allow_new_parts: bool,
) -> Result<BoardChangeSetPreviewResponse, String> {
    preview_board_changeset_impl(project, library, root, changeset, allow_new_parts)
}
fn preview_board_changeset_impl(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    root: &std::path::Path,
    changeset: &ChangeSet,
    allow_new_parts: bool,
) -> Result<BoardChangeSetPreviewResponse, String> {
    if changeset.operations.iter().any(|operation| {
        !matches!(
            operation,
            ChangeSetOperation::AddTrace { .. }
                | ChangeSetOperation::RemoveTrace { .. }
                | ChangeSetOperation::AddVia { .. }
                | ChangeSetOperation::RemoveVia { .. }
                | ChangeSetOperation::MovePart { .. }
                | ChangeSetOperation::PlacePart { .. }
                | ChangeSetOperation::AddBoardZone { .. }
                | ChangeSetOperation::RemoveBoardZone { .. }
                | ChangeSetOperation::SetBoardSilkscreenPolicy { .. }
                | ChangeSetOperation::SetBoardSoldermaskExpansion { .. }
                | ChangeSetOperation::SetPartSoldermaskExpansion { .. }
                | ChangeSetOperation::SetBoardMaskGraphics { .. }
                | ChangeSetOperation::SetBoardTexts { .. }
                | ChangeSetOperation::SetBoardOutline { .. }
                | ChangeSetOperation::SetPartLock { .. }
                | ChangeSetOperation::SetBoardTerritory { .. }
                | ChangeSetOperation::RemoveBoardTerritory { .. }
                | ChangeSetOperation::AddBoardKeepout { .. }
                | ChangeSetOperation::RemoveBoardKeepout { .. }
                | ChangeSetOperation::SetPlacementGroup { .. }
                | ChangeSetOperation::RemovePlacementGroup { .. }
        )
    }) {
        return Err(
            "board changeset preview permits only add_trace, remove_trace, add_via, remove_via, move_part, place_part (existing identity only), add_board_zone, remove_board_zone, set_board_silkscreen_policy, set_board_soldermask_expansion, set_board_mask_graphics, set_board_texts, set_board_outline, set_part_lock, add_board_keepout, remove_board_keepout, set_placement_group and remove_placement_group"
                .into(),
        );
    }
    guard_preview_operations(project, changeset)?;
    for operation in &changeset.operations {
        if let ChangeSetOperation::PlacePart { part } = operation {
            let old = project.board.parts.iter().find(|p| p.id == part.id);
            if let Some(old) = old {
                if old.component_id != part.component_id
                    || old.component_path != part.component_path
                    || old.source_key != part.source_key
                    || old.refdes != part.refdes
                {
                    return Err(
                        "place_part preview must preserve the physical component identity".into(),
                    );
                }
            } else if !allow_new_parts {
                return Err(format!(
                    "place_part preview requires an existing part: {}",
                    part.id
                ));
            }
            if !part.x.is_finite()
                || !part.y.is_finite()
                || !part.rotation.is_finite()
                || !matches!(part.layer.as_str(), "front" | "back")
            {
                return Err(
                    "place_part preview requires finite coordinates and front/back layer".into(),
                );
            }
            let pin_set = |reference: &str| -> Result<BTreeSet<String>, String> {
                let geometry = crate::common::footprint::resolve_part_geometry(reference, library)
                    .ok_or_else(|| format!("unresolved footprint: {reference}"))?;
                let pins = geometry
                    .pads
                    .into_iter()
                    .map(|p| p.pin)
                    .collect::<BTreeSet<_>>();
                if pins.is_empty() {
                    return Err(format!("footprint has no pads: {reference}"));
                }
                Ok(pins)
            };
            let new_pins = pin_set(&part.footprint_ref)?;
            if old
                .map(|old| pin_set(&old.footprint_ref))
                .transpose()?
                .is_some_and(|pins| pins != new_pins)
            {
                return Err("place_part preview requires the same physical pad-number set; review schematic pin remapping separately".into());
            }
        }
    }

    guard_preview_board_ids(project, changeset)?;
    let before_connectivity = board_connectivity(project, library);
    let before_issues = board_preview_issues(project, library, root, &before_connectivity);
    let mut candidate = project.clone();
    apply_changeset(&mut candidate, changeset).map_err(|error| error.to_string())?;
    let after_connectivity = board_connectivity(&candidate, library);
    let mut after_issues = board_preview_issues(&candidate, library, root, &after_connectivity);
    let mut affected_nets = preview_affected_nets(project, library, changeset);
    // A foreign track or via can sever a zone-fed net which the changeset
    // never names. The visible unrouted DRC list is capped, so it cannot be
    // the safety gate for those implicit copper changes.
    for issue in
        preview_connectivity_regressions(&before_connectivity.nets, &after_connectivity.nets)
    {
        if let Some(location) = &issue.location {
            if let Some(name) = &location.net_name {
                affected_nets.insert(name.clone());
            }
        }
        after_issues.push(issue);
    }
    let affected_net_names = affected_nets.clone();
    let before_signal =
        analyze_usb_signal_integrity_with_library(project, &before_connectivity, library);
    let after_signal =
        analyze_usb_signal_integrity_with_library(&candidate, &after_connectivity, library);
    let diff_pair_metrics = preview_diff_pair_metrics(
        project,
        &affected_net_names,
        &before_signal,
        &after_signal,
        &before_connectivity,
        &after_connectivity,
    );
    let new_signal_issues = diff_pair_metrics
        .iter()
        .flat_map(|pair| pair.new_signal_issues.clone())
        .collect::<Vec<_>>();
    let new_issues = new_issues(&before_issues, &after_issues);
    let affected_nets: Vec<_> = affected_nets
        .into_iter()
        .map(|net_name| AffectedNetPreview {
            retired_copper_net: fully_removed_orphan_copper(project, &candidate, &net_name),
            before: before_connectivity
                .nets
                .iter()
                .find(|net| net.net_name == net_name)
                .cloned(),
            after: after_connectivity
                .nets
                .iter()
                .find(|net| net.net_name == net_name)
                .cloned(),
            remaining_open_connections: after_connectivity
                .open_connections
                .iter()
                .filter(|connection| connection.net_name == net_name)
                .cloned()
                .collect(),
            net_name,
        })
        .collect();
    let regression_issues = regression_issues(
        &new_issues,
        &before_issues,
        &after_issues,
        &affected_nets,
        &before_connectivity.nets,
        &after_connectivity.nets,
    );
    let connectivity_non_regressing = connectivity_non_regressing(&affected_nets);
    let moved_parts = moved_parts_preview(project, &candidate, library, changeset);
    let placement_delta = if !moved_parts.is_empty() {
        let before_pa = crate::board::analyze_board_placement(project, library);
        let after_pa = crate::board::analyze_board_placement(&candidate, library);
        Some(PlacementDeltaPreview {
            total_hpwl_before_mm: before_pa.summary.total_hpwl_mm,
            total_hpwl_after_mm: after_pa.summary.total_hpwl_mm,
            signal_hpwl_before_mm: before_pa.summary.signal_hpwl_mm,
            signal_hpwl_after_mm: after_pa.summary.signal_hpwl_mm,
            ratsnest_crossings_before: before_pa.summary.ratsnest_crossings,
            ratsnest_crossings_after: after_pa.summary.ratsnest_crossings,
            worst_decoupling_before_mm: before_pa.summary.worst_decoupling_mm,
            worst_decoupling_after_mm: after_pa.summary.worst_decoupling_mm,
            tight_courtyard_pairs: after_pa.tight_courtyard_pairs,
            edge_clearances: after_pa.edge_clearances,
        })
    } else {
        None
    };
    Ok(BoardChangeSetPreviewResponse {
        candidate_id: None,
        base_revision: None,
        moved_parts,
        placement_delta,
        would_apply: true,
        before_issue_counts: issue_counts(&before_issues),
        after_issue_counts: issue_counts(&after_issues),
        new_issue_count: new_issues.len(),
        new_issues,
        regression_issue_count: regression_issues.len(),
        safe_to_apply: connectivity_non_regressing
            && regression_issues.is_empty()
            && new_signal_issues.is_empty(),
        regression_issues,
        affected_nets,
        diff_pair_metrics,
        silkscreen_change: changeset
            .operations
            .iter()
            .any(|op| {
                matches!(
                    op,
                    ChangeSetOperation::SetBoardSilkscreenPolicy { .. }
                        | ChangeSetOperation::SetBoardSoldermaskExpansion { .. }
                        | ChangeSetOperation::SetPartSoldermaskExpansion { .. }
                        | ChangeSetOperation::SetBoardMaskGraphics { .. }
                        | ChangeSetOperation::SetBoardTexts { .. }
                )
            })
            .then(|| {
                serde_json::json!({
                    "before": crate::common::board_graphics::silk_summary(project, library),
                    "after": crate::common::board_graphics::silk_summary(&candidate, library),
                })
            }),
    })
}

fn preview_diff_pair_metrics(
    project: &Project,
    affected_nets: &BTreeSet<String>,
    before_signal: &crate::common::signal_power::SignalIntegrityReport,
    after_signal: &crate::common::signal_power::SignalIntegrityReport,
    before_connectivity: &crate::common::connectivity::BoardConnectivity,
    after_connectivity: &crate::common::connectivity::BoardConnectivity,
) -> Vec<DiffPairPreviewMetric> {
    project
        .board
        .diff_pair_constraints
        .iter()
        .filter(|constraint| {
            affected_nets.contains(&constraint.plus_net)
                || affected_nets.contains(&constraint.minus_net)
                || {
                    // A foreign scalar-net move can cut the reference plane
                    // without touching either pair member. Report that pair too.
                    let prefix = format!("{}:", constraint.id);
                    let signatures =
                        |report: &crate::common::signal_power::SignalIntegrityReport| {
                            report
                                .issues
                                .iter()
                                .filter(|i| i.message.starts_with(&prefix))
                                .map(|i| serde_json::to_string(i).unwrap())
                                .collect::<BTreeSet<_>>()
                        };
                    signatures(before_signal) != signatures(after_signal)
                }
        })
        .filter_map(|constraint| {
            let before = before_signal
                .pairs
                .iter()
                .find(|measurement| measurement.constraint_id == constraint.id)
                .cloned()?;
            let after = after_signal
                .pairs
                .iter()
                .find(|measurement| measurement.constraint_id == constraint.id)
                .cloned()?;
            let issue_for =
                |issue: &ValidationIssue| issue.message.starts_with(&format!("{}:", constraint.id));
            let before_signal_issues = before_signal
                .issues
                .iter()
                .filter(|issue| issue_for(issue))
                .cloned()
                .collect::<Vec<_>>();
            let after_signal_issues = after_signal
                .issues
                .iter()
                .filter(|issue| issue_for(issue))
                .cloned()
                .collect::<Vec<_>>();
            let new_signal_issues = new_issues(&before_signal_issues, &after_signal_issues);
            let progress = |connectivity: &crate::common::connectivity::BoardConnectivity,
                            net: &str| {
                connectivity
                    .nets
                    .iter()
                    .find(|entry| entry.net_name == net)
                    .cloned()
            };
            Some(DiffPairPreviewMetric {
                constraint_id: constraint.id.clone(),
                before,
                after,
                before_signal_issues,
                after_signal_issues,
                new_signal_issues,
                plus_connectivity: DiffPairMemberConnectivityPreview {
                    before: progress(before_connectivity, &constraint.plus_net),
                    after: progress(after_connectivity, &constraint.plus_net),
                },
                minus_connectivity: DiffPairMemberConnectivityPreview {
                    before: progress(before_connectivity, &constraint.minus_net),
                    after: progress(after_connectivity, &constraint.minus_net),
                },
            })
        })
        .collect()
}

pub(super) fn guard_preview_operations(
    project: &Project,
    changeset: &ChangeSet,
) -> Result<(), String> {
    // Validate pours against the final outline in the same atomic candidate.
    // Never use the renderer's bounding-box fallback to approve malformed edges.
    let mut outline_project = project.clone();
    let mut outline_changed = false;
    for operation in &changeset.operations {
        match operation {
            ChangeSetOperation::SetBoardOutline { outline } => {
                if let Some(profile) = outline {
                    profile.validate()?;
                }
                outline_project.board.outline = outline.clone();
                outline_project
                    .board
                    .traces
                    .retain(|trace| trace.layer != "board_outline");
                outline_changed = true;
            }

            ChangeSetOperation::RemoveTrace { trace_id } => {
                if outline_project
                    .board
                    .traces
                    .iter()
                    .any(|t| t.id == *trace_id && t.layer == "board_outline")
                {
                    outline_project.board.traces.retain(|t| t.id != *trace_id);
                    outline_changed = true;
                }
            }
            ChangeSetOperation::AddTrace { trace } if trace.layer == "board_outline" => {
                outline_project.board.traces.push(trace.clone());
                outline_changed = true;
            }
            _ => {}
        }
    }
    if outline_changed {
        guard_preview_outline(&outline_project.board)?;
    }
    for operation in &changeset.operations {
        match operation {
            ChangeSetOperation::AddTrace { trace } => {
                if trace.layer == "board_outline" {
                    // Final-loop geometry and no-net semantics were checked above.
                    continue;
                }
                if crate::common::board_graphics::silk_side(&trace.layer).is_some() {
                    if trace.net_name.is_some()
                        || ![trace.width, trace.x1, trace.y1, trace.x2, trace.y2]
                            .iter()
                            .all(|v| v.is_finite())
                    {
                        return Err(
                            "silkscreen add_trace requires finite geometry and no net_name".into(),
                        );
                    }
                    continue;
                }
                if trace
                    .net_name
                    .as_deref()
                    .is_none_or(|net| net.trim().is_empty())
                {
                    return Err(
                        "add_trace requires a non-empty net_name for manual copper preview".into(),
                    );
                }
                if !trace.layer.ends_with("_copper") {
                    return Err("add_trace layer must be a copper layer (for example front_copper) for manual copper preview".into());
                }
            }
            ChangeSetOperation::AddVia { via }
                if via
                    .net_name
                    .as_deref()
                    .is_none_or(|net| net.trim().is_empty()) =>
            {
                return Err(
                    "add_via requires a non-empty net_name for manual copper preview".into(),
                );
            }
            ChangeSetOperation::MovePart {
                part_id,
                x,
                y,
                rotation,
                flipped,
                layer,
            } => {
                if !project.board.parts.iter().any(|part| part.id == *part_id) {
                    return Err(format!("move_part part not found: {part_id}"));
                }
                if x.is_none()
                    && y.is_none()
                    && rotation.is_none()
                    && flipped.is_none()
                    && layer.is_none()
                {
                    return Err("move_part requires at least one changed field".into());
                }
                if x.is_some_and(|value| !value.is_finite())
                    || y.is_some_and(|value| !value.is_finite())
                    || rotation.is_some_and(|value| !value.is_finite())
                {
                    return Err("move_part x, y, and rotation must be finite when provided".into());
                }
                if layer
                    .as_deref()
                    .is_some_and(|value| value != "front" && value != "back")
                {
                    return Err("move_part layer must be front or back when provided".into());
                }
            }
            ChangeSetOperation::AddBoardZone { zone } => {
                guard_preview_zone(&outline_project, zone)?
            }
            ChangeSetOperation::RemoveBoardZone { zone_id } => {
                if zone_id.trim().is_empty() {
                    return Err("remove_board_zone requires a non-empty zone_id".into());
                }
                if !project.board.zones.iter().any(|zone| zone.id == *zone_id) {
                    return Err(format!("remove_board_zone zone not found: {zone_id}"));
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn guard_preview_outline(board: &core_rs::Board) -> Result<(), String> {
    if let Some(profile) = &board.outline {
        if board
            .traces
            .iter()
            .any(|trace| trace.layer == "board_outline")
        {
            return Err("Native outline and legacy Edge.Cuts must not coexist".into());
        }
        return profile.validate();
    }

    let edges: Vec<_> = board
        .traces
        .iter()
        .filter(|t| t.layer == "board_outline")
        .collect();
    let invalid = || {
        "board_outline must be one closed, simple, nonzero-area loop with finite geometry, nonnegative width and no net_name".to_string()
    };
    if edges.len() < 3
        || edges.iter().any(|t| {
            t.net_name.is_some()
                || t.width < 0.0
                || ![t.width, t.x1, t.y1, t.x2, t.y2]
                    .iter()
                    .all(|v| v.is_finite())
                || (t.x1 - t.x2).hypot(t.y1 - t.y2) <= 1e-6
        })
    {
        return Err(invalid());
    }
    let near = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).hypot(a[1] - b[1]) <= 1e-6;
    let segments: Vec<_> = edges.iter().map(|t| ([t.x1, t.y1], [t.x2, t.y2])).collect();
    // Branches, duplicate edges and touching loops are not a single contour.
    for (a, b) in &segments {
        for point in [*a, *b] {
            let degree: usize = segments
                .iter()
                .map(|(u, v)| usize::from(near(point, *u)) + usize::from(near(point, *v)))
                .sum();
            if degree != 2 {
                return Err(invalid());
            }
        }
    }
    let mut remaining = segments.clone();
    let (first, mut last) = remaining.remove(0);
    let mut polygon = vec![first, last];
    while !remaining.is_empty() {
        if near(last, first) {
            return Err(invalid());
        }
        let Some(index) = remaining
            .iter()
            .position(|(a, b)| near(last, *a) || near(last, *b))
        else {
            return Err(invalid());
        };
        let (a, b) = remaining.remove(index);
        last = if near(last, a) { b } else { a };
        if !remaining.is_empty() {
            polygon.push(last);
        }
    }
    if !near(last, first) {
        return Err(invalid());
    }
    let n = polygon.len();
    let area: f64 = (0..n)
        .map(|i| polygon[i][0] * polygon[(i + 1) % n][1] - polygon[(i + 1) % n][0] * polygon[i][1])
        .sum();
    if area.abs() <= 1e-9 {
        return Err(invalid());
    }
    for i in 0..n {
        let a = polygon[i];
        let b = polygon[(i + 1) % n];
        let c = polygon[(i + 2) % n];
        let cross = (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0]);
        let dot = (b[0] - a[0]) * (c[0] - b[0]) + (b[1] - a[1]) * (c[1] - b[1]);
        if cross.abs() <= 1e-9 && dot < 0.0 {
            return Err(invalid());
        }
        for j in (i + 1)..n {
            if j == (i + 1) % n || (j + 1) % n == i {
                continue;
            }
            if preview_closed_segments_intersect(a, b, polygon[j], polygon[(j + 1) % n]) {
                return Err(invalid());
            }
        }
    }
    Ok(())
}

fn guard_preview_zone(project: &Project, zone: &BoardZone) -> Result<(), String> {
    if zone.id.trim().is_empty() {
        return Err("add_board_zone requires a non-empty id".into());
    }
    if zone.net_name.trim().is_empty() {
        return Err("add_board_zone requires a non-empty net_name".into());
    }
    let inner = zone
        .layer
        .strip_prefix("in")
        .and_then(|v| v.strip_suffix("_copper"))
        .and_then(|v| v.parse::<usize>().ok())
        .is_some_and(|v| (1..project.board.layer_count.saturating_sub(1)).contains(&v));
    if !matches!(zone.layer.as_str(), "front_copper" | "back_copper") && !inner {
        return Err("add_board_zone layer must be a copper layer in the board stackup".into());
    }
    if zone.outline.len() < 3 || zone.outline.iter().flatten().any(|v| !v.is_finite()) {
        return Err("add_board_zone outline requires at least three finite points".into());
    }
    let board_outline = board_outline_polygon(&project.board)
        .ok_or_else(|| "add_board_zone requires a board outline".to_string())?;
    let full_board = zone.outline.len() == board_outline.len()
        && zone.outline.iter().all(|point| {
            board_outline.iter().any(|other| {
                (point[0] - other[0]).abs() <= 1e-6 && (point[1] - other[1]).abs() <= 1e-6
            })
        });
    if !zone.clearance.is_finite()
        || !zone.edge_clearance.is_finite()
        || !zone.spoke_width.is_finite()
        || zone.clearance < 0.0
        || zone.edge_clearance < 0.0
        || zone.spoke_width < 0.0
    {
        return Err("add_board_zone clearance, edge_clearance, and spoke_width must be finite and non-negative".into());
    }
    let area: f64 = zone
        .outline
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let q = zone.outline[(i + 1) % zone.outline.len()];
            p[0] * q[1] - q[0] * p[1]
        })
        .sum();
    if area.abs() <= 1e-9 {
        return Err("add_board_zone outline must have non-zero area".into());
    }
    for i in 0..zone.outline.len() {
        let a = zone.outline[i];
        let b = zone.outline[(i + 1) % zone.outline.len()];
        if (a[0] - b[0]).hypot(a[1] - b[1]) <= 1e-9 {
            return Err("add_board_zone outline has repeated adjacent points".into());
        }
        for j in (i + 1)..zone.outline.len() {
            let next_i = (i + 1) % zone.outline.len();
            let next_j = (j + 1) % zone.outline.len();
            if i == j || next_i == j || next_j == i {
                continue;
            }
            if preview_closed_segments_intersect(a, b, zone.outline[j], zone.outline[next_j]) {
                return Err("add_board_zone outline must be simple (not self-intersecting)".into());
            }
        }
        if !preview_point_in_or_on_polygon(a, &board_outline) {
            return Err("add_board_zone outline must be inside the board outline".into());
        }
        let along = |t: f64| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
        if [0.25, 0.5, 0.75]
            .iter()
            .any(|t| !preview_point_in_or_on_polygon(along(*t), &board_outline))
        {
            return Err("add_board_zone outline edge must remain inside the board outline".into());
        }
        // Sharing the board edge is allowed; passing through it is not.
        if !full_board {
            for j in 0..board_outline.len() {
                let board_end = board_outline[(j + 1) % board_outline.len()];
                if preview_segments_properly_cross(a, b, board_outline[j], board_end) {
                    return Err("add_board_zone outline edge crosses the board outline".into());
                }
            }
        }
    }
    Ok(())
}

fn preview_point_in_or_on_polygon(point: [f64; 2], polygon: &[[f64; 2]]) -> bool {
    point_in_polygon(point[0], point[1], polygon)
        || polygon.iter().enumerate().any(|(index, start)| {
            let end = polygon[(index + 1) % polygon.len()];
            point_segment_distance(point[0], point[1], start[0], start[1], end[0], end[1]) <= 1e-6
        })
}

fn preview_segments_properly_cross(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2]) -> bool {
    let cross = |p: [f64; 2], q: [f64; 2], r: [f64; 2]| {
        (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0])
    };
    let (ab_c, ab_d, cd_a, cd_b) = (
        cross(a, b, c),
        cross(a, b, d),
        cross(c, d, a),
        cross(c, d, b),
    );
    ((ab_c > 1e-9 && ab_d < -1e-9) || (ab_c < -1e-9 && ab_d > 1e-9))
        && ((cd_a > 1e-9 && cd_b < -1e-9) || (cd_a < -1e-9 && cd_b > 1e-9))
}

fn preview_closed_segments_intersect(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2]) -> bool {
    let cross = |p: [f64; 2], q: [f64; 2], r: [f64; 2]| {
        (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0])
    };
    let ab_c = cross(a, b, c);
    let ab_d = cross(a, b, d);
    let cd_a = cross(c, d, a);
    let cd_b = cross(c, d, b);
    let on_segment = |p: [f64; 2], q: [f64; 2], r: [f64; 2]| {
        q[0] >= p[0].min(r[0]) - 1e-9
            && q[0] <= p[0].max(r[0]) + 1e-9
            && q[1] >= p[1].min(r[1]) - 1e-9
            && q[1] <= p[1].max(r[1]) + 1e-9
    };
    ((ab_c > 1e-9 && ab_d < -1e-9) || (ab_c < -1e-9 && ab_d > 1e-9))
        && ((cd_a > 1e-9 && cd_b < -1e-9) || (cd_a < -1e-9 && cd_b > 1e-9))
        || (ab_c.abs() <= 1e-9 && on_segment(a, c, b))
        || (ab_d.abs() <= 1e-9 && on_segment(a, d, b))
        || (cd_a.abs() <= 1e-9 && on_segment(c, a, d))
        || (cd_b.abs() <= 1e-9 && on_segment(c, b, d))
}

pub(super) fn board_preview_issues(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    root: &std::path::Path,
    connectivity: &BoardConnectivity,
) -> Vec<ValidationIssue> {
    let mut issues = run_board_drc(project).issues;
    issues.extend(crate::routes::components::critical_part_verification_issues(project, root));
    issues.extend(board_copper_drc_uncapped(project, library));
    issues.extend(board_manufacturing_drc_with_connectivity(
        project,
        library,
        connectivity,
    ));
    issues.extend(crate::common::fabrication_gate::configuration_issues(
        project,
    ));
    issues.extend(diff_pair_constraint_drc(project));
    issues.extend(crate::common::reference_plane::reference_plane_issues(
        project, library,
    ));
    issues.extend(crate::common::drc::design_intent_drc(project, library));
    issues.extend(crate::common::routing_quality::issues_with_connectivity(
        project,
        library,
        Some(connectivity),
    ));
    issues
}

pub(super) fn issue_counts(issues: &[ValidationIssue]) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for issue in issues {
        *counts.entry(issue.code.clone()).or_default() += 1;
    }
    counts
}

pub(super) fn new_issues(
    before: &[ValidationIssue],
    after: &[ValidationIssue],
) -> Vec<ValidationIssue> {
    // Codes are not identities: a pre-existing clearance warning may disappear
    // while another warning of the same code appears elsewhere.  Compare the
    // complete serialized issue (including severity, text, hint and location)
    // as a multiset so that replacement is still reported as newly introduced.
    let mut remaining = BTreeMap::<String, usize>::new();
    for issue in before {
        *remaining.entry(issue_fingerprint(issue)).or_default() += 1;
    }
    after
        .iter()
        .filter(|issue| {
            let count = remaining.entry(issue_fingerprint(issue)).or_default();
            if *count > 0 {
                *count -= 1;
                false
            } else {
                true
            }
        })
        .cloned()
        .collect()
}

fn issue_fingerprint(issue: &ValidationIssue) -> String {
    serde_json::to_string(issue).expect("ValidationIssue is always serializable")
}

pub(super) fn fully_removed_orphan_copper(before: &Project, after: &Project, name: &str) -> bool {
    let has_net = |project: &Project| project.schematic.nets.iter().any(|net| net.name == name);
    let has_copper = |project: &Project| {
        project
            .board
            .traces
            .iter()
            .any(|trace| trace.net_name.as_deref() == Some(name))
            || project
                .board
                .vias
                .iter()
                .any(|via| via.net_name.as_deref() == Some(name))
            || project.board.zones.iter().any(|zone| zone.net_name == name)
    };
    !has_net(before) && !has_net(after) && has_copper(before) && !has_copper(after)
}

pub(super) fn connectivity_non_regressing(affected_nets: &[AffectedNetPreview]) -> bool {
    affected_nets
        .iter()
        .all(|net| match (&net.before, &net.after) {
            (Some(before), Some(after)) => after.completion >= before.completion,
            (None, None) => net.retired_copper_net,
            _ => false,
        })
}

pub(super) fn preview_connectivity_regressions(
    before: &[crate::common::connectivity::NetProgress],
    after: &[crate::common::connectivity::NetProgress],
) -> Vec<ValidationIssue> {
    before
        .iter()
        .filter_map(|old| {
            let new = after.iter().find(|net| net.net_name == old.net_name)?;
            if new.connected_segments >= old.connected_segments && new.completion >= old.completion
            {
                return None;
            }
            Some(ValidationIssue {
                code: "BOARD_CONNECTIVITY_REGRESSION".into(),
                severity: ValidationSeverity::Error,
                message: format!(
                    "Net {} connectivity regresses from {}/{} to {}/{} connections",
                    old.net_name,
                    old.connected_segments,
                    old.required_segments,
                    new.connected_segments,
                    new.required_segments
                ),
                hint: Some(
                    "Preserve every existing connection, including foreign zone-fed power nets"
                        .into(),
                ),
                location: Some(IssueLocation::net(&old.net_name)),
                detail: None,
            })
        })
        .collect()
}

pub(super) fn regression_issues(
    new_issues: &[ValidationIssue],
    _before_issues: &[ValidationIssue],
    _after_issues: &[ValidationIssue],
    _affected_nets: &[AffectedNetPreview],
    _before_nets: &[crate::common::connectivity::NetProgress],
    _after_nets: &[crate::common::connectivity::NetProgress],
) -> Vec<ValidationIssue> {
    // Unrouted nets are expected during editing. Keep them in the raw DRC
    // delta, but do not make their appearance or relocation an apply blocker.
    // Actual connectivity loss is checked independently, including nets not
    // explicitly named by the changeset.
    new_issues
        .iter()
        .filter(|issue| issue.code != "BOARD_NET_UNROUTED")
        .cloned()
        .collect()
}

pub(super) fn preview_affected_nets(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    changeset: &ChangeSet,
) -> BTreeSet<String> {
    let mut nets: BTreeSet<_> = changeset
        .operations
        .iter()
        .filter_map(|operation| match operation {
            ChangeSetOperation::AddTrace { trace } => trace.net_name.clone(),
            ChangeSetOperation::AddVia { via } => via.net_name.clone(),
            ChangeSetOperation::RemoveTrace { trace_id } => project
                .board
                .traces
                .iter()
                .find(|trace| trace.id == *trace_id)
                .and_then(|trace| trace.net_name.clone()),
            ChangeSetOperation::RemoveVia { via_id } => project
                .board
                .vias
                .iter()
                .find(|via| via.id == *via_id)
                .and_then(|via| via.net_name.clone()),
            ChangeSetOperation::MovePart { .. } => None,
            ChangeSetOperation::AddBoardZone { zone } => Some(zone.net_name.clone()),
            ChangeSetOperation::RemoveBoardZone { zone_id } => project
                .board
                .zones
                .iter()
                .find(|zone| zone.id == *zone_id)
                .map(|zone| zone.net_name.clone()),
            _ => None,
        })
        .collect();
    let pads = resolve_board_pads(project, library);
    if changeset
        .operations
        .iter()
        .any(|op| matches!(op, ChangeSetOperation::SetBoardOutline { .. }))
    {
        // Changing the profile can change pours, zone-fed connectivity and
        // every saved pair's reference plane, even without touching a track.
        nets.extend(pads.iter().filter_map(|pad| pad.net.clone()));
        nets.extend(
            project
                .board
                .traces
                .iter()
                .filter_map(|trace| trace.net_name.clone()),
        );
        nets.extend(
            project
                .board
                .vias
                .iter()
                .filter_map(|via| via.net_name.clone()),
        );
        nets.extend(project.board.zones.iter().map(|zone| zone.net_name.clone()));
        for pair in &project.board.diff_pair_constraints {
            nets.insert(pair.plus_net.clone());
            nets.insert(pair.minus_net.clone());
        }
    }

    // A replaced footprint definition moves the pads of every part using it.
    for id in changeset
        .operations
        .iter()
        .filter_map(|operation| match operation {
            ChangeSetOperation::SetProjectLibraryFootprint { id, .. } => Some(id),
            _ => None,
        })
    {
        let users: BTreeSet<&str> = project
            .board
            .parts
            .iter()
            .filter(|part| part.footprint_ref == *id)
            .map(|part| part.refdes.as_str())
            .collect();
        nets.extend(
            pads.iter()
                .filter(|pad| users.contains(pad.refdes.as_str()))
                .filter_map(|pad| pad.net.clone()),
        );
    }

    for part_id in changeset
        .operations
        .iter()
        .filter_map(|operation| match operation {
            ChangeSetOperation::MovePart { part_id, .. } => Some(part_id),
            ChangeSetOperation::PlacePart { part } => Some(&part.id),
            _ => None,
        })
    {
        let Some(part) = project.board.parts.iter().find(|part| part.id == *part_id) else {
            continue;
        };
        let component_path = board_part_component_path(part)
            .ok()
            .map(|path| path.to_string());
        nets.extend(
            pads.iter()
                .filter(|pad| {
                    pad.component_id == part.component_id && pad.component_path == component_path
                })
                .filter_map(|pad| pad.net.clone()),
        );
    }
    nets
}

// A newly placed footprint adds physical endpoints to nets that were already
// incomplete. Their diagnostic text changes (for example, 0/2 -> 0/3), but
// this is not a new electrical defect. Keep this exception narrowly scoped to
// placing previously unplaced parts; actual DRC issues remain blocking.
pub(super) fn placement_unrouted_update(
    issue: &ValidationIssue,
    placement_nets: &BTreeSet<String>,
    before: &[crate::common::connectivity::NetProgress],
    after: &[crate::common::connectivity::NetProgress],
) -> bool {
    if issue.code != "BOARD_NET_UNROUTED" {
        return false;
    }
    let Some(name) = issue
        .location
        .as_ref()
        .and_then(|loc| loc.net_name.as_deref())
    else {
        return false;
    };
    if !placement_nets.contains(name) {
        return false;
    }
    let Some(old) = before.iter().find(|net| net.net_name == name) else {
        return false;
    };
    let Some(new) = after.iter().find(|net| net.net_name == name) else {
        return false;
    };
    old.completion < 1.0
        && new.completion < 1.0
        && new.required_segments > old.required_segments
        && new.connected_segments >= old.connected_segments
        && new.completion >= old.completion
}

pub(crate) fn guard_preview_board_ids(
    project: &Project,
    changeset: &ChangeSet,
) -> Result<(), String> {
    let trace_ids: BTreeSet<_> = project
        .board
        .traces
        .iter()
        .map(|trace| trace.id.as_str())
        .collect();
    let via_ids: BTreeSet<_> = project
        .board
        .vias
        .iter()
        .map(|via| via.id.as_str())
        .collect();
    let zone_ids: BTreeSet<_> = project
        .board
        .zones
        .iter()
        .map(|zone| zone.id.as_str())
        .collect();
    let removed_traces: BTreeSet<_> = changeset
        .operations
        .iter()
        .filter_map(|op| match op {
            ChangeSetOperation::RemoveTrace { trace_id } => Some(trace_id.as_str()),
            _ => None,
        })
        .collect();
    let removed_vias: BTreeSet<_> = changeset
        .operations
        .iter()
        .filter_map(|op| match op {
            ChangeSetOperation::RemoveVia { via_id } => Some(via_id.as_str()),
            _ => None,
        })
        .collect();
    let removed_zones: BTreeSet<_> = changeset
        .operations
        .iter()
        .filter_map(|op| match op {
            ChangeSetOperation::RemoveBoardZone { zone_id } => Some(zone_id.as_str()),
            _ => None,
        })
        .collect();
    let mut added_traces = BTreeSet::new();
    let mut added_vias = BTreeSet::new();
    let mut added_zones = BTreeSet::new();
    for op in &changeset.operations {
        match op {
            ChangeSetOperation::AddTrace { trace } => {
                if !added_traces.insert(trace.id.as_str()) {
                    return Err(format!("Board trace ID collision: {}. Each add_trace ID may appear only once per changeset.", trace.id));
                }
                if trace_ids.contains(trace.id.as_str())
                    && !removed_traces.contains(trace.id.as_str())
                {
                    return Err(format!("Board trace ID collision: {}. Remove this trace first in the same changeset before adding it to explicitly replace it.", trace.id));
                }
            }
            ChangeSetOperation::AddVia { via } => {
                if !added_vias.insert(via.id.as_str()) {
                    return Err(format!("Board via ID collision: {}. Each add_via ID may appear only once per changeset.", via.id));
                }
                if via_ids.contains(via.id.as_str()) && !removed_vias.contains(via.id.as_str()) {
                    return Err(format!("Board via ID collision: {}. Remove this via first in the same changeset before adding it to explicitly replace it.", via.id));
                }
            }
            ChangeSetOperation::AddBoardZone { zone } => {
                if !added_zones.insert(zone.id.as_str()) {
                    return Err(format!("Board zone ID collision: {}. Each add_board_zone ID may appear only once per changeset.", zone.id));
                }
                if zone_ids.contains(zone.id.as_str()) && !removed_zones.contains(zone.id.as_str())
                {
                    return Err(format!("Board zone ID collision: {}. Remove this zone first in the same changeset before adding it to explicitly replace it.", zone.id));
                }
            }
            _ => {}
        }
    }
    Ok(())
}

#[derive(Debug, Serialize)]
pub(crate) struct AffectedNetPreview {
    pub(crate) net_name: String,
    /// True only when obsolete copper with no schematic net is fully removed.
    pub(crate) retired_copper_net: bool,
    pub(crate) before: Option<crate::common::connectivity::NetProgress>,
    pub(crate) after: Option<crate::common::connectivity::NetProgress>,
    pub(crate) remaining_open_connections: Vec<crate::common::connectivity::OpenConnection>,
}
#[derive(Debug, Serialize)]
pub(crate) struct BoardChangeSetPreviewResponse {
    /// Apply exactly this preview with `board/candidates/:candidate_id/apply`.
    /// Set by the HTTP preview handlers; internal callers leave it empty.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) candidate_id: Option<String>,
    /// The project revision the preview was computed against (decimal string).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) base_revision: Option<String>,
    /// Where each moved part's origin, centre and pads land, resolved by the
    /// server so no caller has to redo the footprint transform.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) moved_parts: Vec<MovedPartPreview>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) placement_delta: Option<PlacementDeltaPreview>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) silkscreen_change: Option<serde_json::Value>,
    pub(crate) would_apply: bool,
    pub(crate) before_issue_counts: BTreeMap<String, usize>,
    pub(crate) after_issue_counts: BTreeMap<String, usize>,
    pub(crate) new_issue_count: usize,
    pub(crate) new_issues: Vec<ValidationIssue>,
    pub(crate) regression_issue_count: usize,
    pub(crate) regression_issues: Vec<ValidationIssue>,
    pub(crate) safe_to_apply: bool,
    pub(crate) affected_nets: Vec<AffectedNetPreview>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) diff_pair_metrics: Vec<DiffPairPreviewMetric>,
}

#[derive(Debug, Serialize)]
pub(crate) struct PlacementDeltaPreview {
    pub(crate) total_hpwl_before_mm: f64,
    pub(crate) total_hpwl_after_mm: f64,
    pub(crate) signal_hpwl_before_mm: f64,
    pub(crate) signal_hpwl_after_mm: f64,
    pub(crate) ratsnest_crossings_before: usize,
    pub(crate) ratsnest_crossings_after: usize,
    pub(crate) worst_decoupling_before_mm: Option<f64>,
    pub(crate) worst_decoupling_after_mm: Option<f64>,
    pub(crate) tight_courtyard_pairs: Vec<board_engine_rs::board::CourtyardGapCheck>,
    pub(crate) edge_clearances: Vec<board_engine_rs::board::PartEdgeClearanceCheck>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct MovedPartPreview {
    pub(crate) part_id: String,
    pub(crate) refdes: String,
    pub(crate) before: PartPlacementPreview,
    pub(crate) after: PartPlacementPreview,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct PartPlacementPreview {
    /// `BoardPart.x/y`: the placed courtyard origin, not the body centre.
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) rotation: f64,
    pub(crate) layer: String,
    pub(crate) flipped: bool,
    /// Body centre in board coordinates; absent when the footprint is unresolved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) center: Option<[f64; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) courtyard_bounds: Option<(f64, f64, f64, f64)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) courtyard_corners: Option<[(f64, f64); 4]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) has_plated_pads: Option<bool>,
    pub(crate) pads: Vec<PadPlacementPreview>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct PadPlacementPreview {
    pub(crate) pin: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) net: Option<String>,
    pub(crate) cx: f64,
    pub(crate) cy: f64,
    pub(crate) w: f64,
    pub(crate) h: f64,
}

fn moved_parts_preview(
    before: &Project,
    after: &Project,
    library: &HashMap<String, ComponentFootprint>,
    changeset: &ChangeSet,
) -> Vec<MovedPartPreview> {
    let moved: BTreeSet<&str> = changeset
        .operations
        .iter()
        .filter_map(|operation| match operation {
            ChangeSetOperation::MovePart { part_id, .. } => Some(part_id.as_str()),
            ChangeSetOperation::PlacePart { part } => Some(part.id.as_str()),
            _ => None,
        })
        .collect();
    if moved.is_empty() {
        return Vec::new();
    }
    let before_pads = resolve_board_pads(before, library);
    let after_pads = resolve_board_pads(after, library);
    let placement =
        |project: &Project, pads: &[crate::common::footprint::BoardPad], part_id: &str| {
            let part = project.board.parts.iter().find(|part| part.id == part_id)?;
            let own: Vec<_> = pads
                .iter()
                .filter(|pad| pad.refdes == part.refdes)
                .collect();
            let geometry = resolve_part_geometry(&part.footprint_ref, library);
            let corners = geometry.as_ref().map(|g| resolved_courtyard_corners(part, g));
            Some(PartPlacementPreview {
                x: part.x,
                y: part.y,
                rotation: part.rotation,
                layer: part.layer.clone(),
                flipped: part.flipped,
                courtyard_bounds: corners.as_ref().map(courtyard_bounds),
                courtyard_corners: corners,
                has_plated_pads: geometry.as_ref().map(|g| g.pads.iter().any(|pad| pad.plated)),
                center: own.first().map(|pad| [pad.part_cx, pad.part_cy]),
                pads: own
                    .iter()
                    .map(|pad| PadPlacementPreview {
                        pin: pad.pin.clone(),
                        net: pad.net.clone(),
                        cx: pad.cx,
                        cy: pad.cy,
                        w: pad.w,
                        h: pad.h,
                    })
                    .collect(),
            })
        };
    moved
        .into_iter()
        .filter_map(|part_id| {
            let part = after.board.parts.iter().find(|part| part.id == part_id)?;
            Some(MovedPartPreview {
                part_id: part_id.to_string(),
                refdes: part.refdes.clone(),
                before: placement(before, &before_pads, part_id)?,
                after: placement(after, &after_pads, part_id)?,
            })
        })
        .collect()
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct DiffPairPreviewMetric {
    pub(crate) constraint_id: String,
    pub(crate) before: DiffPairMeasurement,
    pub(crate) after: DiffPairMeasurement,
    pub(crate) before_signal_issues: Vec<ValidationIssue>,
    pub(crate) after_signal_issues: Vec<ValidationIssue>,
    pub(crate) new_signal_issues: Vec<ValidationIssue>,
    pub(crate) plus_connectivity: DiffPairMemberConnectivityPreview,
    pub(crate) minus_connectivity: DiffPairMemberConnectivityPreview,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct DiffPairMemberConnectivityPreview {
    pub(crate) before: Option<crate::common::connectivity::NetProgress>,
    pub(crate) after: Option<crate::common::connectivity::NetProgress>,
}
