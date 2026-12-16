// Auto-router submodule: api.
// Split from mod.rs; see mod.rs for the module graph and re-exports.
// Items are moved verbatim; cross-module references resolve via
// `pub(crate) use` re-exports in the parent module.
use super::*;
use crate::auth::State;
use crate::common::drc::*;
use crate::db::ProjectDb;
use crate::{AppState, ComponentFootprint, ErrorResponse};
use axum::{extract::Path, http::StatusCode, response::IntoResponse, Json};
use core_rs::Project;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[derive(Debug, Deserialize)]
pub(crate) struct AutorouteRequest {
    /// Restrict routing to these net names; when omitted, every net is routed.
    pub(crate) nets: Option<Vec<String>>,
    /// Copper layer for the generated tracks (default "front_copper").
    pub(crate) layer: Option<String>,
    /// "astar" = rip-up & retry, multi-layer, via-aware router (recommended);
    /// "direct" = naive straight pad-to-pad tracks.
    pub(crate) mode: Option<String>,
    /// Accepted for compatibility; the rip-up router always uses both layers.
    pub(crate) multi_layer: Option<bool>,
    /// Try alternative connection orderings; default true.
    pub(crate) optimize: Option<bool>,
    /// Number of ordering trials when optimizing, clamped to 1..8.
    pub(crate) max_iterations: Option<usize>,
    /// Length-specified routing: net name -> target length in canvas units
    /// (10 = 1 mm). Each listed net is routed so its total copper length
    /// reaches the target (distributed across its connections), detouring
    /// through open space where the shortest path is too short. Nets without a
    /// target route normally.
    pub(crate) length_targets: Option<HashMap<String, f64>>,
    /// When true, start the router in the background and return immediately
    /// with { started: true }. Progress is read from GET .../autoroute/progress.
    /// Default false: run synchronously and return the full result (MCP).
    pub(crate) run_async: Option<bool>,
}

#[derive(Debug, Serialize)]
pub(crate) struct AutorouteResponse {
    pub(crate) nets_routed: usize,
    pub(crate) traces_created: usize,
    pub(crate) total_traces: usize,
    pub(crate) vias_created: usize,
    pub(crate) total_vias: usize,
    pub(crate) astar_fallbacks: usize,
    pub(crate) unrouted_connections: Vec<UnroutedConnection>,
    /// Total copper length of the chosen board (canvas units, 10 = 1 mm).
    pub(crate) wirelength: f64,
    /// Optimiser passes run before stopping.
    pub(crate) iterations: usize,
    /// Copper shorts left in the chosen board (0 = clean per P2 DRC).
    pub(crate) remaining_shorts: usize,
    pub(crate) unresolved_pins: Vec<String>,
    pub(crate) skipped_parts: Vec<String>,
}

/// Cancel a running async auto-route or fix-shorts task for a project.
/// Sets the cancel flag; the background task polls it and aborts cleanly.
pub(crate) async fn cancel_autoroute_handler(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    if let Some(flag) = state.autoroute_cancel.lock().unwrap().get(&id) {
        flag.store(true, Ordering::SeqCst);
    }
    let progress = {
        let map = state.autoroute_progress.lock().unwrap();
        map.get(&id).cloned()
    };
    (
        StatusCode::OK,
        Json(serde_json::json!({
            "cancelled": true,
            "was_running": progress.is_some_and(|p| p.running),
        })),
    )
}

pub(crate) async fn autoroute_project_handler(
    Path(id): Path<String>,
    State(state): State<AppState>,
    admission: Option<axum::Extension<crate::server_load::SearchAdmission>>,
    request: Option<Json<AutorouteRequest>>,
) -> impl IntoResponse {
    let (nets, layer, mode, multi_layer, optimize, max_iterations, length_targets, run_async) =
        match request {
            Some(Json(body)) => (
                body.nets,
                body.layer,
                body.mode,
                body.multi_layer.unwrap_or(false),
                body.optimize.unwrap_or(true),
                body.max_iterations.unwrap_or(2),
                body.length_targets,
                body.run_async.unwrap_or(false),
            ),
            None => (None, None, None, false, true, 2, None, false),
        };
    let layer = layer
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "front_copper".to_string());
    let mode = match mode.as_deref().map(str::trim) {
        Some("astar") => RouteMode::Astar,
        _ => RouteMode::Direct,
    };
    let net_filter: Option<BTreeSet<String>> = nets.map(|values| {
        values
            .into_iter()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .collect()
    });

    let library = {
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
        if let Some(profile) = project.design_rules.fabrication_profile {
            if let Err(error) = profile.check(project.board.layer_count, &project.design_rules, project.board.stackup.as_ref()) {
                return (StatusCode::UNPROCESSABLE_ENTITY, Json(ErrorResponse { error })).into_response();
            }
        }
        state.persist_project(project);
        state.project_footprints(project).await
    };

    // Fresh progress slot for this run, so the editor can show "starting…".
    {
        let mut map = state.autoroute_progress.lock().unwrap();
        if map.get(&id).is_some_and(|run| run.running) {
            return (
                StatusCode::CONFLICT,
                Json(ErrorResponse { error: "An autoroute is already running for this project".into() }),
            ).into_response();
        }
        map.insert(
            id.clone(),
            AutorouteProgress {
                running: true,
                status: "starting".to_string(),
                ..AutorouteProgress::idle()
            },
        );
    }

    // The search runs on a blocking thread either way so a tokio worker is
    // never parked on the rip-up & retry loop. async: return instantly and let
    // the caller poll progress; sync (default, MCP): await the result.
    // Each run gets its own flag, registered under its project, so a cancel
    // stops only this project's search.
    let cancel = Arc::new(AtomicBool::new(false));
    state
        .autoroute_cancel
        .lock()
        .unwrap()
        .insert(id.clone(), cancel.clone());
    // The search slot lives as long as the search, also after an async 202.
    let admission = admission.and_then(|slot| slot.take());
    let spawn = {
        let projects = state.projects.clone();
        let project_db = state.project_db.clone();
        let progress_cell = state.autoroute_progress.clone();
        let id2 = id.clone();
        let context = crate::project_activity::capture_context();
        tokio::task::spawn_blocking(move || {
            let _admission = admission;
            crate::project_activity::WRITE_CONTEXT.sync_scope(context, || {
                run_autoroute_blocking(
                    projects,
                    library,
                    project_db,
                    id2,
                    net_filter,
                    layer,
                    mode,
                    multi_layer,
                    optimize,
                    max_iterations,
                    None,
                    length_targets,
                    progress_cell,
                    cancel,
                )
            })
        })
    };

    if run_async {
        return (
            StatusCode::ACCEPTED,
            Json(serde_json::json!({ "started": true })),
        )
            .into_response();
    }

    match spawn.await {
        Ok(Ok((outcome, total_traces, total_vias))) => (
            StatusCode::OK,
            Json(AutorouteResponse {
                nets_routed: outcome.nets_routed,
                traces_created: outcome.traces_created,
                total_traces,
                vias_created: outcome.vias_created,
                total_vias,
                astar_fallbacks: outcome.astar_fallbacks,
                unrouted_connections: outcome.unrouted_connections,
                wirelength: (outcome.wirelength * 10.0).round() / 10.0,
                iterations: outcome.iterations,
                remaining_shorts: outcome.remaining_shorts,
                unresolved_pins: outcome.unresolved_pins,
                skipped_parts: outcome.skipped_parts,
            }),
        )
            .into_response(),
        Ok(Err((status, error))) => (status, Json(ErrorResponse { error })).into_response(),
        Err(error) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse {
                error: format!("auto-route task failed: {}", error),
            }),
        )
            .into_response(),
    }
}

/// Read the live progress of the most recent auto-route run for a project.
/// Returns an idle slot when nothing has run yet.
pub(crate) async fn autoroute_progress_handler(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    let progress = {
        let map = state.autoroute_progress.lock().unwrap();
        map.get(&id)
            .cloned()
            .unwrap_or_else(AutorouteProgress::idle)
    };
    Json(progress)
}

/// Run one auto-route on a snapshot of the project — never holding the global
/// projects write lock during the search — while reporting live progress. The
/// routed board is written back under a brief lock and persisted once done.
#[allow(clippy::too_many_arguments)]
fn run_autoroute_blocking(
    projects: Arc<tokio::sync::RwLock<HashMap<String, Project>>>,
    library: HashMap<String, ComponentFootprint>,
    project_db: Arc<ProjectDb>,
    id: String,
    net_filter: Option<BTreeSet<String>>,
    layer: String,
    mode: RouteMode,
    multi_layer: bool,
    optimize: bool,
    max_iterations: usize,
    layer_count: Option<usize>,
    length_targets: Option<HashMap<String, f64>>,
    progress_cell: Arc<std::sync::Mutex<HashMap<String, AutorouteProgress>>>,
    cancel: Arc<std::sync::atomic::AtomicBool>,
) -> Result<(AutorouteOutcome, usize, usize), (StatusCode, String)> {
    let reporter = ProgressReporter::new(Some(progress_cell), id.clone()).with_cancel(cancel);
    reporter.report(|p| {
        p.running = true;
        p.status = "routing".to_string();
        p.threads = rayon::current_num_threads();
        p.message = "配線中…".to_string();
        p.elapsed_ms = 0;
    });
    let started = std::time::Instant::now();

    let snapshot = {
        let projects = projects.blocking_read();
        projects.get(&id).cloned()
    };
    let Some(mut snapshot) = snapshot else {
        reporter.report(|p| {
            p.running = false;
            p.status = "error".to_string();
            p.message = format!("project not found: {}", id);
            p.elapsed_ms = started.elapsed().as_millis() as u64;
        });
        return Err((StatusCode::NOT_FOUND, format!("project not found: {id}")));
    };

    let baseline = snapshot.clone();
    // A restore may have landed before this worker acquired its snapshot.
    // Resolve the worker's exact pinned definitions, not the dispatch-time set.
    let mut library = library;
    crate::project_archive::overlay_footprints(&mut library, &snapshot);

    let outcome = autoroute_project(
        &mut snapshot,
        &library,
        net_filter.as_ref(),
        &layer,
        mode,
        multi_layer,
        optimize,
        max_iterations,
        layer_count,
        length_targets.as_ref(),
        &reporter,
    );
    let total_traces = snapshot.board.traces.len();
    let total_vias = snapshot.board.vias.len();
    let elapsed_ms = started.elapsed().as_millis() as u64;

    // A cancelled search is incomplete: discard it and leave the board as it was.
    if reporter.is_cancelled() {
        let error = "auto-route cancelled; board unchanged".to_string();
        reporter.report(|p| {
            p.running = false;
            p.status = "cancelled".into();
            p.message = error.clone();
            p.elapsed_ms = elapsed_ms;
            p.current_net = String::new();
            p.partial_traces.clear();
            p.partial_vias.clear();
        });
        return Err((StatusCode::CONFLICT, error));
    }

    let commit = {
        let mut projects = projects.blocking_write();
        match projects.get_mut(&id) {
            Some(current) => commit_routed_snapshot(current, &baseline, snapshot, &project_db),
            None => Err((
                StatusCode::NOT_FOUND,
                format!("project removed during routing: {id}"),
            )),
        }
    };
    if let Err((status, error)) = commit {
        reporter.report(|p| {
            p.running = false;
            p.status = "error".into();
            p.message = error.clone();
            p.elapsed_ms = elapsed_ms;
            p.partial_traces.clear();
            p.partial_vias.clear();
        });
        return Err((status, error));
    }

    reporter.report(|p| {
        p.running = false;
        p.status = "done".to_string();
        p.elapsed_ms = elapsed_ms;
        p.current_net = String::new();
        p.partial_traces = Vec::new();
        p.partial_vias = Vec::new();
        let warn = if outcome.remaining_shorts > 0 {
            format!(" ⚠ {} shorts", outcome.remaining_shorts)
        } else if outcome.astar_fallbacks > 0 {
            format!(" ⚠ {} unrouted", outcome.astar_fallbacks)
        } else {
            String::new()
        };
        let patterns = if outcome.iterations > 1 {
            format!(", {} patterns tried", outcome.iterations)
        } else {
            String::new()
        };
        p.message = format!(
            "自動配線完了: {} nets, {} tracks, {} vias ({}s, {} threads{}){}",
            outcome.nets_routed,
            outcome.traces_created,
            outcome.vias_created,
            elapsed_ms / 1000,
            p.threads,
            patterns,
            warn,
        );
    });

    Ok((outcome, total_traces, total_vias))
}

/// Called under the project write lock: never overwrite edits made while the
/// router worked on a clone. Include design rules/constraints, not just copper.
fn commit_routed_snapshot(
    current: &mut Project,
    baseline: &Project,
    routed: Project,
    db: &ProjectDb,
) -> Result<(), (StatusCode, String)> {
    if serde_json::to_value(&*current).ok() != serde_json::to_value(baseline).ok() {
        return Err((
            StatusCode::CONFLICT,
            "project changed during auto-route; candidate discarded, re-read before retrying"
                .into(),
        ));
    }
    db.upsert(&routed)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    *current = routed;
    Ok(())
}

// ── Advanced fix: rip up the short cluster and re-route it jointly ────

#[derive(Debug, Deserialize)]
pub(crate) struct FixShortsRequest {
    pub(crate) max_iterations: Option<usize>,
}

#[derive(Debug, Serialize)]
pub(crate) struct FixShortsResponse {
    pub(crate) before_shorts: usize,
    pub(crate) after_shorts: usize,
    /// Nets that were ripped up and re-routed together (the conflict cluster).
    pub(crate) rerouted_nets: Vec<String>,
    /// True if the re-route reduced shorts and was kept; false = reverted.
    pub(crate) applied: bool,
}

// ── Equal-length (length-matching) routing ───────────────────────────

#[derive(Deserialize)]
pub(crate) struct SmoothTuningRequest {
    nets: Vec<String>,
    #[serde(default)]
    bezier: bool,
}

/// Generate on a snapshot. The normal candidate gate binds the inspected
/// operations to this revision and the original footprint geometry.
pub(crate) async fn preview_tuning_smoothing(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<SmoothTuningRequest>,
) -> impl IntoResponse {
    let Some(before) = state.projects.read().await.get(&id).cloned() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if request.nets.is_empty() || request.nets.iter().any(|n| {
        n.trim().is_empty() || !before.board.traces.iter().any(|t| t.net_name.as_ref()==Some(n))
    }) {
        return (StatusCode::BAD_REQUEST, "select existing routed nets").into_response();
    }
    let library = state.project_footprints(&before).await;
    let root = state.paths.root.clone();
    let job = tokio::task::spawn_blocking(move || {
        let mut after = before.clone();
        let nets = request.nets;
        let changed = if request.bezier {
            route_bezier_lengths(&mut after, &library, &nets)
        } else {
            smooth_tuned_lengths(&mut after, &library, &nets)
        };
        if changed == 0 {
            return Ok::<_, String>(None);
        }
        let changeset = core_rs::ChangeSet {
            id: format!("smooth-{}", crate::project_revision(&before)),
            author: "pcb-length-smoothing".into(),
            operations: crate::projects::board_copper_diff_operations(&before, &after),
            rationale: Some("Smooth residual tuned corners at fixed net lengths".into()),
            created_at: String::new(),
        };
        let preview = crate::projects::preview_board_changeset_for_project(
            &before, &library, &root, &changeset,
        )?;
        let geometry = crate::preview_candidates::geometry_fingerprint(&before,&changeset,&library)?;
        Ok(Some((before, changeset, preview, geometry)))
    }).await;
    match job {
        Ok(Ok(Some((before, changeset, mut preview, geometry)))) => {
            let (candidate, revision) = crate::preview_candidates::register_with_geometry(
                &state, &before, &changeset, preview.safe_to_apply, Some(geometry),
            );
            preview.candidate_id = Some(candidate);
            preview.base_revision = Some(revision.to_string());
            Json(preview).into_response()
        }
        Ok(Ok(None)) => Json(serde_json::json!({"changed_nets":0,"candidate_id":null})).into_response(),
        Ok(Err(error)) => (StatusCode::UNPROCESSABLE_ENTITY, Json(ErrorResponse{error})).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// A background computation must never replace an intervening editor save.
async fn publish_routing_edit(
    state: &AppState,
    id: &str,
    baseline: u64,
    mut project: Project,
) -> Result<(), StatusCode> {
    let mut projects = state.projects.write().await;
    let current = projects.get_mut(id).filter(|p| crate::project_revision(p) == baseline)
        .ok_or(StatusCode::CONFLICT)?;
    if !state.store_project(&mut project) {
        return Err(StatusCode::INTERNAL_SERVER_ERROR);
    }
    *current = project;
    state.announce_revision(current);
    Ok(())
}

pub(crate) async fn match_lengths_handler(
    Path(id): Path<String>,
    State(state): State<AppState>,
    request: Option<Json<LengthMatchRequest>>,
) -> impl IntoResponse {
    let req = request.map(|Json(r)| r);
    let nets = req
        .as_ref()
        .and_then(|r| r.nets.clone())
        .unwrap_or_default();
    let target = req.as_ref().and_then(|r| r.target);
    let tolerance = req.as_ref().and_then(|r| r.tolerance).unwrap_or(10.0);

    let snapshot = {
        let projects = state.projects.read().await;
        projects.get(&id).cloned()
    };
    let Some(mut project) = snapshot else {
        return (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("project not found: {}", id),
            }),
        )
            .into_response();
    };
    let baseline = crate::project_revision(&project);
    let library = state.project_footprints(&project).await;

    let result = if req.as_ref().is_some_and(|r| r.bezier) {
        if nets.is_empty() || target.is_some() || req.as_ref().is_some_and(|r| r.reconstruct_only || r.dense_groups.is_some()) {
            return (StatusCode::BAD_REQUEST, "select tuned nets only for Bezier routing").into_response();
        }
        serde_json::json!({"reconstructed":route_bezier_lengths(&mut project, &library, &nets)})
    } else if let Some(groups) = req.as_ref().and_then(|r| r.dense_groups.as_ref()) {
        if req.as_ref().is_some_and(|r| r.reconstruct_only) || !nets.is_empty() || target.is_some() {
            return (StatusCode::BAD_REQUEST, "dense groups require their own length matching request").into_response();
        }
        match tune_dense_groups(&mut project, &library, groups) {
            Ok(count) => serde_json::json!({"signals_matched":count,"groups_matched":groups.len()}),
            Err(error) => return (StatusCode::UNPROCESSABLE_ENTITY, error).into_response(),
        }
    } else if req.as_ref().is_some_and(|r| r.reconstruct_only) {
        if nets.is_empty() {
            return (StatusCode::BAD_REQUEST, "select nets for reconstruction").into_response();
        }
        serde_json::json!({"reconstructed":reconstruct_lengths(&mut project, &library, &nets)})
    } else {
        serde_json::json!(compute_match_lengths(&mut project, &library, &nets, target, tolerance))
    };

    match publish_routing_edit(&state, &id, baseline, project).await {
        Ok(()) => Json(result).into_response(),
        Err(status) => (status, "Could not commit routing edit. Re-read the board.").into_response(),
    }
}

/// One differential pair, resolved from the persisted net names.
/// Match all automatically detected and manually named pairs in one atomic
/// server command. The server owns pair discovery and target calculation.
pub(crate) async fn match_diff_pairs_handler(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<DiffPairMatchRequest>,
) -> impl IntoResponse {
    if !request.offset.is_finite() || !request.tolerance.is_finite() || request.tolerance < 0.0 {
        return invalid_length_tune_response(
            "offset must be finite and tolerance must be finite and non-negative".to_string(),
        );
    }
    let Some(mut project) = state.projects.read().await.get(&id).cloned() else {
        return (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("project not found: {id}"),
            }),
        )
            .into_response();
    };
    let baseline = crate::project_revision(&project);
    let library = state.project_footprints(&project).await;
    let result = match compute_diff_pairs(&mut project, &library, request) {
        Ok(r) => r,
        Err(e) => return invalid_length_tune_response(e),
    };
    match publish_routing_edit(&state, &id, baseline, project).await {
        Ok(()) => Json(result).into_response(),
        Err(status) => (status, "Could not commit routing edit. Re-read the board.").into_response(),
    }
}

/// Intent for an interactive length-tuning gesture.  The coordinates are only
/// a pointer target; all copper properties are resolved from the saved board.
fn invalid_length_tune_response(error: String) -> axum::response::Response {
    (
        StatusCode::UNPROCESSABLE_ENTITY,
        Json(ErrorResponse { error }),
    )
        .into_response()
}

/// Resolve a persisted trace from a pointer intent, then calculate the
/// short-lived display preview.  No board state is mutated by this endpoint.
pub(crate) async fn preview_length_tune_handler(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<LengthTunePreviewRequest>,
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
    match preview_length_tune_with_settings(
        project,
        (request.x, request.y),
        request.trace_id.as_deref(),
        request.visible_layers.as_deref(),
        request.target,
        request.tolerance,
        request.meander,
    ) {
        Ok((run, geometry)) => Json(length_tune_response(run, geometry)).into_response(),
        Err(error) => invalid_length_tune_response(error),
    }
}

/// Recalculate and persist an interactive tune from the current board.  This
/// deliberately does not trust a preview's points or client-generated IDs.
pub(crate) async fn commit_length_tune_handler(
    Path(id): Path<String>,
    State(state): State<AppState>,
    axum::extract::Query(guard): axum::extract::Query<crate::projects::undo::EditGuard>,
    Json(request): Json<LengthTuneCommitRequest>,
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
    let library = state.project_footprints(project).await;
    let before = project.clone();
    let (run, geometry) = match commit_length_tune_with_settings(
        project,
        (request.x, request.y),
        &request.trace_id,
        request.target,
        request.tolerance,
        request.meander,
        &library,
    ) {
        Ok(result) => result,
        Err(error) => return invalid_length_tune_response(error),
    };
    let preview = length_tune_response(run, geometry);
    let board = project.board.clone();
    let revision = state.persist_project(project);
    state.project_history.write().await.entry(id).or_default().record(
        before, project.clone(), core_rs::ChangeSet {
            id: format!("length-tune-{revision}"), author: "pcb-length-tune".into(),
            rationale: Some("Tune a selected trace span".into()), created_at: String::new(),
            operations: vec![],
        },
    );
    Json(LengthTuneCommitResponse { preview, board }).into_response()
}

/// Smarter than a per-net rip-up: find every net involved in a copper short,
/// rip them ALL up, and re-route just that cluster jointly (other nets stay put
/// as fixed obstacles) with the optimiser. Keep the result only if shorts drop.
pub(crate) async fn fix_shorts_handler(
    Path(id): Path<String>,
    State(state): State<AppState>,
    request: Option<Json<FixShortsRequest>>,
) -> impl IntoResponse {
    let max_iterations = request.and_then(|Json(b)| b.max_iterations).unwrap_or(40);

    // Like the autoroute handler, run the search on a snapshot so the projects
    // write lock is never held for the whole (potentially slow) re-route.
    let snapshot = {
        let projects = state.projects.read().await;
        projects.get(&id).cloned()
    };
    let Some(mut project) = snapshot else {
        return (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("project not found: {}", id),
            }),
        )
            .into_response();
    };
    if state.autoroute_progress.lock().unwrap().get(&id).is_some_and(|p| p.running) {
        return (StatusCode::CONFLICT, Json(ErrorResponse {
            error: "A routing job is already running for this project".into(),
        })).into_response();
    }
    let baseline = crate::project_revision(&project);
    let library = state.project_footprints(&project).await;

    let reporter = ProgressReporter::new(Some(state.autoroute_progress.clone()), id.clone());
    reporter.report(|p| {
        p.running = true;
        p.status = "routing".to_string();
        p.threads = rayon::current_num_threads();
        p.message = "fix_shorts: 配線中…".to_string();
        p.elapsed_ms = 0;
    });

    let count_shorts = |p: &Project| {
        board_copper_drc(p, &library)
            .iter()
            .filter(|i| i.code == "BOARD_COPPER_SHORT")
            .count()
    };

    let before_shorts = count_shorts(&project);
    let cluster = collect_shorting_nets(&project, &library);
    if cluster.is_empty() {
        reporter.report(|p| {
            p.running = false;
            p.status = "done".to_string();
            p.message = format!("fix_shorts: ショートなし ({})", before_shorts);
        });
        return (
            StatusCode::OK,
            Json(FixShortsResponse {
                before_shorts,
                after_shorts: before_shorts,
                rerouted_nets: Vec::new(),
                applied: false,
            }),
        )
            .into_response();
    }

    let rerouted_nets: Vec<String> = cluster.iter().cloned().collect();
    let filter: BTreeSet<String> = cluster;
    autoroute_project(
        &mut project,
        &library,
        Some(&filter),
        "front_copper",
        RouteMode::Astar,
        true,
        true,
        max_iterations,
        None,
        None,
        &reporter,
    );
    let after_shorts = count_shorts(&project);

    let applied = after_shorts < before_shorts;
    if applied {
        if let Err(status) = publish_routing_edit(&state, &id, baseline, project).await {
            reporter.report(|p| {
                p.running = false;
                p.status = "error".into();
                p.message = "Short repair discarded. Re-read the board.".into();
            });
            return (status, "Short repair discarded. Re-read the board.").into_response();
        }
    }
    let final_shorts = if applied { after_shorts } else { before_shorts };

    reporter.report(|p| {
        p.running = false;
        p.status = "done".to_string();
        p.message = format!(
            "fix_shorts: {} shorts → {} {}",
            before_shorts,
            final_shorts,
            if applied { "(applied)" } else { "(reverted)" },
        );
    });


    (
        StatusCode::OK,
        Json(FixShortsResponse {
            before_shorts,
            after_shorts: final_shorts,
            rerouted_nets,
            applied,
        }),
    )
        .into_response()
}

#[cfg(test)]
mod length_tune_api_tests {
    use super::*;
    use crate::{db::ProjectDb, LibraryPaths};
    use axum::{
        body::Body,
        http::{Request, StatusCode},
        routing::post,
        Router,
    };
    use core_rs::{BoardTrace, Project};
    use std::{
        sync::Arc,
        time::{SystemTime, UNIX_EPOCH},
    };
    use tower::ServiceExt;

    struct TestDirectory(std::path::PathBuf);

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    struct TestState {
        // Drop database handles before removing the owned directory.
        state: AppState,
        _directory: TestDirectory,
    }

    impl std::ops::Deref for TestState {
        type Target = AppState;

        fn deref(&self) -> &Self::Target {
            &self.state
        }
    }

    fn state() -> TestState {
        let suffix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        state_at(suffix)
    }

    fn state_at(suffix: u128) -> TestState {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        // as_nanos() changes the unit, not the clock's resolution. Parallel
        // tests can observe the same tick; never reuse an existing directory.
        let directory = loop {
            let root = std::env::temp_dir().join(format!(
                "air-eda-length-tune-api-{}-{suffix}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed),
            ));
            match std::fs::create_dir(&root) {
                Ok(()) => break TestDirectory(root),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("cannot create test fixture {}: {error}", root.display()),
            }
        };
        let paths = LibraryPaths::new(directory.0.join("library"));
        paths.ensure_dirs().unwrap();
        let state = AppState::new(
            paths,
            String::new(),
            Arc::new(ProjectDb::open(&directory.0.join("projects.sqlite")).unwrap()),
        );
        TestState {
            state,
            _directory: directory,
        }
    }

    #[test]
    fn same_clock_tick_fixtures_have_independent_persistent_stores() {
        let tick = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let first = state_at(tick);
        let second = state_at(tick);
        assert_ne!(
            first.paths.root, second.paths.root,
            "a clock tick is not a unique fixture ID"
        );
        let mut first_project = Project::new("shared-id");
        first_project.name = "first fixture".into();
        let mut second_project = first_project.clone();
        second_project.name = "second fixture".into();
        // Another fixture's active SQLite writer must not block this save.
        // With the old shared path, the read-to-write upgrade fails SQLITE_BUSY.
        {
            let mut connection = second.project_db.conn.lock().unwrap();
            let _writer = connection
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .unwrap();
            first.project_db.upsert(&first_project).unwrap();
        }
        second.project_db.upsert(&second_project).unwrap();
        assert_eq!(
            first.project_db.get("shared-id").unwrap().unwrap().name,
            "first fixture"
        );
        assert_eq!(
            second.project_db.get("shared-id").unwrap().unwrap().name,
            "second fixture"
        );
    }

    #[test]
    fn parallel_same_tick_fixtures_keep_concurrent_writes_isolated() {
        const WORKERS: usize = 8;
        let tick = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let start = std::sync::Barrier::new(WORKERS);
        let fixtures = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..WORKERS)
                .map(|worker| {
                    let start = &start;
                    scope.spawn(move || {
                        start.wait();
                        let state = state_at(tick);
                        let mut project = Project::new("same-project-id");
                        for revision in 0..8 {
                            project.name = format!("worker-{worker}-revision-{revision}");
                            state.project_db.upsert(&project).unwrap();
                        }
                        (state, project.name)
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().unwrap())
                .collect::<Vec<_>>()
        });
        let roots: std::collections::BTreeSet<_> = fixtures
            .iter()
            .map(|(state, _)| &state.paths.root)
            .collect();
        assert_eq!(roots.len(), WORKERS);
        for (state, expected_name) in fixtures {
            let stored = state.project_db.get("same-project-id").unwrap().unwrap();
            assert_eq!(stored.name, expected_name);
        }
    }

    #[tokio::test]
    async fn preview_and_commit_use_the_persisted_trace_and_return_the_updated_board() {
        let state = state();
        let mut project = Project {
            id: "tune-api".into(),
            name: "Tune API".into(),
            ..Project::default()
        };
        project.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: "stored-run".into(),
            layer: "front_copper".into(),
            width: 2.0,
            net_name: Some("SIG".into()),
            x1: 0.0,
            y1: 0.0,
            x2: 120.0,
            y2: 0.0,
        });
        project.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: "silk-run".into(),
            layer: "silkscreen".into(),
            width: 2.0,
            net_name: Some("SIG".into()),
            x1: 0.0,
            y1: 20.0,
            x2: 120.0,
            y2: 20.0,
        });
        state.persist_project(&mut project);
        state
            .projects
            .write()
            .await
            .insert(project.id.clone(), project);
        let app = Router::new()
            .route(
                "/api/v1/projects/:id/autoroute/length-tune/preview",
                post(preview_length_tune_handler),
            )
            .route(
                "/api/v1/projects/:id/autoroute/length-tune/commit",
                post(commit_length_tune_handler),
            )
            .with_state(state.clone());

        let preview = app.clone().oneshot(
            Request::post("/api/v1/projects/tune-api/autoroute/length-tune/preview")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"x":50,"y":5,"target":300,"tolerance":5,"visible_layers":["front_copper"]}"#))
                .unwrap(),
        ).await.unwrap();
        assert_eq!(preview.status(), StatusCode::OK);
        let preview_json: serde_json::Value = serde_json::from_slice(
            &axum::body::to_bytes(preview.into_body(), usize::MAX)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(preview_json["source_trace_id"], "stored-run");
        assert!(preview_json["teeth"].as_u64().unwrap() > 0);

        let silk = app
            .clone()
            .oneshot(
                Request::post("/api/v1/projects/tune-api/autoroute/length-tune/preview")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"trace_id":"silk-run","x":50,"y":20,"target":300,"tolerance":5}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(silk.status(), StatusCode::UNPROCESSABLE_ENTITY);

        let committed = app
            .oneshot(
                Request::post("/api/v1/projects/tune-api/autoroute/length-tune/commit")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"trace_id":"stored-run","x":50,"y":30,"target":300,"tolerance":5}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(committed.status(), StatusCode::OK);
        let stored = state.project_db.get("tune-api").unwrap().unwrap();
        assert!(stored
            .board
            .traces
            .iter()
            .all(|trace| trace.id != "stored-run"));
        assert!(stored
            .board
            .traces
            .iter()
            .any(|trace| trace.id.starts_with("lt-SIG-")));
    }

    #[tokio::test]
    async fn diff_pair_command_uses_the_persisted_board_stackup_not_client_layer_count() {
        let state = state();
        let mut project = Project {
            id: "diff-api".into(),
            name: "Diff API".into(),
            ..Project::default()
        };
        project.board.layer_count = 2;
        for (id, net, y) in [("p", "USB_P", 0.0), ("n", "USB_N", 20.0)] {
            project.board.traces.push(BoardTrace {
                bulge: 0.0,
                id: id.into(),
                layer: "front_copper".into(),
                width: 2.0,
                net_name: Some(net.into()),
                x1: 0.0,
                y1: y,
                x2: 120.0,
                y2: y,
            });
        }
        state.persist_project(&mut project);
        state
            .projects
            .write()
            .await
            .insert(project.id.clone(), project);
        let app = Router::new()
            .route(
                "/api/v1/projects/:id/autoroute/match-diff-pairs",
                post(match_diff_pairs_handler),
            )
            .with_state(state.clone());

        let response = app
            .oneshot(
                Request::post("/api/v1/projects/diff-api/autoroute/match-diff-pairs")
                    .header("content-type", "application/json")
                    // `layer_count` is intentionally ignored: board.layer_count is
                    // the source of authority for this command.
                    .body(Body::from(r#"{"offset":0,"tolerance":5,"layer_count":20}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let stored = state.project_db.get("diff-api").unwrap().unwrap();
        assert_eq!(stored.board.layer_count, 2);
    }

    #[tokio::test]
    async fn regular_routing_commands_ignore_client_layer_count_and_keep_board_stackup() {
        let state = state();
        let mut project = Project {
            id: "stackup-api".into(),
            name: "Stackup API".into(),
            ..Project::default()
        };
        project.board.layer_count = 2;
        state.persist_project(&mut project);
        state
            .projects
            .write()
            .await
            .insert(project.id.clone(), project);
        let app = Router::new()
            .route(
                "/api/v1/projects/:id/autoroute",
                post(autoroute_project_handler),
            )
            .route(
                "/api/v1/projects/:id/autoroute/match-lengths",
                post(match_lengths_handler),
            )
            .with_state(state.clone());

        let autoroute = app
            .clone()
            .oneshot(
                Request::post("/api/v1/projects/stackup-api/autoroute")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"layer_count":20}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(autoroute.status(), StatusCode::OK);

        let length_match = app
            .oneshot(
                Request::post("/api/v1/projects/stackup-api/autoroute/match-lengths")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"layer_count":20}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(length_match.status(), StatusCode::OK);
        assert_eq!(
            state
                .project_db
                .get("stackup-api")
                .unwrap()
                .unwrap()
                .board
                .layer_count,
            2
        );
    }
}

#[cfg(test)]
mod snapshot_tests {
    use super::*;

    #[test]
    fn routing_never_overwrites_intervening_design_rule_edits() {
        let db = ProjectDb::open(std::path::Path::new(":memory:")).unwrap();
        let baseline = Project::new("routing-snapshot");
        let mut current = baseline.clone();
        current.design_rules.min_clearance += 1.0;
        db.upsert(&current).unwrap();
        let before = serde_json::to_value(&current).unwrap();
        assert_eq!(
            commit_routed_snapshot(&mut current, &baseline, baseline.clone(), &db)
                .unwrap_err()
                .0,
            StatusCode::CONFLICT
        );
        assert_eq!(serde_json::to_value(&current).unwrap(), before);
        assert_eq!(
            serde_json::to_value(db.get(&current.id).unwrap().unwrap()).unwrap(),
            before
        );
        let baseline = current.clone();
        let mut routed = baseline.clone();
        routed.name = "accepted snapshot".into();
        commit_routed_snapshot(&mut current, &baseline, routed, &db).unwrap();
        assert_eq!(current.name, "accepted snapshot");
    }
}
