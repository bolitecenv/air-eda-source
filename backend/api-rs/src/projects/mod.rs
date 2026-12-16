// Project lifecycle handlers: create / get / changeset / board / validate / save / load.
use crate::auth::State;
use crate::kicad_symbol::SymbolGraphic;
use crate::sheet::{
    build_module_hierarchy_sheet, build_module_sheet, connectivity::persisted_nets, migrate,
    SCHEMATIC_WIDTH,
};
use crate::{AppState, ErrorResponse};
use axum::{
    extract::{Path, Query},
    http::StatusCode,
    response::IntoResponse,
    Json,
};
use core_rs::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};

mod connectivity;
mod extraction;
pub(crate) use connectivity::*;
mod wire_commands;
pub(crate) use wire_commands::*;
pub(crate) mod board_preview;
pub(crate) use board_preview::*;
mod board_updates;
pub(crate) use board_updates::*;
mod navigation;
pub(crate) use navigation::{get_navigation, navigation_thumbnail, set_navigation};
mod smart;
pub(crate) use smart::smart_layout;
mod layout;
pub(crate) use layout::*;
mod checks;
pub(crate) use checks::*;
mod project_preview;
pub(crate) use project_preview::*;
mod symbols;
use symbols::project_symbol_graphics;
/// Server-side undo/redo history for one project, kept for the current editing
/// session (not persisted). Every accepted edit stores exact server-side
/// before/after snapshots. Undo restores the preceding snapshot and redo
/// restores the accepted snapshot, so derived connectivity and normalization
/// cannot make an inverse operation fail. The browser and MCP server share
/// this single history instead of keeping their own snapshots.
pub(crate) mod undo;
pub(crate) use undo::{redo_project, undo_project};
pub(crate) type ProjectHistory = undo::ProjectHistory;

mod symbol_units;
pub(crate) use symbol_units::{apply_symbol_units, get_symbol_units, preview_symbol_units};
// Apply creation defaults here so loading a legacy project keeps its saved DFM policy.
fn new_project(id: String, name: Option<String>) -> Project {
    Project {
        id,
        name: name.unwrap_or_else(|| "AIR-eda demo project".to_string()),
        design_rules: DesignRulesConfig {
            jlcdfm_assembly_checks: true,
            ..DesignRulesConfig::default()
        },
        ..Project::default()
    }
}

pub(crate) async fn create_project(
    State(state): State<AppState>,
    Json(request): Json<CreateProjectRequest>,
) -> impl IntoResponse {
    if !crate::workspace::valid_id(&request.id) {
        return crate::project_versions::failure(StatusCode::BAD_REQUEST, "invalid project id");
    }
    let access = match crate::workspace::creation_access(&state, &request.options) {
        Ok(access) => access,
        Err(error) => return error.into_response(),
    };
    if request
        .name
        .as_ref()
        .is_some_and(|name| name.trim().is_empty() || name.len() > 480)
    {
        return crate::project_versions::failure(StatusCode::BAD_REQUEST, "invalid project name");
    }
    let mut project = new_project(request.id.clone(), request.name);
    project.design_rules.via_in_pad_plan = request.via_in_pad_plan;
    if let Some(profile) = request.fabrication_profile {
        if let Err(e) = project.initialize_fabrication(profile) {
            return crate::project_versions::failure(StatusCode::BAD_REQUEST, e);
        }
    }

    {
        let mut projects = state.projects.write().await;
        if projects.contains_key(&request.id) || state.project_db.contains(&request.id) {
            return (
                StatusCode::CONFLICT,
                Json(ErrorResponse {
                    error: "project id already exists".into(),
                }),
            )
                .into_response();
        }
        // Keep a durable starting state so the first live edit can be rewound.
        if let Err(error) =
            crate::workspace::with_creation(access, || state.project_db.upsert(&project))
        {
            return crate::project_versions::failure(StatusCode::INTERNAL_SERVER_ERROR, error);
        }
        projects.insert(request.id, project.clone());
    }
    state.announce_revision(&project);

    (StatusCode::CREATED, Json(project)).into_response()
}

pub(crate) async fn ensure_project(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    let project = {
        let mut projects = state.projects.write().await;
        if !projects.contains_key(&id) {
            let project = match state.project_db.get(&id) {
                Ok(Some(project)) => project,
                Ok(None) => new_project(id.clone(), None),
                Err(error) => {
                    return crate::project_versions::failure(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        error,
                    )
                }
            };
            if let Err(error) = state.project_db.upsert(&project) {
                return crate::project_versions::failure(StatusCode::INTERNAL_SERVER_ERROR, error);
            }
            projects.insert(id.clone(), project);
        }
        let project = projects.get(&id).unwrap().clone();
        if !state.project_db.contains(&id) {
            if let Err(error) = state.project_db.upsert(&project) {
                return crate::project_versions::failure(StatusCode::INTERNAL_SERVER_ERROR, error);
            }
        }
        project
    };
    // Idempotent: ensuring an existing project creates no history or notification.
    state.announce_revision(&project);
    Json(project).into_response()
}

pub(crate) mod board_snapshot;

pub(crate) async fn get_project(
    Path(id): Path<String>,
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
) -> impl IntoResponse {
    let mut projects = state.projects.write().await;

    if let Some(project) = projects.get_mut(&id) {
        let pinned = crate::project_archive::pin_library(project, &state.paths.root);
        if !pinned && headers.contains_key("x-air-pcb-context") {
            let snapshot = board_snapshot::Snapshot::new(project);
            if let Some(fields) = snapshot.fields_since(project, &headers) {
                return snapshot.partial(fields);
            }
        }
        let graphics = project_symbol_graphics(&state, project);
        if migrate::freeze_wires(project, &graphics) || pinned {
            refresh_geometric_nets_for_project(&state, project);
            state.persist_project(project);
        }
        let snapshot = board_snapshot::Snapshot::new(project);
        // Prime the same content-addressed representation used on save. A first
        // edit should not pay the one-time cost of encoding an entire imported PCB.
        if project.board.traces.len() + project.board.vias.len() >= 1000 {
            let mut cache = state.pcb_encoding.lock().unwrap();
            if !snapshot.cached(&cache) {
                let board = snapshot.encode(project, &mut cache);
                drop(cache);
                if let Err(error) =
                    crate::project_activity::prepare_board(&state.project_db, &id, &board)
                {
                    tracing::warn!("Could not prepare stored PCB {id}: {error}");
                }
            }
        }
        return snapshot.full(project);
    }

    (
        StatusCode::NOT_FOUND,
        Json(ErrorResponse {
            error: format!("project not found: {}", id),
        }),
    )
        .into_response()
}

/// Delete a project entirely — from memory, the durable store and the undo
/// history. Used to clean up scratch/test projects; there is no "trash".
pub(crate) async fn delete_project(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    // Hold the project lock across the durable transaction: an edit must not
    // repersist a project between its DB deletion and removal from memory.
    // On storage failure retain both the live design and undo history.
    let mut projects = state.projects.write().await;
    let in_db = match state.project_db.delete(&id) {
        Ok(deleted) => deleted,
        Err(error) => {
            tracing::error!("failed to delete project {id} from db: {error}");
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse {
                    error: "プロジェクトを削除できませんでした。データは保持されています。"
                        .to_string(),
                }),
            )
                .into_response();
        }
    };
    let in_memory = projects.remove(&id).is_some();
    state.project_history.write().await.remove(&id);

    if in_memory || in_db {
        (StatusCode::NO_CONTENT).into_response()
    } else {
        (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("project not found: {}", id),
            }),
        )
            .into_response()
    }
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub(crate) struct ModuleSummaryDto {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) interface_version: u32,
    pub(crate) description: Option<String>,
    pub(crate) port_count: usize,
    pub(crate) component_count: usize,
    pub(crate) instance_count: usize,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub(crate) struct ModuleInstanceRelationshipDto {
    pub(crate) parent_module_id: String,
    pub(crate) instance_id: String,
    pub(crate) refdes: String,
    pub(crate) module_id: String,
    pub(crate) expected_interface_version: u32,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub(crate) struct HierarchyResponse {
    pub(crate) top_module_id: String,
    pub(crate) modules: Vec<ModuleSummaryDto>,
    pub(crate) instances: Vec<ModuleInstanceRelationshipDto>,
}

fn hierarchy_response(project: &Project) -> HierarchyResponse {
    let modules = project
        .schematic
        .modules
        .values()
        .map(|module| ModuleSummaryDto {
            id: module.id.clone(),
            name: module.name.clone(),
            interface_version: module.interface_version,
            description: module.description.clone(),
            port_count: module.ports.len(),
            component_count: module.components.len(),
            instance_count: module.instances.len(),
        })
        .collect();
    let instances = project
        .schematic
        .modules
        .iter()
        .flat_map(|(parent_module_id, module)| {
            module
                .instances
                .iter()
                .map(move |instance| ModuleInstanceRelationshipDto {
                    parent_module_id: parent_module_id.clone(),
                    instance_id: instance.id.clone(),
                    refdes: instance.refdes.clone(),
                    module_id: instance.module_id.clone(),
                    expected_interface_version: instance.expected_interface_version,
                })
        })
        .collect();
    HierarchyResponse {
        top_module_id: project.schematic.top_module_id.clone(),
        modules,
        instances,
    }
}

fn synchronized_hierarchy_view(project: &Project) -> Project {
    let mut project = project.clone();
    project.schematic.synchronize_top_module_from_legacy_view();
    project
}

pub(crate) async fn get_project_hierarchy(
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
    let project = synchronized_hierarchy_view(project);
    (StatusCode::OK, Json(hierarchy_response(&project))).into_response()
}

#[derive(Debug, Serialize)]
pub(crate) struct ExpandedComponentsResponse {
    pub(crate) components: Vec<ExpandedComponent>,
    pub(crate) issues: Vec<HierarchyExpansionIssue>,
}

pub(crate) async fn get_expanded_components(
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
    let project = synchronized_hierarchy_view(project);
    let expansion = expand_components(&project.schematic);
    (
        StatusCode::OK,
        Json(ExpandedComponentsResponse {
            components: expansion.components,
            issues: expansion.issues,
        }),
    )
        .into_response()
}

pub(crate) async fn get_project_module(
    Path((id, module_id)): Path<(String, String)>,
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
    let project = synchronized_hierarchy_view(project);
    let Some(module) = project.schematic.modules.get(&module_id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("module not found: {}", module_id),
            }),
        )
            .into_response();
    };
    (StatusCode::OK, Json(module.clone())).into_response()
}

pub(crate) async fn run_module_validation(
    Path((id, module_id)): Path<(String, String)>,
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
    let project = synchronized_hierarchy_view(project);
    let Some(report) = run_module_hierarchy_validation(&project.schematic, &module_id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("module not found: {}", module_id),
            }),
        )
            .into_response();
    };
    (StatusCode::OK, Json(ValidationResponse { report })).into_response()
}

#[derive(Debug, Serialize)]
pub(crate) struct RevisionResponse {
    /// Changes whenever the schematic or board changes. Cheap to poll so the web
    /// editor can live-sync edits made via the MCP server / API.
    pub(crate) revision: u64,
}

pub(crate) async fn get_project_revision(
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
        Json(RevisionResponse {
            revision: crate::project_revision(project),
        }),
    )
        .into_response()
}

pub(crate) async fn apply_project_changeset(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(changeset): Json<ChangeSet>,
) -> impl IntoResponse {
    // Prepare on a private snapshot. The registry is shared only for lookup
    // and publication, never for geometry or schematic reconstruction.
    let Some(mut candidate) = state.projects.read().await.get(&id).cloned() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let worker = state.clone();
    let prepared = tokio::task::spawn_blocking(move || {
        let base = crate::project_revision(&candidate);
        let before = prepare_changeset(&worker, &mut candidate, &changeset)?;
        Ok::<_, String>((base, before, candidate, changeset))
    })
    .await;
    let (base, before, mut candidate, changeset) = match prepared {
        Ok(Ok(v)) => v,
        Ok(Err(error)) => {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(ErrorResponse { error }),
            )
                .into_response()
        }
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    let mut projects = state.projects.write().await;
    let Some(project) = projects.get_mut(&id) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if crate::project_revision(project) != base {
        return (
            StatusCode::CONFLICT,
            Json(ErrorResponse {
                error: "Project changed during edit. Re-read and retry.".into(),
            }),
        )
            .into_response();
    }
    if !state.store_project(&mut candidate) {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    *project = candidate;
    state
        .project_history
        .write()
        .await
        .entry(id)
        .or_default()
        .record(before, project.clone(), changeset.clone());
    let revision = state.announce_revision(project);
    let saved = project.clone();
    drop(projects);
    (
        StatusCode::OK,
        crate::revision_header(revision),
        Json(ChangeSetApplyResponse {
            project: saved,
            applied_changeset_id: changeset.id,
        }),
    )
        .into_response()
}

/// Apply, record history, persist. The caller holds the projects write lock,
/// so a caller that checked the revision first applies against exactly it.
/// On error the project is left as it was.
pub(crate) async fn apply_changeset_to_project(
    state: &AppState,
    id: &str,
    project: &mut Project,
    changeset: &ChangeSet,
) -> Result<u64, String> {
    let before = prepare_changeset(state, project, changeset)?;
    if !state.store_project(project) {
        *project = before;
        return Err("Could not persist changeset".into());
    }
    {
        let mut histories = state.project_history.write().await;
        histories.entry(id.to_string()).or_default().record(
            before,
            project.clone(),
            changeset.clone(),
        );
    }
    Ok(state.announce_revision(project))
}

fn prepare_changeset(
    state: &AppState,
    project: &mut Project,
    changeset: &ChangeSet,
) -> Result<Project, String> {
    if changeset_has_legacy_wire_layout(changeset) {
        return Err(
            "legacy routes and wire_links are migration-only; submit authored wires".to_string(),
        );
    }

    // An old project is converted before every edit, not just a wire edit. A
    // placement or label change must never be able to save endpoint pairs back
    // over the authored geometry that replaces them.
    let original = project.clone();
    let graphics = project_symbol_graphics(state, project);
    if changeset
        .operations
        .iter()
        .any(|op| matches!(op, ChangeSetOperation::ExtractModule { .. }))
    {
        let [ChangeSetOperation::ExtractModule { request }] = changeset.operations.as_slice()
        else {
            return Err("Module extraction must be a standalone atomic changeset; preview each extraction first".into());
        };
        if request.expected_fingerprint.as_deref()
            != Some(extraction::fingerprint(project, request, &graphics).as_str())
        {
            return Err("Extraction preview is missing or stale; preview the exact selection again before applying".into());
        }
        let (candidate, preview) = extraction::prepare(project, request, &graphics)?;
        if request.expected_fingerprint.as_deref() != Some(preview.source_fingerprint.as_str()) {
            return Err("Extraction preview is missing or stale; preview the exact selection again before applying".into());
        }
        *project = candidate;
        return Ok(original);
    }
    migrate::freeze_wires(project, &graphics);
    let before = project.clone();
    if let Err(error) = apply_changeset(project, changeset) {
        *project = original;
        return Err(error.to_string());
    }
    crate::project_archive::pin_library(project, &state.paths.root);
    refresh_geometric_nets_for_project(state, project);
    // A membership edit is valid only if authored geometry preserves it.
    if let Some(lost) = project_preview::lost_requested_connections(project, changeset).first() {
        *project = original;
        let hint = if lost.contains("schematic/connect-nets") {
            ""
        } else {
            "; arrange parts then use schematic/connect-nets or connect-pins-as-wire"
        };
        return Err(format!("connection postcondition failed: {lost}{hint}"));
    }

    Ok(before)
}

fn changeset_has_legacy_wire_layout(changeset: &ChangeSet) -> bool {
    changeset.operations.iter().any(|operation| {
        matches!(
            operation,
            ChangeSetOperation::PatchModuleLayout {
                routes: Some(_),
                ..
            } | ChangeSetOperation::PatchModuleLayout {
                wire_links: Some(_),
                ..
            }
        )
    })
}

/// Plans an extraction without changing the project. Confirmation submits the
/// same request as an `extract_module` ChangeSet operation.
pub(crate) async fn preview_module_extraction_handler(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<ModuleExtractionRequest>,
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
    let graphics = project_symbol_graphics(&state, project);
    match extraction::prepare(project, &request, &graphics) {
        Ok((_, preview)) => (StatusCode::OK, Json(preview)).into_response(),
        Err(error) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(ErrorResponse {
                error: error.to_string(),
            }),
        )
            .into_response(),
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct RestoreProjectRequest {
    pub(crate) project: Project,
}

pub(crate) async fn restore_project(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<RestoreProjectRequest>,
) -> impl IntoResponse {
    let mut project = request.project;
    if project.id != id {
        return (
            StatusCode::BAD_REQUEST,
            Json(ErrorResponse {
                error: format!("project id mismatch: path={} body={}", id, project.id),
            }),
        )
            .into_response();
    }

    crate::project_archive::pin_library(&mut project, &state.paths.root);
    {
        let mut projects = state.projects.write().await;
        projects.insert(id.clone(), project.clone());
    }
    {
        let mut histories = state.project_history.write().await;
        if let Some(history) = histories.get_mut(&id) {
            history.clear();
        }
    }
    state.persist_project(&mut project);

    (StatusCode::OK, Json(project)).into_response()
}

/// Pin counts for the components' symbols, so ERC can tell a pin that is left
/// open from one the symbol does not have.
async fn validation_context(state: &AppState, project: &Project) -> ValidationContext {
    let library = state.project_footprints(project).await;

    let mut context = ValidationContext::default();
    for component in &project.schematic.components {
        let Some(symbol_ref) = component.symbol_ref.as_deref().map(str::trim) else {
            continue;
        };
        if symbol_ref.is_empty() {
            continue;
        }

        let pin_count = library
            .values()
            .find(|part| {
                part.symbol_ref
                    .as_deref()
                    .map(|value| value.eq_ignore_ascii_case(symbol_ref))
                    .unwrap_or(false)
                    && !part.pins.is_empty()
            })
            .map(|part| part.pins.len());

        if let Some(count) = pin_count {
            context.pin_counts.insert(component.id.clone(), count);
        }
    }

    context
}

pub(crate) async fn save_project(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> impl IntoResponse {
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

    crate::project_archive::pin_library(project, &state.paths.root);
    if let Err(error) = state.project_db.upsert(project) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse {
                error: format!("failed to save project: {}", error),
            }),
        )
            .into_response();
    }

    (
        StatusCode::OK,
        Json(ProjectPersistResponse {
            id: id.clone(),
            file_path: format!("sqlite:projects/{}", id),
        }),
    )
        .into_response()
}

pub(crate) async fn load_project(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    let mut loaded_project = match state.project_db.get(&id) {
        Ok(Some(project)) => project,
        Ok(None) => {
            return (
                StatusCode::NOT_FOUND,
                Json(ErrorResponse {
                    error: format!("project not found in store: {}", id),
                }),
            )
                .into_response();
        }
        Err(error) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse {
                    error: format!("failed to load project: {}", error),
                }),
            )
                .into_response();
        }
    };

    loaded_project.id = id.clone();

    {
        let mut projects = state.projects.write().await;
        projects.insert(id, loaded_project.clone());
    }
    // Replaces the content of a project an editor may have open, so it has to
    // announce even though loading does not write back to the store.
    state.announce_revision(&loaded_project);

    (StatusCode::OK, Json(loaded_project)).into_response()
}

#[derive(Debug, Deserialize)]
pub(crate) struct CreateProjectRequest {
    #[serde(default)]
    pub(crate) via_in_pad_plan: core_rs::model::ViaInPadPlan,
    pub(crate) fabrication_profile: Option<core_rs::fabrication::FabricationProfile>,
    #[serde(flatten)]
    pub(crate) options: crate::workspace::CreateOptions,
    pub(crate) id: String,
    pub(crate) name: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct ChangeSetApplyResponse {
    pub(crate) project: Project,
    pub(crate) applied_changeset_id: String,
}

#[derive(Debug, Serialize)]
pub(crate) struct ValidationResponse {
    pub(crate) report: ValidationReport,
}

#[derive(Debug, Serialize)]
pub(crate) struct ProjectPersistResponse {
    pub(crate) id: String,
    pub(crate) file_path: String,
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod project_preview_tests;
