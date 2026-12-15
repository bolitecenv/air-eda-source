//! Portable jobs. Geometry is advisory until the native candidate gate accepts it.
use crate::{auto_router::*, ComponentFootprint};
use core_rs::{ChangeSet, ChangeSetOperation, Project};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap};
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ComputeKind {
    Autoroute,
    AutoPlace,
    MatchLengths,
    MatchDiffPairs,
    LengthPreview,
    MoveRepair,
    PlacementRoute,
    BusVia,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComputeRequest {
    pub kind: ComputeKind,
    #[serde(default = "empty_object")]
    pub options: Value,
}
fn empty_object() -> Value {
    json!({})
}
#[derive(Serialize, Deserialize)]
pub struct ComputeOutput {
    pub operations: Vec<ChangeSetOperation>,
    pub result: Value,
}
fn decode<T: serde::de::DeserializeOwned>(v: &Value) -> Result<T, String> {
    serde_json::from_value(v.clone()).map_err(|e| e.to_string())
}
fn set(ops: Vec<ChangeSetOperation>) -> ChangeSet {
    ChangeSet {
        id: "local-compute".into(),
        author: "pcb-compute".into(),
        rationale: None,
        created_at: String::new(),
        operations: ops,
    }
}
#[derive(Deserialize)]
struct RouteOptions {
    nets: Option<Vec<String>>,
    layer: Option<String>,
    mode: Option<String>,
    multi_layer: Option<bool>,
    optimize: Option<bool>,
    max_iterations: Option<usize>,
    length_targets: Option<HashMap<String, f64>>,
}
#[derive(Deserialize)]
struct PlacementOptions {
    operations: Vec<ChangeSetOperation>,
    nets: Option<Vec<String>>,
    net_order: Option<Vec<String>>,
    max_iterations: Option<usize>,
}
fn route_result(r: AutorouteOutcome, p: &Project) -> Value {
    json!({"nets_routed":r.nets_routed,"traces_created":r.traces_created,"total_traces":p.board.traces.len(),"vias_created":r.vias_created,"total_vias":p.board.vias.len(),"astar_fallbacks":r.astar_fallbacks,"wirelength":r.wirelength,"iterations":r.iterations,"remaining_shorts":r.remaining_shorts,"unrouted_connections":r.unrouted_connections,"unresolved_pins":r.unresolved_pins,"skipped_parts":r.skipped_parts})
}
pub fn compute_job(
    before: &Project,
    library: &HashMap<String, ComponentFootprint>,
    request: &ComputeRequest,
    progress: &ProgressReporter,
) -> Result<ComputeOutput, String> {
    let mut project = before.clone();
    let options = &request.options;
    let mut prefix = vec![];
    let result = match request.kind {
        ComputeKind::Autoroute => {
            let r: RouteOptions = decode(options)?;
            let nets = r.nets.map(|v| {
                v.into_iter()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect::<BTreeSet<_>>()
            });
            let layer = r
                .layer
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "front_copper".into());
            let mode = if r.mode.as_deref().map(str::trim) == Some("astar") {
                RouteMode::Astar
            } else {
                RouteMode::Direct
            };
            let outcome = autoroute_project(
                &mut project,
                library,
                nets.as_ref(),
                &layer,
                mode,
                r.multi_layer.unwrap_or(false),
                r.optimize.unwrap_or(true),
                r.max_iterations.unwrap_or(2),
                None,
                r.length_targets.as_ref(),
                progress,
            );
            route_result(outcome, &project)
        }
        ComputeKind::AutoPlace => {
            let r = crate::board::plan_auto_place(&mut project, library, Some(decode(options)?))?;
            // Keep existing placement identities when the legacy planner
            // regenerates bp-* IDs for a full re-placement.
            for part in &mut project.board.parts {
                let path = core_rs::board_part_component_path(part).map_err(|e| e.to_string())?;
                if let Some(old) = before.board.parts.iter().find(|old| {
                    core_rs::board_part_component_path(old).ok().as_ref() == Some(&path)
                }) {
                    part.id = old.id.clone();
                    part.component_path = old.component_path.clone();
                    part.source_key = old.source_key.clone();
                    part.lock = old.lock.clone();
                }
            }
            for old in &before.board.parts {
                if !project.board.parts.iter().any(|p| p.id == old.id) {
                    return Err(
                        "automatic placement cannot discard an unresolved existing part".into(),
                    );
                }
            }
            for p in &project.board.parts {
                if !before.board.parts.iter().any(|old| {
                    serde_json::to_value(old).unwrap() == serde_json::to_value(p).unwrap()
                }) {
                    prefix.push(ChangeSetOperation::PlacePart { part: p.clone() });
                }
            }
            for old in &before.board.territories {
                if !project.board.territories.iter().any(|p| p.path == old.path) {
                    prefix.push(ChangeSetOperation::RemoveBoardTerritory {
                        territory_path: old.path.clone(),
                    });
                }
            }
            for t in &project.board.territories {
                if !before.board.territories.iter().any(|old| {
                    serde_json::to_value(old).unwrap() == serde_json::to_value(t).unwrap()
                }) {
                    prefix.push(ChangeSetOperation::SetBoardTerritory {
                        territory: t.clone(),
                    });
                }
            }
            serde_json::to_value(r).unwrap()
        }
        ComputeKind::MatchLengths => {
            let r: LengthMatchRequest = decode(options)?;
            let nets = r.nets.unwrap_or_default();
            let tolerance = r.tolerance.unwrap_or(10.);
            if !tolerance.is_finite()
                || tolerance < 0.
                || r.target.is_some_and(|n| !n.is_finite() || n <= 0.)
            {
                return Err("invalid length matching target or tolerance".into());
            }
            if r.bezier {
                if nets.is_empty() || r.dense_groups.is_some() || r.target.is_some() || r.reconstruct_only {
                    return Err("select tuned nets only for Bezier routing".into());
                }
                json!({"reconstructed":route_bezier_lengths(&mut project, library, &nets)})
            } else if let Some(groups) = r.dense_groups {
                if r.reconstruct_only || !nets.is_empty() || r.target.is_some() {
                    return Err("dense groups require their own length matching request".into());
                }
                let matched = tune_dense_groups(&mut project, library, &groups)?;
                json!({"signals_matched":matched,"groups_matched":groups.len()})
            } else if r.reconstruct_only {
                if nets.is_empty() {
                    return Err("select nets for reconstruction".into());
                }
                json!({"reconstructed":reconstruct_lengths(&mut project, library, &nets)})
            } else {
                serde_json::to_value(compute_match_lengths(
                    &mut project, library, &nets, r.target, tolerance,
                ))
                .unwrap()
            }
        }
        ComputeKind::MatchDiffPairs => {
            let r = compute_diff_pairs(&mut project, library, decode(options)?)?;
            json!({"results":r.results})
        }
        ComputeKind::LengthPreview => {
            let r: LengthTunePreviewRequest = decode(options)?;
            let (run, geometry) = preview_length_tune_with_settings(
                before,
                (r.x, r.y),
                r.trace_id.as_deref(),
                r.visible_layers.as_deref(),
                r.target,
                r.tolerance,
                r.meander,
            )?;
            return Ok(ComputeOutput {
                operations: vec![],
                result: serde_json::to_value(length_tune_response(run, geometry)).unwrap(),
            });
        }
        ComputeKind::MoveRepair => {
            let mut sets = vec![];
            let result = crate::move_assist::plan_part_move(
                before,
                library,
                decode(options)?,
                |_, s| {
                    sets.push(s.operations.clone());
                    Ok(json!({"local_candidate":sets.len()-1}))
                },
                progress,
            )?;
            let operations = sets.pop().unwrap_or_default();
            return Ok(ComputeOutput { operations, result });
        }
        ComputeKind::PlacementRoute => {
            let r: PlacementOptions = decode(options)?;
            if r.operations.is_empty()
                || r.operations
                    .iter()
                    .any(|op| !matches!(op, ChangeSetOperation::MovePart { .. }))
            {
                return Err("placement routing requires move_part operations".into());
            }
            prefix = r.operations;
            core_rs::apply_changeset(&mut project, &set(prefix.clone()))
                .map_err(|e| e.to_string())?;
            let layers = project.board.layer_count;
            if let Some(order) = r.net_order {
                let mut unique = BTreeSet::new();
                let mut results = vec![];
                for net in order.into_iter().filter(|n| unique.insert(n.clone())) {
                    if progress.is_cancelled() {
                        break;
                    }
                    let filter = BTreeSet::from([net]);
                    let outcome = autoroute_project(
                        &mut project,
                        library,
                        Some(&filter),
                        "front_copper",
                        RouteMode::Astar,
                        true,
                        true,
                        1,
                        Some(layers),
                        None,
                        progress,
                    );
                    results.push(route_result(outcome, &project));
                }
                json!({"routes":results})
            } else {
                let nets = r.nets.map(|n| n.into_iter().collect::<BTreeSet<_>>());
                let outcome = autoroute_project(
                    &mut project,
                    library,
                    nets.as_ref(),
                    "front_copper",
                    RouteMode::Astar,
                    true,
                    true,
                    r.max_iterations.unwrap_or(1).clamp(1, 8),
                    Some(layers),
                    None,
                    progress,
                );
                route_result(outcome, &project)
            }
        }
        ComputeKind::BusVia => {
            // Preserve the native forward/reverse search. Both geometries are
            // computed locally; only a server-validated alternative can apply.
            let mut candidates = Vec::new();
            let result =
                crate::board::bus_via::plan_bus_via(before, library, &decode(options)?, |c| {
                    candidates.push(ComputeOutput {
                        operations: c.operations.clone(),
                        result: json!({"traces":c.traces,"vias":c.vias,"members":c.members}),
                    });
                    Err("collect next candidate".into())
                });
            if candidates.is_empty() {
                return Err(result
                    .err()
                    .unwrap_or_else(|| "no bus via candidate".into()));
            }
            let mut first = candidates.remove(0);
            first.result["alternatives"] = serde_json::to_value(candidates).unwrap();
            return Ok(first);
        }
    };
    if progress.is_cancelled() {
        return Err("computation cancelled".into());
    }
    let copper = crate::projects::board_copper_diff_operations(before, &project);
    // Remove obsolete copper before moving placements, then add replacements.
    let (removes, adds): (Vec<_>, Vec<_>) = copper.into_iter().partition(|op| {
        matches!(
            op,
            ChangeSetOperation::RemoveTrace { .. } | ChangeSetOperation::RemoveVia { .. }
        )
    });
    let operations = removes.into_iter().chain(prefix).chain(adds).collect();
    Ok(ComputeOutput { operations, result })
}
