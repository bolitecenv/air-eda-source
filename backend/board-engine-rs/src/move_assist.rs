//! What a part move disturbs, and one bounded repair candidate for it.
//!
//! A move that looks clear on the front copper can still land on a back-side
//! part or an inner-layer track, and it always leaves the copper that reached
//! its old pads behind. This answers, before anything is applied:
//!
//! * which existing copper was attached to the moved pads (it stays put),
//! * every object on every layer inside the new courtyard plus a margin —
//!   foreign parts on either side, inner tracks, vias, pours,
//! * the exact board preview of the move alone, and optionally
//! * a repair candidate: the same moves plus a re-route of only the nets the
//!   moved pads carry (pour nets excluded), with the numbers a reviewer
//!   compares candidates by.
//!
//! Both previews are registered as candidates, so a reviewed one is applied by
//! id. Nothing here writes to the project.
use crate::common::footprint::{part_world_bbox, resolve_board_pads, BoardPad};
use crate::common::geometry::{point_in_polygon, point_rect_distance, segment_rect_distance};
use crate::projects::board_copper_diff_operations;

use crate::ComponentFootprint;

use core_rs::{apply_changeset, ChangeSet, ChangeSetOperation, Project};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Canvas units per mm.
const MM: f64 = 10.0;
/// A trace end counts as landing on a pad when it is this close to the pad
/// rectangle (canvas units); route offsets leave sub-micron residue.
const TOUCH: f64 = 0.05;

#[derive(Debug, Deserialize)]
pub struct MovePreviewRequest {
    pub operations: Vec<ChangeSetOperation>,
    /// Extra room around the new courtyard to report occupants in (mm).
    #[serde(default)]
    pub margin_mm: Option<f64>,
    /// Also build a re-route candidate for the moved parts' nets.
    #[serde(default)]
    pub repair: bool,
    /// Override the nets the repair re-routes (default: the moved pads' nets,
    /// minus nets that own a copper pour).
    #[serde(default)]
    pub reroute_nets: Option<Vec<String>>,
    #[serde(default)]
    pub max_iterations: Option<usize>,
}

#[derive(Debug, Serialize)]
struct Occupant {
    kind: &'static str,
    id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    net_name: Option<String>,
    /// Copper layer, or the board side for a part.
    layer: String,
    /// How it constrains the moved part: "same_side", "opposite_side",
    /// "inner_layer" or "all_layers" (vias and through-hole parts).
    relation: &'static str,
    /// Edge distance to the new courtyard in mm (0 when inside it).
    distance_mm: f64,
}

#[derive(Debug, Serialize)]
struct AttachedCopper {
    kind: &'static str,
    id: String,
    net_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    layer: Option<String>,
    /// The pad it reached before the move, as "refdes.pin".
    pad: String,
}

#[derive(Debug, Serialize)]
struct PartImpact {
    part_id: String,
    refdes: String,
    side: String,
    nets: BTreeSet<String>,
    /// New courtyard [x1, y1, x2, y2] in canvas units.
    courtyard_after: Option<[f64; 4]>,
    attached_copper: Vec<AttachedCopper>,
    region_occupants: Vec<Occupant>,
}

fn round_mm(canvas: f64) -> f64 {
    (canvas / MM * 1000.0).round() / 1000.0
}

fn moved_part_ids(operations: &[ChangeSetOperation]) -> Result<BTreeSet<String>, String> {
    if operations.is_empty() {
        return Err("move preview needs one or more move_part operations".into());
    }
    operations
        .iter()
        .map(|operation| match operation {
            ChangeSetOperation::MovePart { part_id, .. } => Ok(part_id.clone()),
            _ => Err("move preview accepts move_part operations only".to_string()),
        })
        .collect()
}

fn side_of(part: &core_rs::BoardPart) -> &'static str {
    if part.layer == "back" || part.flipped {
        "back"
    } else {
        "front"
    }
}

fn copper_side(layer: &str) -> Option<&'static str> {
    match layer {
        "front_copper" => Some("front"),
        "back_copper" => Some("back"),
        _ => None,
    }
}

fn pad_touches(pad: &BoardPad, x: f64, y: f64) -> bool {
    point_rect_distance(x, y, pad.cx, pad.cy, pad.w / 2.0, pad.h / 2.0) <= TOUCH
}

/// Copper that reached the part's pads before the move.
fn attached_copper(project: &Project, pads: &[&BoardPad]) -> Vec<AttachedCopper> {
    let mut found = Vec::new();
    for trace in &project.board.traces {
        let Some(net) = trace.net_name.as_deref() else {
            continue;
        };
        let side = copper_side(&trace.layer);
        for pad in pads {
            if pad.net.as_deref() != Some(net) {
                continue;
            }
            let on_layer = match side {
                Some(side) => pad.on_side(side),
                None => pad.plated,
            };
            if on_layer
                && (pad_touches(pad, trace.x1, trace.y1) || pad_touches(pad, trace.x2, trace.y2))
            {
                found.push(AttachedCopper {
                    kind: "trace",
                    id: trace.id.clone(),
                    net_name: trace.net_name.clone(),
                    layer: Some(trace.layer.clone()),
                    pad: format!("{}.{}", pad.refdes, pad.pin),
                });
                break;
            }
        }
    }
    for via in &project.board.vias {
        if let Some(pad) = pads
            .iter()
            .find(|pad| pad.net == via.net_name && pad_touches(pad, via.x, via.y))
        {
            found.push(AttachedCopper {
                kind: "via",
                id: via.id.clone(),
                net_name: via.net_name.clone(),
                layer: None,
                pad: format!("{}.{}", pad.refdes, pad.pin),
            });
        }
    }
    found
}

/// Everything on any layer within `margin` of the moved part's new courtyard,
/// judged on the board as it stands (the moved part's own copper excluded).
fn region_occupants(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    part: &core_rs::BoardPart,
    bbox: (f64, f64, f64, f64),
    margin: f64,
    own: &BTreeSet<String>,
) -> Vec<Occupant> {
    let side = side_of(part);
    let (cx, cy) = ((bbox.0 + bbox.2) / 2.0, (bbox.1 + bbox.3) / 2.0);
    let (hw, hh) = ((bbox.2 - bbox.0) / 2.0, (bbox.3 - bbox.1) / 2.0);
    let mut found = Vec::new();

    for trace in &project.board.traces {
        if trace.net_name.is_none() || own.contains(&trace.id) || !trace.layer.ends_with("_copper")
        {
            continue;
        }
        let gap = segment_rect_distance((trace.x1, trace.y1), (trace.x2, trace.y2), cx, cy, hw, hh)
            - trace.width / 2.0;
        if gap > margin {
            continue;
        }
        let relation = match copper_side(&trace.layer) {
            Some(layer_side) if layer_side == side => "same_side",
            Some(_) => "opposite_side",
            None => "inner_layer",
        };
        found.push(Occupant {
            kind: "trace",
            id: trace.id.clone(),
            net_name: trace.net_name.clone(),
            layer: trace.layer.clone(),
            relation,
            distance_mm: round_mm(gap.max(0.0)),
        });
    }
    for via in &project.board.vias {
        if own.contains(&via.id) {
            continue;
        }
        let gap = point_rect_distance(via.x, via.y, cx, cy, hw, hh) - via.diameter / 2.0;
        if gap <= margin {
            found.push(Occupant {
                kind: "via",
                id: via.id.clone(),
                net_name: via.net_name.clone(),
                layer: "all_copper".to_string(),
                relation: "all_layers",
                distance_mm: round_mm(gap.max(0.0)),
            });
        }
    }
    for zone in &project.board.zones {
        let corners = [
            (bbox.0, bbox.1),
            (bbox.2, bbox.1),
            (bbox.2, bbox.3),
            (bbox.0, bbox.3),
        ];
        let overlaps = corners
            .iter()
            .any(|(x, y)| point_in_polygon(*x, *y, &zone.outline))
            || zone.outline.iter().any(|point| {
                point[0] >= bbox.0 - margin
                    && point[0] <= bbox.2 + margin
                    && point[1] >= bbox.1 - margin
                    && point[1] <= bbox.3 + margin
            });
        if overlaps {
            let relation = match copper_side(&zone.layer) {
                Some(layer_side) if layer_side == side => "same_side",
                Some(_) => "opposite_side",
                None => "inner_layer",
            };
            found.push(Occupant {
                kind: "zone",
                id: zone.id.clone(),
                net_name: Some(zone.net_name.clone()),
                layer: zone.layer.clone(),
                relation,
                distance_mm: 0.0,
            });
        }
    }
    for other in &project.board.parts {
        if other.id == part.id {
            continue;
        }
        let Some(b) = part_world_bbox(other, library) else {
            continue;
        };
        let dx = (b.0 - bbox.2).max(bbox.0 - b.2).max(0.0);
        let dy = (b.1 - bbox.3).max(bbox.1 - b.3).max(0.0);
        let gap = dx.hypot(dy);
        if gap > margin {
            continue;
        }
        let through =
            crate::common::footprint::resolve_part_geometry(&other.footprint_ref, library)
                .is_some_and(|geometry| geometry.pads.iter().any(|pad| pad.plated));
        let relation = if through {
            "all_layers"
        } else if side_of(other) == side {
            "same_side"
        } else {
            "opposite_side"
        };
        found.push(Occupant {
            kind: "part",
            id: other.id.clone(),
            net_name: None,
            layer: format!("{} ({})", side_of(other), other.refdes),
            relation,
            distance_mm: round_mm(gap),
        });
    }
    found.sort_by(|a, b| a.distance_mm.total_cmp(&b.distance_mm));
    found
}

fn changeset(id: String, operations: Vec<ChangeSetOperation>, rationale: &str) -> ChangeSet {
    ChangeSet {
        id,
        author: "preview".into(),
        operations,
        rationale: Some(rationale.into()),
        created_at: "preview".into(),
    }
}

fn copper_length(project: &Project, nets: Option<&BTreeSet<String>>) -> f64 {
    project
        .board
        .traces
        .iter()
        .filter(|trace| match (&trace.net_name, nets) {
            (Some(net), Some(nets)) => nets.contains(net),
            (Some(_), None) => trace.layer.ends_with("_copper"),
            (None, _) => false,
        })
        .map(|trace| (trace.x2 - trace.x1).hypot(trace.y2 - trace.y1))
        .sum()
}

/// The numbers candidates are compared by. Narrowest width per net shows a
/// power path that was re-routed at signal width.
fn repair_metrics(
    before: &Project,
    after: &Project,
    operations: &[ChangeSetOperation],
    nets: &BTreeSet<String>,
) -> Value {
    let count = |predicate: fn(&ChangeSetOperation) -> bool| {
        operations
            .iter()
            .filter(|operation| predicate(operation))
            .count()
    };
    let narrowest = |project: &Project| {
        let mut widths = BTreeMap::<String, f64>::new();
        for trace in &project.board.traces {
            if let Some(net) = trace.net_name.as_ref().filter(|net| nets.contains(*net)) {
                let entry = widths.entry(net.clone()).or_insert(f64::INFINITY);
                *entry = entry.min(round_mm(trace.width));
            }
        }
        widths
    };
    json!({
        "moved_parts": count(|op| matches!(op, ChangeSetOperation::MovePart { .. })),
        "removed_traces": count(|op| matches!(op, ChangeSetOperation::RemoveTrace { .. })),
        "added_traces": count(|op| matches!(op, ChangeSetOperation::AddTrace { .. })),
        "removed_vias": count(|op| matches!(op, ChangeSetOperation::RemoveVia { .. })),
        "added_vias": count(|op| matches!(op, ChangeSetOperation::AddVia { .. })),
        "rerouted_copper_mm": {
            "before": round_mm(copper_length(before, Some(nets))),
            "after": round_mm(copper_length(after, Some(nets))),
        },
        "narrowest_width_mm": { "before": narrowest(before), "after": narrowest(after) },
    })
}

/// POST /api/v1/projects/:id/board/move-preview
pub fn plan_part_move(
    before: &Project,
    library: &HashMap<String, ComponentFootprint>,
    request: MovePreviewRequest,
    mut register: impl FnMut(&Project, &ChangeSet) -> Result<Value, String>,
    progress: &crate::auto_router::ProgressReporter,
) -> Result<Value, String> {
    let id = &before.id;
    let moved = moved_part_ids(&request.operations)?;
    let margin = request.margin_mm.unwrap_or(1.0).clamp(0.0, 20.0) * MM;

    let move_set = changeset(
        format!("preview-move-{id}"),
        request.operations.clone(),
        "part move preview",
    );
    let mut moved_project = before.clone();
    if let Err(error) = apply_changeset(&mut moved_project, &move_set) {
        return Err(error.to_string());
    }

    let before_pads = resolve_board_pads(before, library);
    let mut impacts = Vec::new();
    let mut moved_nets = BTreeSet::new();
    for part_id in &moved {
        let Some(old) = before.board.parts.iter().find(|part| part.id == *part_id) else {
            return Err(format!("move_part part not found: {part_id}"));
        };
        let new = moved_project
            .board
            .parts
            .iter()
            .find(|part| part.id == *part_id)
            .unwrap();
        let pads: Vec<&BoardPad> = before_pads
            .iter()
            .filter(|pad| pad.refdes == old.refdes)
            .collect();
        let nets: BTreeSet<String> = pads.iter().filter_map(|pad| pad.net.clone()).collect();
        moved_nets.extend(nets.iter().cloned());
        let attached = attached_copper(before, &pads);
        let own: BTreeSet<String> = attached.iter().map(|copper| copper.id.clone()).collect();
        let bbox = part_world_bbox(new, library);
        impacts.push(PartImpact {
            part_id: part_id.clone(),
            refdes: new.refdes.clone(),
            side: side_of(new).to_string(),
            nets,
            courtyard_after: bbox.map(|b| [b.0, b.1, b.2, b.3]),
            region_occupants: bbox
                .map(|bbox| region_occupants(before, library, new, bbox, margin, &own))
                .unwrap_or_default(),
            attached_copper: attached,
        });
    }

    let move_only = register(before, &move_set)?;

    let repair = if request.repair {
        let pour_nets: BTreeSet<String> = before
            .board
            .zones
            .iter()
            .map(|zone| zone.net_name.clone())
            .collect();
        let nets: BTreeSet<String> = match &request.reroute_nets {
            Some(nets) => nets.iter().cloned().collect(),
            None => moved_nets.difference(&pour_nets).cloned().collect(),
        };
        if nets.is_empty() {
            Some(json!({ "skipped": "no non-pour net reaches the moved pads" }))
        } else {
            let mut candidate = moved_project.clone();
            let layer_count = candidate.board.layer_count;
            let route = crate::auto_router::autoroute_project(
                &mut candidate,
                library,
                Some(&nets),
                "front_copper",
                crate::auto_router::RouteMode::Astar,
                true,
                true,
                request.max_iterations.unwrap_or(1).clamp(1, 8),
                Some(layer_count),
                None,
                progress,
            );
            let mut operations = request.operations.clone();
            operations.extend(board_copper_diff_operations(before, &candidate));
            let repair_set = changeset(
                format!("preview-move-repair-{id}"),
                operations.clone(),
                "part move plus re-route of the moved parts' nets",
            );
            match register(before, &repair_set) {
                Ok(preview) => Some(json!({
                    "rerouted_nets": nets,
                    "excluded_pour_nets": moved_nets.intersection(&pour_nets).collect::<Vec<_>>(),
                    "metrics": repair_metrics(before, &candidate, &operations, &nets),
                    "route": {
                        "unrouted_connections": route.unrouted_connections,
                        "remaining_shorts": route.remaining_shorts,
                    },
                    "operations": operations.iter().map(|operation| {
                        let mut value = serde_json::to_value(operation).unwrap_or_default();
                        if let Some(fields) = value.as_object_mut() {
                            fields.retain(|_, field| !field.is_null());
                        }
                        value
                    }).collect::<Vec<_>>(),
                    "preview": preview,
                })),
                Err(error) => Some(json!({ "rerouted_nets": nets, "error": error })),
            }
        }
    } else {
        None
    };

    Ok(json!({"parts":impacts,"move_only":move_only,"repair":repair}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_rs::{BoardPart, BoardTrace, BoardVia};

    fn part(id: &str, refdes: &str, x: f64, layer: &str) -> BoardPart {
        BoardPart {
            lock: None,
            id: id.into(),
            component_id: id.into(),
            component_path: None,
            source_key: None,
            refdes: refdes.into(),
            footprint_ref: "TEST_PAD".into(),
            x,
            y: 0.0,
            layer: layer.into(),
            rotation: 0.0,
            flipped: false,
        }
    }

    fn library() -> HashMap<String, ComponentFootprint> {
        use crate::{FootprintBody, FootprintModel, FootprintPad};
        HashMap::from([(
            "TEST_PAD".to_string(),
            ComponentFootprint {
                id: "TEST_PAD".to_string(),
                footprint_ref: Some("TEST_PAD".into()),
                footprint_model: Some(FootprintModel {
                    width: 40.0,
                    height: 40.0,
                    body: FootprintBody {
                        x: 0.0,
                        y: 0.0,
                        width: 40.0,
                        height: 40.0,
                        round: None,
                    },
                    pads: vec![FootprintPad {
                        pin: "1".to_string(),
                        x: 15.0,
                        y: 15.0,
                        width: 10.0,
                        height: 10.0,
                        round: None,
                        shape: None,
                        angle: None,
                        roundrect_rratio: None,
                        plated_through: None,
                        hole_diameter: None,
                        hole_shape: None,
                        hole_width: None,
                        hole_height: None,
                        opposite_side: None,
                    }],
                    silk: vec![],
                }),
                ..Default::default()
            },
        )])
    }

    #[test]
    fn occupants_cover_the_opposite_side_and_inner_layers() {
        let library = library();
        let mut project = Project::default();
        project.board.layer_count = 4;
        let moved = part("q1", "Q1", 0.0, "front");
        project.board.parts.push(moved.clone());
        project.board.parts.push(part("c1", "C1", 30.0, "back"));
        project.board.parts.push(part("far", "R9", 500.0, "front"));
        project.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: "gh-a".into(),
            layer: "in1_copper".into(),
            width: 2.0,
            net_name: Some("GH_A".into()),
            x1: -50.0,
            y1: 30.0,
            x2: 90.0,
            y2: 30.0,
        });
        project.board.vias.push(BoardVia {
            id: "v-far".into(),
            x: 300.0,
            y: 300.0,
            diameter: 6.0,
            drill: 3.0,
            net_name: Some("X".into()),
            stack: None,
        });
        let bbox = part_world_bbox(&moved, &library).unwrap();
        let found = region_occupants(&project, &library, &moved, bbox, 10.0, &BTreeSet::new());
        let ids: Vec<_> = found.iter().map(|o| (o.id.as_str(), o.relation)).collect();
        assert!(ids.contains(&("c1", "opposite_side")), "{ids:?}");
        assert!(ids.contains(&("gh-a", "inner_layer")), "{ids:?}");
        assert!(!ids.iter().any(|(id, _)| *id == "far" || *id == "v-far"));
    }

    #[test]
    fn attached_copper_is_what_reached_the_old_pad() {
        let pad = BoardPad {
            angle: 0.0,
            shape: String::new(),
            roundrect_rratio: 0.25,
            refdes: "Q1".into(),
            component_id: "q1".into(),
            component_path: None,
            pin: "1".into(),
            net: Some("SW".into()),
            cx: 20.0,
            cy: 20.0,
            w: 10.0,
            h: 10.0,
            part_cx: 20.0,
            part_cy: 20.0,
            side: "front".into(),
            plated: false,
            round: false,
        };
        let mut project = Project::default();
        for (id, net, layer, x1) in [
            ("stub", "SW", "front_copper", 24.0),
            ("foreign", "GND", "front_copper", 24.0),
            ("back", "SW", "back_copper", 24.0),
            ("away", "SW", "front_copper", 60.0),
        ] {
            project.board.traces.push(BoardTrace {
                bulge: 0.0,
                id: id.into(),
                layer: layer.into(),
                width: 2.0,
                net_name: Some(net.into()),
                x1,
                y1: 20.0,
                x2: 100.0,
                y2: 20.0,
            });
        }
        let ids: Vec<_> = attached_copper(&project, &[&pad])
            .into_iter()
            .map(|c| c.id)
            .collect();
        assert_eq!(ids, vec!["stub"]);
    }
}
