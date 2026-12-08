//! Read-only computation contexts and authoritative validation of browser candidates.
use crate::auth::State;
use crate::{
    compute_jobs::{ComputeKind, ComputeRequest},
    AppState, ComponentFootprint,
};
use axum::{
    extract::Path,
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use core_rs::{ChangeSet, ChangeSetOperation, Project};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};
const TTL: Duration = Duration::from_secs(1800);
static SEQUENCE: AtomicU64 = AtomicU64::new(0);
#[derive(Clone)]
pub(crate) struct ComputeContext {
    project_id: String,
    revision: u64,
    library_hash: String,
    pub(crate) request: ComputeRequest,
    created: Instant,
}
pub(crate) fn compute_library(
    project: &Project,
    all: &HashMap<String, ComponentFootprint>,
) -> HashMap<String, ComponentFootprint> {
    let mut schematic = project.schematic.clone();
    schematic.synchronize_top_module_from_legacy_view();
    let names = project
        .board
        .parts
        .iter()
        .map(|p| p.footprint_ref.clone())
        .chain(
            core_rs::expand_components(&schematic)
                .components
                .into_iter()
                .filter_map(|p| p.footprint_ref),
        )
        .collect::<BTreeSet<_>>();
    names
        .into_iter()
        .filter_map(|name| {
            let key = name.trim();
            let model = all
                .get(key)
                .filter(|m| m.footprint_model.is_some())
                .or_else(|| {
                    all.values().find(|m| {
                        m.footprint_model.is_some()
                            && m.footprint_ref
                                .as_deref()
                                .is_some_and(|f| f.eq_ignore_ascii_case(key))
                    })
                });
            model.map(|m| (key.to_string(), m.clone()))
        })
        .collect()
}
fn library_hash(library: &HashMap<String, ComponentFootprint>) -> String {
    let ordered = library.iter().collect::<BTreeMap<_, _>>();
    crate::project_archive::hash(&serde_json::to_vec(&ordered).unwrap())
}
fn refuse(status: StatusCode, error: impl ToString) -> Response {
    (status, Json(json!({"error":error.to_string()}))).into_response()
}
pub(crate) async fn context(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<ComputeRequest>,
) -> Response {
    let Some(project) = state.projects.read().await.get(&id).cloned() else {
        return refuse(StatusCode::NOT_FOUND, "project not found");
    };
    let all = state.project_footprints(&project).await;
    let library = compute_library(&project, &all);
    let revision = crate::project_revision(&project);
    let hash = library_hash(&library);
    let context_id = format!(
        "compute-{revision}-{}",
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    );
    let entry = ComputeContext {
        project_id: id,
        revision,
        library_hash: hash,
        request,
        created: Instant::now(),
    };
    {
        let mut contexts = state.compute_contexts.lock().unwrap();
        contexts.retain(|_, c| c.created.elapsed() < TTL);
        if contexts.len() >= 128 {
            if let Some(old) = contexts
                .iter()
                .min_by_key(|(_, c)| c.created)
                .map(|(id, _)| id.clone())
            {
                contexts.remove(&old);
            }
        }
        contexts.insert(context_id.clone(), entry);
    }
    ([(axum::http::header::CACHE_CONTROL,"no-store")],Json(json!({"context_id":context_id,"snapshot":{"engine_build":env!("BOARD_COMPUTE_BUILD"),"project":project,"library":library}}))).into_response()
}
pub(crate) async fn resolve(
    state: &AppState,
    id: &str,
    context_id: &str,
) -> Result<
    (ComputeContext, Project, HashMap<String, ComponentFootprint>),
    (StatusCode, &'static str),
> {
    let context = state
        .compute_contexts
        .lock()
        .unwrap()
        .get(context_id)
        .cloned()
        .filter(|c| c.project_id == id && c.created.elapsed() < TTL)
        .ok_or({
            (
                StatusCode::CONFLICT,
                "computation context expired; calculate again",
            )
        })?;
    let project = state
        .projects
        .read()
        .await
        .get(id)
        .cloned()
        .ok_or((StatusCode::NOT_FOUND, "project not found"))?;
    if crate::project_revision(&project) != context.revision {
        return Err((
            StatusCode::CONFLICT,
            "board changed during computation; calculate again",
        ));
    }
    let library = compute_library(&project, &state.project_footprints(&project).await);
    if library_hash(&library) != context.library_hash {
        return Err((
            StatusCode::CONFLICT,
            "footprint geometry changed during computation; calculate again",
        ));
    }
    Ok((context, project, library))
}
#[derive(Deserialize)]
pub(crate) struct ValidateRequest {
    context_id: String,
    engine_build: String,
    operations: Vec<ChangeSetOperation>,
}
/// Browser outputs may change only the kind of objects named by this job.
fn guard_scope(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    request: &ComputeRequest,
    operations: &[ChangeSetOperation],
) -> Result<(), String> {
    if operations.len() > 200_000 {
        return Err("too many candidate operations".into());
    }
    if request.kind == ComputeKind::LengthPreview {
        return Err("display previews cannot be applied".into());
    }
    let expected_moves = request
        .options
        .get("operations")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let moves = operations
        .iter()
        .filter(|op| matches!(op, ChangeSetOperation::MovePart { .. }))
        .map(|op| serde_json::to_value(op).unwrap())
        .collect::<Vec<_>>();
    let moving = matches!(
        request.kind,
        ComputeKind::MoveRepair | ComputeKind::PlacementRoute
    );
    if moving {
        let expected: Vec<ChangeSetOperation> =
            serde_json::from_value(Value::Array(expected_moves)).map_err(|e| e.to_string())?;
        if serde_json::to_value(expected).unwrap() != Value::Array(moves.clone()) {
            return Err("candidate changed the requested placement operations".into());
        }
    } else if !moves.is_empty() {
        return Err("this job cannot move parts".into());
    }
    let named = |key: &str| {
        request.options.get(key).and_then(Value::as_array).map(|v| {
            v.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect::<BTreeSet<_>>()
        })
    };
    let mut allowed = match request.kind {
        ComputeKind::BusVia => Some(
            request.options["sources"]
                .as_array()
                .ok_or("missing bus sources")?
                .iter()
                .filter_map(|s| s["net_name"].as_str())
                .map(str::to_string)
                .collect(),
        ),
        ComputeKind::MatchLengths => named("nets").filter(|s| !s.is_empty()),
        ComputeKind::MatchDiffPairs => {
            let manual = request.options["manual_names"]
                .as_array()
                .map(|v| {
                    v.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            Some(
                crate::auto_router::tuning::resolve_diff_pairs(project, &manual)
                    .into_iter()
                    .flat_map(|(_, p, n)| [p, n])
                    .collect(),
            )
        }
        ComputeKind::MoveRepair => {
            if request.options["repair"].as_bool() != Some(true) {
                Some(BTreeSet::new())
            } else {
                named("reroute_nets").or_else(|| {
                    let parts = moves
                        .iter()
                        .filter_map(|m| m["part_id"].as_str())
                        .filter_map(|id| project.board.parts.iter().find(|p| p.id == id))
                        .map(|p| p.refdes.clone())
                        .collect::<BTreeSet<_>>();
                    Some(
                        crate::common::footprint::resolve_board_pads(project, library)
                            .into_iter()
                            .filter(|p| parts.contains(&p.refdes))
                            .filter_map(|p| p.net)
                            .collect(),
                    )
                })
            }
        }
        ComputeKind::PlacementRoute => named("net_order").or_else(|| named("nets")),
        ComputeKind::Autoroute => named("nets"),
        _ => None,
    };
    if matches!(
        request.kind,
        ComputeKind::Autoroute | ComputeKind::PlacementRoute | ComputeKind::MoveRepair
    ) {
        if let Some(nets) = &mut allowed {
            nets.extend(project.board.zones.iter().map(|z| z.net_name.clone()));
        }
    }
    let mut schematic = project.schematic.clone();
    schematic.synchronize_top_module_from_legacy_view();
    let components = core_rs::expand_components(&schematic).components;
    for op in operations {
        if let ChangeSetOperation::PlacePart { part } = op {
            let path = core_rs::board_part_component_path(part).map_err(|e| e.to_string())?;
            if !components.iter().any(|c| {
                c.component_path == path
                    && c.component_id == part.component_id
                    && c.refdes == part.refdes
                    && c.footprint_ref.as_deref() == Some(part.footprint_ref.as_str())
            }) {
                return Err(
                    "automatic placement must preserve schematic part identity and footprint"
                        .into(),
                );
            }
            if let Some(old) = project
                .board
                .parts
                .iter()
                .find(|p| core_rs::board_part_component_path(p).ok().as_ref() == Some(&path))
            {
                if old.id != part.id || old.lock != part.lock {
                    return Err("automatic placement must preserve part IDs and locks".into());
                }
            } else if project.board.parts.iter().any(|p| p.id == part.id) {
                return Err("automatic placement part ID collision".into());
            }
        }
        if let ChangeSetOperation::AddTrace { trace } = op {
            if trace.net_name.is_none()
                || !route_preview_rs::layers::copper_layers(project.board.layer_count)
                    .contains(&trace.layer)
            {
                return Err("candidate may add only net-connected copper tracks".into());
            }
        }
        if let ChangeSetOperation::AddVia { via } = op {
            if via.net_name.is_none() {
                return Err("candidate may add only net-connected vias".into());
            }
        }
        let net = match op {
            ChangeSetOperation::AddTrace { trace } if request.kind != ComputeKind::AutoPlace => {
                trace.net_name.as_deref()
            }
            ChangeSetOperation::AddVia { via } if request.kind != ComputeKind::AutoPlace => {
                via.net_name.as_deref()
            }
            ChangeSetOperation::RemoveTrace { trace_id } if request.kind != ComputeKind::BusVia => {
                project
                    .board
                    .traces
                    .iter()
                    .find(|t| t.id == *trace_id)
                    .and_then(|t| t.net_name.as_deref())
            }
            ChangeSetOperation::RemoveVia { via_id } if request.kind != ComputeKind::BusVia => {
                project
                    .board
                    .vias
                    .iter()
                    .find(|v| v.id == *via_id)
                    .and_then(|v| v.net_name.as_deref())
            }
            ChangeSetOperation::MovePart { .. } if moving => continue,
            ChangeSetOperation::PlacePart { .. }
            | ChangeSetOperation::SetBoardTerritory { .. }
            | ChangeSetOperation::RemoveBoardTerritory { .. }
                if request.kind == ComputeKind::AutoPlace =>
            {
                continue
            }
            _ => return Err("operation is outside the computation scope".into()),
        };
        if allowed
            .as_ref()
            .is_some_and(|nets| net.is_none_or(|n| !nets.contains(n)))
        {
            return Err("candidate changes a net outside the requested computation".into());
        }
        // Even an all-net job cannot remove drawings or the board outline.
        if let ChangeSetOperation::RemoveTrace { trace_id } = op {
            if !project.board.traces.iter().any(|t| {
                t.id == *trace_id
                    && route_preview_rs::layers::copper_layers(project.board.layer_count)
                        .contains(&t.layer)
            }) {
                return Err("candidate cannot remove non-copper geometry".into());
            }
        }
    }
    Ok(())
}
async fn validate_operations(
    state: &AppState,
    id: &str,
    context_id: &str,
    operations: Vec<ChangeSetOperation>,
) -> Response {
    let (context, project, library) = match resolve(state, id, context_id).await {
        Ok(v) => v,
        Err((status, message)) => return refuse(status, message),
    };
    if let Err(e) = guard_scope(&project, &library, &context.request, &operations) {
        return refuse(StatusCode::UNPROCESSABLE_ENTITY, e);
    }
    let changeset = ChangeSet {
        id: format!("{context_id}-candidate"),
        author: "pcb-local-compute".into(),
        rationale: Some(format!(
            "{:?} computed from a revision-guarded snapshot",
            context.request.kind
        )),
        created_at: String::new(),
        operations,
    };
    let root = state.paths.root.clone();
    let before = project.clone();
    let models = library.clone();
    let set = changeset.clone();
    let allow_new_parts = context.request.kind == ComputeKind::AutoPlace;
    let result = tokio::task::spawn_blocking(move || {
        crate::projects::board_preview::preview_board_computation_for_project(
            &before,
            &models,
            &root,
            &set,
            allow_new_parts,
        )
    })
    .await;
    let mut preview = match result {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => return refuse(StatusCode::UNPROCESSABLE_ENTITY, e),
        Err(e) => return refuse(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    if let Err((status, message)) = resolve(state, id, context_id).await {
        return refuse(status, message);
    }
    let safe = preview.safe_to_apply
        && preview.regression_issue_count == 0
        && preview
            .diff_pair_metrics
            .iter()
            .all(|m| m.new_signal_issues.is_empty());
    // Unsafe optimizer results must not acquire an apply token. In particular,
    // the explicitly requested removal-only exception belongs to manual edits.
    if !safe {
        preview.safe_to_apply = false;
        return Json(preview).into_response();
    }
    let fingerprint =
        match crate::preview_candidates::geometry_fingerprint(&project, &changeset, &library) {
            Ok(v) => v,
            Err(e) => return refuse(StatusCode::UNPROCESSABLE_ENTITY, e),
        };
    let (candidate_id, base) = crate::preview_candidates::register_with_geometry(
        state,
        &project,
        &changeset,
        safe,
        Some(fingerprint),
    );
    preview.candidate_id = Some(candidate_id);
    preview.base_revision = Some(base.to_string());
    Json(preview).into_response()
}
pub(crate) async fn validate(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<ValidateRequest>,
) -> Response {
    if request.engine_build != env!("BOARD_COMPUTE_BUILD") {
        return refuse(
            StatusCode::CONFLICT,
            "computation engine changed; reload and calculate again",
        );
    }
    validate_operations(&state, &id, &request.context_id, request.operations).await
}
