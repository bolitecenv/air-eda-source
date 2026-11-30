//! Read-only schematic changeset impact, including stranded copper and provenance.
use crate::auth::State;
use crate::common::connectivity::board_connectivity;
use crate::common::footprint::resolve_board_pads;
use crate::sheet::migrate;
use crate::{AppState, ComponentFootprint, ErrorResponse};
use axum::{extract::Path, http::StatusCode, response::IntoResponse, Json};
use core_rs::*;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::board_preview::{
    board_preview_issues, fully_removed_orphan_copper, issue_counts, new_issues,
    placement_unrouted_update, preview_affected_nets, preview_connectivity_regressions,
    regression_issues, AffectedNetPreview,
};
use super::changeset_has_legacy_wire_layout;
use super::connectivity::refresh_geometric_nets_for_project;
use super::symbols::project_symbol_graphics;

// ─── Whole-project change preview ───────────────────────────────────────────
// A pin remap, a part replacement and the copper that has to follow them are
// one design change. Previewing the schematic and the board separately let one
// half land without the other; this previews any ChangeSet — schematic, board
// and sourcing operations together — on a clone, through the same migration
// and net refresh an apply runs, and registers it as one candidate.

#[derive(Debug, Serialize)]
pub(crate) struct PinNetChange {
    pub(crate) pin: String,
    pub(crate) before: Option<String>,
    pub(crate) after: Option<String>,
}

/// A component pin whose net changed inside one module definition. The
/// project-level `pin_net_changes` only sees what the top module expands to,
/// so a module that is not (yet) instantiated there is reported here.
#[derive(Debug, Serialize)]
pub(crate) struct ModulePinNetChange {
    pub(crate) module_id: String,
    /// "component_id:pin", the module-local pin token.
    pub(crate) pin: String,
    pub(crate) before: Option<String>,
    pub(crate) after: Option<String>,
}

fn module_pin_nets(project: &Project) -> BTreeMap<(String, String), String> {
    let mut pins = BTreeMap::new();
    for (module_id, module) in &project.schematic.modules {
        for net in &module.nets {
            for endpoint in &net.endpoints {
                if let NetEndpoint::ComponentPin { component_id, pin } = endpoint {
                    pins.entry((module_id.clone(), format!("{component_id}:{pin}")))
                        .or_insert_with(|| net.name.clone());
                }
            }
        }
    }
    pins
}

pub(super) fn module_pin_net_changes(before: &Project, after: &Project) -> Vec<ModulePinNetChange> {
    let old = module_pin_nets(before);
    let new = module_pin_nets(after);
    old.keys()
        .chain(new.keys())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|key| old.get(*key) != new.get(*key))
        .map(|key| ModulePinNetChange {
            module_id: key.0.clone(),
            pin: key.1.clone(),
            before: old.get(key).cloned(),
            after: new.get(key).cloned(),
        })
        .collect()
}

/// Net memberships a ChangeSet asked for that are gone once the drawing has
/// been read back. A module whose nets follow its drawing rebuilds them from
/// wires and labels after every ChangeSet, so a pin on an unplaced symbol
/// unit — or one no wire or label reaches — silently leaves the net it was
/// just connected to. Only the last request per pin counts, and a pin whose
/// component the same ChangeSet removed is not checked.
pub(crate) fn lost_requested_connections(project: &Project, changeset: &ChangeSet) -> Vec<String> {
    let mut lost = Vec::new();
    let mut requested: BTreeMap<(String, String, String), String> = BTreeMap::new();
    for op in &changeset.operations {
        match op {
            ChangeSetOperation::ConnectNet { net_name, pin } => {
                if !project
                    .schematic
                    .nets
                    .iter()
                    .any(|net| net.name == *net_name && net.pins.contains(pin))
                {
                    lost.push(format!("{net_name} lost {pin}"));
                }
            }
            ChangeSetOperation::ConnectModuleComponentPin {
                module_id,
                net_name,
                component_id,
                pin,
            }
            | ChangeSetOperation::SetModuleComponentPinNet {
                module_id,
                net_name,
                component_id,
                pin,
            }
            | ChangeSetOperation::ReconnectModuleComponentPin {
                module_id,
                net_name,
                new_component_id: component_id,
                new_pin: pin,
                ..
            } => {
                requested.insert(
                    (module_id.clone(), component_id.clone(), pin.clone()),
                    net_name.clone(),
                );
            }
            ChangeSetOperation::ConnectModuleEndpoint {
                module_id,
                net_name,
                endpoint: NetEndpoint::ComponentPin { component_id, pin },
            } => {
                requested.insert(
                    (module_id.clone(), component_id.clone(), pin.clone()),
                    net_name.clone(),
                );
            }
            ChangeSetOperation::DisconnectModuleEndpoint {
                module_id,
                endpoint: NetEndpoint::ComponentPin { component_id, pin },
                ..
            } => {
                requested.remove(&(module_id.clone(), component_id.clone(), pin.clone()));
            }
            _ => {}
        }
    }
    for ((module_id, component_id, pin), net_name) in requested {
        let Some(module) = project.schematic.modules.get(&module_id) else {
            continue;
        };
        if !module.components.iter().any(|c| c.id == component_id) {
            continue;
        }
        let kept = module.nets.iter().any(|net| {
            net.name == net_name
                && net.endpoints.iter().any(|endpoint| {
                    matches!(endpoint, NetEndpoint::ComponentPin { component_id: c, pin: p }
                        if *c == component_id && *p == pin)
                })
        });
        if !kept {
            lost.push(format!(
                "{net_name} lost {module_id}/{component_id}:{pin}; the module's nets follow its drawing, so place the symbol unit that carries the pin and draw the connection (schematic/connect-nets)"
            ));
        }
    }
    lost
}

#[derive(Debug, Serialize)]
pub(crate) struct StrandedCopper {
    pub(crate) kind: &'static str,
    pub(crate) id: String,
    pub(crate) net_name: Option<String>,
    /// The pad it lands on, as "refdes.pin", and that pad's net now.
    pub(crate) pad: String,
    pub(crate) pad_net: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct ProjectChangeSetPreview {
    pub(crate) would_apply: bool,
    pub(crate) safe_to_apply: bool,
    /// Why it is not safe, one line each.
    pub(crate) blockers: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) candidate_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) base_revision: Option<String>,
    pub(crate) pin_net_changes: Vec<PinNetChange>,
    pub(crate) module_pin_net_changes: Vec<ModulePinNetChange>,
    pub(crate) validation: serde_json::Value,
    pub(crate) board: serde_json::Value,
    /// Copper still reaching a pad whose net is now different: the old net's
    /// route, physically left behind by a schematic change.
    pub(crate) stranded_copper: Vec<StrandedCopper>,
    pub(crate) sourcing: serde_json::Value,
}

pub(super) fn stranded_copper(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
) -> Vec<StrandedCopper> {
    let pads = resolve_board_pads(project, library);
    let touches = |pad: &crate::common::footprint::BoardPad, x: f64, y: f64| {
        (x - pad.cx).abs() <= pad.w / 2.0 + 0.05 && (y - pad.cy).abs() <= pad.h / 2.0 + 0.05
    };
    let mut found = Vec::new();
    for trace in project
        .board
        .traces
        .iter()
        .filter(|t| t.layer.ends_with("_copper"))
    {
        let Some(net) = trace.net_name.as_deref() else {
            continue;
        };
        let side = match trace.layer.as_str() {
            "front_copper" => Some("front"),
            "back_copper" => Some("back"),
            _ => None,
        };
        if let Some(pad) = pads.iter().find(|pad| {
            pad.net.as_deref().is_some_and(|pad_net| pad_net != net)
                && side.map_or(pad.plated, |side| pad.on_side(side))
                && (touches(pad, trace.x1, trace.y1) || touches(pad, trace.x2, trace.y2))
        }) {
            found.push(StrandedCopper {
                kind: "trace",
                id: trace.id.clone(),
                net_name: trace.net_name.clone(),
                pad: format!("{}.{}", pad.refdes, pad.pin),
                pad_net: pad.net.clone(),
            });
        }
    }
    for via in &project.board.vias {
        let Some(net) = via.net_name.as_deref() else {
            continue;
        };
        if let Some(pad) = pads.iter().find(|pad| {
            pad.net.as_deref().is_some_and(|pad_net| pad_net != net) && touches(pad, via.x, via.y)
        }) {
            found.push(StrandedCopper {
                kind: "via",
                id: via.id.clone(),
                net_name: via.net_name.clone(),
                pad: format!("{}.{}", pad.refdes, pad.pin),
                pad_net: pad.net.clone(),
            });
        }
    }
    found
}

fn stale_sourcing_paths(view: &serde_json::Value) -> BTreeSet<String> {
    view["groups"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|group| group["status"] == "stale")
        .flat_map(|group| group["members"].as_array().cloned().unwrap_or_default())
        .filter_map(|member| member["component_path"].as_str().map(str::to_string))
        .collect()
}

/// Reparenting an unchanged, uniquely identified component does not create a
/// new provenance finding. Keep the complete finding fingerprint, changing
/// only its old occurrence path to the new path for the delta comparison.
/// Ambiguous occurrences and any edited component definition remain strict.
pub(super) fn relocated_provenance_baseline(
    before: &Project,
    after: &Project,
    issues: &[ValidationIssue],
) -> Vec<ValidationIssue> {
    let old = expand_components(&before.schematic).components;
    let new = expand_components(&after.schematic).components;
    let mut paths = HashMap::new();
    for source in &old {
        if old
            .iter()
            .filter(|c| c.component_id == source.component_id)
            .count()
            != 1
        {
            continue;
        }
        let targets: Vec<_> = new
            .iter()
            .filter(|c| c.component_id == source.component_id)
            .collect();
        let [target] = targets.as_slice() else {
            continue;
        };
        let definition = |project: &Project, component: &ExpandedComponent| {
            project
                .schematic
                .modules
                .get(&component.definition_module_id)
                .and_then(|m| m.components.iter().find(|c| c.id == component.component_id))
                .and_then(|c| serde_json::to_value(c).ok())
        };
        if definition(before, source).is_some()
            && definition(before, source) == definition(after, target)
        {
            paths.insert(
                source.component_path.to_string(),
                target.component_path.to_string(),
            );
        }
    }
    issues
        .iter()
        .cloned()
        .map(|mut issue| {
            if issue.code == "MFG_CRITICAL_PART_UNVERIFIED"
                || issue.code == "MFG_CRITICAL_PART_EVIDENCE_UNSTRUCTURED"
            {
                if let Some(location) = issue.location.as_mut() {
                    if let Some(path) = location.component_id.as_ref().and_then(|id| paths.get(id))
                    {
                        location.component_id = Some(path.clone());
                    }
                }
            }
            issue
        })
        .collect()
}

pub(crate) async fn preview_project_changeset(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(changeset): Json<ChangeSet>,
) -> impl IntoResponse {
    let Some(original) = state.projects.read().await.get(&id).cloned() else {
        return (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("project not found: {id}"),
            }),
        )
            .into_response();
    };
    let refuse = |error: String| {
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(ErrorResponse { error }),
        )
            .into_response()
    };
    if changeset_has_legacy_wire_layout(&changeset) {
        return refuse(
            "legacy routes and wire_links are migration-only; submit authored wires".into(),
        );
    }

    // The exact pipeline `apply_changeset_to_project` runs, on a clone.
    let mut before = original.clone();
    let graphics = project_symbol_graphics(&state, &before);
    migrate::freeze_wires(&mut before, &graphics);
    let mut after = before.clone();
    if let Err(error) = apply_changeset(&mut after, &changeset) {
        return refuse(error.to_string());
    }
    refresh_geometric_nets_for_project(&state, &mut after);
    if let Some(lost) = lost_requested_connections(&after, &changeset).first() {
        return refuse(format!("connection postcondition failed: {lost}"));
    }

    let library = state.project_footprints(&before).await;
    // A changeset may pin or replace project footprints; the candidate is
    // judged with its own geometry.
    let library_after = state.project_footprints(&after).await;
    let root = state.paths.root.clone();

    // Schematic: which pins changed net.
    let pins_before = crate::common::footprint::resolve_schematic_pin_nets(&before);
    let pins_after = crate::common::footprint::resolve_schematic_pin_nets(&after);
    let pin_net_changes: Vec<PinNetChange> = pins_before
        .keys()
        .chain(pins_after.keys())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|pin| pins_before.get(*pin) != pins_after.get(*pin))
        .map(|pin| PinNetChange {
            pin: pin.clone(),
            before: pins_before.get(pin).cloned(),
            after: pins_after.get(pin).cloned(),
        })
        .collect();

    // Validation (ERC/DRC as /validation reports it).
    let validation_before = crate::projects::project_validation_report(&state, &before)
        .await
        .issues;
    let validation_after = crate::projects::project_validation_report(&state, &after)
        .await
        .issues;
    let validation_comparison = relocated_provenance_baseline(&before, &after, &validation_before);
    let validation_new = new_issues(&validation_comparison, &validation_after);
    // Board: the same DRC and connectivity delta a board preview gives.
    let connectivity_before = board_connectivity(&before, &library);
    let connectivity_after = board_connectivity(&after, &library_after);
    let board_before = board_preview_issues(&before, &library, &root, &connectivity_before);
    let board_after = board_preview_issues(&after, &library_after, &root, &connectivity_after);
    let board_comparison = relocated_provenance_baseline(&before, &after, &board_before);
    let board_new = new_issues(&board_comparison, &board_after);
    let mut affected: BTreeSet<String> = pin_net_changes
        .iter()
        .flat_map(|change| change.before.iter().chain(change.after.iter()).cloned())
        .collect();
    affected.extend(preview_affected_nets(&before, &library, &changeset));
    let new_placement_only = !changeset.operations.is_empty() && changeset.operations.iter().all(|op| {
        matches!(op, ChangeSetOperation::PlacePart { part }
            if !before.board.parts.iter().any(|existing| existing.id == part.id
                || board_part_component_path(existing).ok() == board_part_component_path(part).ok()))
    });
    let mut placement_nets = BTreeSet::new();
    if new_placement_only {
        let placed_ids: BTreeSet<_> = changeset
            .operations
            .iter()
            .filter_map(|op| match op {
                ChangeSetOperation::PlacePart { part } => Some(part.component_id.as_str()),
                _ => None,
            })
            .collect();
        placement_nets.extend(
            resolve_board_pads(&after, &library_after)
                .iter()
                .filter(|pad| placed_ids.contains(pad.component_id.as_str()))
                .filter_map(|pad| pad.net.clone()),
        );
        affected.extend(placement_nets.iter().cloned());
    }
    let affected_nets: Vec<AffectedNetPreview> = affected
        .into_iter()
        .map(|net_name| AffectedNetPreview {
            retired_copper_net: fully_removed_orphan_copper(&before, &after, &net_name),
            before: connectivity_before
                .nets
                .iter()
                .find(|net| net.net_name == net_name)
                .cloned(),
            after: connectivity_after
                .nets
                .iter()
                .find(|net| net.net_name == net_name)
                .cloned(),
            remaining_open_connections: connectivity_after
                .open_connections
                .iter()
                .filter(|connection| connection.net_name == net_name)
                .cloned()
                .collect(),
            net_name,
        })
        .collect();
    let mut board_regressions = regression_issues(
        &board_new,
        &board_before,
        &board_after,
        &affected_nets,
        &connectivity_before.nets,
        &connectivity_after.nets,
    );
    let no_existing_connection_lost =
        preview_connectivity_regressions(&connectivity_before.nets, &connectivity_after.nets)
            .is_empty();
    let is_placement_update = |issue: &ValidationIssue| {
        new_placement_only
            && no_existing_connection_lost
            && placement_unrouted_update(
                issue,
                &placement_nets,
                &connectivity_before.nets,
                &connectivity_after.nets,
            )
    };
    board_regressions.retain(|issue| !is_placement_update(issue));
    let validation_new_errors = validation_new
        .iter()
        .filter(|issue| {
            matches!(issue.severity, ValidationSeverity::Error)
                && issue.code != "BOARD_NET_UNROUTED"
                && !is_placement_update(issue)
        })
        .count();

    // Copper the change left reaching the wrong pad, minus what already did.
    let stranded_before: BTreeSet<String> = stranded_copper(&before, &library)
        .into_iter()
        .map(|copper| copper.id)
        .collect();
    let stranded: Vec<StrandedCopper> = stranded_copper(&after, &library_after)
        .into_iter()
        .filter(|copper| !stranded_before.contains(&copper.id))
        .collect();

    // Sourcing: selections a value/footprint change invalidated.
    let catalog = crate::routes::sourcing::catalog();
    let sourcing_before = crate::routes::sourcing::sourcing_view(&before, &catalog);
    let sourcing_after = crate::routes::sourcing::sourcing_view(&after, &catalog);
    let newly_stale: Vec<String> = match (&sourcing_before, &sourcing_after) {
        (Ok(old), Ok(new)) => stale_sourcing_paths(new)
            .difference(&stale_sourcing_paths(old))
            .cloned()
            .collect(),
        _ => Vec::new(),
    };

    let mut blockers = Vec::new();
    if new_placement_only && !no_existing_connection_lost {
        blockers.push("an existing net lost connectivity during placement".into());
    }
    if validation_new_errors > 0 {
        blockers.push(format!("{validation_new_errors} new ERC/DRC error(s)"));
    }
    if !board_regressions.is_empty() {
        blockers.push(format!(
            "{} board regression issue(s)",
            board_regressions.len()
        ));
    }
    // A net the change creates has no "before"; one it empties has no
    // "after" — any copper it left is reported as stranded instead.
    let lost_progress = affected_nets
        .iter()
        .any(|net| match (&net.before, &net.after) {
            (Some(before), Some(after)) => after.completion < before.completion,
            (Some(_), None) => after
                .schematic
                .nets
                .iter()
                .any(|n| n.name == net.net_name && !n.pins.is_empty()),
            _ => false,
        });
    if lost_progress {
        blockers.push("an affected net lost routing progress".into());
    }
    if !stranded.is_empty() {
        blockers.push(format!(
            "{} copper object(s) still reach pads that changed net; remove or reroute them in the same changeset",
            stranded.len()
        ));
    }
    if !newly_stale.is_empty() {
        blockers.push(format!(
            "{} sourcing selection(s) went stale",
            newly_stale.len()
        ));
    }
    if let Err(error) = &sourcing_after {
        blockers.push(format!(
            "sourcing view unavailable after the change: {error}"
        ));
    }
    let safe = blockers.is_empty();
    let (candidate_id, base_revision) =
        crate::preview_candidates::register(&state, &original, &changeset, safe);

    Json(ProjectChangeSetPreview {
        would_apply: true,
        safe_to_apply: safe,
        blockers,
        candidate_id: Some(candidate_id),
        base_revision: Some(base_revision.to_string()),
        pin_net_changes,
        module_pin_net_changes: module_pin_net_changes(&before, &after),
        validation: serde_json::json!({
            "before_issue_counts": issue_counts(&validation_before),
            "after_issue_counts": issue_counts(&validation_after),
            "new_issues": validation_new,
            "placement_unrouted_updates": board_new.iter().filter(|issue| is_placement_update(issue)).collect::<Vec<_>>(),
        }),
        board: serde_json::json!({
            "before_issue_counts": issue_counts(&board_before),
            "after_issue_counts": issue_counts(&board_after),
            "new_issues": board_new,
            "regression_issues": board_regressions,
            "affected_nets": affected_nets,
        }),
        stranded_copper: stranded,
        sourcing: serde_json::json!({
            "before": sourcing_before.as_ref().map(|view| view["summary"].clone()).unwrap_or_default(),
            "after": sourcing_after.as_ref().map(|view| view["summary"].clone()).unwrap_or_default(),
            "newly_stale": newly_stale,
        }),
    })
    .into_response()
}
