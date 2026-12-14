use crate::common::drc::board_copper_drc;
use crate::common::geometry::{point_in_polygon, segment_rect_distance, segment_segment_distance};
use core_rs::{BoardPart, BoardTrace, Project};
use std::collections::HashMap;

#[test]
fn crossing_segments_have_zero_distance() {
    let d = segment_segment_distance((0.0, 0.0), (100.0, 0.0), (50.0, -50.0), (50.0, 50.0));
    assert!(
        d < 1e-9,
        "crossing segments should have distance 0, got {d}"
    );
}

#[test]
fn parallel_segments_report_the_gap() {
    let d = segment_segment_distance((0.0, 0.0), (100.0, 0.0), (0.0, 10.0), (100.0, 10.0));
    assert!(
        (d - 10.0).abs() < 1e-6,
        "parallel gap should be 10, got {d}"
    );
}

#[test]
fn segment_rect_distance_is_zero_when_passing_through() {
    // Segment straight through a rect centered at origin.
    let d = segment_rect_distance((-20.0, 0.0), (20.0, 0.0), 0.0, 0.0, 5.0, 5.0);
    assert!(d < 1e-9, "segment through rect should be 0, got {d}");
    // Segment clearly outside.
    let d2 = segment_rect_distance((-20.0, 30.0), (20.0, 30.0), 0.0, 0.0, 5.0, 5.0);
    assert!((d2 - 25.0).abs() < 1e-6, "expected 25, got {d2}");
}

#[test]
fn copper_drc_flags_crossing_nets_as_short() {
    let mut project = Project {
        id: "t".into(),
        name: "t".into(),
        ..Project::default()
    };
    // One placed part (so DRC runs) with an unresolved footprint -> no pads.
    project.board.parts.push(BoardPart {
        lock: None,
        id: "bp1".into(),
        component_id: "c1".into(),
        component_path: None,
        source_key: None,
        refdes: "U1".into(),
        footprint_ref: "UNKNOWN_FOOTPRINT".into(),
        x: 0.0,
        y: 0.0,
        layer: "front".into(),
        rotation: 0.0,
        flipped: false,
    });
    let mk = |id: &str, net: &str, x1, y1, x2, y2| BoardTrace {
        bulge: 0.0,
        id: id.into(),
        layer: "front_copper".into(),
        width: 2.4,
        net_name: Some(net.into()),
        x1,
        y1,
        x2,
        y2,
    };
    project
        .board
        .traces
        .push(mk("a", "NETA", 0.0, 0.0, 100.0, 0.0));
    project
        .board
        .traces
        .push(mk("b", "NETB", 50.0, -50.0, 50.0, 50.0));

    let issues = board_copper_drc(&project, &HashMap::new());
    assert!(
        issues.iter().any(|i| i.code == "BOARD_COPPER_SHORT"),
        "expected a BOARD_COPPER_SHORT, got {:?}",
        issues.iter().map(|i| &i.code).collect::<Vec<_>>()
    );
}

#[test]
fn copper_drc_ignores_same_net_and_wide_spacing() {
    let mut project = Project {
        id: "t".into(),
        name: "t".into(),
        ..Project::default()
    };
    project.board.parts.push(BoardPart {
        lock: None,
        id: "bp1".into(),
        component_id: "c1".into(),
        component_path: None,
        source_key: None,
        refdes: "U1".into(),
        footprint_ref: "UNKNOWN_FOOTPRINT".into(),
        x: 0.0,
        y: 0.0,
        layer: "front".into(),
        rotation: 0.0,
        flipped: false,
    });
    let mk = |id: &str, net: &str, y| BoardTrace {
        bulge: 0.0,
        id: id.into(),
        layer: "front_copper".into(),
        width: 2.4,
        net_name: Some(net.into()),
        x1: 0.0,
        y1: y,
        x2: 100.0,
        y2: y,
    };
    // Same net crossing is fine; far apart different nets are fine.
    project.board.traces.push(mk("a", "NETA", 0.0));
    project.board.traces.push(mk("b", "NETB", 60.0));
    let issues = board_copper_drc(&project, &HashMap::new());
    assert!(
        issues.is_empty(),
        "expected no issues, got {:?}",
        issues.iter().map(|i| &i.code).collect::<Vec<_>>()
    );
}

#[test]
fn point_in_polygon_basic() {
    let sq = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
    assert!(point_in_polygon(5.0, 5.0, &sq));
    assert!(!point_in_polygon(15.0, 5.0, &sq));
    assert!(!point_in_polygon(5.0, -1.0, &sq));
}

#[test]
fn copper_drc_flags_track_outside_outline() {
    let mut project = Project {
        id: "t".into(),
        name: "t".into(),
        ..Project::default()
    };
    project.board.parts.push(BoardPart {
        lock: None,
        id: "bp1".into(),
        component_id: "c1".into(),
        component_path: None,
        source_key: None,
        refdes: "U1".into(),
        footprint_ref: "UNKNOWN_FOOTPRINT".into(),
        x: 0.0,
        y: 0.0,
        layer: "front".into(),
        rotation: 0.0,
        flipped: false,
    });
    // Board outline square 0..100.
    let edge = |id: &str, x1, y1, x2, y2| BoardTrace {
        bulge: 0.0,
        id: id.into(),
        layer: "board_outline".into(),
        width: 1.0,
        net_name: None,
        x1,
        y1,
        x2,
        y2,
    };
    project.board.traces.push(edge("e1", 0.0, 0.0, 100.0, 0.0));
    project
        .board
        .traces
        .push(edge("e2", 100.0, 0.0, 100.0, 100.0));
    project
        .board
        .traces
        .push(edge("e3", 100.0, 100.0, 0.0, 100.0));
    project.board.traces.push(edge("e4", 0.0, 100.0, 0.0, 0.0));
    // A track that runs outside the top edge (y = -20).
    project.board.traces.push(BoardTrace {
        bulge: 0.0,
        id: "t-out".into(),
        layer: "front_copper".into(),
        width: 2.4,
        net_name: Some("NETA".into()),
        x1: 20.0,
        y1: -20.0,
        x2: 80.0,
        y2: -20.0,
    });
    let issues = board_copper_drc(&project, &HashMap::new());
    assert!(
        issues
            .iter()
            .any(|i| i.code == "BOARD_COPPER_OUTSIDE_OUTLINE"),
        "expected BOARD_COPPER_OUTSIDE_OUTLINE, got {:?}",
        issues.iter().map(|i| &i.code).collect::<Vec<_>>()
    );
}
