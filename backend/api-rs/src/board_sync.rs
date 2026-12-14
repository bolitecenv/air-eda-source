//! Turning "here is the board I have now" into the operations that produce it.
//!
//! The PCB editor pushes its whole board, but the project's edit history and
//! its rules are expressed as ChangeSet operations — the same ones an agent
//! uses over MCP. Rather than let the editor bypass that by assigning the board
//! wholesale, the write is compared against what is stored and applied as the
//! operations that close the gap. One editing path, one set of rules.

use core_rs::{
    Board, BoardNetSetting, BoardPart, BoardTerritory, BoardTrace, BoardVia, BoardZone,
    ChangeSetOperation,
};

/// Territory membership is a schematic projection, and the auto-placed bounds
/// describe its placement envelope. An editor returning these unchanged is not
/// asking to edit either. Refresh that projection and extend its envelope for
/// the user's new placements, in the same atomic board change. Explicit region
/// edits still go through the strict membership/bounds checks in the handler.
pub(crate) fn reconcile_unchanged_territories(
    schematic: &core_rs::Schematic,
    current: &Board,
    incoming: &mut Board,
) {
    if serde_json::to_value(&current.territories).ok()
        != serde_json::to_value(&incoming.territories).ok()
    {
        return;
    }
    if current.territories.is_empty() {
        return;
    }
    incoming.territories = core_rs::project_pcb_territories(schematic)
        .into_iter()
        .map(|mut territory| {
            territory.bounds = current
                .territories
                .iter()
                .find(|saved| saved.path == territory.path)
                .and_then(|saved| saved.bounds);
            if let Some(mut bounds) = territory.bounds {
                for part in &incoming.parts {
                    let Ok(path) = core_rs::board_part_component_path(part) else {
                        continue;
                    };
                    if !territory.member_component_paths.contains(&path) {
                        continue;
                    }
                    let max_x = (bounds.x + bounds.width).max(part.x);
                    let max_y = (bounds.y + bounds.height).max(part.y);
                    bounds.x = bounds.x.min(part.x);
                    bounds.y = bounds.y.min(part.y);
                    bounds.width = max_x - bounds.x;
                    bounds.height = max_y - bounds.y;
                }
                territory.bounds = Some(bounds);
            }
            territory
        })
        .collect();
}

fn part_moved_only(current: &BoardPart, incoming: &BoardPart) -> bool {
    current.component_id == incoming.component_id
        && current.component_path == incoming.component_path
        && current.refdes == incoming.refdes
        && current.footprint_ref == incoming.footprint_ref
}

fn part_placement_differs(current: &BoardPart, incoming: &BoardPart) -> bool {
    current.x != incoming.x
        || current.y != incoming.y
        || current.rotation != incoming.rotation
        || current.flipped != incoming.flipped
        || current.layer != incoming.layer
}

fn trace_differs(current: &BoardTrace, incoming: &BoardTrace) -> bool {
    current.layer != incoming.layer
        || current.width != incoming.width
        || current.net_name != incoming.net_name
        || current.bulge != incoming.bulge
        || current.x1 != incoming.x1
        || current.y1 != incoming.y1
        || current.x2 != incoming.x2
        || current.y2 != incoming.y2
}

fn via_differs(current: &BoardVia, incoming: &BoardVia) -> bool {
    current.x != incoming.x
        || current.y != incoming.y
        || current.diameter != incoming.diameter
        || current.drill != incoming.drill
        || current.net_name != incoming.net_name
}

fn net_setting_differs(current: &BoardNetSetting, incoming: &BoardNetSetting) -> bool {
    current.trace_width != incoming.trace_width
        || current.via_diameter != incoming.via_diameter
        || current.via_drill != incoming.via_drill
}

fn zone_differs(current: &BoardZone, incoming: &BoardZone) -> bool {
    current.layer != incoming.layer
        || current.net_name != incoming.net_name
        || current.outline != incoming.outline
        || current.clearance != incoming.clearance
        || current.edge_clearance != incoming.edge_clearance
        || current.thermal_relief != incoming.thermal_relief
        || current.spoke_width != incoming.spoke_width
}

fn territory_differs(current: &BoardTerritory, incoming: &BoardTerritory) -> bool {
    current.name != incoming.name
        || current.refdes_chain != incoming.refdes_chain
        || current.member_component_paths != incoming.member_component_paths
        || match (current.bounds, incoming.bounds) {
            (None, None) => false,
            (Some(left), Some(right)) => {
                left.x != right.x
                    || left.y != right.y
                    || left.width != right.width
                    || left.height != right.height
            }
            _ => true,
        }
}

/// Operations that take `current` to `incoming`. Removals come first so an id
/// reused for something else cannot collide with its old meaning.
///
/// Every editable board property is represented by an operation. This keeps a
/// whole-board web write under the same validation and undo rules as a narrow
/// MCP ChangeSet.
pub(crate) fn board_sync_operations(current: &Board, incoming: &Board) -> Vec<ChangeSetOperation> {
    // Silkscreen policy is edited through its explicit, previewable ChangeSet.
    // Older web snapshots omit it; never interpret omission as clearing it.
    let mut operations = Vec::new();
    if current.texts != incoming.texts {
        operations.push(ChangeSetOperation::SetBoardTexts {
            texts: incoming.texts.clone(),
        });
    }

    // Preserve operation order while looking up each peer by ID in constant time.
    let old_traces: std::collections::HashMap<_, _> = current
        .traces
        .iter()
        .rev()
        .map(|t| (t.id.as_str(), t))
        .collect();
    let new_traces: std::collections::HashSet<_> =
        incoming.traces.iter().map(|t| t.id.as_str()).collect();
    let old_vias: std::collections::HashMap<_, _> = current
        .vias
        .iter()
        .rev()
        .map(|v| (v.id.as_str(), v))
        .collect();
    let new_vias: std::collections::HashSet<_> =
        incoming.vias.iter().map(|v| v.id.as_str()).collect();

    let changed_existing_traces: std::collections::HashSet<&str> = incoming
        .traces
        .iter()
        .filter(|trace| {
            old_traces
                .get(trace.id.as_str())
                .is_some_and(|existing| trace_differs(existing, trace))
        })
        .map(|trace| trace.id.as_str())
        .collect();
    let remove_changed_traces_first = changed_existing_traces.len() > 1;

    for part in &current.parts {
        if !incoming.parts.iter().any(|other| other.id == part.id) {
            operations.push(ChangeSetOperation::RemoveBoardPart {
                part_id: part.id.clone(),
            });
        }
    }
    for trace in &current.traces {
        if !new_traces.contains(trace.id.as_str())
            || (remove_changed_traces_first && changed_existing_traces.contains(trace.id.as_str()))
        {
            operations.push(ChangeSetOperation::RemoveTrace {
                trace_id: trace.id.clone(),
            });
        }
    }
    for via in &current.vias {
        if !new_vias.contains(via.id.as_str()) {
            operations.push(ChangeSetOperation::RemoveVia {
                via_id: via.id.clone(),
            });
        }
    }
    for zone in &current.zones {
        if !incoming.zones.iter().any(|other| other.id == zone.id) {
            operations.push(ChangeSetOperation::RemoveBoardZone {
                zone_id: zone.id.clone(),
            });
        }
    }
    for territory in &current.territories {
        if !incoming
            .territories
            .iter()
            .any(|other| other.path == territory.path)
        {
            operations.push(ChangeSetOperation::RemoveBoardTerritory {
                territory_path: territory.path.clone(),
            });
        }
    }

    for part in &incoming.parts {
        match current.parts.iter().find(|other| other.id == part.id) {
            None => operations.push(ChangeSetOperation::PlacePart { part: part.clone() }),
            Some(existing) => {
                // A part that only moved says so, which is what an agent would
                // have written and what a reviewer wants to read.
                if part_moved_only(existing, part) {
                    if part_placement_differs(existing, part) {
                        operations.push(ChangeSetOperation::MovePart {
                            part_id: part.id.clone(),
                            x: Some(part.x),
                            y: Some(part.y),
                            rotation: Some(part.rotation),
                            flipped: Some(part.flipped),
                            layer: Some(part.layer.clone()),
                        });
                    }
                } else {
                    operations.push(ChangeSetOperation::PlacePart { part: part.clone() });
                }
            }
        }
    }

    for trace in &incoming.traces {
        let changed = match old_traces.get(trace.id.as_str()) {
            None => true,
            Some(existing) => trace_differs(existing, trace),
        };
        if changed {
            operations.push(ChangeSetOperation::AddTrace {
                trace: trace.clone(),
            });
        }
    }

    for via in &incoming.vias {
        let changed = match old_vias.get(via.id.as_str()) {
            None => true,
            Some(existing) => via_differs(existing, via),
        };
        if changed {
            operations.push(ChangeSetOperation::AddVia { via: via.clone() });
        }
    }

    for setting in &incoming.net_settings {
        let changed = match current
            .net_settings
            .iter()
            .find(|other| other.net_name == setting.net_name)
        {
            None => true,
            Some(existing) => net_setting_differs(existing, setting),
        };
        if changed {
            operations.push(ChangeSetOperation::SetNetSetting {
                setting: setting.clone(),
            });
        }
    }

    for zone in &incoming.zones {
        let changed = match current.zones.iter().find(|other| other.id == zone.id) {
            None => true,
            Some(existing) => zone_differs(existing, zone),
        };
        if changed {
            operations.push(ChangeSetOperation::AddBoardZone { zone: zone.clone() });
        }
    }

    for territory in &incoming.territories {
        let changed = match current
            .territories
            .iter()
            .find(|other| other.path == territory.path)
        {
            None => true,
            Some(existing) => territory_differs(existing, territory),
        };
        if changed {
            operations.push(ChangeSetOperation::SetBoardTerritory {
                territory: territory.clone(),
            });
        }
    }

    let layer_count = incoming.layer_count.clamp(2, 20);
    if current.layer_count != layer_count {
        operations.push(ChangeSetOperation::SetBoardLayerCount { layer_count });
    }

    operations
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(id: &str, x: f64) -> BoardPart {
        BoardPart {
            lock: None,
            id: id.to_string(),
            component_id: "c1".to_string(),
            component_path: None,
            source_key: None,
            refdes: "R1".to_string(),
            footprint_ref: "R_0603".to_string(),
            x,
            y: 0.0,
            rotation: 0.0,
            layer: "front".to_string(),
            flipped: false,
        }
    }

    fn trace(id: &str, width: f64) -> BoardTrace {
        BoardTrace {
            bulge: 0.0,
            id: id.to_string(),
            layer: "front_copper".to_string(),
            width,
            net_name: Some("N1".to_string()),
            x1: 0.0,
            y1: 0.0,
            x2: 10.0,
            y2: 0.0,
        }
    }

    fn zone(id: &str, clearance: f64) -> BoardZone {
        BoardZone {
            id: id.to_string(),
            layer: "back_copper".to_string(),
            net_name: "GND".to_string(),
            outline: vec![[0.0, 0.0], [20.0, 0.0], [20.0, 20.0]],
            clearance,
            edge_clearance: clearance,
            thermal_relief: true,
            spoke_width: 2.5,
        }
    }

    fn territory(path: &str, x: f64) -> BoardTerritory {
        BoardTerritory {
            path: path.to_string(),
            name: "Top".to_string(),
            refdes_chain: vec![],
            member_component_paths: vec![],
            bounds: Some(core_rs::BoardTerritoryBounds {
                x,
                y: 0.0,
                width: 20.0,
                height: 20.0,
            }),
        }
    }

    #[test]
    fn an_unchanged_board_needs_no_operations() {
        let mut board = Board::default();
        board.parts.push(part("bp1", 0.0));
        board.traces.push(trace("t1", 2.0));

        assert!(board_sync_operations(&board, &board.clone()).is_empty());
    }

    #[test]
    fn a_dragged_part_becomes_a_move() {
        let mut current = Board::default();
        current.parts.push(part("bp1", 0.0));
        let mut incoming = Board::default();
        incoming.parts.push(part("bp1", 40.0));

        let operations = board_sync_operations(&current, &incoming);

        assert_eq!(operations.len(), 1);
        assert!(matches!(
            &operations[0],
            ChangeSetOperation::MovePart { part_id, x: Some(x), .. }
                if part_id == "bp1" && (*x - 40.0).abs() < 1e-9
        ));
    }

    #[test]
    fn a_new_track_becomes_an_add_and_a_deleted_one_a_remove() {
        let mut current = Board::default();
        current.traces.push(trace("t1", 2.0));
        let mut incoming = Board::default();
        incoming.traces.push(trace("t2", 2.0));

        let operations = board_sync_operations(&current, &incoming);

        assert_eq!(operations.len(), 2);
        assert!(matches!(
            &operations[0],
            ChangeSetOperation::RemoveTrace { trace_id } if trace_id == "t1"
        ));
        assert!(matches!(
            &operations[1],
            ChangeSetOperation::AddTrace { trace } if trace.id == "t2"
        ));
    }

    #[test]
    fn an_edited_track_is_written_back_once() {
        let mut current = Board::default();
        current.traces.push(trace("t1", 2.0));
        let mut incoming = Board::default();
        incoming.traces.push(trace("t1", 4.0));

        let operations = board_sync_operations(&current, &incoming);

        assert_eq!(operations.len(), 1);
        assert!(matches!(
            &operations[0],
            ChangeSetOperation::AddTrace { trace } if (trace.width - 4.0).abs() < 1e-9
        ));
    }

    #[test]
    fn a_part_swapped_for_another_footprint_is_placed_rather_than_moved() {
        let mut current = Board::default();
        current.parts.push(part("bp1", 0.0));
        let mut incoming = Board::default();
        let mut replacement = part("bp1", 0.0);
        replacement.footprint_ref = "R_0805".to_string();
        incoming.parts.push(replacement);

        let operations = board_sync_operations(&current, &incoming);

        assert!(matches!(
            &operations[0],
            ChangeSetOperation::PlacePart { part } if part.footprint_ref == "R_0805"
        ));
    }

    #[test]
    fn zones_territories_and_stackup_are_changeset_operations() {
        let mut current = Board::default();
        current.zones.push(zone("old-zone", 2.5));
        current.territories.push(territory("/top", 0.0));
        let mut incoming = Board::default();
        incoming.zones.push(zone("new-zone", 3.0));
        incoming.territories.push(territory("/top", 40.0));
        incoming.layer_count = 4;

        let operations = board_sync_operations(&current, &incoming);

        assert!(matches!(
            operations[0],
            ChangeSetOperation::RemoveBoardZone { ref zone_id } if zone_id == "old-zone"
        ));
        assert!(operations.iter().any(|operation| matches!(
            operation,
            ChangeSetOperation::AddBoardZone { zone } if zone.id == "new-zone"
        )));
        assert!(operations.iter().any(|operation| matches!(
            operation,
            ChangeSetOperation::SetBoardTerritory { territory }
                if territory.path == "/top" && territory.bounds.as_ref().is_some_and(|bounds| bounds.x == 40.0)
        )));
        assert!(operations.iter().any(|operation| matches!(
            operation,
            ChangeSetOperation::SetBoardLayerCount { layer_count: 4 }
        )));
    }

    #[test]
    fn simultaneous_multi_net_trace_shift_does_not_self_collide() {
        let mut t1 = trace("t1", 2.0);
        t1.net_name = Some("VIN".to_string());
        t1.y1 = 10.0;
        t1.y2 = 10.0;
        let mut t2 = trace("t2", 2.0);
        t2.net_name = Some("VOUT".to_string());
        t2.y1 = 20.0;
        t2.y2 = 20.0;

        let mut project = core_rs::Project::new("multi-trace-move");
        project.board.traces = vec![t1.clone(), t2.clone()];

        // Shift both traces down by +10: t1 lands where t2 used to be.
        let mut t1_moved = t1;
        t1_moved.y1 = 20.0;
        t1_moved.y2 = 20.0;
        let mut t2_moved = t2;
        t2_moved.y1 = 30.0;
        t2_moved.y2 = 30.0;
        let mut incoming = project.board.clone();
        incoming.traces = vec![t1_moved, t2_moved];

        let operations = board_sync_operations(&project.board, &incoming);
        let changeset = core_rs::ChangeSet {
            id: "multi-move".to_string(),
            author: "pcb-editor".to_string(),
            rationale: None,
            created_at: String::new(),
            operations,
        };
        core_rs::apply_changeset(&mut project, &changeset)
            .expect("shifting multiple traces together must not fail with false overlap");
        assert_eq!(project.board.traces.len(), 2);
        assert_eq!(project.board.traces[0].y1, 20.0);
        assert_eq!(project.board.traces[1].y1, 30.0);
    }
}
