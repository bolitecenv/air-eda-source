//! Reconciliation of schematic instances with placed board parts.
use crate::auth::State;
use crate::common::footprint::*;
use crate::{AppState, ComponentFootprint, ErrorResponse};
use axum::{extract::Path, http::StatusCode, response::IntoResponse, Json};
use core_rs::*;
use serde::Serialize;
use std::collections::{BTreeSet, HashMap};

#[derive(Debug, Serialize)]
pub(crate) struct BoardPartsFromSchematicResponse {
    pub(crate) parts: Vec<BoardPartCandidateDto>,
}

#[derive(Debug, Serialize)]
pub(crate) struct BoardPartCandidateDto {
    pub(crate) id: String,
    pub(crate) source_key: String,
    pub(crate) legacy_source_key: String,
    pub(crate) component_id: String,
    /// Concrete hierarchy occurrence, never just the reusable definition id.
    pub(crate) component_path: String,
    pub(crate) refdes: String,
    pub(crate) footprint_ref: String,
}

/// The board parts the schematic implies, resolved by the backend: which
/// components become parts, how each is keyed (occurrence-aware), and which
/// footprint each gets (explicit component footprint, else the symbol's
/// majority footprint from the library, else UNKNOWN_FOOTPRINT). The editor
/// draws these candidates at the schematic layout positions; it no longer
/// decides the generation policy itself. Reusable modules are expanded first:
/// a definition only becomes a board part for each concrete instance of it.
pub(crate) async fn get_parts_from_schematic(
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
    let parts = schematic_part_candidates(project, &library)
        .into_iter()
        .map(|candidate| BoardPartCandidateDto {
            id: candidate.id,
            source_key: candidate.source_key,
            legacy_source_key: candidate.legacy_source_key,
            component_id: candidate.component_id,
            component_path: candidate.component_path,
            refdes: candidate.refdes,
            footprint_ref: candidate.footprint_ref,
        })
        .collect();

    (
        StatusCode::OK,
        Json(BoardPartsFromSchematicResponse { parts }),
    )
        .into_response()
}

/// One board part the schematic implies, plus where a part that does not exist
/// yet is placed: at the symbol's spot on the sheet, so a freshly synced board
/// mirrors the drawing instead of stacking everything in a corner.
pub(crate) struct SchematicPartCandidate {
    pub(crate) id: String,
    pub(crate) source_key: String,
    pub(crate) legacy_source_key: String,
    pub(crate) component_id: String,
    pub(crate) component_path: String,
    pub(crate) refdes: String,
    pub(crate) footprint_ref: String,
    pub(crate) seed_x: f64,
    pub(crate) seed_y: f64,
}

pub(crate) fn schematic_part_candidates(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
) -> Vec<SchematicPartCandidate> {
    let mut schematic = project.schematic.clone();
    schematic.synchronize_top_module_from_legacy_view();

    // Majority footprint per symbol across the library (same rule the editor
    // used), keyed by uppercase symbol ref.
    let pairs: Vec<(&str, &str)> = library
        .values()
        .filter_map(|part| {
            let symbol = part.symbol_ref.as_deref()?;
            let footprint = part.footprint_ref.as_deref()?;
            Some((symbol, footprint))
        })
        .collect();
    let symbol_footprint = core_rs::symbol_footprint_map(&pairs);

    // Keep the same occurrence-based source key used by board auto-placement,
    // while carrying the concrete component path for hierarchy-safe storage.
    // Reading `schematic.components` here used to omit every child module.
    let mut occurrences_by_component = HashMap::<String, usize>::new();
    let parts = expand_components(&schematic)
        .components
        .into_iter()
        .enumerate()
        .filter_map(|(index, occurrence)| {
            if occurrence.refdes.starts_with('#') {
                return None;
            }
            let definition = schematic
                .modules
                .get(&occurrence.definition_module_id)
                .and_then(|module| {
                    module
                        .components
                        .iter()
                        .find(|component| component.id == occurrence.component_id)
                });
            let explicit = occurrence
                .footprint_ref
                .as_deref()
                .filter(|footprint| *footprint != "UNKNOWN_FOOTPRINT");
            let mapped = definition
                .and_then(|component| component.symbol_ref.as_deref())
                .map(str::trim)
                .filter(|symbol| !symbol.is_empty())
                .map(str::to_uppercase)
                .as_ref()
                .and_then(|symbol| symbol_footprint.get(symbol))
                .map(String::as_str);
            let footprint_ref = explicit
                .or(mapped)
                .unwrap_or("UNKNOWN_FOOTPRINT")
                .to_string();
            let occurrence_number = occurrences_by_component
                .entry(occurrence.component_id.clone())
                .or_insert(0usize);
            let source_key = format!("{}@{}", occurrence.component_id, *occurrence_number);
            let id = format!("part-{}-{}", occurrence.component_id, *occurrence_number);
            *occurrence_number += 1;
            let component_path = occurrence.component_path.to_string();
            // Where the symbol sits on its own sheet. A part that is already on
            // the board keeps its placement; this only seeds a new one.
            let placement = schematic
                .modules
                .get(&occurrence.definition_module_id)
                .and_then(|module| module.layout.components.get(&occurrence.component_id))
                .or_else(|| schematic.layout.components.get(&occurrence.component_id));
            Some(SchematicPartCandidate {
                id,
                source_key,
                // Old flat-sheet layout entries were keyed by component index.
                // Hierarchy occurrences have no flat position, so their path is
                // a stable migration key and the web editor uses its fallback.
                legacy_source_key: if occurrence.component_path.instance_ids().is_empty() {
                    format!("{}#{index}", occurrence.component_id)
                } else {
                    component_path.clone()
                },
                component_id: occurrence.component_id,
                component_path,
                refdes: occurrence.refdes,
                footprint_ref,
                seed_x: placement
                    .map(|p| p.x)
                    .unwrap_or(120.0 + index as f64 * 80.0),
                seed_y: placement.map(|p| p.y).unwrap_or(120.0),
            })
        })
        .collect();
    parts
}

/// Copper that only existed to reach a part which is no longer on the board.
/// Traces are matched geometrically — an endpoint sitting on one of the removed
/// part's pads — because that is what "this track went to R4" means on a board;
/// the editor's own route bookkeeping never reaches the server.
pub(crate) fn traces_without_removed_parts(
    board: &Board,
    pads: &[BoardPad],
    removed: &[BoardPart],
) -> Vec<BoardTrace> {
    if removed.is_empty() {
        return board.traces.clone();
    }
    let keys: BTreeSet<String> = removed
        .iter()
        .map(|part| {
            part.component_path
                .as_ref()
                .map(|path| path.to_string())
                .unwrap_or_else(|| part.component_id.clone())
        })
        .collect();
    let orphan_pads: Vec<&BoardPad> = pads
        .iter()
        .filter(|pad| {
            let key = pad
                .component_path
                .clone()
                .unwrap_or_else(|| pad.component_id.clone());
            keys.contains(&key)
        })
        .collect();
    if orphan_pads.is_empty() {
        return board.traces.clone();
    }
    // Half a canvas unit (0.05 mm) of slack: a track drawn to a pad centre can
    // be a rounding step away from the resolved pad rectangle.
    const TOUCH_SLACK: f64 = 0.5;
    let touches = |x: f64, y: f64| {
        orphan_pads.iter().any(|pad| {
            (x - pad.cx).abs() <= pad.w / 2.0 + TOUCH_SLACK
                && (y - pad.cy).abs() <= pad.h / 2.0 + TOUCH_SLACK
        })
    };
    board
        .traces
        .iter()
        .filter(|trace| {
            let copper = trace.layer.ends_with("_copper");
            !(copper && (touches(trace.x1, trace.y1) || touches(trace.x2, trace.y2)))
        })
        .cloned()
        .collect()
}

/// How a sync treats parts the schematic no longer implies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PartSyncStrategy {
    /// The board ends up with exactly the schematic's parts.
    Replace,
    /// Parts the schematic dropped stay on the board.
    Merge,
}

pub(crate) struct PartSyncOutcome {
    pub(crate) parts: Vec<BoardPart>,
    /// Placed parts the schematic no longer implies (empty when merging).
    pub(crate) removed: Vec<BoardPart>,
    pub(crate) added: usize,
    pub(crate) kept: usize,
}

/// The identity a placed part is reconciled by. `source_key` is canonical;
/// boards written before it existed fall back to the hierarchy path, then to a
/// top-level occurrence key — the same ladder the editor used.
fn part_source_key(part: &BoardPart) -> String {
    part.source_key
        .clone()
        .or_else(|| part.component_path.as_ref().map(|path| path.to_string()))
        .unwrap_or_else(|| format!("{}@0", part.component_id))
}

/// Reconcile the placed parts against what the schematic implies. A part that
/// is already on the board keeps its placement (position, side, orientation)
/// and its id; only parts the board does not have yet are created, at the
/// candidate's seed position.
pub(crate) fn reconcile_board_parts(
    existing: &[BoardPart],
    candidates: &[SchematicPartCandidate],
    strategy: PartSyncStrategy,
) -> PartSyncOutcome {
    // A board written before occurrence keys existed carries the legacy
    // index-based key; map it forward so its placement is recognised.
    let legacy_to_source: HashMap<&str, &str> = candidates
        .iter()
        .map(|candidate| {
            (
                candidate.legacy_source_key.as_str(),
                candidate.source_key.as_str(),
            )
        })
        .collect();

    let mut unclaimed: Vec<Option<&BoardPart>> = existing.iter().map(Some).collect();
    let mut by_source: HashMap<String, usize> = HashMap::new();
    let mut by_path: HashMap<String, usize> = HashMap::new();
    let mut by_component: HashMap<&str, Vec<usize>> = HashMap::new();
    for (index, part) in existing.iter().enumerate() {
        if let Some(path) = &part.component_path {
            by_path.insert(path.to_string(), index);
        }
        let key = part_source_key(part);
        let migrated = legacy_to_source
            .get(key.as_str())
            .map(|value| (*value).to_string())
            .unwrap_or(key);
        by_source.entry(migrated).or_insert(index);
        by_component
            .entry(part.component_id.as_str())
            .or_default()
            .push(index);
    }

    let mut added = 0usize;
    let mut kept = 0usize;
    let mut parts = Vec::with_capacity(candidates.len());
    for candidate in candidates {
        // Concrete paths survive hierarchy extraction. Occurrence-number keys
        // are only a fallback for legacy parts without a canonical path.
        let matched = by_path
            .get(&candidate.component_path)
            .copied()
            .filter(|index| unclaimed[*index].is_some())
            .or_else(|| {
                by_source
                    .get(&candidate.source_key)
                    .copied()
                    .filter(|index| {
                        unclaimed[*index].is_some_and(|part| part.component_path.is_none())
                    })
                    .or_else(|| {
                        by_component
                            .get(candidate.component_id.as_str())
                            .filter(|indexes| indexes.len() == 1)
                            .map(|indexes| indexes[0])
                            .filter(|index| {
                                unclaimed[*index].is_some_and(|part| part.component_path.is_none())
                            })
                    })
            });
        let existing_part = matched.and_then(|index| unclaimed[index].take());
        if existing_part.is_some() {
            kept += 1;
        } else {
            added += 1;
        }
        parts.push(BoardPart {
            lock: existing_part.and_then(|part| part.lock.clone()),
            id: existing_part
                .map(|part| part.id.clone())
                .unwrap_or_else(|| candidate.id.clone()),
            component_id: candidate.component_id.clone(),
            component_path: ComponentInstancePath::parse(&candidate.component_path).ok(),
            source_key: Some(candidate.source_key.clone()),
            refdes: candidate.refdes.clone(),
            footprint_ref: candidate.footprint_ref.clone(),
            x: existing_part.map(|part| part.x).unwrap_or(candidate.seed_x),
            y: existing_part.map(|part| part.y).unwrap_or(candidate.seed_y),
            layer: existing_part
                .map(|part| part.layer.clone())
                .unwrap_or_else(|| "front".to_string()),
            rotation: existing_part.map(|part| part.rotation).unwrap_or(0.0),
            flipped: existing_part.map(|part| part.flipped).unwrap_or(false),
        });
    }

    let leftover: Vec<BoardPart> = unclaimed.into_iter().flatten().cloned().collect();
    match strategy {
        PartSyncStrategy::Replace => {
            // A locked part is a mechanical fixture; only an explicit
            // set_part_lock release lets a sync take it off the board.
            let (locked, removed): (Vec<_>, Vec<_>) =
                leftover.into_iter().partition(|part| part.lock.is_some());
            kept += locked.len();
            parts.extend(locked);
            PartSyncOutcome {
                parts,
                removed,
                added,
                kept,
            }
        }
        PartSyncStrategy::Merge => {
            parts.extend(leftover);
            PartSyncOutcome {
                parts,
                removed: Vec::new(),
                added,
                kept,
            }
        }
    }
}

// ─── Board render model (backend-authoritative geometry for the editor) ───
// The frontend draws these primitives 1:1 instead of recomputing clearance
// geometry in JS, so the editor matches the SVG render and the Gerber output.
