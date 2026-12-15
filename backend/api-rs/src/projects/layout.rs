//! Schematic arrangement and layout patch persistence.
use crate::auth::State;
use crate::kicad_symbol::SymbolGraphic;
use crate::sheet::migrate;
use crate::{AppState, ErrorResponse};
use axum::{extract::Path, http::StatusCode, response::IntoResponse, Json};
use core_rs::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

use super::connectivity::{
    labels_following_component_placements, refresh_geometric_nets,
    refresh_geometric_nets_for_project, same_hierarchical_nets,
    wires_following_component_placements,
};
use super::symbols::project_symbol_graphics;
use super::synchronized_hierarchy_view;

/// Arrange one sheet using designer-supplied functional blocks. Omitted blocks
/// retain the legacy part-role zones for existing clients. Kept placements are
/// obstacles; moving already-wired groups must preserve their connectivity.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct ArrangeRequest {
    pub(crate) origin_x: Option<f64>,
    pub(crate) origin_y: Option<f64>,
    pub(crate) gap: Option<f64>,
    pub(crate) zone_gap: Option<f64>,
    pub(crate) max_height: Option<f64>,
    #[serde(default)]
    pub(crate) replace: bool,
    #[serde(default)]
    pub(crate) blocks: Vec<crate::sheet::functional::FunctionalBlock>,
}

#[derive(Debug, Serialize)]
pub(crate) struct ArrangeResponse {
    pub(crate) placed: usize,
    pub(crate) kept: usize,
    pub(crate) zones: Vec<crate::sheet::arrange::ZoneBounds>,
    pub(crate) blocks: Vec<crate::sheet::functional::BlockBounds>,
    pub(crate) project: Project,
}

/// Arrange, apply, persist. Shared so the MCP-facing endpoint and the editor's
/// open-a-project path place parts by exactly one policy.
async fn arrange_and_apply(
    state: &AppState,
    id: &str,
    request: ArrangeRequest,
) -> Result<ArrangeResponse, (StatusCode, String)> {
    // Symbol sizes first, under a read lock: a zone column is only as wide as
    // its widest part, and the old fixed grid ignored that and overlapped every
    // large symbol with its neighbour.
    let (snapshot, graphics) = {
        let projects = state.projects.read().await;
        let project = projects
            .get(id)
            .ok_or_else(|| (StatusCode::NOT_FOUND, format!("project not found: {}", id)))?
            .clone();
        let graphics = project_symbol_graphics(state, &project);
        (project, graphics)
    };

    let defaults = crate::sheet::arrange::ArrangeOptions::default();
    let options = crate::sheet::arrange::ArrangeOptions {
        origin_x: request.origin_x.unwrap_or(defaults.origin_x),
        origin_y: request.origin_y.unwrap_or(defaults.origin_y),
        gap: request.gap.unwrap_or(defaults.gap),
        zone_gap: request.zone_gap.unwrap_or(defaults.zone_gap),
        max_height: request.max_height.unwrap_or(defaults.max_height),
        replace: request.replace,
    };
    let arrangement = crate::sheet::functional::arrange_functional(
        &snapshot,
        &graphics,
        &options,
        &request.blocks,
    )
    .map_err(|error| (StatusCode::UNPROCESSABLE_ENTITY, error))?;
    let placed = arrangement
        .placements
        .iter()
        .filter(|(component_id, placement)| {
            snapshot
                .schematic
                .layout
                .components
                .get(*component_id)
                .map(|before| before.x != placement.x || before.y != placement.y)
                .unwrap_or(true)
        })
        .count();

    let mut projects = state.projects.write().await;
    let project = projects
        .get_mut(id)
        .ok_or_else(|| (StatusCode::NOT_FOUND, format!("project not found: {}", id)))?;

    if crate::project_revision(project) != crate::project_revision(&snapshot) {
        return Err((
            StatusCode::CONFLICT,
            "project changed during arrangement; re-read before retrying".into(),
        ));
    }
    // Through a ChangeSet like every other layout edit, so it lands in history
    // and can be undone in one step.
    let original = project.clone();
    migrate::freeze_wires(project, &graphics);
    let top_module_id = project.schematic.top_module_id.clone();
    let before = project.clone();
    let wires = wires_following_component_placements(
        project,
        &top_module_id,
        &arrangement.placements,
        &graphics,
    );
    let labels = labels_following_component_placements(
        project,
        &top_module_id,
        &arrangement.placements,
        &graphics,
    );
    let changeset = ChangeSet {
        id: format!("arrange-schematic-{}", top_module_id),
        author: "arrange".to_string(),
        operations: vec![ChangeSetOperation::PatchModuleLayout {
            module_id: top_module_id,
            components: Some(arrangement.placements.clone()),
            instances: None,
            routes: None,
            labels,
            label_nets: None,
            label_mirrors: None,
            page: None,
            annotations: None,
            wire_links: None,
            wires,
        }],
        rationale: Some(
            if request.blocks.is_empty() {
                "arrange schematic into zones"
            } else {
                "arrange schematic into functional blocks"
            }
            .into(),
        ),
        created_at: String::new(),
    };
    if let Err(error) = apply_changeset(project, &changeset) {
        *project = original;
        return Err((StatusCode::UNPROCESSABLE_ENTITY, error.to_string()));
    }
    refresh_geometric_nets(project, &graphics);
    if !request.blocks.is_empty() && !arrangement_preserves_nets(&before, project) {
        *project = original;
        return Err((StatusCode::UNPROCESSABLE_ENTITY,
            "functional arrangement would change connectivity; keep existing wiring and revise the placement".into()));
    }

    {
        let mut histories = state.project_history.write().await;
        histories
            .entry(id.to_string())
            .or_default()
            .record_with_merge_key(before, project.clone(), changeset, None);
    }
    state.persist_project(project);

    Ok(ArrangeResponse {
        placed,
        kept: arrangement.kept,
        zones: arrangement.zones,
        blocks: arrangement.blocks,
        project: project.clone(),
    })
}

pub(crate) async fn arrange_schematic(
    Path(id): Path<String>,
    State(state): State<AppState>,
    body: Option<Json<ArrangeRequest>>,
) -> impl IntoResponse {
    let request = body.map(|Json(value)| value).unwrap_or_default();
    match arrange_and_apply(&state, &id, request).await {
        Ok(response) => (StatusCode::OK, Json(response)).into_response(),
        Err((status, error)) => (status, Json(ErrorResponse { error })).into_response(),
    }
}

/// Arrange one hierarchical module with the same zone policy as the top-level
/// schematic.  A module's local endpoints are projected into the flat view the
/// arranger consumes; the resulting placements are still committed to that
/// module through a normal ChangeSet.
pub(crate) async fn arrange_module_schematic(
    Path((id, module_id)): Path<(String, String)>,
    State(state): State<AppState>,
    body: Option<Json<ArrangeRequest>>,
) -> impl IntoResponse {
    let request = body.map(|Json(value)| value).unwrap_or_default();
    let (graphics, module_view, baseline_revision) = {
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
        let snapshot = synchronized_hierarchy_view(project);
        let Some(module) = snapshot.schematic.modules.get(&module_id) else {
            return (
                StatusCode::NOT_FOUND,
                Json(ErrorResponse {
                    error: format!("module not found: {module_id}"),
                }),
            )
                .into_response();
        };
        let graphics = project_symbol_graphics(&state, &snapshot);
        let mut module_view = snapshot.clone();
        module_view.schematic.components = module.components.clone();
        module_view.schematic.layout = module.layout.clone();
        module_view.schematic.nets = module
            .nets
            .iter()
            .map(|net| core_rs::Net {
                name: net.name.clone(),
                pins: net
                    .endpoints
                    .iter()
                    .filter_map(|endpoint| match endpoint {
                        core_rs::NetEndpoint::ComponentPin { component_id, pin } => {
                            Some(format!("{component_id}:{pin}"))
                        }
                        _ => None,
                    })
                    .collect(),
            })
            .collect();
        (graphics, module_view, crate::project_revision(project))
    };
    let defaults = crate::sheet::arrange::ArrangeOptions::default();
    let options = crate::sheet::arrange::ArrangeOptions {
        origin_x: request.origin_x.unwrap_or(defaults.origin_x),
        origin_y: request.origin_y.unwrap_or(defaults.origin_y),
        gap: request.gap.unwrap_or(defaults.gap),
        zone_gap: request.zone_gap.unwrap_or(defaults.zone_gap),
        max_height: request.max_height.unwrap_or(defaults.max_height),
        replace: request.replace,
    };
    let arrangement = match crate::sheet::functional::arrange_functional(
        &module_view,
        &graphics,
        &options,
        &request.blocks,
    ) {
        Ok(arrangement) => arrangement,
        Err(error) => {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(ErrorResponse { error }),
            )
                .into_response()
        }
    };
    let placed = arrangement
        .placements
        .iter()
        .filter(|(component_id, placement)| {
            module_view
                .schematic
                .layout
                .components
                .get(*component_id)
                .map(|before| before.x != placement.x || before.y != placement.y)
                .unwrap_or(true)
        })
        .count();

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
    if crate::project_revision(project) != baseline_revision {
        return (
            StatusCode::CONFLICT,
            Json(ErrorResponse {
                error: "project changed during arrangement; re-read before retrying".into(),
            }),
        )
            .into_response();
    }
    if !project.schematic.modules.contains_key(&module_id) {
        return (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("module not found: {module_id}"),
            }),
        )
            .into_response();
    }
    let original = project.clone();
    migrate::freeze_wires(project, &graphics);
    let before = project.clone();
    let wires = wires_following_component_placements(
        project,
        &module_id,
        &arrangement.placements,
        &graphics,
    );
    let labels = labels_following_component_placements(
        project,
        &module_id,
        &arrangement.placements,
        &graphics,
    );
    let changeset = ChangeSet {
        id: format!("arrange-module-{module_id}"),
        author: "arrange".to_string(),
        operations: vec![ChangeSetOperation::PatchModuleLayout {
            module_id: module_id.clone(),
            components: Some(arrangement.placements.clone()),
            instances: None,
            routes: None,
            labels,
            label_nets: None,
            label_mirrors: None,
            page: None,
            annotations: None,
            wire_links: None,
            wires,
        }],
        rationale: Some(
            if request.blocks.is_empty() {
                "arrange module schematic into zones"
            } else {
                "arrange module schematic into functional blocks"
            }
            .into(),
        ),
        created_at: String::new(),
    };
    if let Err(error) = apply_changeset(project, &changeset) {
        *project = original;
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(ErrorResponse {
                error: error.to_string(),
            }),
        )
            .into_response();
    }
    refresh_geometric_nets(project, &graphics);
    if !request.blocks.is_empty() && !arrangement_preserves_nets(&before, project) {
        *project = original;
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(ErrorResponse {
            error: "functional arrangement would change connectivity; keep existing wiring and revise the placement".into(),
        })).into_response();
    }

    {
        let mut histories = state.project_history.write().await;
        histories
            .entry(id.clone())
            .or_default()
            .record_with_merge_key(before, project.clone(), changeset, None);
    }
    state.persist_project(project);
    (
        StatusCode::OK,
        Json(ArrangeResponse {
            placed,
            kept: arrangement.kept,
            zones: arrangement.zones,
            blocks: arrangement.blocks,
            project: project.clone(),
        }),
    )
        .into_response()
}

fn arrangement_preserves_nets(before: &Project, after: &Project) -> bool {
    before.schematic.modules.iter().all(|(id, module)| {
        after
            .schematic
            .modules
            .get(id)
            .is_some_and(|next| same_hierarchical_nets(&module.nets, &next.nets))
    })
}

/// What the editor calls when it opens a project with unplaced parts. Same
/// zoning, defaults only, and it answers with the project because that is what
/// the editor reloads from.
pub(crate) async fn auto_layout_schematic(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    let context = match crate::project_activity::automatic_layout_context(&state, &id) {
        Ok(context) => context,
        Err(error) => return crate::project_versions::failure(StatusCode::CONFLICT, error),
    };
    crate::project_activity::WRITE_CONTEXT
        .scope(context, async {
            match arrange_and_apply(&state, &id, ArrangeRequest::default()).await {
                Ok(response) => (StatusCode::OK, Json(response.project)).into_response(),
                Err((status, error)) => (status, Json(ErrorResponse { error })).into_response(),
            }
        })
        .await
}

/// Replace the schematic sheet layout (symbol placements + authored wires). The
/// sheet lives with the project so it survives reloads and is the same for every
/// client, rather than being kept in one browser.
/// Partial update: only the parts of the layout that are present are replaced,
/// so symbol placements and label/annotation overlays can be saved independently
/// without one writer clobbering the other's work.
#[derive(Debug, Deserialize)]
pub(crate) struct SchematicLayoutPatch {
    /// Merge keyed entries for agent touch-ups. The editor's default remains
    /// full replacement of each supplied field (including an empty map).
    #[serde(default)]
    pub(crate) merge: bool,
    pub(crate) components: Option<std::collections::BTreeMap<String, SymbolPlacement>>,
    pub(crate) instances: Option<std::collections::BTreeMap<String, ModuleInstancePlacement>>,
    pub(crate) labels: Option<std::collections::BTreeMap<String, WirePoint>>,
    pub(crate) label_nets: Option<std::collections::BTreeSet<String>>,
    /// Free-standing labels drawn mirrored. Sent whole, like the labels.
    #[serde(default)]
    pub(crate) label_mirrors: Option<std::collections::BTreeSet<String>>,
    /// Rectangles and notes drawn on the sheet. Sent whole, like the labels:
    /// the editor owns the set and replaces it.
    pub(crate) annotations: Option<std::collections::BTreeMap<String, SheetAnnotation>>,
    /// Authored wire polylines. Once present, these determine the netlist.
    pub(crate) wires: Option<Vec<SchematicWire>>,
    /// Absolute first vertices of the authored polylines in a marquee move.
    #[serde(default)]
    pub(crate) wire_origins: std::collections::BTreeMap<String, WirePoint>,
    #[serde(default)]
    pub(crate) loose_wire_origins: std::collections::BTreeMap<String, WirePoint>,
    /// Present (even as null) to change the sheet size; omitted leaves it alone.
    /// The custom deserializer is what makes an explicit `null` mean "clear it"
    /// rather than "not supplied" — serde treats both as None otherwise.
    #[serde(default, deserialize_with = "deserialize_present")]
    pub(crate) page: Option<Option<SchematicPage>>,
    /// Coalescing token for server-side undo: consecutive writes with the same
    /// token (one drag/gesture) become a single undo step. Omitted writes each
    /// get their own step.
    #[serde(default)]
    pub(crate) history_token: Option<String>,
}

fn deserialize_present<'de, T, D>(deserializer: D) -> Result<Option<T>, D::Error>
where
    T: serde::Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    T::deserialize(deserializer).map(Some)
}

fn prepare_layout_patch(
    project: &Project,
    module_id: &str,
    patch: &mut SchematicLayoutPatch,
    graphics: &HashMap<String, SymbolGraphic>,
) -> Result<(), &'static str> {
    let Some(module) = project.schematic.modules.get(module_id) else {
        return Ok(());
    };
    if !patch.wire_origins.is_empty()
        && (patch.wires.is_some()
            || patch.wire_origins.keys().any(|id| {
                !module
                    .layout
                    .wires
                    .iter()
                    .any(|wire| &wire.id == id && wire.points.len() >= 2)
            }))
    {
        return Err("selected wire no longer exists or conflicts with an explicit replacement");
    }
    if !patch.loose_wire_origins.is_empty() {
        if patch.annotations.is_some() {
            return Err("cannot move loose wires and replace annotations in the same request");
        }
        let mut annotations = module.layout.annotations.clone();
        for (id, target) in &patch.loose_wire_origins {
            let Some(SheetAnnotation::Wire { points, .. }) = annotations.get_mut(id) else {
                return Err("selected loose wire no longer exists");
            };
            let Some(origin) = points.first().copied() else {
                return Err("selected loose wire is empty");
            };
            for point in points {
                point.x += target.x - origin.x;
                point.y += target.y - origin.y;
            }
        }
        patch.annotations = Some(annotations);
    }
    if patch.merge {
        if let Some(entries) = patch.components.as_mut() {
            let mut merged = module.layout.components.clone();
            merged.append(entries);
            *entries = merged;
        }
        if let Some(entries) = patch.instances.as_mut() {
            let mut merged = module.layout.instances.clone();
            merged.append(entries);
            *entries = merged;
        }
    }
    if let Some(components) = patch.components.as_ref() {
        if patch.wires.is_none() {
            patch.wires =
                wires_following_component_placements(project, module_id, components, graphics);
        }
        if patch.labels.is_none() || patch.merge {
            let mut labels =
                labels_following_component_placements(project, module_id, components, graphics)
                    .unwrap_or_else(|| module.layout.labels.clone());
            if let Some(entries) = patch.labels.as_mut() {
                labels.append(entries);
            }
            patch.labels = Some(labels);
        }
    } else if patch.merge {
        if let Some(entries) = patch.labels.as_mut() {
            let mut merged = module.layout.labels.clone();
            merged.append(entries);
            *entries = merged;
        }
    }
    if !patch.wire_origins.is_empty() {
        let wires = patch
            .wires
            .get_or_insert_with(|| module.layout.wires.clone());
        super::connectivity::move_selected_wires(&module.layout.wires, wires, &patch.wire_origins);
    }
    Ok(())
}

/// A layout PATCH may be a no-op (for example, a client can flush an already
/// acknowledged drag). Such a request must not become an Undo step: otherwise
/// the next Undo removes the empty PATCH and leaves the visible edit in place.
/// Serialize here rather than deriving `PartialEq` across the entire persisted
/// project model; an encoding failure is conservatively treated as a change.
pub(super) fn project_changed(before: &Project, after: &Project) -> bool {
    match (serde_json::to_value(before), serde_json::to_value(after)) {
        (Ok(before), Ok(after)) => before != after,
        _ => true,
    }
}

pub(crate) async fn set_schematic_layout(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(mut patch): Json<SchematicLayoutPatch>,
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

    let graphics = project_symbol_graphics(&state, project);
    migrate::freeze_wires(project, &graphics);
    let top_module_id = project.schematic.top_module_id.clone();
    if let Err(error) = prepare_layout_patch(project, &top_module_id, &mut patch, &graphics) {
        return (
            StatusCode::CONFLICT,
            Json(ErrorResponse {
                error: error.into(),
            }),
        )
            .into_response();
    }
    let before = project.clone();
    let changeset = ChangeSet {
        id: format!("schematic-layout-{}", top_module_id),
        author: "web-layout".to_string(),
        operations: vec![ChangeSetOperation::PatchModuleLayout {
            module_id: top_module_id,
            components: patch.components,
            instances: patch.instances,
            routes: None,
            labels: patch.labels,
            label_nets: patch.label_nets,
            label_mirrors: patch.label_mirrors,
            page: patch.page,
            annotations: patch.annotations,
            wire_links: None,
            wires: patch.wires,
        }],
        rationale: Some("schematic layout patch".to_string()),
        created_at: String::new(),
    };
    if let Err(error) = apply_changeset(project, &changeset) {
        let status = if matches!(error, ChangeSetError::ModuleNotFound(_)) {
            StatusCode::NOT_FOUND
        } else {
            StatusCode::UNPROCESSABLE_ENTITY
        };
        return (
            status,
            Json(ErrorResponse {
                error: error.to_string(),
            }),
        )
            .into_response();
    }
    refresh_geometric_nets_for_project(&state, project);

    if project_changed(&before, project) {
        let mut histories = state.project_history.write().await;
        histories
            .entry(id.clone())
            .or_default()
            .record_with_merge_key(
                before,
                project.clone(),
                changeset,
                patch.history_token.clone(),
            );
    }
    let revision = state.persist_project(project);

    (
        StatusCode::OK,
        crate::revision_header(revision),
        Json(project.clone()),
    )
        .into_response()
}

/// Patch a single module's layout. This is intentionally ChangeSet-backed so
/// module layout edits share hierarchy synchronization and atomic failure
/// behavior with every other hierarchy mutation.
pub(crate) async fn set_module_layout(
    Path((id, module_id)): Path<(String, String)>,
    State(state): State<AppState>,
    axum::extract::Query(guard): axum::extract::Query<crate::projects::undo::EditGuard>,
    Json(mut patch): Json<SchematicLayoutPatch>,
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
    if let Some(error) = guard.stale(project) {
        return error;
    }

    let graphics = project_symbol_graphics(&state, project);
    migrate::freeze_wires(project, &graphics);
    if let Err(error) = prepare_layout_patch(project, &module_id, &mut patch, &graphics) {
        return (
            StatusCode::CONFLICT,
            Json(ErrorResponse {
                error: error.into(),
            }),
        )
            .into_response();
    }
    let before = project.clone();
    let changeset = ChangeSet {
        id: format!("module-layout-{}", module_id),
        author: "web-layout".to_string(),
        operations: vec![ChangeSetOperation::PatchModuleLayout {
            module_id: module_id.clone(),
            components: patch.components,
            instances: patch.instances,
            routes: None,
            labels: patch.labels,
            label_nets: patch.label_nets,
            label_mirrors: patch.label_mirrors,
            page: patch.page,
            annotations: patch.annotations,
            wire_links: None,
            wires: patch.wires,
        }],
        rationale: Some("module layout patch".to_string()),
        created_at: String::new(),
    };
    if let Err(error) = apply_changeset(project, &changeset) {
        let status = if matches!(error, ChangeSetError::ModuleNotFound(_)) {
            StatusCode::NOT_FOUND
        } else {
            StatusCode::UNPROCESSABLE_ENTITY
        };
        return (
            status,
            Json(ErrorResponse {
                error: error.to_string(),
            }),
        )
            .into_response();
    }
    refresh_geometric_nets_for_project(&state, project);

    if project_changed(&before, project) {
        let mut histories = state.project_history.write().await;
        histories
            .entry(id.clone())
            .or_default()
            .record_with_merge_key(
                before,
                project.clone(),
                changeset,
                patch.history_token.clone(),
            );
    }
    let revision = state.persist_project(project);
    (
        StatusCode::OK,
        crate::revision_header(revision),
        Json(project.clone()),
    )
        .into_response()
}
