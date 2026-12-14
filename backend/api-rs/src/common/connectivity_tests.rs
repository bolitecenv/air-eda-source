use super::connectivity::board_connectivity;
use crate::common::drc::board_manufacturing_drc;
use crate::{ComponentFootprint, FootprintBody, FootprintModel, FootprintPad};
use core_rs::{
    BoardPart, BoardTrace, BoardVia, BoardZone, Component, ComponentInstancePath, HierarchicalNet,
    ModuleInstance, Net, NetEndpoint, Project, SchematicModule, ValidationIssue,
};
use std::collections::{BTreeMap, HashMap};

/// A two-pad footprint 40 units wide, pads at x = 5 and x = 35.
fn library() -> HashMap<String, ComponentFootprint> {
    let pad = |pin: &str, x: f64| FootprintPad {
        pin: pin.to_string(),
        x,
        y: 8.0,
        width: 8.0,
        height: 8.0,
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
    };
    HashMap::from([(
        "part-r".to_string(),
        ComponentFootprint {
            id: "part-r".to_string(),
            supplier: "test".to_string(),
            supplier_part_number: "R".to_string(),
            manufacturer: None,
            mpn: None,
            symbol_ref: Some("Device:R".to_string()),
            footprint_ref: Some("R_0603".to_string()),
            model_3d_ref: None,
            origin: None,
            model_3d: None,
            source_footprint: None,
            footprint_model: Some(FootprintModel {
                width: 40.0,
                height: 20.0,
                body: FootprintBody {
                    x: 10.0,
                    y: 4.0,
                    width: 20.0,
                    height: 12.0,
                    round: None,
                },
                pads: vec![pad("1", 1.0), pad("2", 31.0)],
                silk: vec![],
            }),
            pins: vec![],
            added_at: String::new(),
        },
    )])
}

fn plated_library() -> HashMap<String, ComponentFootprint> {
    let mut library = library();
    for pad in &mut library
        .get_mut("part-r")
        .unwrap()
        .footprint_model
        .as_mut()
        .unwrap()
        .pads
    {
        pad.plated_through = Some(true);
    }
    library
}

fn part(id: &str, component_id: &str, refdes: &str, x: f64, y: f64) -> BoardPart {
    BoardPart {
        lock: None,
        id: id.to_string(),
        component_id: component_id.to_string(),
        component_path: None,
        source_key: None,
        refdes: refdes.to_string(),
        footprint_ref: "R_0603".to_string(),
        x,
        y,
        rotation: 0.0,
        layer: "front".to_string(),
        flipped: false,
    }
}

fn trace(id: &str, net: &str, x1: f64, y1: f64, x2: f64, y2: f64) -> BoardTrace {
    BoardTrace {
        bulge: 0.0,
        id: id.to_string(),
        layer: "front_copper".to_string(),
        width: 2.0,
        net_name: Some(net.to_string()),
        x1,
        y1,
        x2,
        y2,
    }
}

fn trace_on(id: &str, layer: &str, net: &str, x1: f64, y1: f64, x2: f64, y2: f64) -> BoardTrace {
    let mut trace = trace(id, net, x1, y1, x2, y2);
    trace.layer = layer.to_string();
    trace
}

fn zone(id: &str, layer: &str, outline: Vec<[f64; 2]>) -> BoardZone {
    BoardZone {
        id: id.into(),
        layer: layer.into(),
        net_name: "N1".into(),
        outline,
        clearance: 2.0,
        edge_clearance: 0.0,
        thermal_relief: false,
        spoke_width: 0.0,
    }
}

/// Two resistors side by side, R1 pin 2 and R2 pin 1 on net N1.
fn two_part_project() -> Project {
    let mut project = Project {
        id: "t".into(),
        name: "t".into(),
        ..Project::default()
    };
    for (id, refdes) in [("c1", "R1"), ("c2", "R2")] {
        project.schematic.components.push(Component {
            id: id.to_string(),
            refdes: refdes.to_string(),
            value: "10k".to_string(),
            footprint_ref: Some("R_0603".to_string()),
            symbol_ref: Some("Device:R".to_string()),
        });
    }
    project.schematic.nets.push(Net {
        name: "N1".into(),
        pins: vec!["c1:2".into(), "c2:1".into()],
    });
    project.board.parts.push(part("bp1", "c1", "R1", 0.0, 0.0));
    project
        .board
        .parts
        .push(part("bp2", "c2", "R2", 100.0, 0.0));
    project
}

fn codes(issues: &[ValidationIssue]) -> Vec<&str> {
    issues.iter().map(|issue| issue.code.as_str()).collect()
}

#[test]
fn an_unrouted_net_is_reported_as_one_open_connection() {
    let project = two_part_project();
    let result = board_connectivity(&project, &library());

    let net = result
        .nets
        .iter()
        .find(|net| net.net_name == "N1")
        .expect("net is on the board");
    assert_eq!(net.required_segments, 1);
    assert_eq!(net.connected_segments, 0);
    assert_eq!(result.open_connections.len(), 1);
}

#[test]
fn a_track_between_the_pads_completes_the_net() {
    let mut project = two_part_project();
    // R1 pin 2 sits at x = 35, R2 pin 1 at x = 105 (part origin 100 + 5).
    project
        .board
        .traces
        .push(trace("t1", "N1", 35.0, 12.0, 105.0, 12.0));

    let result = board_connectivity(&project, &library());
    let net = &result.nets[0];

    assert_eq!(net.connected_segments, 1);
    assert!((net.completion - 1.0).abs() < 1e-9);
    assert!(result.open_connections.is_empty());
}

#[test]
fn track_body_contacts_pads_without_an_endpoint_inside_either_land() {
    let mut project = two_part_project();
    // Lands span y=8..16. Neither endpoint is in a land; the 2-wide track
    // touches both along its lower edge. A real gap must remain disconnected.
    project
        .board
        .traces
        .push(trace("overpass", "N1", 20.0, 17.0, 120.0, 17.0));
    assert_eq!(
        board_connectivity(&project, &library()).nets[0].connected_segments,
        1
    );
    let island = super::connectivity::copper_island(
        &project,
        &library(),
        super::connectivity::IslandSeed::Trace("overpass"),
    )
    .unwrap();
    assert_eq!(island.pads_reached, vec!["R1.2", "R2.1"]);
    project.board.traces[0].y1 += 0.01;
    project.board.traces[0].y2 += 0.01;
    assert_eq!(
        board_connectivity(&project, &library()).nets[0].connected_segments,
        0
    );
    project.board.traces[0].y1 = 12.0;
    project.board.traces[0].y2 = 12.0;
    project.board.traces[0].layer = "back_copper".into();
    assert_eq!(
        board_connectivity(&project, &library()).nets[0].connected_segments,
        0
    );
    assert_eq!(
        board_connectivity(&project, &plated_library()).nets[0].connected_segments,
        1
    );
    project.board.traces[0].net_name = Some("foreign".into());
    assert_eq!(
        board_connectivity(&project, &plated_library()).nets[0].connected_segments,
        0
    );
}

#[test]
fn endpoint_snap_margin_does_not_bridge_a_physical_pad_gap() {
    let mut project = two_part_project();
    let mut t = trace("thin", "N1", 39.5, 12.0, 105.0, 12.0);
    t.width = 0.2; // 0.4 units of air at the first pad, within the old 0.6 margin.
    project.board.traces.push(t);
    assert_eq!(
        board_connectivity(&project, &library()).nets[0].connected_segments,
        0
    );
}

#[test]
fn overlapping_thermal_hole_preserves_the_smd_pads_layer_transition() {
    let mut project = two_part_project();
    let mut lib = library();
    let pads = &mut lib
        .get_mut("part-r")
        .unwrap()
        .footprint_model
        .as_mut()
        .unwrap()
        .pads;
    pads[0].plated_through = Some(true);
    let mut hole = pads[1].clone();
    hole.plated_through = Some(true);
    hole.x += 2.0;
    hole.y += 2.0;
    hole.width = 4.0;
    hole.height = 4.0;
    hole.hole_diameter = Some(2.0);
    pads.push(hole);
    project
        .board
        .traces
        .push(trace_on("back", "back_copper", "N1", 35., 12., 105., 12.));
    let net = &board_connectivity(&project, &lib).nets[0];
    assert_eq!((net.connected_segments, net.required_segments), (2, 2));
    let island = super::connectivity::copper_island(
        &project,
        &lib,
        super::connectivity::IslandSeed::Trace("back"),
    )
    .unwrap();
    assert_eq!(island.pads_reached, vec!["R1.2", "R2.1"]);
    lib.get_mut("part-r")
        .unwrap()
        .footprint_model
        .as_mut()
        .unwrap()
        .pads
        .pop();
    assert_eq!(
        board_connectivity(&project, &lib).nets[0].connected_segments,
        0
    );
}

#[test]
fn separate_same_number_lands_require_physical_copper_even_with_a_zone() {
    let mut project = two_part_project();
    let mut lib = library();
    let pads = &mut lib
        .get_mut("part-r")
        .unwrap()
        .footprint_model
        .as_mut()
        .unwrap()
        .pads;
    let mut extra = pads[1].clone();
    extra.y += 40.0;
    pads.push(extra);
    project.board.zones.push(zone(
        "plane",
        "front_copper",
        vec![[0., 0.], [120., 0.], [120., 30.], [0., 30.]],
    ));
    let result = board_connectivity(&project, &lib);
    assert_eq!(
        (
            result.nets[0].connected_segments,
            result.nets[0].required_segments
        ),
        (1, 2)
    );
    assert_eq!(result.open_connections.len(), 1);
}

#[test]
fn a_track_that_stops_short_leaves_the_net_open() {
    let mut project = two_part_project();
    project
        .board
        .traces
        .push(trace("t1", "N1", 35.0, 12.0, 70.0, 12.0));

    let result = board_connectivity(&project, &plated_library());

    assert_eq!(result.nets[0].connected_segments, 0);
    assert_eq!(result.open_connections.len(), 1);
}

#[test]
fn same_layer_t_junction_connects_a_branch_to_its_host_trace() {
    let mut project = two_part_project();
    project.schematic.components.push(Component {
        id: "c3".into(),
        refdes: "R3".into(),
        value: "10k".into(),
        footprint_ref: Some("R_0603".into()),
        symbol_ref: Some("Device:R".into()),
    });
    project.schematic.nets[0].pins.push("c3:1".into());
    project
        .board
        .parts
        .push(part("bp3", "c3", "R3", 65.0, 30.0));
    project
        .board
        .traces
        .push(trace("host", "N1", 35.0, 12.0, 105.0, 12.0));
    // The branch end is on the host trace's interior, not its endpoint.
    project
        .board
        .traces
        .push(trace("branch", "N1", 70.0, 12.0, 70.0, 38.0));

    let result = board_connectivity(&project, &library());
    assert_eq!(result.nets[0].connected_segments, 2);
    assert!(result.open_connections.is_empty());
}

#[test]
fn same_layer_crossing_traces_are_connected() {
    let mut project = two_part_project();
    project.schematic.components.push(Component {
        id: "c3".into(),
        refdes: "R3".into(),
        value: "10k".into(),
        footprint_ref: Some("R_0603".into()),
        symbol_ref: Some("Device:R".into()),
    });
    project.schematic.nets[0].pins.push("c3:1".into());
    project
        .board
        .parts
        .push(part("bp3", "c3", "R3", 65.0, 30.0));
    project
        .board
        .traces
        .push(trace("horizontal", "N1", 35.0, 12.0, 105.0, 12.0));
    project
        .board
        .traces
        .push(trace("vertical", "N1", 70.0, 38.0, 70.0, 0.0));

    let result = board_connectivity(&project, &library());
    assert_eq!(result.nets[0].connected_segments, 2);
    assert!(result.open_connections.is_empty());
}

#[test]
fn traces_on_different_layers_need_a_via_to_connect() {
    let mut project = two_part_project();
    project.board.traces.push(trace_on(
        "front",
        "front_copper",
        "N1",
        35.0,
        12.0,
        70.0,
        12.0,
    ));
    project.board.traces.push(trace_on(
        "back",
        "back_copper",
        "N1",
        70.0,
        12.0,
        105.0,
        12.0,
    ));

    assert_eq!(
        board_connectivity(&project, &library()).nets[0].connected_segments,
        0
    );

    project.board.vias.push(BoardVia {
        id: "v1".into(),
        x: 70.0,
        y: 12.0,
        diameter: 6.0,
        drill: 3.0,
        net_name: Some("N1".into()),
        stack: None,
    });
    let result = board_connectivity(&project, &plated_library());
    assert_eq!(result.nets[0].connected_segments, 1);
    assert!(result.open_connections.is_empty());
}

#[test]
fn a_back_trace_does_not_attach_to_a_front_smd_pad() {
    let mut project = two_part_project();
    project.board.traces.push(trace_on(
        "back",
        "back_copper",
        "N1",
        35.0,
        12.0,
        105.0,
        12.0,
    ));

    assert_eq!(
        board_connectivity(&project, &library()).nets[0].connected_segments,
        0
    );
}

#[test]
fn via_in_pad_connects_an_inner_trace_without_dummy_outer_tracks() {
    let mut project = two_part_project();
    project.board.layer_count = 4;
    project.board.traces.push(trace_on(
        "inner",
        "in2_copper",
        "N1",
        35.0,
        12.0,
        105.0,
        12.0,
    ));
    for (id, x) in [("v1", 35.0), ("v2", 105.0)] {
        project.board.vias.push(BoardVia {
            id: id.into(),
            x,
            y: 12.0,
            diameter: 6.0,
            drill: 3.0,
            net_name: Some("N1".into()),
            stack: None,
        });
    }
    assert_eq!(
        board_connectivity(&project, &library()).nets[0].connected_segments,
        1
    );
    project.board.vias[1].net_name = Some("foreign".into());
    assert_eq!(
        board_connectivity(&project, &library()).nets[0].connected_segments,
        0
    );
    project.board.vias[1].net_name = Some("N1".into());
    project.board.vias[1].y = 12.1; // Copper still overlaps off the centreline.
    assert_eq!(
        board_connectivity(&project, &library()).nets[0].connected_segments,
        1
    );
    project.board.vias[1].y = 17.0; // No longer contacts the trace or fits in the land.
    assert_eq!(
        board_connectivity(&project, &library()).nets[0].connected_segments,
        0
    );
}

#[test]
fn trace_width_connects_offset_copper_but_never_a_snapped_air_gap() {
    let mut project = two_part_project();
    project.board.traces = vec![
        trace("a", "N1", 35., 12., 70., 12.),
        trace("b", "N1", 71.5, 12., 105., 12.),
    ];
    assert_eq!(
        board_connectivity(&project, &library()).nets[0].connected_segments,
        1
    );
    project.board.traces[1].x1 = 72.01;
    assert_eq!(
        board_connectivity(&project, &library()).nets[0].connected_segments,
        0
    );
    // These endpoints used to share one 0.2 mm snap bucket despite a gap.
    project.board.traces[0].width = 0.2;
    project.board.traces[1].width = 0.2;
    project.board.traces[1].x1 = 70.9;
    assert_eq!(
        board_connectivity(&project, &library()).nets[0].connected_segments,
        0
    );
    project.board.traces[1].x1 = 70.0;
    project.board.traces[1].layer = "back_copper".into();
    assert_eq!(
        board_connectivity(&project, &library()).nets[0].connected_segments,
        0
    );
}

#[test]
fn via_annulus_contacts_offset_track_and_rejects_a_real_gap() {
    let mut project = two_part_project();
    project
        .board
        .traces
        .push(trace_on("back", "back_copper", "N1", 25., 16., 115., 16.));
    for (id, x) in [("v1", 35.), ("v2", 105.)] {
        project.board.vias.push(BoardVia {
            id: id.into(),
            x,
            y: 12.,
            diameter: 6.,
            drill: 3.,
            net_name: Some("N1".into()),
            stack: None,
        });
    }
    assert_eq!(
        board_connectivity(&project, &library()).nets[0].connected_segments,
        1
    );
    let island = super::connectivity::copper_island(
        &project,
        &library(),
        super::connectivity::IslandSeed::Via("v1"),
    )
    .unwrap();
    assert_eq!(island.pads_reached, vec!["R1.2", "R2.1"]);
    project.board.traces[0].y1 += 0.01;
    project.board.traces[0].y2 += 0.01;
    assert_eq!(
        board_connectivity(&project, &library()).nets[0].connected_segments,
        0
    );
}

#[test]
fn a_via_in_a_circle_bounding_box_corner_does_not_connect() {
    let mut project = two_part_project();
    let mut lib = library();
    for pad in &mut lib
        .get_mut("part-r")
        .unwrap()
        .footprint_model
        .as_mut()
        .unwrap()
        .pads
    {
        pad.shape = Some("circle".into());
    }
    project.board.traces.push(trace_on(
        "back",
        "back_copper",
        "N1",
        38.8,
        15.8,
        108.8,
        15.8,
    ));
    for (id, x) in [("v1", 38.8), ("v2", 108.8)] {
        project.board.vias.push(BoardVia {
            id: id.into(),
            x,
            y: 15.8,
            diameter: 1.0,
            drill: 0.5,
            net_name: Some("N1".into()),
            stack: None,
        });
    }
    assert_eq!(
        board_connectivity(&project, &lib).nets[0].connected_segments,
        0
    );
}

#[test]
fn a_back_trace_attaches_to_plated_pads() {
    let mut project = two_part_project();
    project.board.traces.push(trace_on(
        "back",
        "back_copper",
        "N1",
        35.0,
        12.0,
        105.0,
        12.0,
    ));

    assert_eq!(
        board_connectivity(&project, &plated_library()).nets[0].connected_segments,
        1
    );
}

#[test]
fn a_pour_on_the_net_connects_every_pad_on_it() {
    let mut project = two_part_project();
    project.board.zones.push(zone(
        "z1",
        "front_copper",
        vec![[0.0, 0.0], [200.0, 0.0], [200.0, 100.0], [0.0, 100.0]],
    ));

    let result = board_connectivity(&project, &library());

    assert!((result.nets[0].completion - 1.0).abs() < 1e-9);
    assert!(result.open_connections.is_empty());
}

#[test]
fn a_pad_outside_a_zone_is_not_connected_by_that_zone() {
    let mut project = two_part_project();
    project.board.zones.push(zone(
        "z1",
        "front_copper",
        vec![[0.0, 0.0], [50.0, 0.0], [50.0, 30.0], [0.0, 30.0]],
    ));

    assert_eq!(
        board_connectivity(&project, &library()).nets[0].connected_segments,
        0
    );
}

#[test]
fn separated_same_net_zones_do_not_connect_each_other() {
    let mut project = two_part_project();
    project.board.zones.push(zone(
        "left",
        "front_copper",
        vec![[0.0, 0.0], [50.0, 0.0], [50.0, 30.0], [0.0, 30.0]],
    ));
    project.board.zones.push(zone(
        "right",
        "front_copper",
        vec![[90.0, 0.0], [120.0, 0.0], [120.0, 30.0], [90.0, 30.0]],
    ));

    assert_eq!(
        board_connectivity(&project, &library()).nets[0].connected_segments,
        0
    );
}

#[test]
fn pads_inside_one_zone_are_connected() {
    let mut project = two_part_project();
    project.board.zones.push(zone(
        "z1",
        "front_copper",
        vec![[0.0, 0.0], [120.0, 0.0], [120.0, 30.0], [0.0, 30.0]],
    ));

    assert_eq!(
        board_connectivity(&project, &plated_library()).nets[0].connected_segments,
        1
    );
}

#[test]
fn foreign_track_clearance_splits_an_authored_zone_into_real_islands() {
    let mut project = two_part_project();
    project.board.zones.push(zone(
        "split",
        "front_copper",
        vec![[0.0, 0.0], [120.0, 0.0], [120.0, 30.0], [0.0, 30.0]],
    ));
    project
        .board
        .traces
        .push(trace("barrier", "OTHER", 70.0, -10.0, 70.0, 40.0));
    project
        .board
        .traces
        .push(trace("left", "N1", 35.0, 12.0, 45.0, 12.0));
    project
        .board
        .traces
        .push(trace("right", "N1", 95.0, 12.0, 105.0, 12.0));
    assert_eq!(
        board_connectivity(&project, &library()).nets[0].connected_segments,
        0
    );
    let island = super::connectivity::copper_island(
        &project,
        &library(),
        super::connectivity::IslandSeed::Trace("left"),
    )
    .unwrap();
    assert!(island.pads_reached.contains(&"R1.2".to_string()));
    assert!(!island.pads_reached.contains(&"R2.1".to_string()));
    assert_eq!(island.zone_ids, vec!["split"]);
}

#[test]
fn a_pad_body_can_contact_positive_pour_when_its_center_is_outside() {
    let mut project = two_part_project();
    // The left pad spans x=31..39. Its centre is outside the zone, but
    // x=38..39 of the land overlaps the positive copper after the 2-unit inset.
    project.board.zones.push(zone(
        "edge-contact",
        "front_copper",
        vec![[36.0, 0.0], [120.0, 0.0], [120.0, 30.0], [36.0, 30.0]],
    ));
    assert_eq!(
        board_connectivity(&project, &library()).nets[0].connected_segments,
        1
    );
}

#[test]
fn a_round_pad_bounding_box_corner_is_not_copper_contact() {
    let mut project = two_part_project();
    project.board.parts[1].y = 20.0;
    project.board.zones.push(zone(
        "corner",
        "front_copper",
        vec![[36.0, 13.0], [120.0, 13.0], [120.0, 50.0], [36.0, 50.0]],
    ));
    // Positive copper begins at (38,15), inside the square bounding box but
    // outside the circle of radius 4 centred at (35,12).
    assert_eq!(
        board_connectivity(&project, &library()).nets[0].connected_segments,
        1
    );
    let mut round_library = library();
    round_library
        .get_mut("part-r")
        .unwrap()
        .footprint_model
        .as_mut()
        .unwrap()
        .pads[1]
        .shape = Some("circle".into());
    assert_eq!(
        board_connectivity(&project, &round_library).nets[0].connected_segments,
        0
    );
}

fn thermal_blockers(project: &mut Project, omit_top: bool) {
    for (id, x1, y1, x2, y2) in [
        ("right", 40.0, 0.0, 40.0, 24.0),
        ("left", 30.0, 0.0, 30.0, 24.0),
        ("bottom", 20.0, 17.0, 50.0, 17.0),
        ("top", 20.0, 7.0, 50.0, 7.0),
    ] {
        if omit_top && id == "top" {
            continue;
        }
        project
            .board
            .traces
            .push(trace(id, "FOREIGN", x1, y1, x2, y2));
    }
}

fn thermal_zone(project: &mut Project, thermal_relief: bool) {
    let mut zone = zone(
        "thermal",
        "front_copper",
        // Keep the blocking tracks away from the zone boundary so the test
        // isolates thermal spokes rather than accidentally cutting the plane.
        vec![[-20.0, -20.0], [160.0, -20.0], [160.0, 60.0], [-20.0, 60.0]],
    );
    zone.thermal_relief = thermal_relief;
    project.board.zones.push(zone);
}

#[test]
fn a_thermal_pad_with_all_spokes_blocked_is_not_connected_to_its_zone() {
    let mut project = two_part_project();
    thermal_zone(&mut project, true);
    thermal_blockers(&mut project, false);

    assert_eq!(
        board_connectivity(&project, &library()).nets[0].connected_segments,
        0
    );
}

#[test]
fn foreign_vias_block_thermal_spokes() {
    let mut project = two_part_project();
    thermal_zone(&mut project, true);
    for (id, x, y) in [
        ("right-via", 40.0, 12.0),
        ("left-via", 30.0, 12.0),
        ("bottom-via", 35.0, 17.0),
        ("top-via", 35.0, 7.0),
    ] {
        project.board.vias.push(BoardVia {
            id: id.into(),
            x,
            y,
            diameter: 2.0,
            drill: 1.0,
            net_name: Some("FOREIGN".into()),
            stack: None,
        });
    }

    assert_eq!(
        board_connectivity(&project, &library()).nets[0].connected_segments,
        0
    );
}

#[test]
fn round_oval_pad_uses_the_renderer_thermal_span() {
    let mut project = two_part_project();
    thermal_zone(&mut project, true);
    let mut round_library = library();
    let pad = &mut round_library
        .get_mut("part-r")
        .unwrap()
        .footprint_model
        .as_mut()
        .unwrap()
        .pads[1];
    pad.height = 14.0;
    pad.round = Some(true);
    // The renderer's round span is 14, so its right spoke begins at x=41.5.
    // This via blocks that spoke; the old width-only candidate began at x=38.5.
    project.board.vias.push(BoardVia {
        id: "round-right".into(),
        x: 45.0,
        y: 12.0,
        diameter: 2.0,
        drill: 1.0,
        net_name: Some("FOREIGN".into()),
        stack: None,
    });
    thermal_blockers(&mut project, false);
    // Leave only the round pad's right side nominally available.
    project.board.traces.retain(|trace| trace.id != "right");
    project
        .board
        .traces
        .push(trace("round-bottom", "FOREIGN", 20.0, 20.0, 50.0, 20.0));
    project
        .board
        .traces
        .push(trace("round-top", "FOREIGN", 20.0, 4.0, 50.0, 4.0));

    assert_eq!(
        board_connectivity(&project, &round_library).nets[0].connected_segments,
        0
    );
}

#[test]
fn one_clear_thermal_spoke_connects_the_pad_to_its_zone() {
    let mut project = two_part_project();
    thermal_zone(&mut project, true);
    thermal_blockers(&mut project, true);

    assert_eq!(
        board_connectivity(&project, &library()).nets[0].connected_segments,
        1
    );
}

#[test]
fn a_solid_zone_does_not_connect_across_an_enclosing_foreign_clearance_ring() {
    let mut project = two_part_project();
    thermal_zone(&mut project, false);
    thermal_blockers(&mut project, false);

    assert_eq!(
        board_connectivity(&project, &library()).nets[0].connected_segments,
        0
    );
}

#[test]
fn hierarchy_occurrences_of_the_same_component_pin_are_distinct_pads() {
    let mut project = Project {
        id: "hierarchy-pad-identity".into(),
        name: "hierarchy-pad-identity".into(),
        ..Project::default()
    };
    let top_id = project.schematic.top_module_id.clone();
    project.schematic.modules.insert(
        "pair".into(),
        SchematicModule {
            id: "pair".into(),
            name: "Pair".into(),
            interface_version: 1,
            description: None,
            ports: vec![],
            components: vec![Component {
                id: "c1".into(),
                refdes: "R1".into(),
                value: "10k".into(),
                footprint_ref: Some("R_0603".into()),
                symbol_ref: Some("Device:R".into()),
            }],
            instances: vec![],
            nets: vec![HierarchicalNet {
                name: "N1".into(),
                endpoints: vec![
                    NetEndpoint::ModulePort {
                        port_id: "p".into(),
                        selection: Default::default(),
                    },
                    NetEndpoint::ComponentPin {
                        component_id: "c1".into(),
                        pin: "1".into(),
                    },
                ],
            }],
            layout: Default::default(),
        },
    );
    let top = project.schematic.modules.get_mut(&top_id).unwrap();
    top.instances = ["inst-ports12", "inst-ports34"]
        .into_iter()
        .map(|id| ModuleInstance {
            id: id.into(),
            refdes: id.into(),
            module_id: "pair".into(),
            expected_interface_version: 1,
            parameters: BTreeMap::new(),
        })
        .collect();
    top.nets.push(HierarchicalNet {
        name: "N1".into(),
        endpoints: ["inst-ports12", "inst-ports34"]
            .into_iter()
            .map(|instance_id| NetEndpoint::InstancePort {
                instance_id: instance_id.into(),
                port_id: "p".into(),
                selection: Default::default(),
            })
            .collect(),
    });
    for (index, instance_id) in ["inst-ports12", "inst-ports34"].into_iter().enumerate() {
        let mut board_part = part(&format!("bp{index}"), "c1", "R1", index as f64 * 100.0, 0.0);
        board_part.component_path =
            Some(ComponentInstancePath::new(vec![instance_id.into()], "c1").unwrap());
        project.board.parts.push(board_part);
    }

    let net = &board_connectivity(&project, &library()).nets[0];
    assert_eq!(net.required_segments, 1);
    assert_eq!(net.connected_segments, 0);
}

#[test]
fn a_zone_can_reach_other_layer_copper_only_through_a_via() {
    let mut project = two_part_project();
    project.board.zones.push(zone(
        "z1",
        "front_copper",
        vec![[0.0, 0.0], [60.0, 0.0], [60.0, 30.0], [0.0, 30.0]],
    ));
    project.board.traces.push(trace_on(
        "back",
        "back_copper",
        "N1",
        50.0,
        12.0,
        105.0,
        12.0,
    ));
    assert_eq!(
        board_connectivity(&project, &library()).nets[0].connected_segments,
        0
    );

    project.board.vias.push(BoardVia {
        id: "v1".into(),
        x: 50.0,
        y: 12.0,
        diameter: 6.0,
        drill: 3.0,
        net_name: Some("N1".into()),
        stack: None,
    });
    assert_eq!(
        board_connectivity(&project, &plated_library()).nets[0].connected_segments,
        1
    );
}

#[test]
fn an_unrouted_net_is_a_design_check_error() {
    let project = two_part_project();
    let issues = board_manufacturing_drc(&project, &library());

    assert!(codes(&issues).contains(&"BOARD_NET_UNROUTED"));
    let issue = issues
        .iter()
        .find(|issue| issue.code == "BOARD_NET_UNROUTED")
        .unwrap();
    assert_eq!(
        issue.location.as_ref().and_then(|l| l.net_name.as_deref()),
        Some("N1")
    );
}

#[test]
fn a_partially_routed_net_is_reported_once_with_progress() {
    let mut project = two_part_project();
    project.schematic.components.push(Component {
        id: "c3".into(),
        refdes: "R3".into(),
        value: "10k".into(),
        footprint_ref: Some("R_0603".into()),
        symbol_ref: Some("Device:R".into()),
    });
    project.schematic.nets[0].pins.push("c3:1".into());
    project
        .board
        .parts
        .push(part("bp3", "c3", "R3", 200.0, 0.0));
    // This joins R1/R2, but leaves R3 physically isolated.
    project
        .board
        .traces
        .push(trace("t1", "N1", 31.0, 8.0, 105.0, 8.0));

    let issues: Vec<_> = board_manufacturing_drc(&project, &library())
        .into_iter()
        .filter(|issue| issue.code == "BOARD_NET_UNROUTED")
        .collect();

    assert_eq!(issues.len(), 1);
    assert_eq!(
        issues[0].message,
        "Net N1 is not fully routed (1/2 connections)"
    );
}

#[test]
fn a_track_thinner_than_the_minimum_is_reported() {
    let mut project = two_part_project();
    let mut thin = trace("t1", "N1", 35.0, 12.0, 105.0, 12.0);
    thin.width = 0.5;
    project.board.traces.push(thin);

    let issues = board_manufacturing_drc(&project, &library());
    let issue = issues
        .iter()
        .find(|issue| issue.code == "BOARD_TRACK_TOO_THIN")
        .expect("a thin track should be reported");

    assert_eq!(
        issue.location.as_ref().and_then(|l| l.trace_id.as_deref()),
        Some("t1")
    );
    // The completed net must not also be reported as unrouted.
    assert!(!codes(&issues).contains(&"BOARD_NET_UNROUTED"));
}

#[test]
fn island_stitch_joins_pad_groups_and_skips_an_existing_bridge() {
    for (right_start, needs_stub) in [(20.0, false), (60.0, true)] {
        let mut project = two_part_project();
        project.board.parts[1].layer = "back".into();
        let rectangle =
            |left, right| vec![[left, -25.0], [right, -25.0], [right, 50.0], [left, 50.0]];
        project.board.zones = vec![
            zone("front", "front_copper", rectangle(-25.0, 55.0)),
            zone("back", "back_copper", rectangle(right_start, 155.0)),
        ];
        let outline = rectangle(-35.0, 170.0);
        for (i, (a, b)) in outline
            .iter()
            .zip(outline.iter().cycle().skip(1))
            .enumerate()
        {
            project.board.traces.push(trace_on(
                &format!("edge-{i}"),
                "board_outline",
                "",
                a[0],
                a[1],
                b[0],
                b[1],
            ));
        }
        let library = library();
        let plan = |p: &Project| {
            crate::auto_router::build_island_stitch_changeset(p, &library, None).unwrap()
        };
        assert_eq!(
            board_connectivity(&project, &library).nets[0].connected_segments,
            0
        );
        let bridge = plan(&project);
        assert_eq!(bridge.via_ids.len(), 1);
        assert_eq!(!bridge.trace_ids.is_empty(), needs_stub);
        core_rs::apply_changeset(&mut project, &bridge.changeset).unwrap();
        assert_eq!(
            board_connectivity(&project, &library).nets[0].connected_segments,
            1
        );
        assert!(plan(&project).changeset.operations.is_empty());
    }
}

#[test]
fn island_stitch_crosses_a_padless_core_only_when_both_vias_fit() {
    let rect = |a, b| vec![[a, -25.0], [b, -25.0], [b, 50.0], [a, 50.0]];
    let mut base = two_part_project();
    base.board.parts[1].x = 260.0;
    base.board.zones = vec![
        zone("source", "front_copper", rect(-15.0, 65.0)),
        zone("destination", "front_copper", rect(235.0, 300.0)),
        zone("bridge", "back_copper", rect(45.0, 250.0)),
    ];
    let outline = rect(-35.0, 330.0);
    for (i, (a, b)) in outline
        .iter()
        .zip(outline.iter().cycle().skip(1))
        .enumerate()
    {
        base.board.traces.push(trace_on(
            &format!("edge-{i}"),
            "board_outline",
            "",
            a[0],
            a[1],
            b[0],
            b[1],
        ));
    }
    let library = library();
    let plan =
        |p: &Project| crate::auto_router::build_island_stitch_changeset(p, &library, None).unwrap();
    for blocked in [false, true] {
        let mut project = base.clone();
        if blocked {
            project.board.keepouts.push(core_rs::BoardKeepout {
                id: "right-drill-barrier".into(),
                outline: rect(225.0, 310.0),
                layers: vec!["front_copper".into(), "back_copper".into()],
                forbid_parts: false,
                forbid_traces: false,
                forbid_vias: true,
                forbid_pours: false,
                max_component_height_mm: None,
                reason: None,
            });
        }
        assert_eq!(
            board_connectivity(&project, &library).nets[0].connected_segments,
            0
        );
        let bridge = plan(&project);
        assert!(bridge.trace_ids.is_empty());
        if blocked {
            assert!(bridge.changeset.operations.is_empty());
            assert!(!bridge.skipped.is_empty());
        } else {
            assert!(bridge.skipped.is_empty());
            assert_eq!(bridge.via_ids.len(), 2);
            assert_ne!(bridge.via_ids[0], bridge.via_ids[1]);
            core_rs::apply_changeset(&mut project, &bridge.changeset).unwrap();
            assert_eq!(
                board_connectivity(&project, &library).nets[0].connected_segments,
                1
            );
            assert!(plan(&project).changeset.operations.is_empty());
        }
    }
}

#[test]
fn island_stitch_can_reach_a_fill_with_a_trace_when_drilling_is_forbidden() {
    let rect = |left, right| vec![[left, -25.0], [right, -25.0], [right, 50.0], [left, 50.0]];
    let outline = rect(-35.0, 170.0);
    let mut base = two_part_project();
    base.board
        .zones
        .push(zone("plane", "front_copper", rect(58.0, 150.0)));
    for (i, (a, b)) in outline
        .iter()
        .zip(outline.iter().cycle().skip(1))
        .enumerate()
    {
        base.board.traces.push(trace_on(
            &format!("edge-{i}"),
            "board_outline",
            "",
            a[0],
            a[1],
            b[0],
            b[1],
        ));
    }
    let no_drill = core_rs::BoardKeepout {
        id: "no-drill".into(),
        outline: outline.clone(),
        layers: vec!["front_copper".into()],
        forbid_parts: false,
        forbid_traces: false,
        forbid_vias: true,
        forbid_pours: false,
        max_component_height_mm: None,
        reason: None,
    };
    base.board.keepouts.push(no_drill.clone());
    for (face, plated, barrier, expected) in [
        ("front", false, false, true),
        ("back", false, false, false),
        ("back", true, false, true),
        ("front", false, true, false),
    ] {
        let mut project = base.clone();
        project.board.parts[0].layer = face.into();
        let library = if plated { plated_library() } else { library() };
        if barrier {
            project.board.keepouts.push(core_rs::BoardKeepout {
                id: "track-barrier".into(),
                outline: rect(43.0, 50.0),
                forbid_traces: true,
                forbid_vias: false,
                ..no_drill.clone()
            });
        }
        let plan = |p: &Project| {
            crate::auto_router::build_island_stitch_changeset(p, &library, None).unwrap()
        };
        assert_eq!(
            board_connectivity(&project, &library).nets[0].connected_segments,
            0
        );
        let bridge = plan(&project);
        assert!(bridge.via_ids.is_empty());
        assert_eq!(
            bridge.trace_ids.len(),
            usize::from(expected),
            "{face}, plated={plated}, barrier={barrier}"
        );
        assert_eq!(bridge.skipped.is_empty(), expected);
        if expected {
            core_rs::apply_changeset(&mut project, &bridge.changeset).unwrap();
            assert_eq!(
                board_connectivity(&project, &library).nets[0].connected_segments,
                1
            );
            assert!(plan(&project).changeset.operations.is_empty());
        }
    }
}

#[test]
fn island_stitch_uses_both_outer_layers_when_the_drill_window_misses_the_fill() {
    let library = library();
    let mut base = two_part_project();
    base.board.parts[1].layer = "back".into();
    let rect = |left, right| vec![[left, -25.0], [right, -25.0], [right, 50.0], [left, 50.0]];
    base.board.zones = vec![
        zone("left", "front_copper", rect(-20.0, 54.0)),
        zone("right", "back_copper", rect(75.0, 150.0)),
    ];
    let outline = rect(-25.0, 155.0);
    for (i, (a, b)) in outline
        .iter()
        .zip(outline.iter().cycle().skip(1))
        .enumerate()
    {
        base.board.traces.push(trace_on(
            &format!("edge-{i}"),
            "board_outline",
            "",
            a[0],
            a[1],
            b[0],
            b[1],
        ));
    }
    let keepout = |id: &str, left, right, drill| core_rs::BoardKeepout {
        id: id.into(),
        outline: rect(left, right),
        layers: vec!["back_copper".into()],
        forbid_parts: false,
        forbid_pours: false,
        forbid_vias: drill,
        forbid_traces: !drill,
        max_component_height_mm: None,
        reason: None,
    };
    base.board.keepouts = vec![
        keepout("left-drill", -25., 54., true),
        keepout("right-drill", 75., 155., true),
    ];
    for blocked in [false, true] {
        let mut project = base.clone();
        if blocked {
            project
                .board
                .keepouts
                .push(keepout("back-barrier", 74., 75., false));
        }
        let plan = |p: &Project| {
            crate::auto_router::build_island_stitch_changeset(p, &library, None).unwrap()
        };
        assert_eq!(
            board_connectivity(&project, &library).nets[0].connected_segments,
            0
        );
        let bridge = plan(&project);
        if blocked {
            assert!(bridge.changeset.operations.is_empty());
            assert!(!bridge.skipped.is_empty());
            continue;
        }
        assert!(bridge.skipped.is_empty());
        assert_eq!(bridge.via_ids.len(), 1);
        core_rs::apply_changeset(&mut project, &bridge.changeset).unwrap();
        let via = &project.board.vias[0];
        for layer in ["front_copper", "back_copper"] {
            assert!(project.board.traces.iter().any(
                |t| t.layer == layer && [(t.x1, t.y1), (t.x2, t.y2)].contains(&(via.x, via.y))
            ));
        }
        assert_eq!(
            board_connectivity(&project, &library).nets[0].connected_segments,
            1
        );
        assert!(plan(&project).changeset.operations.is_empty());
    }
}

#[test]
fn island_stitch_protects_a_pad_behind_a_subminimum_pour_neck() {
    let library = library();
    for (width, expected_vias) in [(1.0, 1), (1.5, 0), (3.0, 0)] {
        let mut project = two_part_project();
        project.design_rules.min_track_width = 1.5;
        let outline = vec![[-20., -25.], [150., -25.], [150., 50.], [-20., 50.]];
        for (i, (a, b)) in outline
            .iter()
            .zip(outline.iter().cycle().skip(1))
            .enumerate()
        {
            project.board.traces.push(trace_on(
                &format!("edge-{i}"),
                "board_outline",
                "",
                a[0],
                a[1],
                b[0],
                b[1],
            ));
        }
        let y0 = 12.0 - width / 2.0;
        let y1 = 12.0 + width / 2.0;
        let front = vec![
            [0., -10.],
            [50., -10.],
            [50., y0],
            [85., y0],
            [85., -10.],
            [125., -10.],
            [125., 40.],
            [85., 40.],
            [85., y1],
            [50., y1],
            [50., 40.],
            [0., 40.],
        ];
        project.board.zones = vec![
            zone("front", "front_copper", front),
            zone("back", "back_copper", outline),
        ];
        project.board.vias.push(BoardVia {
            id: "right-return".into(),
            net_name: Some("N1".into()),
            x: 103.,
            y: 27.,
            diameter: 6.,
            drill: 3.,
            stack: None,
        });
        assert_eq!(
            board_connectivity(&project, &library).nets[0].connected_segments,
            1
        );
        let plan =
            crate::auto_router::build_island_stitch_changeset(&project, &library, None).unwrap();
        assert_eq!(plan.via_ids.len(), expected_vias, "neck width {width}");
        assert!(plan.trace_ids.is_empty() && plan.skipped.is_empty());
        core_rs::apply_changeset(&mut project, &plan.changeset).unwrap();
        let repeated =
            crate::auto_router::build_island_stitch_changeset(&project, &library, None).unwrap();
        assert!(repeated.changeset.operations.is_empty() && repeated.skipped.is_empty());
    }
}

#[test]
fn supply_search_reserves_returns_and_discards_rejected_links() {
    let mut project = two_part_project();
    project.schematic.nets.push(Net {
        name: "RET".into(),
        pins: vec!["c1:1".into(), "c2:2".into()],
    });
    let outline = vec![[-35., -30.], [175., -30.], [175., 65.], [-35., 65.]];
    for (i, (a, b)) in outline
        .iter()
        .zip(outline.iter().cycle().skip(1))
        .enumerate()
    {
        project.board.traces.push(trace_on(
            &format!("edge-{i}"),
            "board_outline",
            "",
            a[0],
            a[1],
            b[0],
            b[1],
        ));
    }
    for layer in ["front_copper", "back_copper"] {
        let mut plane = zone(layer, layer, outline.clone());
        plane.net_name = "RET".into();
        project.board.zones.push(plane);
    }
    let zones = vec!["back_copper".into(), "front_copper".into()];
    let library = library();
    let original = serde_json::to_value(&project).unwrap();
    for accepted in [false, true] {
        let mut reviewed = 0;
        let plan=crate::auto_router::plan_supply_with_returns(&project,&library,"N1",&zones,|_,change|{
            assert!(change.operations.iter().any(|op| matches!(op,core_rs::ChangeSetOperation::AddVia{via} if via.net_name.as_deref()==Some("RET"))));
            reviewed+=1;
            accepted
        }).unwrap();
        assert!(reviewed > 0);
        assert_eq!(serde_json::to_value(&project).unwrap(), original);
        assert_eq!(!plan.changeset.operations.is_empty(), accepted);
        if accepted {
            let mut applied = project.clone();
            core_rs::apply_changeset(&mut applied, &plan.changeset).unwrap();
            assert!(board_connectivity(&applied, &library)
                .nets
                .iter()
                .all(|n| n.connected_segments == n.required_segments));
            let repeated = crate::auto_router::plan_supply_with_returns(
                &applied,
                &library,
                "N1",
                &zones,
                |_, _| panic!("already complete"),
            )
            .unwrap();
            assert!(repeated.changeset.operations.is_empty());
        }
    }
    // A front-side barrier requires a layer transition along the route.
    project
        .board
        .traces
        .push(trace("barrier", "other", 70., -30., 70., 65.));
    let layered=crate::auto_router::plan_supply_with_returns(&project,&library,"N1",&zones,|_,change|{
        change.operations.iter().any(|op|matches!(op,core_rs::ChangeSetOperation::AddVia{via} if via.id.starts_with("supply-transfer-")))
    }).unwrap();
    assert!(
        layered
            .via_ids
            .iter()
            .filter(|id| id.starts_with("supply-transfer-"))
            .count()
            >= 2
    );
    core_rs::apply_changeset(&mut project, &layered.changeset).unwrap();
    assert!(board_connectivity(&project, &library)
        .nets
        .iter()
        .all(|n| n.connected_segments == n.required_segments));
}
