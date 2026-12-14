use super::apply::apply_changeset;
use super::inverse::invert_change_set;
use super::schematic::module_port_is_connected;
use super::{ChangeSet, ChangeSetError, ChangeSetOperation, ReplacePartPayload};
use crate::model::{
    BoardPart, BoardTrace, Component, ModuleInstance, ModuleInstancePlacement, ModulePort,
    NetEndpoint, Project, SchematicModule, SchematicPage, SymbolPlacement,
};
use crate::model::{PortDirection, SignalType};
use std::collections::{BTreeMap, BTreeSet};

fn empty_project() -> Project {
    Project {
        id: "p".to_string(),
        name: "p".to_string(),
        ..Project::default()
    }
}

fn board_part(id: &str) -> BoardPart {
    BoardPart {
        lock: None,
        id: id.to_string(),
        component_id: "cmp-1".to_string(),
        component_path: None,
        source_key: None,
        refdes: "R1".to_string(),
        footprint_ref: "R_0603".to_string(),
        x: 100.0,
        y: 100.0,
        layer: "front".to_string(),
        rotation: 0.0,
        flipped: false,
    }
}

fn changeset(operations: Vec<ChangeSetOperation>) -> ChangeSet {
    ChangeSet {
        id: "cs".to_string(),
        author: "test".to_string(),
        operations,
        rationale: None,
        created_at: "now".to_string(),
    }
}

fn trace(id: &str, net: &str, width: f64, x1: f64, y1: f64, x2: f64, y2: f64) -> BoardTrace {
    BoardTrace {
        bulge: 0.0,
        id: id.to_string(),
        layer: "front_copper".to_string(),
        width,
        net_name: Some(net.to_string()),
        x1,
        y1,
        x2,
        y2,
    }
}

#[test]
fn trace_guard_allows_wide_trace_with_positive_body_gap() {
    let mut project = empty_project();
    project
        .board
        .traces
        .push(trace("existing", "OTHER", 2.0, 0.0, 8.0, 10.0, 8.0));
    apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::AddTrace {
            trace: trace("new", "NEW", 10.0, 0.0, 0.0, 10.0, 0.0),
        }]),
    )
    .unwrap();
    assert_eq!(project.board.traces.len(), 2);
}

#[test]
fn trace_guard_rejects_overlap_with_existing_wide_trace() {
    let mut project = empty_project();
    project
        .board
        .traces
        .push(trace("existing", "OTHER", 10.0, 0.0, 5.0, 10.0, 5.0));
    let result = apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::AddTrace {
            trace: trace("new", "NEW", 2.0, 0.0, 0.0, 10.0, 0.0),
        }]),
    );
    assert!(matches!(
        result,
        Err(ChangeSetError::TraceOverlapsNet { .. })
    ));
}

#[test]
fn trace_guard_rejects_actual_crossing() {
    let mut project = empty_project();
    project
        .board
        .traces
        .push(trace("existing", "OTHER", 2.0, 5.0, -5.0, 5.0, 5.0));
    let result = apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::AddTrace {
            trace: trace("new", "NEW", 2.0, 0.0, 0.0, 10.0, 0.0),
        }]),
    );
    assert!(matches!(
        result,
        Err(ChangeSetError::TraceOverlapsNet { .. })
    ));
}

#[test]
fn trace_guard_allows_same_net_overlap() {
    let mut project = empty_project();
    project
        .board
        .traces
        .push(trace("existing", "NET", 10.0, 0.0, 0.0, 10.0, 0.0));
    apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::AddTrace {
            trace: trace("new", "NET", 2.0, 0.0, 0.0, 10.0, 0.0),
        }]),
    )
    .unwrap();
}

fn module_port(id: &str) -> ModulePort {
    ModulePort {
        id: id.to_string(),
        name: id.to_string(),
        direction: PortDirection::Input,
        signal_type: SignalType::Digital,
        width: 1,
        required: true,
        description: None,
    }
}

fn child_module() -> SchematicModule {
    SchematicModule {
        id: "module-child".to_string(),
        name: "Child".to_string(),
        interface_version: 1,
        description: None,
        ports: vec![module_port("port-in")],
        components: vec![],
        instances: vec![],
        nets: vec![],
        layout: Default::default(),
    }
}

fn component(id: &str, refdes: &str) -> Component {
    Component {
        id: id.to_string(),
        refdes: refdes.to_string(),
        value: "10k".to_string(),
        footprint_ref: Some("R_0603".to_string()),
        symbol_ref: Some("Device:R".to_string()),
    }
}

#[test]
fn module_circuit_crud_connects_without_mutating_top_projection() {
    let mut project = empty_project();
    apply_changeset(
        &mut project,
        &changeset(vec![
            ChangeSetOperation::CreateModule {
                module: child_module(),
            },
            ChangeSetOperation::AddModuleComponent {
                module_id: "module-child".to_string(),
                component: component("r1", "R1"),
            },
            ChangeSetOperation::ConnectModuleComponentPin {
                module_id: "module-child".to_string(),
                net_name: "SIG".to_string(),
                component_id: "r1".to_string(),
                pin: "1".to_string(),
            },
            ChangeSetOperation::ReplaceModuleComponentPart {
                module_id: "module-child".to_string(),
                target_component_id: "r1".to_string(),
                replacement: ReplacePartPayload {
                    value: Some("22k".to_string()),
                    footprint_ref: None,
                    symbol_ref: None,
                    normalized_part: None,
                },
            },
        ]),
    )
    .unwrap();
    assert_eq!(
        project.schematic.modules["module-child"].components[0].value,
        "22k"
    );
    assert_eq!(
        project.schematic.modules["module-child"].nets[0].name,
        "SIG"
    );
    assert!(project.schematic.components.is_empty());

    apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::RemoveModuleComponent {
            module_id: "module-child".to_string(),
            component_id: "r1".to_string(),
        }]),
    )
    .unwrap();
    assert!(project.schematic.modules["module-child"]
        .components
        .is_empty());
    assert!(project.schematic.modules["module-child"].nets.is_empty());
}

#[test]
fn reconnect_module_component_pin_replaces_once_and_rejects_stale_retry() {
    let mut project = empty_project();
    apply_changeset(
        &mut project,
        &changeset(vec![
            ChangeSetOperation::CreateModule {
                module: child_module(),
            },
            ChangeSetOperation::AddModuleComponent {
                module_id: "module-child".to_string(),
                component: component("r1", "R1"),
            },
            ChangeSetOperation::AddModuleComponent {
                module_id: "module-child".to_string(),
                component: component("r2", "R2"),
            },
            ChangeSetOperation::ConnectModuleEndpoint {
                module_id: "module-child".to_string(),
                net_name: "SIG".to_string(),
                endpoint: NetEndpoint::ModulePort {
                    port_id: "port-in".to_string(),
                    selection: Default::default(),
                },
            },
            ChangeSetOperation::ConnectModuleComponentPin {
                module_id: "module-child".to_string(),
                net_name: "SIG".to_string(),
                component_id: "r1".to_string(),
                pin: "1".to_string(),
            },
        ]),
    )
    .unwrap();
    let reconnect = ChangeSetOperation::ReconnectModuleComponentPin {
        module_id: "module-child".to_string(),
        net_name: "SIG".to_string(),
        old_component_id: "r1".to_string(),
        old_pin: "1".to_string(),
        new_component_id: "r2".to_string(),
        new_pin: "2".to_string(),
    };

    apply_changeset(&mut project, &changeset(vec![reconnect.clone()])).unwrap();
    let before_retry = project.clone();
    let stale_retry = apply_changeset(&mut project, &changeset(vec![reconnect]));

    assert!(matches!(
        stale_retry,
        Err(ChangeSetError::EndpointNotFound(_))
    ));
    assert_eq!(
        serde_json::to_value(&project).unwrap(),
        serde_json::to_value(&before_retry).unwrap()
    );
    assert_eq!(
        project.schematic.modules["module-child"].nets[0]
            .endpoints
            .iter()
            .filter(|endpoint| matches!(endpoint, NetEndpoint::ComponentPin { .. }))
            .count(),
        1
    );
    assert!(project.schematic.modules["module-child"].nets[0]
        .endpoints
        .iter()
        .any(|endpoint| matches!(endpoint, NetEndpoint::ModulePort { .. })));
}

#[test]
fn failed_module_circuit_changeset_rolls_back_all_operations() {
    let mut project = empty_project();
    apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::CreateModule {
            module: child_module(),
        }]),
    )
    .unwrap();
    let result = apply_changeset(
        &mut project,
        &changeset(vec![
            ChangeSetOperation::AddModuleComponent {
                module_id: "module-child".to_string(),
                component: component("r1", "R1"),
            },
            ChangeSetOperation::ConnectModuleComponentPin {
                module_id: "module-child".to_string(),
                net_name: "SIG".to_string(),
                component_id: "missing".to_string(),
                pin: "1".to_string(),
            },
        ]),
    );
    assert!(matches!(result, Err(ChangeSetError::ComponentNotFound(_))));
    assert!(project.schematic.modules["module-child"]
        .components
        .is_empty());
}

#[test]
fn restore_module_definition_is_scoped_and_transactional() {
    let mut project = empty_project();
    let mut sibling = child_module();
    sibling.id = "module-sibling".to_string();
    sibling.name = "Sibling".to_string();
    let top_component = component("top-r1", "R1");
    project.board.parts.push(board_part("board-r1"));
    apply_changeset(
        &mut project,
        &changeset(vec![
            ChangeSetOperation::AddComponent {
                component: top_component.clone(),
            },
            ChangeSetOperation::CreateModule {
                module: child_module(),
            },
            ChangeSetOperation::CreateModule {
                module: sibling.clone(),
            },
        ]),
    )
    .unwrap();
    let snapshot = project.schematic.modules["module-child"].clone();
    let board_before_restore = serde_json::to_value(&project.board).unwrap();

    apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::AddModuleComponent {
            module_id: "module-child".to_string(),
            component: component("child-r1", "R2"),
        }]),
    )
    .unwrap();
    apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::RestoreModuleDefinition {
            module: snapshot.clone(),
        }]),
    )
    .unwrap();

    assert_eq!(
        serde_json::to_value(&project.schematic.modules["module-child"]).unwrap(),
        serde_json::to_value(&snapshot).unwrap()
    );
    assert_eq!(
        serde_json::to_value(&project.schematic.modules["module-sibling"]).unwrap(),
        serde_json::to_value(&sibling).unwrap()
    );
    assert_eq!(
        serde_json::to_value(&project.schematic.components).unwrap(),
        serde_json::to_value(vec![top_component]).unwrap()
    );
    assert_eq!(
        serde_json::to_value(&project.board).unwrap(),
        board_before_restore
    );

    let before = project.clone();
    let mut missing = snapshot;
    missing.id = "module-missing".to_string();
    let result = apply_changeset(
        &mut project,
        &changeset(vec![
            ChangeSetOperation::UpdateConstraint {
                rule: "must-roll-back".to_string(),
            },
            ChangeSetOperation::RestoreModuleDefinition { module: missing },
        ]),
    );
    assert!(
        matches!(result, Err(ChangeSetError::ModuleNotFound(module)) if module == "module-missing")
    );
    assert_eq!(project.constraints.rules, before.constraints.rules);
    assert_eq!(
        serde_json::to_value(&project.schematic.modules).unwrap(),
        serde_json::to_value(&before.schematic.modules).unwrap()
    );
    assert_eq!(
        serde_json::to_value(&project.board).unwrap(),
        serde_json::to_value(&before.board).unwrap()
    );
}

#[test]
fn place_part_then_move_updates_only_given_fields() {
    let mut project = empty_project();
    apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::PlacePart {
            part: board_part("bp-1"),
        }]),
    )
    .unwrap();
    assert_eq!(project.board.parts.len(), 1);

    apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::MovePart {
            part_id: "bp-1".to_string(),
            x: Some(200.0),
            y: None,
            rotation: Some(90.0),
            flipped: None,
            layer: None,
        }]),
    )
    .unwrap();

    let part = &project.board.parts[0];
    assert_eq!(part.x, 200.0);
    assert_eq!(part.y, 100.0); // unchanged
    assert_eq!(part.rotation, 90.0);
    assert!(!part.flipped);
}

#[test]
fn place_part_replaces_existing_by_id() {
    let mut project = empty_project();
    let mut second = board_part("bp-1");
    second.refdes = "R9".to_string();
    apply_changeset(
        &mut project,
        &changeset(vec![
            ChangeSetOperation::PlacePart {
                part: board_part("bp-1"),
            },
            ChangeSetOperation::PlacePart { part: second },
        ]),
    )
    .unwrap();
    assert_eq!(project.board.parts.len(), 1);
    assert_eq!(project.board.parts[0].refdes, "R9");
}

fn locked_hole() -> Project {
    let mut project = empty_project();
    let mut hole = board_part("h1");
    hole.refdes = "H1".to_string();
    hole.lock = Some(crate::model::BoardPartLock {
        reason: Some("enclosure boss".to_string()),
        ..Default::default()
    });
    apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::PlacePart { part: hole }]),
    )
    .unwrap();
    project
}

fn move_to(part_id: &str, x: f64) -> ChangeSetOperation {
    ChangeSetOperation::MovePart {
        part_id: part_id.to_string(),
        x: Some(x),
        y: None,
        rotation: None,
        flipped: None,
        layer: None,
    }
}

#[test]
fn locked_part_refuses_move_replace_and_remove() {
    let mut project = locked_hole();
    let x = project.board.parts[0].x;

    let moved = apply_changeset(&mut project, &changeset(vec![move_to("h1", x + 2.9)]));
    let Err(error) = moved else {
        panic!("a locked part moved")
    };
    assert!(matches!(error, ChangeSetError::BoardPartLocked { .. }));
    assert!(error
        .to_string()
        .contains("H1 (h1) is locked (enclosure boss)"));

    let mut shifted = project.board.parts[0].clone();
    shifted.y += 1.0;
    assert!(matches!(
        apply_changeset(
            &mut project,
            &changeset(vec![ChangeSetOperation::PlacePart { part: shifted }])
        ),
        Err(ChangeSetError::BoardPartLocked { .. })
    ));
    assert!(matches!(
        apply_changeset(
            &mut project,
            &changeset(vec![ChangeSetOperation::RemoveBoardPart {
                part_id: "h1".to_string()
            }])
        ),
        Err(ChangeSetError::BoardPartLocked { .. })
    ));
    assert_eq!(project.board.parts[0].x, x);
}

#[test]
fn locked_part_accepts_a_no_op_move_and_keeps_its_lock_on_re_place() {
    let mut project = locked_hole();
    let x = project.board.parts[0].x;
    apply_changeset(&mut project, &changeset(vec![move_to("h1", x)])).unwrap();

    let mut same = project.board.parts[0].clone();
    same.lock = None;
    same.refdes = "H9".to_string();
    apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::PlacePart { part: same }]),
    )
    .unwrap();
    assert_eq!(project.board.parts[0].refdes, "H9");
    assert!(project.board.parts[0].lock.is_some());
}

#[test]
fn explicit_release_lets_the_move_through_and_inverts() {
    let before = locked_hole();
    let snapshot = serde_json::to_value(&before).unwrap();
    let x = before.board.parts[0].x;
    let cs = changeset(vec![
        ChangeSetOperation::SetPartLock {
            part_id: "h1".to_string(),
            lock: None,
        },
        move_to("h1", x + 2.9),
        ChangeSetOperation::SetPartLock {
            part_id: "h1".to_string(),
            lock: Some(crate::model::BoardPartLock::default()),
        },
    ]);
    let mut after = before.clone();
    apply_changeset(&mut after, &cs).unwrap();
    assert_eq!(after.board.parts[0].x, x + 2.9);
    assert_eq!(
        after.board.parts[0].lock,
        Some(crate::model::BoardPartLock::default())
    );

    let restored = apply_and_invert(&before, &cs);
    assert_eq!(serde_json::to_value(&restored).unwrap(), snapshot);
}

#[test]
fn a_tolerance_lock_allows_small_moves_from_its_anchor_only() {
    let mut project = locked_hole();
    let (x, y) = (project.board.parts[0].x, project.board.parts[0].y);
    apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::SetPartLock {
            part_id: "h1".to_string(),
            lock: Some(crate::model::BoardPartLock {
                reason: Some("enclosure boss ±0.3 mm".into()),
                tolerance_mm: Some(0.3),
                anchor: None,
            }),
        }]),
    )
    .unwrap();
    assert_eq!(
        project.board.parts[0].lock.as_ref().unwrap().anchor,
        Some([x, y])
    );
    // 0.29 mm is inside; a second step that leaves the 0.3 mm circle is not.
    apply_changeset(&mut project, &changeset(vec![move_to("h1", x + 2.9)])).unwrap();
    assert!(matches!(
        apply_changeset(&mut project, &changeset(vec![move_to("h1", x + 3.5)])),
        Err(ChangeSetError::BoardPartLocked { .. })
    ));
    // Rotation is never part of the tolerance.
    assert!(apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::MovePart {
            part_id: "h1".into(),
            x: None,
            y: None,
            rotation: Some(90.0),
            flipped: None,
            layer: None,
        }])
    )
    .is_err());
}

#[test]
fn keepouts_and_groups_validate_and_invert() {
    let before = locked_hole();
    let snapshot = serde_json::to_value(&before).unwrap();
    let mut second = board_part("r2");
    second.refdes = "R2".into();
    let mut after = before.clone();
    apply_changeset(
        &mut after,
        &changeset(vec![ChangeSetOperation::PlacePart { part: second }]),
    )
    .unwrap();
    let base = after.clone();
    let base_snapshot = serde_json::to_value(&base).unwrap();
    let keepout = crate::model::BoardKeepout {
        id: "ko-sensor".into(),
        outline: vec![[0.0, 0.0], [50.0, 0.0], [50.0, 50.0], [0.0, 50.0]],
        layers: vec!["front_copper".into()],
        forbid_parts: true,
        forbid_traces: false,
        forbid_vias: false,
        forbid_pours: false,
        max_component_height_mm: None,
        reason: Some("magnetic sensor".into()),
    };
    let mut nothing = keepout.clone();
    nothing.forbid_parts = false;
    assert!(matches!(
        apply_changeset(
            &mut after.clone(),
            &changeset(vec![ChangeSetOperation::AddBoardKeepout {
                keepout: nothing
            }])
        ),
        Err(ChangeSetError::InvalidKeepout { .. })
    ));
    let group = crate::model::PlacementGroup {
        id: "g".into(),
        name: "decoupling".into(),
        part_ids: vec!["h1".into(), "r2".into()],
        max_span_mm: Some(5.0),
    };
    let cs = changeset(vec![
        ChangeSetOperation::AddBoardKeepout { keepout },
        ChangeSetOperation::SetPlacementGroup { group },
    ]);
    apply_changeset(&mut after, &cs).unwrap();
    assert_eq!(after.board.keepouts.len(), 1);
    assert_eq!(after.board.placement_groups.len(), 1);
    let reloaded: Project = serde_json::from_value(serde_json::to_value(&after).unwrap()).unwrap();
    assert_eq!(reloaded.board.keepouts, after.board.keepouts);
    assert_eq!(
        serde_json::to_value(apply_and_invert(&base, &cs)).unwrap(),
        base_snapshot
    );
    let _ = snapshot;
}

#[test]
fn power_paths_validate_their_conditions_and_invert() {
    let before = locked_hole();
    let snapshot = serde_json::to_value(&before).unwrap();
    let path = |current_a: f64, shunt_part: &str| crate::model::PowerPath {
        id: "phase-a".into(),
        name: "Phase A".into(),
        nets: vec!["SW_A".into()],
        current_a,
        outer_copper_oz: Some(1.0),
        inner_copper_oz: None,
        max_temp_rise_c: Some(10.0),
        max_drop_mv: None,
        shunt: Some(crate::model::ShuntSense {
            part_id: shunt_part.into(),
            sense_nets: vec!["ISENSE_P".into(), "ISENSE_N".into()],
        }),
    };
    for bad in [path(0.0, "h1"), path(5.0, "missing")] {
        assert!(matches!(
            apply_changeset(
                &mut before.clone(),
                &changeset(vec![ChangeSetOperation::SetPowerPath { path: bad }])
            ),
            Err(ChangeSetError::InvalidPowerPath { .. })
        ));
    }
    let cs = changeset(vec![ChangeSetOperation::SetPowerPath {
        path: path(5.0, "h1"),
    }]);
    let mut after = before.clone();
    apply_changeset(&mut after, &cs).unwrap();
    let reloaded: Project = serde_json::from_value(serde_json::to_value(&after).unwrap()).unwrap();
    assert_eq!(reloaded.board.power_paths, after.board.power_paths);
    assert_eq!(
        serde_json::to_value(apply_and_invert(&before, &cs)).unwrap(),
        snapshot
    );
}

#[test]
fn move_missing_part_errors() {
    let mut project = empty_project();
    let result = apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::MovePart {
            part_id: "nope".to_string(),
            x: Some(1.0),
            y: None,
            rotation: None,
            flipped: None,
            layer: None,
        }]),
    );
    assert!(matches!(result, Err(ChangeSetError::BoardPartNotFound(_))));
}

#[test]
fn remove_board_part_and_missing_errors() {
    let mut project = empty_project();
    apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::PlacePart {
            part: board_part("bp-1"),
        }]),
    )
    .unwrap();
    apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::RemoveBoardPart {
            part_id: "bp-1".to_string(),
        }]),
    )
    .unwrap();
    assert!(project.board.parts.is_empty());

    let result = apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::RemoveBoardPart {
            part_id: "bp-1".to_string(),
        }]),
    );
    assert!(matches!(result, Err(ChangeSetError::BoardPartNotFound(_))));
}

#[test]
fn set_net_setting_upserts_by_net_name() {
    let mut project = empty_project();
    apply_changeset(
        &mut project,
        &changeset(vec![
            ChangeSetOperation::SetNetSetting {
                setting: crate::model::BoardNetSetting {
                    net_name: "GND".to_string(),
                    trace_width: Some(3.0),
                    via_diameter: None,
                    via_drill: None,
                },
            },
            ChangeSetOperation::SetNetSetting {
                setting: crate::model::BoardNetSetting {
                    net_name: "GND".to_string(),
                    trace_width: Some(5.0),
                    via_diameter: None,
                    via_drill: None,
                },
            },
        ]),
    )
    .unwrap();
    assert_eq!(project.board.net_settings.len(), 1);
    assert_eq!(project.board.net_settings[0].trace_width, Some(5.0));
}

#[test]
fn set_net_setting_rejects_via_geometry_below_design_rule_minimums() {
    let mut project = empty_project();
    let min_drill = project.design_rules.min_via_drill;
    assert!(min_drill > 0.0);

    let result = apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::SetNetSetting {
            setting: crate::model::BoardNetSetting {
                net_name: "GND".to_string(),
                trace_width: None,
                via_diameter: None,
                via_drill: Some(min_drill - 0.5),
            },
        }]),
    );
    assert!(matches!(
        result,
        Err(ChangeSetError::NetSettingBelowMinimum {
            field: "via_drill",
            ..
        })
    ));
    // Rejected outright: nothing was written.
    assert!(project.board.net_settings.is_empty());
}

#[test]
fn board_zone_territory_and_stackup_operations_are_invertible() {
    let mut project = empty_project();
    let before = project.clone();
    let changes = changeset(vec![
        ChangeSetOperation::AddBoardZone {
            zone: crate::BoardZone {
                id: "zone-gnd-back".to_string(),
                layer: "back_copper".to_string(),
                net_name: "GND".to_string(),
                outline: vec![[0.0, 0.0], [30.0, 0.0], [30.0, 20.0]],
                clearance: 2.5,
                edge_clearance: 2.5,
                thermal_relief: true,
                spoke_width: 2.5,
            },
        },
        ChangeSetOperation::SetBoardTerritory {
            territory: crate::BoardTerritory {
                path: "/top".to_string(),
                name: "Top".to_string(),
                refdes_chain: vec![],
                member_component_paths: vec![],
                bounds: Some(crate::BoardTerritoryBounds {
                    x: 10.0,
                    y: 20.0,
                    width: 40.0,
                    height: 30.0,
                }),
            },
        },
        ChangeSetOperation::SetBoardLayerCount { layer_count: 4 },
    ]);

    apply_changeset(&mut project, &changes).unwrap();
    assert_eq!(project.board.zones.len(), 1);
    assert_eq!(project.board.territories.len(), 1);
    assert_eq!(project.board.layer_count, 4);

    let inverse = invert_change_set(&before, &changes).unwrap();
    apply_changeset(&mut project, &inverse).unwrap();
    assert!(project.board.zones.is_empty());
    assert!(project.board.territories.is_empty());
    assert_eq!(project.board.layer_count, 2);
}

#[test]
fn board_zone_rejects_incomplete_geometry() {
    let mut project = empty_project();
    let result = apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::AddBoardZone {
            zone: crate::BoardZone {
                id: "bad-zone".to_string(),
                layer: "back_copper".to_string(),
                net_name: "GND".to_string(),
                outline: vec![[0.0, 0.0], [10.0, 0.0]],
                clearance: 2.5,
                edge_clearance: 2.5,
                thermal_relief: true,
                spoke_width: 2.5,
            },
        }]),
    );

    assert!(matches!(
        result,
        Err(ChangeSetError::InvalidBoardZone { .. })
    ));
    assert!(project.board.zones.is_empty());
}

#[test]
fn board_zone_validates_full_board_containment_and_simple_outline() {
    let mut project = empty_project();
    let corners = [[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]];
    project.board.traces = (0..4)
        .map(|index| BoardTrace {
            bulge: 0.0,
            id: format!("edge-{index}"),
            layer: "board_outline".into(),
            width: 0.0,
            net_name: None,
            x1: corners[index][0],
            y1: corners[index][1],
            x2: corners[(index + 1) % 4][0],
            y2: corners[(index + 1) % 4][1],
        })
        .collect();
    let zone = |id: &str, outline| crate::BoardZone {
        id: id.into(),
        layer: "back_copper".into(),
        net_name: "GND".into(),
        outline,
        clearance: 2.5,
        edge_clearance: 2.5,
        thermal_relief: true,
        spoke_width: 2.5,
    };
    apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::AddBoardZone {
            zone: zone("full", corners.to_vec()),
        }]),
    )
    .unwrap();
    for (id, outline) in [
        ("outside", vec![[10.0, 10.0], [110.0, 10.0], [10.0, 20.0]]),
        (
            "touch",
            vec![
                [10.0, 10.0],
                [40.0, 10.0],
                [40.0, 40.0],
                [10.0, 40.0],
                [25.0, 10.0],
            ],
        ),
        (
            "overlap",
            vec![
                [10.0, 10.0],
                [40.0, 10.0],
                [20.0, 10.0],
                [20.0, 40.0],
                [10.0, 40.0],
            ],
        ),
    ] {
        assert!(matches!(
            apply_changeset(
                &mut project,
                &changeset(vec![ChangeSetOperation::AddBoardZone {
                    zone: zone(id, outline)
                }])
            ),
            Err(ChangeSetError::InvalidBoardZone { .. })
        ));
    }
    assert_eq!(project.board.zones.len(), 1);
    // A zone cut to the board shares its edge, KiCad-style: accepted.
    apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::AddBoardZone {
            zone: zone(
                "left-half",
                vec![[0.0, 0.0], [50.0, 0.0], [50.0, 100.0], [0.0, 100.0]],
            ),
        }]),
    )
    .unwrap();
    assert_eq!(project.board.zones.len(), 2);
}

#[test]
fn board_zone_accepts_only_inner_layers_present_in_the_stackup() {
    let mut project = empty_project();
    apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::SetBoardLayerCount {
            layer_count: 4,
        }]),
    )
    .unwrap();
    let zone = |layer: &str| crate::BoardZone {
        id: format!("zone-{layer}"),
        layer: layer.to_string(),
        net_name: "GND".to_string(),
        outline: vec![[0.0, 0.0], [30.0, 0.0], [30.0, 20.0]],
        clearance: 2.5,
        edge_clearance: 2.5,
        thermal_relief: true,
        spoke_width: 2.5,
    };

    apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::AddBoardZone {
            zone: zone("in1_copper"),
        }]),
    )
    .unwrap();
    assert_eq!(project.board.zones[0].layer, "in1_copper");

    let result = apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::AddBoardZone {
            zone: zone("in3_copper"),
        }]),
    );
    assert!(matches!(
        result,
        Err(ChangeSetError::InvalidBoardZone { .. })
    ));
    assert_eq!(project.board.zones.len(), 1);
}

#[test]
fn hierarchy_changeset_connects_instance_and_preserves_top_serialization() {
    let mut project = empty_project();
    apply_changeset(
        &mut project,
        &changeset(vec![
            ChangeSetOperation::CreateModule {
                module: child_module(),
            },
            ChangeSetOperation::InstantiateModule {
                parent_module_id: crate::IMPLICIT_TOP_MODULE_ID.to_string(),
                instance: ModuleInstance {
                    id: "inst-child".to_string(),
                    refdes: "M1".to_string(),
                    module_id: "module-child".to_string(),
                    expected_interface_version: 1,
                    parameters: Default::default(),
                },
            },
            ChangeSetOperation::ConnectModuleEndpoint {
                module_id: crate::IMPLICIT_TOP_MODULE_ID.to_string(),
                net_name: "DATA".to_string(),
                endpoint: NetEndpoint::InstancePort {
                    instance_id: "inst-child".to_string(),
                    port_id: "port-in".to_string(),
                    selection: Default::default(),
                },
            },
        ]),
    )
    .unwrap();

    assert!(project.schematic.nets.is_empty());
    let serialized = serde_json::to_string(&project.schematic).unwrap();
    let restored: crate::Schematic = serde_json::from_str(&serialized).unwrap();
    assert!(matches!(
        restored.modules[crate::IMPLICIT_TOP_MODULE_ID].nets[0].endpoints[0],
        NetEndpoint::InstancePort { .. }
    ));
}

#[test]
fn hierarchy_changeset_refuses_unsafe_removals_without_discarding_connections() {
    let mut project = empty_project();
    apply_changeset(
        &mut project,
        &changeset(vec![
            ChangeSetOperation::CreateModule {
                module: child_module(),
            },
            ChangeSetOperation::InstantiateModule {
                parent_module_id: crate::IMPLICIT_TOP_MODULE_ID.to_string(),
                instance: ModuleInstance {
                    id: "inst-child".to_string(),
                    refdes: "M1".to_string(),
                    module_id: "module-child".to_string(),
                    expected_interface_version: 1,
                    parameters: Default::default(),
                },
            },
            ChangeSetOperation::ConnectModuleEndpoint {
                module_id: crate::IMPLICIT_TOP_MODULE_ID.to_string(),
                net_name: "DATA".to_string(),
                endpoint: NetEndpoint::InstancePort {
                    instance_id: "inst-child".to_string(),
                    port_id: "port-in".to_string(),
                    selection: Default::default(),
                },
            },
        ]),
    )
    .unwrap();

    let remove_instance = apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::RemoveModuleInstance {
            parent_module_id: crate::IMPLICIT_TOP_MODULE_ID.to_string(),
            instance_id: "inst-child".to_string(),
        }]),
    );
    assert!(matches!(
        remove_instance,
        Err(ChangeSetError::InstanceInUse { .. })
    ));
    assert_eq!(
        project.schematic.modules[crate::IMPLICIT_TOP_MODULE_ID].nets[0]
            .endpoints
            .len(),
        1
    );

    let remove_port = apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::RemoveModulePort {
            module_id: "module-child".to_string(),
            port_id: "port-in".to_string(),
        }]),
    );
    assert!(matches!(remove_port, Err(ChangeSetError::PortInUse { .. })));

    let remove_module = apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::RemoveModule {
            module_id: "module-child".to_string(),
        }]),
    );
    assert!(matches!(remove_module, Err(ChangeSetError::ModuleInUse(_))));
}

#[test]
fn hierarchy_changeset_reports_missing_targets_and_updates_unconnected_port() {
    let mut project = empty_project();
    let missing_instance = apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::InstantiateModule {
            parent_module_id: crate::IMPLICIT_TOP_MODULE_ID.to_string(),
            instance: ModuleInstance {
                id: "missing".to_string(),
                refdes: "M1".to_string(),
                module_id: "missing-module".to_string(),
                expected_interface_version: 1,
                parameters: Default::default(),
            },
        }]),
    );
    assert!(matches!(
        missing_instance,
        Err(ChangeSetError::ModuleNotFound(_))
    ));

    apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::CreateModule {
            module: child_module(),
        }]),
    )
    .unwrap();
    let mut updated_port = module_port("port-renamed");
    updated_port.required = false;
    apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::UpdateModulePort {
            module_id: "module-child".to_string(),
            port_id: "port-in".to_string(),
            port: updated_port,
        }]),
    )
    .unwrap();
    assert_eq!(
        project.schematic.modules["module-child"].ports[0].id,
        "port-renamed"
    );

    let missing_port = apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::ConnectModuleEndpoint {
            module_id: "module-child".to_string(),
            net_name: "DATA".to_string(),
            endpoint: NetEndpoint::ModulePort {
                port_id: "missing-port".to_string(),
                selection: Default::default(),
            },
        }]),
    );
    assert!(matches!(
        missing_port,
        Err(ChangeSetError::PortNotFound { .. })
    ));

    let missing_instance = apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::RemoveModuleInstance {
            parent_module_id: "module-child".to_string(),
            instance_id: "missing-instance".to_string(),
        }]),
    );
    assert!(matches!(
        missing_instance,
        Err(ChangeSetError::InstanceNotFound { .. })
    ));

    apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::AddModulePort {
            module_id: "module-child".to_string(),
            port: module_port("port-free"),
        }]),
    )
    .unwrap();
    apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::RemoveModulePort {
            module_id: "module-child".to_string(),
            port_id: "port-free".to_string(),
        }]),
    )
    .unwrap();
}

#[test]
fn disconnect_module_endpoint_detaches_and_frees_a_connected_port() {
    let mut project = empty_project();
    apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::CreateModule {
            module: child_module(),
        }]),
    )
    .unwrap();
    // A module port wired to a net is "in use": it cannot be edited/removed.
    apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::ConnectModuleEndpoint {
            module_id: "module-child".to_string(),
            net_name: "DATA".to_string(),
            endpoint: NetEndpoint::ModulePort {
                port_id: "port-in".to_string(),
                selection: Default::default(),
            },
        }]),
    )
    .unwrap();
    assert!(matches!(
        apply_changeset(
            &mut project,
            &changeset(vec![ChangeSetOperation::RemoveModulePort {
                module_id: "module-child".to_string(),
                port_id: "port-in".to_string(),
            }]),
        ),
        Err(ChangeSetError::PortInUse { .. })
    ));

    // Disconnecting the endpoint frees the port for later edits/removal.
    apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::DisconnectModuleEndpoint {
            module_id: "module-child".to_string(),
            net_name: "DATA".to_string(),
            endpoint: NetEndpoint::ModulePort {
                port_id: "port-in".to_string(),
                selection: Default::default(),
            },
        }]),
    )
    .unwrap();
    assert!(project.schematic.modules["module-child"]
        .nets
        .iter()
        .all(|net| net.name != "DATA"));
    assert!(!module_port_is_connected(
        &project.schematic,
        "module-child",
        "port-in"
    ));
    apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::RemoveModulePort {
            module_id: "module-child".to_string(),
            port_id: "port-in".to_string(),
        }]),
    )
    .unwrap();
}

#[test]
fn disconnect_module_endpoint_rejects_absent_endpoint_and_drops_empty_nets() {
    let mut project = empty_project();
    apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::CreateModule {
            module: child_module(),
        }]),
    )
    .unwrap();
    // No such net.
    assert!(matches!(
        apply_changeset(
            &mut project,
            &changeset(vec![ChangeSetOperation::DisconnectModuleEndpoint {
                module_id: "module-child".to_string(),
                net_name: "MISSING".to_string(),
                endpoint: NetEndpoint::ModulePort {
                    port_id: "port-in".to_string(),
                    selection: Default::default(),
                },
            }]),
        ),
        Err(ChangeSetError::EndpointNotFound(_))
    ));

    // Endpoint exists but is not on the named net.
    apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::AddModulePort {
            module_id: "module-child".to_string(),
            port: module_port("port-aux"),
        }]),
    )
    .unwrap();
    apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::ConnectModuleEndpoint {
            module_id: "module-child".to_string(),
            net_name: "DATA".to_string(),
            endpoint: NetEndpoint::ModulePort {
                port_id: "port-in".to_string(),
                selection: Default::default(),
            },
        }]),
    )
    .unwrap();
    assert!(matches!(
        apply_changeset(
            &mut project,
            &changeset(vec![ChangeSetOperation::DisconnectModuleEndpoint {
                module_id: "module-child".to_string(),
                net_name: "DATA".to_string(),
                endpoint: NetEndpoint::ModulePort {
                    port_id: "port-aux".to_string(),
                    selection: Default::default(),
                },
            }]),
        ),
        Err(ChangeSetError::EndpointNotFound(_))
    ));

    // Disconnecting the last endpoint drops the now-empty net.
    apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::DisconnectModuleEndpoint {
            module_id: "module-child".to_string(),
            net_name: "DATA".to_string(),
            endpoint: NetEndpoint::ModulePort {
                port_id: "port-in".to_string(),
                selection: Default::default(),
            },
        }]),
    )
    .unwrap();
    assert!(project.schematic.modules["module-child"]
        .nets
        .iter()
        .all(|net| net.name != "DATA"));
}

#[test]
fn interface_changes_bump_once_and_instances_can_accept_the_new_version() {
    let mut project = empty_project();
    apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::CreateModule {
            module: child_module(),
        }]),
    )
    .unwrap();
    apply_changeset(
        &mut project,
        &changeset(vec![
            ChangeSetOperation::AddModulePort {
                module_id: "module-child".to_string(),
                port: module_port("port-extra"),
            },
            ChangeSetOperation::UpdateModule {
                module_id: "module-child".to_string(),
                name: Some("Renamed".to_string()),
                description: None,
            },
        ]),
    )
    .unwrap();
    assert_eq!(
        project.schematic.modules["module-child"].interface_version,
        2
    );
    apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::InstantiateModule {
            parent_module_id: crate::IMPLICIT_TOP_MODULE_ID.to_string(),
            instance: ModuleInstance {
                id: "inst-child".to_string(),
                refdes: "M1".to_string(),
                module_id: "module-child".to_string(),
                expected_interface_version: 2,
                parameters: Default::default(),
            },
        }]),
    )
    .unwrap();
    apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::AddModulePort {
            module_id: "module-child".to_string(),
            port: module_port("port-third"),
        }]),
    )
    .unwrap();
    assert_eq!(
        project.schematic.modules["module-child"].interface_version,
        3
    );
    assert!(crate::run_hierarchy_validation(&project.schematic)
        .issues
        .iter()
        .any(|issue| issue.code == "HIER_INTERFACE_VERSION_MISMATCH"));
    apply_changeset(
        &mut project,
        &changeset(vec![
            ChangeSetOperation::AcceptModuleInstanceInterfaceVersion {
                parent_module_id: crate::IMPLICIT_TOP_MODULE_ID.to_string(),
                instance_id: "inst-child".to_string(),
                expected_interface_version: 3,
            },
        ]),
    )
    .unwrap();
    assert!(!crate::run_hierarchy_validation(&project.schematic)
        .issues
        .iter()
        .any(|issue| issue.code == "HIER_INTERFACE_VERSION_MISMATCH"));
}

#[test]
fn patch_module_layout_updates_only_present_fields_and_syncs_top_layout() {
    let mut project = empty_project();
    project.schematic.layout.page = Some(SchematicPage {
        name: "A4".to_string(),
        width_mm: 297.0,
        height_mm: 210.0,
    });
    project.schematic.synchronize_top_module_from_legacy_view();

    let components = BTreeMap::from([(
        "cmp-r1".to_string(),
        SymbolPlacement {
            x: 20.0,
            y: 40.0,
            rotation: 90.0,
        },
    )]);
    apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::PatchModuleLayout {
            module_id: crate::IMPLICIT_TOP_MODULE_ID.to_string(),
            components: Some(components.clone()),
            instances: Some(BTreeMap::from([(
                "inst-child".to_string(),
                ModuleInstancePlacement {
                    x: 80.0,
                    y: 60.0,
                    width: 180.0,
                    height: 100.0,
                },
            )])),
            routes: None,
            labels: Some(BTreeMap::from([(
                "hier-label:ROW1:cmp-r1:1".to_string(),
                crate::WirePoint { x: 120.0, y: 80.0 },
            )])),
            label_nets: Some(BTreeSet::from(["GND".to_string()])),
            label_mirrors: None,
            page: Some(None),
            annotations: Some(BTreeMap::from([(
                "annot-1".to_string(),
                crate::SheetAnnotation::Rect {
                    x: 10.0,
                    y: 20.0,
                    width: 200.0,
                    height: 120.0,
                    stroke: crate::StrokeStyle::Dashed,
                    stroke_width: 2.0,
                },
            )])),
            wire_links: None,
            wires: None,
        }]),
    )
    .unwrap();

    let layout = &project.schematic.modules[crate::IMPLICIT_TOP_MODULE_ID].layout;
    assert_eq!(layout.components["cmp-r1"].x, components["cmp-r1"].x);
    assert_eq!(layout.components["cmp-r1"].y, components["cmp-r1"].y);
    assert_eq!(
        layout.components["cmp-r1"].rotation,
        components["cmp-r1"].rotation
    );
    assert_eq!(layout.instances["inst-child"].x, 80.0);
    assert_eq!(layout.labels["hier-label:ROW1:cmp-r1:1"].x, 120.0);
    assert_eq!(layout.labels["hier-label:ROW1:cmp-r1:1"].y, 80.0);
    assert_eq!(
        layout.annotations["annot-1"],
        crate::SheetAnnotation::Rect {
            x: 10.0,
            y: 20.0,
            width: 200.0,
            height: 120.0,
            stroke: crate::StrokeStyle::Dashed,
            stroke_width: 2.0,
        }
    );
    assert!(layout.routes.is_empty());
    assert!(layout.page.is_none());
    assert!(project.schematic.layout.page.is_none());
}

#[test]
fn patch_top_module_layout_never_changes_hierarchical_nets() {
    let mut project = empty_project();
    let top_id = crate::IMPLICIT_TOP_MODULE_ID.to_string();
    let before_nets = vec![crate::HierarchicalNet {
        name: "PORT_ENABLE".to_string(),
        endpoints: vec![
            crate::NetEndpoint::ComponentPin {
                component_id: "cmp-cdc".to_string(),
                pin: "7".to_string(),
            },
            crate::NetEndpoint::InstancePort {
                instance_id: "port-1".to_string(),
                port_id: "enable".to_string(),
                selection: crate::PortSelection::Whole,
            },
        ],
    }];
    project.schematic.modules.get_mut(&top_id).unwrap().nets = before_nets.clone();
    // A stale/empty legacy projection is not an electrical edit.
    project.schematic.nets.clear();

    apply_changeset(
        &mut project,
        &changeset(vec![ChangeSetOperation::PatchModuleLayout {
            module_id: top_id.clone(),
            components: None,
            instances: Some(BTreeMap::from([(
                "port-1".to_string(),
                ModuleInstancePlacement {
                    x: 40.0,
                    y: 60.0,
                    width: 120.0,
                    height: 80.0,
                },
            )])),
            routes: None,
            labels: None,
            label_nets: Some(BTreeSet::from(["PORT_ENABLE".to_string()])),
            label_mirrors: None,
            page: None,
            annotations: None,
            wire_links: None,
            wires: None,
        }]),
    )
    .unwrap();

    let top = &project.schematic.modules[&top_id];
    assert_eq!(
        serde_json::to_value(&top.nets).unwrap(),
        serde_json::to_value(&before_nets).unwrap(),
    );
    assert!(top.layout.label_nets.contains("PORT_ENABLE"));
    assert_eq!(top.layout.instances["port-1"].x, 40.0);
}

#[test]
fn patch_module_layout_missing_module_rolls_back_the_whole_changeset() {
    let mut project = empty_project();
    let before = project.clone();
    let result = apply_changeset(
        &mut project,
        &changeset(vec![
            ChangeSetOperation::UpdateConstraint {
                rule: "would-have-been-applied".to_string(),
            },
            ChangeSetOperation::PatchModuleLayout {
                module_id: "missing".to_string(),
                components: Some(BTreeMap::new()),
                instances: None,
                routes: None,
                labels: None,
                label_nets: None,
                label_mirrors: None,
                page: None,
                annotations: None,
                wire_links: None,
                wires: None,
            },
        ]),
    );

    assert!(matches!(result, Err(ChangeSetError::ModuleNotFound(module)) if module == "missing"));
    assert_eq!(project.constraints.rules, before.constraints.rules);
}

#[test]
fn mixed_flat_and_hierarchy_operations_preserve_and_connect_new_component() {
    let mut project = empty_project();
    let component = crate::Component {
        id: "cmp-new".to_string(),
        refdes: "R1".to_string(),
        value: "1k".to_string(),
        footprint_ref: Some("R_0603".to_string()),
        symbol_ref: Some("Device:R".to_string()),
    };

    apply_changeset(
        &mut project,
        &changeset(vec![
            ChangeSetOperation::AddComponent {
                component: component.clone(),
            },
            ChangeSetOperation::ConnectModuleEndpoint {
                module_id: crate::IMPLICIT_TOP_MODULE_ID.to_string(),
                net_name: "SIGNAL".to_string(),
                endpoint: NetEndpoint::ComponentPin {
                    component_id: component.id.clone(),
                    pin: "1".to_string(),
                },
            },
            ChangeSetOperation::CreateModule {
                module: child_module(),
            },
        ]),
    )
    .unwrap();

    assert_eq!(project.schematic.components[0].id, "cmp-new");
    assert_eq!(project.schematic.nets[0].pins, ["cmp-new:1"]);
    let top = &project.schematic.modules[crate::IMPLICIT_TOP_MODULE_ID];
    assert_eq!(top.components[0].id, "cmp-new");
    assert!(top.nets[0].endpoints.iter().any(|endpoint| matches!(
        endpoint,
        NetEndpoint::ComponentPin { component_id, pin }
            if component_id == "cmp-new" && pin == "1"
    )));
    assert!(project.schematic.modules.contains_key("module-child"));
}

// ── invert_change_set (server-side undo via inverse operations) ──

fn apply_and_invert(before: &Project, cs: &ChangeSet) -> Project {
    let mut after = before.clone();
    apply_changeset(&mut after, cs).unwrap();
    let inverse = invert_change_set(before, cs).unwrap();
    apply_changeset(&mut after, &inverse).unwrap();
    after
}

#[test]
fn invert_flat_component_and_net_operations_returns_to_original() {
    let mut before = empty_project();
    let component = component("r1", "R1");
    apply_changeset(
        &mut before,
        &changeset(vec![ChangeSetOperation::AddComponent {
            component: component.clone(),
        }]),
    )
    .unwrap();
    let snapshot = serde_json::to_value(&before).unwrap();

    let cs = changeset(vec![
        ChangeSetOperation::SetPinNet {
            net_name: "SIG".to_string(),
            pin: "r1:1".to_string(),
        },
        ChangeSetOperation::SetPinNet {
            net_name: "GND".to_string(),
            pin: "r1:2".to_string(),
        },
        ChangeSetOperation::ReplacePart {
            target_component_id: "r1".to_string(),
            replacement: ReplacePartPayload {
                value: Some("22k".to_string()),
                footprint_ref: Some("R_0805".to_string()),
                symbol_ref: None,
                normalized_part: None,
            },
        },
    ]);
    let restored = apply_and_invert(&before, &cs);
    assert_eq!(serde_json::to_value(&restored).unwrap(), snapshot);

    // The inverse must also survive being applied and inverted again (redo).
    let mut undone = before.clone();
    apply_changeset(&mut undone, &cs).unwrap();
    let inverse = invert_change_set(&before, &cs).unwrap();
    apply_changeset(&mut undone, &inverse).unwrap();
    assert_eq!(
        serde_json::to_value(&undone).unwrap(),
        serde_json::to_value(&before).unwrap()
    );
    let redo = invert_change_set(&before, &inverse).unwrap();
    apply_changeset(&mut undone, &redo).unwrap();
    assert_eq!(
        serde_json::to_value(&undone).unwrap(),
        serde_json::to_value(apply_and_invert(&before, &cs)).unwrap()
    );
}

#[test]
fn set_no_connect_marks_the_pin_and_inverts_cleanly() {
    let mut before = empty_project();
    apply_changeset(
        &mut before,
        &changeset(vec![ChangeSetOperation::AddComponent {
            component: component("u1", "U1"),
        }]),
    )
    .unwrap();
    let snapshot = serde_json::to_value(&before).unwrap();
    let cs = changeset(vec![ChangeSetOperation::SetNoConnect {
        module_id: None,
        pin: "u1:3".to_string(),
        no_connect: true,
    }]);

    let mut after = before.clone();
    apply_changeset(&mut after, &cs).unwrap();
    let top = &after.schematic.modules[&after.schematic.top_module_id];
    assert!(top.layout.no_connects.contains("u1:3"));
    assert!(after.schematic.layout.no_connects.contains("u1:3"));

    let restored = apply_and_invert(&before, &cs);
    assert_eq!(serde_json::to_value(&restored).unwrap(), snapshot);
}

#[test]
fn invert_module_operations_returns_to_original() {
    let before = empty_project();
    let snapshot = serde_json::to_value(&before).unwrap();

    let mut after = before.clone();
    let cs = changeset(vec![
        ChangeSetOperation::CreateModule {
            module: child_module(),
        },
        ChangeSetOperation::AddModuleComponent {
            module_id: "module-child".to_string(),
            component: component("r1", "R1"),
        },
        ChangeSetOperation::ConnectModuleComponentPin {
            module_id: "module-child".to_string(),
            net_name: "SIG".to_string(),
            component_id: "r1".to_string(),
            pin: "1".to_string(),
        },
        ChangeSetOperation::SetModuleComponentPinNet {
            module_id: "module-child".to_string(),
            net_name: "SIG2".to_string(),
            component_id: "r1".to_string(),
            pin: "2".to_string(),
        },
        ChangeSetOperation::PatchModuleLayout {
            module_id: "module-child".to_string(),
            components: Some(
                [(
                    "r1".to_string(),
                    crate::SymbolPlacement {
                        x: 42.0,
                        y: 7.0,
                        rotation: 90.0,
                    },
                )]
                .into_iter()
                .collect(),
            ),
            instances: None,
            routes: None,
            labels: None,
            label_nets: Some(BTreeSet::from(["GND".to_string()])),
            label_mirrors: None,
            page: None,
            annotations: Some(BTreeMap::from([(
                "annot-1".to_string(),
                crate::SheetAnnotation::Text {
                    x: 12.0,
                    y: 34.0,
                    text: "populate for 5 V only".to_string(),
                    font_size: 13.0,
                },
            )])),
            wire_links: None,
            wires: None,
        },
    ]);
    apply_changeset(&mut after, &cs).unwrap();
    let inverse = invert_change_set(&before, &cs).unwrap();
    apply_changeset(&mut after, &inverse).unwrap();
    assert_eq!(serde_json::to_value(&after).unwrap(), snapshot);
}

#[test]
fn invert_board_operations_returns_to_original() {
    let mut before = empty_project();
    apply_changeset(
        &mut before,
        &changeset(vec![ChangeSetOperation::PlacePart {
            part: board_part("u1"),
        }]),
    )
    .unwrap();
    let snapshot = serde_json::to_value(&before).unwrap();

    let cs = changeset(vec![
        ChangeSetOperation::MovePart {
            part_id: "u1".to_string(),
            x: Some(150.0),
            y: Some(220.0),
            rotation: Some(90.0),
            flipped: Some(true),
            layer: Some("back".to_string()),
        },
        ChangeSetOperation::AddTrace {
            trace: crate::BoardTrace {
                bulge: 0.0,
                id: "t1".to_string(),
                layer: "front_copper".to_string(),
                width: 2.0,
                net_name: Some("SIG".to_string()),
                x1: 0.0,
                y1: 0.0,
                x2: 10.0,
                y2: 10.0,
            },
        },
        ChangeSetOperation::RemoveTrace {
            trace_id: "t1".to_string(),
        },
        ChangeSetOperation::AddVia {
            via: crate::BoardVia {
                id: "v1".to_string(),
                x: 5.0,
                y: 5.0,
                diameter: 12.0,
                drill: 6.0,
                net_name: Some("SIG".to_string()),
                stack: None,
            },
        },
        ChangeSetOperation::SetNetSetting {
            setting: crate::BoardNetSetting {
                net_name: "SIG".to_string(),
                trace_width: Some(4.0),
                via_diameter: None,
                via_drill: None,
            },
        },
    ]);
    let restored = apply_and_invert(&before, &cs);
    assert_eq!(serde_json::to_value(&restored).unwrap(), snapshot);
}

#[test]
fn invert_removing_a_component_restores_it_and_its_connections() {
    let mut before = empty_project();
    apply_changeset(
        &mut before,
        &changeset(vec![ChangeSetOperation::AddComponent {
            component: component("r1", "R1"),
        }]),
    )
    .unwrap();
    let snapshot = serde_json::to_value(&before).unwrap();

    let cs = changeset(vec![ChangeSetOperation::RemoveComponent {
        component_id: "r1".to_string(),
        occurrence: None,
    }]);
    let restored = apply_and_invert(&before, &cs);
    assert_eq!(serde_json::to_value(&restored).unwrap(), snapshot);
}

#[test]
fn schematic_wires_are_stable_objects_with_an_exact_inverse() {
    let before = empty_project();
    let wire = crate::SchematicWire {
        id: "wire-user-1".to_string(),
        points: vec![
            crate::WirePoint { x: 40.0, y: 60.0 },
            crate::WirePoint { x: 140.0, y: 60.0 },
            crate::WirePoint { x: 140.0, y: 120.0 },
        ],
    };
    let add = changeset(vec![ChangeSetOperation::AddSchematicWire {
        module_id: crate::IMPLICIT_TOP_MODULE_ID.to_string(),
        wire: wire.clone(),
    }]);

    let mut project = before.clone();
    apply_changeset(&mut project, &add).unwrap();
    assert_eq!(
        project.schematic.layout.wires,
        vec![wire.clone()],
        "the operation stores the exact polyline, not a routed substitute"
    );
    let inverse = invert_change_set(&before, &add).unwrap();
    apply_changeset(&mut project, &inverse).unwrap();
    assert!(project.schematic.layout.wires.is_empty());

    apply_changeset(&mut project, &add).unwrap();
    let updated_points = vec![
        crate::WirePoint { x: 40.0, y: 60.0 },
        crate::WirePoint { x: 80.0, y: 60.0 },
        crate::WirePoint { x: 80.0, y: 180.0 },
        crate::WirePoint { x: 140.0, y: 180.0 },
    ];
    let update = changeset(vec![ChangeSetOperation::UpdateSchematicWire {
        module_id: crate::IMPLICIT_TOP_MODULE_ID.to_string(),
        wire_id: wire.id.clone(),
        points: updated_points.clone(),
    }]);
    let before_update = project.clone();
    apply_changeset(&mut project, &update).unwrap();
    assert_eq!(project.schematic.layout.wires[0].points, updated_points);
    let inverse = invert_change_set(&before_update, &update).unwrap();
    apply_changeset(&mut project, &inverse).unwrap();
    assert_eq!(project.schematic.layout.wires, vec![wire.clone()]);

    let remove = changeset(vec![ChangeSetOperation::RemoveSchematicWire {
        module_id: crate::IMPLICIT_TOP_MODULE_ID.to_string(),
        wire_id: wire.id.clone(),
    }]);
    let restored = apply_and_invert(&project, &remove);
    assert_eq!(
        serde_json::to_value(&restored).unwrap(),
        serde_json::to_value(&project).unwrap()
    );
}

#[test]
fn schematic_wire_rejects_an_empty_or_duplicate_identity() {
    let mut project = empty_project();
    let invalid = changeset(vec![ChangeSetOperation::AddSchematicWire {
        module_id: crate::IMPLICIT_TOP_MODULE_ID.to_string(),
        wire: crate::SchematicWire {
            id: String::new(),
            points: vec![crate::WirePoint { x: 0.0, y: 0.0 }],
        },
    }]);
    assert!(matches!(
        apply_changeset(&mut project, &invalid),
        Err(ChangeSetError::InvalidSchematicWire { .. })
    ));

    let first = changeset(vec![ChangeSetOperation::AddSchematicWire {
        module_id: crate::IMPLICIT_TOP_MODULE_ID.to_string(),
        wire: crate::SchematicWire {
            id: "wire-1".to_string(),
            points: vec![
                crate::WirePoint { x: 0.0, y: 0.0 },
                crate::WirePoint { x: 20.0, y: 0.0 },
            ],
        },
    }]);
    apply_changeset(&mut project, &first).unwrap();
    assert!(matches!(
        apply_changeset(&mut project, &first),
        Err(ChangeSetError::SchematicWireAlreadyExists { .. })
    ));
}

#[test]
fn invert_rejects_extract_module_as_a_boundary() {
    let before = empty_project();
    let cs = changeset(vec![ChangeSetOperation::ExtractModule {
        request: crate::ModuleExtractionRequest {
            expected_fingerprint: None,
            port_types: Default::default(),
            parent_module_id: crate::IMPLICIT_TOP_MODULE_ID.to_string(),
            component_ids: vec![],
            module_id: "module-child".to_string(),
            module_name: "Child".to_string(),
            instance_id: "child-instance".to_string(),
            instance_refdes: "U100".to_string(),
        },
    }]);
    assert!(matches!(
        invert_change_set(&before, &cs),
        Err(ChangeSetError::NotInvertible(_))
    ));
}

#[test]
fn invert_update_constraint_removes_only_the_added_rule() {
    let mut before = empty_project();
    let cs = changeset(vec![ChangeSetOperation::UpdateConstraint {
        rule: "keepout-1".to_string(),
    }]);
    apply_changeset(&mut before, &cs).unwrap();
    apply_changeset(&mut before, &cs).unwrap();
    assert_eq!(before.constraints.rules, ["keepout-1", "keepout-1"]);

    // Undoing the second UpdateConstraint must drop exactly that one rule.
    let inverse = invert_change_set(&before, &cs).unwrap();
    apply_changeset(&mut before, &inverse).unwrap();
    assert_eq!(before.constraints.rules, ["keepout-1"]);
}

#[test]
fn explicit_mask_windows_round_trip_without_changing_copper_and_reject_invalid_batches() {
    let window = |id: &str, side: &str| crate::model::BoardMaskGraphic {
        id: id.into(),
        side: side.into(),
        owner_part_id: None,
        points: vec![[10., 10.], [20., 10.], [20., 20.], [10., 20.]],
        filled: true,
        width: 0.,
    };
    let mut before = empty_project();
    before.board.mask_graphics = vec![window("old", "back")];
    let cs = changeset(vec![ChangeSetOperation::SetBoardMaskGraphics {
        graphics: vec![window("power-front", "front"), window("power-back", "back")],
    }]);
    let inverse = invert_change_set(&before, &cs).unwrap();
    let mut after = before.clone();
    apply_changeset(&mut after, &cs).unwrap();
    assert_eq!(after.board.mask_graphics.len(), 2);
    assert_eq!(
        serde_json::to_value(&before.board.traces).unwrap(),
        serde_json::to_value(&after.board.traces).unwrap()
    );
    apply_changeset(&mut after, &inverse).unwrap();
    assert_eq!(after.board.mask_graphics, before.board.mask_graphics);
    for bad in [
        vec![window("duplicate", "front"), window("duplicate", "back")],
        vec![window("bad-side", "inner")],
        {
            let mut g = window("nan", "front");
            g.points[0][0] = f64::NAN;
            vec![g]
        },
    ] {
        let bad_cs = changeset(vec![ChangeSetOperation::SetBoardMaskGraphics {
            graphics: bad,
        }]);
        assert!(matches!(
            apply_changeset(&mut after, &bad_cs),
            Err(ChangeSetError::InvalidMaskGraphic { .. })
        ));
        assert_eq!(after.board.mask_graphics, before.board.mask_graphics);
    }
}
#[test]
fn native_outline_replaces_legacy_atomically_and_inverse_restores_it() {
    let mut before = empty_project();
    let mut legacy = trace("edge", "", 1., 0., 0., 100., 0.);
    legacy.layer = "board_outline".into();
    legacy.net_name = None;
    before.board.traces = vec![legacy, trace("copper", "A", 2., 40., 40., 60., 40.)];
    let cs = changeset(vec![ChangeSetOperation::SetBoardOutline {
        outline: Some(crate::BoardOutline::Circle {
            center: [50., 50.],
            radius: 50.,
        }),
    }]);
    let mut after = before.clone();
    apply_changeset(&mut after, &cs).unwrap();
    assert_eq!(after.board.traces.len(), 1);
    assert_eq!(after.board.traces[0].id, "copper");
    let inverse = invert_change_set(&before, &cs).unwrap();
    apply_changeset(&mut after, &inverse).unwrap();
    // Core inverses restore objects; the API undo snapshot also restores array order.
    after.board.traces.sort_by(|a, b| a.id.cmp(&b.id));
    before.board.traces.sort_by(|a, b| a.id.cmp(&b.id));
    assert_eq!(
        serde_json::to_value(&after).unwrap(),
        serde_json::to_value(&before).unwrap()
    );
    let invalid = changeset(vec![ChangeSetOperation::SetBoardOutline {
        outline: Some(crate::BoardOutline::Circle {
            center: [50., 50.],
            radius: -1.,
        }),
    }]);
    assert!(apply_changeset(&mut after, &invalid).is_err());
    assert_eq!(
        serde_json::to_value(&after).unwrap(),
        serde_json::to_value(&before).unwrap()
    );
}

#[test]
fn a_project_footprint_is_pinned_replaced_and_restored_by_its_inverse() {
    let mut project = Project::new("footprint-op");
    let record = |pads: usize| {
        serde_json::json!({
            "ref": "Edge:Card", "name": "Card", "units": "canvas", "width": 10, "height": 10,
            "body": {"x": 0, "y": 0, "width": 10, "height": 10},
            "pads": (0..pads).map(|i| serde_json::json!({"pin": format!("P{i}"), "x": i, "y": 0, "width": 1, "height": 2, "opposite_side": i % 2 == 1})).collect::<Vec<_>>(),
        })
    };
    let set = |footprint| changeset(vec![ChangeSetOperation::SetProjectLibraryFootprint { id: "Edge:Card".into(), footprint }]);
    apply_changeset(&mut project, &set(Some(record(2)))).unwrap();
    assert_eq!(project.library.footprints["Edge:Card"]["pads"][1]["opposite_side"], true);

    // Replacing it can be undone to the earlier definition, and the first
    // insertion undoes to absence.
    let before = project.clone();
    let replace = set(Some(record(4)));
    let undo = invert_change_set(&before, &replace).unwrap();
    apply_changeset(&mut project, &replace).unwrap();
    assert_eq!(project.library.footprints["Edge:Card"]["pads"].as_array().unwrap().len(), 4);
    apply_changeset(&mut project, &undo).unwrap();
    assert_eq!(project.library.footprints["Edge:Card"], before.library.footprints["Edge:Card"]);
    let first = invert_change_set(&Project::new("empty"), &set(Some(record(2)))).unwrap();
    assert!(matches!(&first.operations[0], ChangeSetOperation::SetProjectLibraryFootprint { footprint: None, .. }));

    // Malformed records and in-use removal are refused without changes.
    let mut wrong_ref = record(1);
    wrong_ref["ref"] = serde_json::json!("Other:Ref");
    for bad in [Some(wrong_ref), Some(serde_json::json!({"ref": "Edge:Card", "pads": []})), Some(serde_json::json!("text"))] {
        let error = apply_changeset(&mut project, &set(bad)).unwrap_err();
        assert!(matches!(error, ChangeSetError::InvalidLibraryFootprint { .. }), "{error}");
    }
    let path = changeset(vec![ChangeSetOperation::SetProjectLibraryFootprint { id: "../x".into(), footprint: Some(record(1)) }]);
    assert!(apply_changeset(&mut project, &path).is_err());
    project.board.parts.push(serde_json::from_value(serde_json::json!({
        "id": "p1", "component_id": "j1", "refdes": "J1", "footprint_ref": "Edge:Card", "x": 0.0, "y": 0.0, "layer": "front"
    })).unwrap());
    let error = apply_changeset(&mut project, &set(None)).unwrap_err();
    assert!(error.to_string().contains("still uses this footprint"), "{error}");
    project.board.parts.clear();
    apply_changeset(&mut project, &set(None)).unwrap();
    assert!(!project.library.footprints.contains_key("Edge:Card"));
}

#[test]
fn trace_guard_uses_circular_sweep_on_either_side_of_the_edit() {
    let mut arc=trace("arc","A",1.,0.,0.,20.,0.);
    arc.bulge=1.;
    for swap in [true,false] {
        for (y,blocked) in [(0.,false),(-10.,true)] {
            let line=trace("line","B",1.,10.,y-1.,10.,y+1.);
            let mut p=empty_project();
            let (saved,added)=if swap{(arc.clone(),line)}else{(line,arc.clone())};
            p.board.traces.push(saved);
            let edit=changeset(vec![ChangeSetOperation::AddTrace{trace:added}]);
            assert_eq!(apply_changeset(&mut p,&edit).is_err(),blocked);
        }
    }
}
