//! Sheet rendering, readability, board design checks, and project validation.
use crate::auth::State;
use crate::common::connectivity::{board_connectivity, BoardConnectivity};
use crate::common::drc::*;
use crate::sheet::{
    annotation_contacts, build_module_hierarchy_sheet, build_module_sheet, build_sheet,
    check::{locate_issues, run_readability_check, run_sheet_check},
    migrate, sheet_response_dto, SCHEMATIC_WIDTH,
};
use crate::{AppState, ComponentFootprint, ErrorResponse};
use axum::{extract::Path, http::StatusCode, response::IntoResponse, Json};
use core_rs::*;
use serde::Serialize;
use std::collections::HashMap;

use super::connectivity::{
    apply_sheet_connection_metadata, prepare_sheet_for_review, refresh_geometric_nets_for_project,
};
use super::symbols::project_symbol_graphics;
use super::{synchronized_hierarchy_view, validation_context, ValidationResponse};

/// The schematic sheet as the editor should draw it: each symbol's cell and
/// pin positions, and the routed wires between them. The editor renders this
/// instead of re-deriving the geometry, so what it shows and what the design
/// check judges are the same drawing.
pub(crate) async fn get_schematic_sheet(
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

    let graphics = project_symbol_graphics(&state, project);
    // A sheet response never exposes endpoint-pair routes. If an older project
    // still has them, freeze the exact picture once before it reaches the
    // editor, then every subsequent response reads only authored geometry.
    if migrate::freeze_wires(project, &graphics) {
        refresh_geometric_nets_for_project(&state, project);
        state.persist_project(project);
    }
    let mut sheet = build_sheet(project, &graphics);
    let hierarchy = build_module_hierarchy_sheet(
        project,
        &project.schematic.top_module_id,
        &graphics,
        SCHEMATIC_WIDTH,
    );

    if let Some(module) = project
        .schematic
        .modules
        .get(&project.schematic.top_module_id)
    {
        prepare_sheet_for_review(&mut sheet, module, hierarchy.as_ref());
    }
    let mut response = sheet_response_dto(&sheet, hierarchy);
    if let Some(module) = project
        .schematic
        .modules
        .get(&project.schematic.top_module_id)
    {
        response.annotation_contacts = annotation_contacts(&sheet, &module.layout);
        apply_sheet_connection_metadata(&mut response, module);
    }
    (StatusCode::OK, Json(response)).into_response()
}

/// The same, for a module opened as its own sheet.
pub(crate) async fn get_module_sheet(
    Path((id, module_id)): Path<(String, String)>,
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

    let graphics = project_symbol_graphics(&state, project);
    if migrate::freeze_wires(project, &graphics) {
        refresh_geometric_nets_for_project(&state, project);
        state.persist_project(project);
    }
    let project = synchronized_hierarchy_view(project);
    let Some(mut sheet) = build_module_sheet(&project, &module_id, &graphics) else {
        return (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("module not found: {}", module_id),
            }),
        )
            .into_response();
    };
    let hierarchy = build_module_hierarchy_sheet(&project, &module_id, &graphics, SCHEMATIC_WIDTH);

    if let Some(module) = project.schematic.modules.get(&module_id) {
        prepare_sheet_for_review(&mut sheet, module, hierarchy.as_ref());
    }
    let mut response = sheet_response_dto(&sheet, hierarchy);
    if let Some(module) = project.schematic.modules.get(&module_id) {
        response.annotation_contacts = annotation_contacts(&sheet, &module.layout);
        apply_sheet_connection_metadata(&mut response, module);
    }
    (StatusCode::OK, Json(response)).into_response()
}

/// Design check for the schematic: the netlist rules from core-rs plus the
/// rules that need the drawn sheet (overlapping wires, wires cutting through
/// symbols, ends that land on nothing). Board checks are left to the PCB side.
pub(crate) async fn run_schematic_design_check(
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

    let mut context = validation_context(&state, project).await;
    let graphics = project_symbol_graphics(&state, project);
    let mut sheet = build_sheet(project, &graphics);

    let hierarchy = build_module_hierarchy_sheet(
        project,
        &project.schematic.top_module_id,
        &graphics,
        SCHEMATIC_WIDTH,
    );
    if let Some(module) = project
        .schematic
        .modules
        .get(&project.schematic.top_module_id)
    {
        prepare_sheet_for_review(&mut sheet, module, hierarchy.as_ref());
    }

    // The sheet resolved the symbols, so ERC can check the pins the parts
    // actually have instead of assuming they are numbered 1..=N.
    for component in &sheet.components {
        if component.layout.unresolved {
            continue;
        }
        context.pin_numbers.insert(
            component.id.clone(),
            component
                .layout
                .pins
                .iter()
                .map(|pin| pin.number.clone())
                .collect(),
        );
    }

    let mut issues = run_erc_with_context(project, &context).issues;
    issues.extend(run_drc(project).issues);
    locate_issues(&sheet, &mut issues);
    issues.extend(run_sheet_check(&sheet));
    issues.extend(run_readability_check(project, &graphics, &sheet));

    (
        StatusCode::OK,
        Json(ValidationResponse {
            report: ValidationReport { issues },
        }),
    )
        .into_response()
}

/// Design check for one module's own sheet.
///
/// The project-level endpoint answers for the flat projection, which is the top
/// module — so a circuit built inside a module was never checked at all: no
/// ERC, no readability rules, no wires-through-symbols. This runs the same
/// sheet rules against the module's own drawing.
///
/// The netlist rules (ERC, DRC) stay with the project endpoint: they reason
/// about the whole design, and a module is not a design on its own.
pub(crate) async fn run_module_design_check(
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
    let graphics = project_symbol_graphics(&state, &project);
    let Some(mut sheet) = build_module_sheet(&project, &module_id, &graphics) else {
        return (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("module not found: {}", module_id),
            }),
        )
            .into_response();
    };

    let hierarchy = build_module_hierarchy_sheet(&project, &module_id, &graphics, SCHEMATIC_WIDTH);
    if let Some(module) = project.schematic.modules.get(&module_id) {
        prepare_sheet_for_review(&mut sheet, module, hierarchy.as_ref());
    }

    let module_view = module_view(&project, &module_id);
    let mut issues = run_sheet_check(&sheet);
    locate_issues(&sheet, &mut issues);
    issues.extend(run_readability_check(&module_view, &graphics, &sheet));

    (
        StatusCode::OK,
        Json(ValidationResponse {
            report: ValidationReport { issues },
        }),
    )
        .into_response()
}

/// Design check for the board: the structural rules from core-rs plus the ones
/// that need pad geometry (clearance, shorts, edge, placement overlap, track
/// width, unrouted nets). The schematic has its own endpoint; this one answers
/// only for the copper.
pub(crate) async fn run_board_design_check(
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
    let issues = board_design_check_issues(project, &library, &state.paths.root);

    (
        StatusCode::OK,
        Json(ValidationResponse {
            report: ValidationReport { issues },
        }),
    )
        .into_response()
}

/// Every source the board design check — and with it the Gerber export gate —
/// reads. One list, so the check and the gate cannot drift apart.
pub(crate) fn board_design_check_issues(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    library_root: &std::path::Path,
) -> Vec<ValidationIssue> {
    let mut issues = run_board_drc(project).issues;
    issues.extend(
        crate::routes::components::critical_part_verification_issues(project, library_root),
    );
    issues.extend(board_copper_drc_uncapped(project, library));
    issues.extend(board_manufacturing_drc(project, library));
    issues.extend(crate::common::fabrication_gate::configuration_issues(
        project,
    ));
    issues.extend(crate::common::drc::diff_pair_constraint_drc(project));
    issues.extend(crate::common::reference_plane::reference_plane_issues(
        project, library,
    ));
    issues.extend(crate::common::drc::design_intent_drc(project, library));
    issues.extend(crate::common::routing_quality::issues(project, library));
    issues
}

/// The ERC/DRC report `/validation` returns.
pub(crate) async fn project_validation_report(
    state: &AppState,
    project: &Project,
) -> ValidationReport {
    let context = validation_context(state, project).await;
    let mut report = run_validation_with_context(project, &context);
    report
        .issues
        .extend(crate::common::usb_hub::validate_usb3_hub(project));
    report.issues.extend(
        crate::routes::components::critical_part_verification_issues(project, &state.paths.root),
    );
    // P2: append copper clearance / short / placement-overlap issues, which need
    // footprint pad geometry available only at this (API) layer.
    let library = state.project_footprints(project).await;
    report.issues.extend(board_copper_drc(project, &library));
    // A net can contain some copper while still leaving pads isolated.  The
    // generic validation above only sees schematic intent; use pad-resolved
    // connectivity so partial routes are reported just like empty ones.
    report
        .issues
        .extend(board_manufacturing_drc(project, &library));
    report
        .issues
        .extend(crate::common::fabrication_gate::configuration_issues(
            project,
        ));
    report
        .issues
        .extend(crate::common::routing_quality::issues(project, &library));
    report
}

/// What the copper connects: per-net routing progress and the pad pairs still
/// open. The PCB editor draws the ratsnest from this instead of working it out
/// from pad geometry itself.
pub(crate) async fn get_board_connectivity(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    // The editor asks for this after every edit. Work from a snapshot, off
    // the async workers, so the next save is not queued behind the analysis.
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

    #[derive(Serialize)]
    struct Response {
        #[serde(flatten)]
        connectivity: BoardConnectivity,
        part_transforms: Vec<crate::board::RenderPartTransform>,
    }
    let built = tokio::task::spawn_blocking(move || Response {
        connectivity: board_connectivity(&project, &library),
        part_transforms: crate::board::resolved_part_transforms(&project, &library),
    })
    .await;
    match built {
        Ok(response) => (StatusCode::OK, Json(response)).into_response(),
        Err(error) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse {
                error: format!("connectivity failed: {error}"),
            }),
        )
            .into_response(),
    }
}

pub(crate) async fn run_project_validation(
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

    let report = project_validation_report(&state, project).await;
    (StatusCode::OK, Json(ValidationResponse { report })).into_response()
}

pub(super) fn module_view(project: &Project, module_id: &str) -> Project {
    // `build_module_sheet` projects the module into a flat view; the readability
    // rules read the same view, so they see this module's parts and nets rather
    // than the top module's.
    let mut module_view = project.clone();
    if let Some(module) = project.schematic.modules.get(module_id) {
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
    }

    module_view
}
