use super::check::{locate_issues, run_sheet_check};
use super::layout::{component_layout, BoundsBox, CellPrimitive};
use super::router::{Point, RoutedWire};
use super::{build_sheet, sheet_response_dto, Sheet, SheetComponent, SheetPin};
use crate::kicad_symbol::{SymbolGraphic, SymbolPin, SymbolPrimitive};
use core_rs::{
    run_erc_with_context, Component, IssueLocation, Net, Project, SymbolPlacement,
    ValidationContext, ValidationIssue,
};
use std::collections::HashMap;

fn two_pin_symbol(name: &str) -> SymbolGraphic {
    SymbolGraphic {
        name: name.to_string(),
        symbol_name: None,
        reference: Some("R".to_string()),
        footprint: None,
        primitives: vec![],
        pins: vec![
            SymbolPin {
                x: -3.81,
                y: 0.0,
                angle: 0.0,
                length: 1.27,
                number: "1".to_string(),
                name: Some("~".to_string()),
                pin_type: None,
            },
            SymbolPin {
                x: 3.81,
                y: 0.0,
                angle: 180.0,
                length: 1.27,
                number: "2".to_string(),
                name: Some("~".to_string()),
                pin_type: None,
            },
        ],
        units: vec![],
    }
}

fn project_with(components: Vec<Component>, nets: Vec<Net>) -> Project {
    let mut project = Project {
        id: "p".into(),
        name: "p".into(),
        ..Project::default()
    };
    project.schematic.components = components;
    project.schematic.nets = nets;
    link_net_pins(&mut project);
    project
}

/// Record a drawn wire between each net's pins, in order. The sheet only draws
/// the connections `layout.wire_links` says were drawn — membership alone never
/// says which pins were joined to which — so a fixture that wants wires has to
/// say so. Chaining the pins is the shape these tests were written against.
fn link_net_pins(project: &mut Project) {
    let links: Vec<(String, String)> = project
        .schematic
        .nets
        .iter()
        .flat_map(|net| {
            net.pins.windows(2).map(|pair| {
                core_rs::wire_link(
                    format!("component:{}", pair[0]),
                    format!("component:{}", pair[1]),
                )
            })
        })
        .collect();
    project.schematic.layout.wire_links.extend(links);
    let top = project.schematic.top_module_id.clone();
    if let Some(module) = project.schematic.modules.get_mut(&top) {
        module.layout.wire_links = project.schematic.layout.wire_links.clone();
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

fn place(project: &mut Project, id: &str, x: f64, y: f64) {
    project.schematic.layout.components.insert(
        id.to_string(),
        SymbolPlacement {
            x,
            y,
            rotation: 0.0,
        },
    );
}

#[test]
fn sheet_response_exposes_server_resolved_pin_anchors_and_drag_baseline() {
    let mut project = project_with(vec![component("r1", "R1")], vec![]);
    place(&mut project, "r1", 120.0, 80.0);
    let sheet = build_sheet(&project, &graphics());
    let response = sheet_response_dto(&sheet, None);

    assert_eq!(response.pin_anchors.len(), 2);
    assert!(response.pin_anchors.iter().all(|anchor| {
        anchor.component_id == "r1"
            && anchor.placement_x == 120.0
            && anchor.placement_y == 80.0
            && sheet
                .pins
                .iter()
                .any(|pin| pin.token == anchor.pin && pin.x == anchor.x && pin.y == anchor.y)
    }));
}

#[test]
fn sheet_response_exposes_server_derived_junctions() {
    let sheet = Sheet {
        components: vec![],
        pins: vec![],
        boxes: vec![],
        labels: vec![],
        wires: vec![
            RoutedWire {
                key: "wire-a".to_string(),
                name: "SIG".to_string(),
                authored: true,
                from_pin: String::new(),
                to_pin: String::new(),
                points: vec![Point { x: 0.0, y: 100.0 }, Point { x: 200.0, y: 100.0 }],
            },
            RoutedWire {
                key: "wire-b".to_string(),
                name: "SIG".to_string(),
                authored: true,
                from_pin: String::new(),
                to_pin: String::new(),
                points: vec![Point { x: 100.0, y: 200.0 }, Point { x: 100.0, y: 100.0 }],
            },
        ],
    };
    let response = sheet_response_dto(&sheet, None);
    assert_eq!(response.junctions.len(), 1);
    assert_eq!(response.junctions[0].net, "SIG");
    assert_eq!(
        (response.junctions[0].x, response.junctions[0].y),
        (100.0, 100.0)
    );
}

fn graphics() -> HashMap<String, SymbolGraphic> {
    HashMap::from([("Device:R".to_string(), two_pin_symbol("Device:R"))])
}

fn three_pin_symbol() -> SymbolGraphic {
    SymbolGraphic {
        name: "Device:IC".to_string(),
        symbol_name: None,
        reference: Some("U".to_string()),
        footprint: None,
        primitives: vec![SymbolPrimitive::Rectangle {
            x1: -5.0,
            y1: -5.0,
            x2: 5.0,
            y2: 5.0,
        }],
        pins: vec![
            SymbolPin {
                x: -6.0,
                y: 2.0,
                angle: 0.0,
                length: 1.0,
                number: "1".to_string(),
                name: Some("A".to_string()),
                pin_type: None,
            },
            SymbolPin {
                x: -6.0,
                y: -2.0,
                angle: 0.0,
                length: 1.0,
                number: "2".to_string(),
                name: Some("B".to_string()),
                pin_type: None,
            },
            SymbolPin {
                x: 6.0,
                y: 2.0,
                angle: 180.0,
                length: 1.0,
                number: "3".to_string(),
                name: Some("C".to_string()),
                pin_type: None,
            },
        ],
        units: vec![],
    }
}

/// A capacitor as KiCad actually draws it: pins stacked vertically, the two
/// plates as horizontal polylines. It is laid out the way it is drawn — the
/// symbol is the only thing that says which way a part faces.
fn vertical_two_pin_symbol() -> SymbolGraphic {
    SymbolGraphic {
        name: "Device:C".to_string(),
        symbol_name: None,
        reference: Some("C".to_string()),
        footprint: None,
        primitives: vec![
            SymbolPrimitive::Polyline {
                points: vec![[-2.032, 0.762], [2.032, 0.762]],
            },
            SymbolPrimitive::Polyline {
                points: vec![[-2.032, -0.762], [2.032, -0.762]],
            },
        ],
        pins: vec![
            SymbolPin {
                x: 0.0,
                y: 3.81,
                angle: 270.0,
                length: 2.794,
                number: "1".to_string(),
                name: Some("~".to_string()),
                pin_type: None,
            },
            SymbolPin {
                x: 0.0,
                y: -3.81,
                angle: 90.0,
                length: 2.794,
                number: "2".to_string(),
                name: Some("~".to_string()),
                pin_type: None,
            },
        ],
        units: vec![],
    }
}

#[test]
fn a_two_pin_symbol_is_drawn_the_way_the_library_draws_it() {
    let graphic = vertical_two_pin_symbol();
    let layout = component_layout(Some(&graphic), Some("Device:C"));
    // Without these the editor falls back to a plain box and every 2-pin part
    // draws identically.
    assert_eq!(layout.primitives.len(), 2, "both plates survive the layout");

    let mut plate_y = Vec::new();
    for primitive in &layout.primitives {
        match primitive {
            CellPrimitive::Polyline { points } => {
                assert_eq!(points.len(), 2);
                // The plates are horizontal in the library and stay horizontal
                // here: nothing rotates a part its author drew upright.
                assert!(
                    (points[0][1] - points[1][1]).abs() < 1e-6,
                    "plate is horizontal, as drawn: {points:?}"
                );
                assert!(
                    (points[0][0] - points[1][0]).abs() > 1.0,
                    "plate has length: {points:?}"
                );
                plate_y.push(points[0][1]);
                for point in points {
                    assert!(
                        point[0] >= 0.0 && point[0] <= layout.width,
                        "primitive fits the cell: {point:?}"
                    );
                    assert!(
                        point[1] >= 0.0 && point[1] <= layout.height,
                        "primitive fits the cell: {point:?}"
                    );
                }
            }
            other => panic!("expected polyline primitive, got {other:?}"),
        }
    }
    plate_y.sort_by(|left, right| left.partial_cmp(right).unwrap());
    assert!(
        plate_y[1] - plate_y[0] > 1.0,
        "the two plates are drawn apart, not on top of each other"
    );
}

#[test]
fn two_pin_stubs_run_from_the_pin_point_up_to_the_body() {
    let graphic = vertical_two_pin_symbol();
    let layout = component_layout(Some(&graphic), Some("Device:C"));
    let top = layout.pins.iter().find(|pin| pin.number == "1").unwrap();
    let bottom = layout.pins.iter().find(|pin| pin.number == "2").unwrap();

    // The library stacks this part's pins, so the cell does too.
    assert!(top.y < bottom.y, "pin 1 is laid out above pin 2");
    let middle = (top.y + bottom.y) / 2.0;
    // Each stub reaches inward from its pin point without crossing the centre,
    // so the lead draws as one unbroken line into the shape.
    assert!(
        top.y < top.inner_y && top.inner_y < middle,
        "top stub runs inward: {} -> {}",
        top.y,
        top.inner_y
    );
    assert!(
        bottom.y > bottom.inner_y && bottom.inner_y > middle,
        "bottom stub runs inward: {} -> {}",
        bottom.y,
        bottom.inner_y
    );
    assert!(
        (top.inner_x - top.x).abs() < 1e-6 && (bottom.inner_x - bottom.x).abs() < 1e-6,
        "stubs stay on the pin column"
    );
}

#[test]
fn a_symbol_with_no_body_gets_one_derived_from_its_own_leads() {
    // Parts added through the library API routinely arrive as pins only. The
    // editor used to draw a box across the whole cell for them, which put
    // every pin inside the body it was supposed to attach to.
    let graphic = two_pin_symbol("Device:R");
    let layout = component_layout(Some(&graphic), Some("Device:R"));
    assert_eq!(layout.pins.len(), 2);
    assert_eq!(layout.primitives.len(), 1, "a body was derived");

    let CellPrimitive::Rectangle { x1, y1, x2, y2 } = layout.primitives[0] else {
        panic!("expected a rectangle body, got {:?}", layout.primitives[0]);
    };
    for pin in &layout.pins {
        assert!(
            pin.x <= x1 + 1e-6 || pin.x >= x2 - 1e-6 || pin.y <= y1 + 1e-6 || pin.y >= y2 - 1e-6,
            "pin {} attaches at ({}, {}), inside the derived body",
            pin.number,
            pin.x,
            pin.y
        );
    }

    let left = layout.pins.iter().find(|pin| pin.number == "1").unwrap();
    let right = layout.pins.iter().find(|pin| pin.number == "2").unwrap();
    assert!(left.x < left.inner_x);
    assert!(right.x > right.inner_x);
}

#[test]
fn a_pins_only_ic_keeps_its_pins_outside_the_derived_body() {
    // U2, U3 and U4 of the motor board, added through the library API with a
    // pinout and no shape, were drawn with all 28 pins inside their own body.
    let mut graphic = three_pin_symbol();
    graphic.primitives.clear();
    let layout = component_layout(Some(&graphic), Some("Device:IC"));

    assert_eq!(layout.pins.len(), 3);
    let CellPrimitive::Rectangle { x1, y1, x2, y2 } = layout.primitives[0] else {
        panic!("expected a rectangle body, got {:?}", layout.primitives[0]);
    };
    for pin in &layout.pins {
        assert!(
            pin.x <= x1 + 1e-6 || pin.x >= x2 - 1e-6 || pin.y <= y1 + 1e-6 || pin.y >= y2 - 1e-6,
            "pin {} attaches at ({}, {}), inside the body ({x1}, {y1})-({x2}, {y2})",
            pin.number,
            pin.x,
            pin.y
        );
    }
    // The body reaches past the outermost pin rows, so the first and last lead
    // of a row do not run along the top and bottom edge of the box.
    let top = layout
        .pins
        .iter()
        .map(|pin| pin.y)
        .fold(f64::INFINITY, f64::min);
    assert!(top > y1, "the body starts above the topmost pin");
}

#[test]
fn a_lead_shorter_than_the_grid_step_still_has_a_direction() {
    // Its inner end used to be snapped to the grid on its own, which rounded
    // it onto the pin point: a stub with no length, and a label with no way to
    // tell which side of the symbol to leave from.
    let graphic = two_pin_symbol("Device:R");
    let layout = component_layout(Some(&graphic), Some("Device:R"));
    for pin in &layout.pins {
        assert!(
            (pin.inner_x - pin.x).hypot(pin.inner_y - pin.y) > 1.0,
            "pin {} has a lead to draw",
            pin.number
        );
    }
}

/// A quad-pack drawn the way KiCad draws one: a square body with pins on a
/// 2.54 mm pitch down each edge, their connection points one pin-length clear
/// of the body.
fn quad_pack_symbol(per_side: usize) -> SymbolGraphic {
    let pitch = 2.54;
    let half = (per_side as f64 - 1.0) * pitch / 2.0 + pitch;
    let lead = 5.08;
    let mut pins = Vec::new();
    let mut number = 1;
    // (edge angle, whether the run is vertical)
    for (angle, vertical) in [(0.0, true), (90.0, false), (180.0, true), (270.0, false)] {
        for index in 0..per_side {
            let offset = -((per_side as f64 - 1.0) * pitch / 2.0) + index as f64 * pitch;
            let (x, y) = match angle as i32 {
                0 => (-half - lead, offset),
                90 => (offset, -half - lead),
                180 => (half + lead, offset),
                _ => (offset, half + lead),
            };
            let _ = vertical;
            pins.push(SymbolPin {
                x,
                y,
                angle,
                length: lead,
                number: number.to_string(),
                name: Some(format!("P{number}")),
                pin_type: None,
            });
            number += 1;
        }
    }
    SymbolGraphic {
        name: "MCU:Quad".to_string(),
        symbol_name: None,
        reference: Some("U".to_string()),
        footprint: None,
        primitives: vec![SymbolPrimitive::Rectangle {
            x1: -half,
            y1: -half,
            x2: half,
            y2: half,
        }],
        pins,
        units: vec![],
    }
}

#[test]
fn a_dense_symbol_keeps_every_pin_on_its_own_grid_point() {
    // Scaling a symbol down to fit a size ceiling used to pull its pins closer
    // together than the grid step they are snapped to, quietly stacking
    // neighbours on one point — a 100-pin part lost 68 pins that way, and every
    // net on them became unwireable.
    for per_side in [3, 12, 25] {
        let graphic = quad_pack_symbol(per_side);
        let layout = component_layout(Some(&graphic), Some("MCU:Quad"));
        assert_eq!(layout.pins.len(), per_side * 4);

        let mut seen: Vec<(i64, i64)> = layout
            .pins
            .iter()
            .map(|pin| ((pin.x * 100.0) as i64, (pin.y * 100.0) as i64))
            .collect();
        seen.sort_unstable();
        let before = seen.len();
        seen.dedup();
        assert_eq!(
            seen.len(),
            before,
            "{per_side} pins per side: pins share a point after snapping",
        );

        // And every pin still lands on the grid the wires are routed on.
        for pin in &layout.pins {
            assert!(
                (pin.x / 20.0).fract().abs() < 1e-6 && (pin.y / 20.0).fract().abs() < 1e-6,
                "pin {} is off the 20px grid at ({}, {})",
                pin.number,
                pin.x,
                pin.y
            );
        }
    }
}

#[test]
fn a_pin_lead_reaches_the_body_it_belongs_to() {
    // The inner point is where the lead meets the body. If a symbol's pins are
    // written on the body edge instead of one lead clear of it, the leads draw
    // *inside* the body and the connection points sit on its outline.
    let graphic = quad_pack_symbol(4);
    let layout = component_layout(Some(&graphic), Some("MCU:Quad"));
    let CellPrimitive::Rectangle { x1, y1, x2, y2 } = layout.primitives[0] else {
        panic!("expected the body rectangle");
    };
    for pin in &layout.pins {
        let on_edge = (pin.inner_x - x1).abs() < 1.0
            || (pin.inner_x - x2).abs() < 1.0
            || (pin.inner_y - y1).abs() < 1.0
            || (pin.inner_y - y2).abs() < 1.0;
        assert!(
            on_edge,
            "pin {} stops at ({}, {}), not on the body [{x1}..{x2}]x[{y1}..{y2}]",
            pin.number, pin.inner_x, pin.inner_y
        );
        // ...and the connection point is outside the body, not on it.
        let outside =
            pin.x <= x1 + 1e-6 || pin.x >= x2 - 1e-6 || pin.y <= y1 + 1e-6 || pin.y >= y2 - 1e-6;
        assert!(
            outside,
            "pin {} attaches at ({}, {}), inside the body",
            pin.number, pin.x, pin.y
        );
    }
}

#[test]
fn symbol_primitives_and_pin_names_are_scaled_into_the_cell() {
    let graphic = three_pin_symbol();
    let layout = component_layout(Some(&graphic), Some("Device:IC"));
    assert_eq!(layout.primitives.len(), 1);
    match &layout.primitives[0] {
        CellPrimitive::Rectangle { x1, y1, x2, y2 } => {
            assert!(*x1 < *x2, "rectangle corners are ordered");
            assert!(*y1 < *y2, "rectangle corners are ordered");
            assert!(*x2 <= layout.width, "primitive fits inside the cell");
            assert!(*y2 <= layout.height, "primitive fits inside the cell");
        }
        other => panic!("expected rectangle primitive, got {other:?}"),
    }
    // Pin names travel with the cell pins, so the editor can draw them without
    // re-deriving the transform.
    let names: Vec<&str> = layout.pins.iter().map(|pin| pin.name.as_str()).collect();
    assert!(names.contains(&"A"));
    assert!(names.contains(&"B"));
    assert!(names.contains(&"C"));
}

fn codes(issues: &[ValidationIssue]) -> Vec<&str> {
    issues.iter().map(|issue| issue.code.as_str()).collect()
}

fn wire(key: &str, net: &str, points: &[(f64, f64)]) -> RoutedWire {
    RoutedWire {
        key: key.to_string(),
        name: net.to_string(),
        authored: false,
        from_pin: String::new(),
        to_pin: String::new(),
        points: points.iter().map(|(x, y)| Point { x: *x, y: *y }).collect(),
    }
}

fn sheet_of(wires: Vec<RoutedWire>, pins: Vec<(f64, f64)>) -> Sheet {
    Sheet {
        components: vec![],
        labels: vec![],
        boxes: vec![],
        pins: pins
            .into_iter()
            .enumerate()
            .map(|(index, (x, y))| SheetPin {
                token: format!("c{}:1", index),
                x,
                y,
            })
            .collect(),
        wires,
    }
}

#[test]
fn a_two_pin_symbol_keeps_its_own_pin_spacing() {
    let graphic = two_pin_symbol("Device:R");
    let layout = component_layout(Some(&graphic), Some("Device:R"));

    assert!(!layout.unresolved);
    assert_eq!(layout.pins.len(), 2);
    // 7.62 mm apart in the library is three grid steps apart on the sheet —
    // the spacing the symbol asked for, not one every 2-pin part shares.
    assert_eq!((layout.pins[0].x, layout.pins[0].y), (20.0, 20.0));
    assert_eq!((layout.pins[1].x, layout.pins[1].y), (80.0, 20.0));
}

#[test]
fn a_component_without_a_symbol_is_pinless() {
    let layout = component_layout(None, Some("Device:Missing"));
    assert!(layout.unresolved);
    assert!(layout.pins.is_empty());
}

#[test]
fn sheet_routes_a_wire_between_two_placed_pins() {
    let mut project = project_with(
        vec![component("c1", "R1"), component("c2", "R2")],
        vec![Net {
            name: "N1".into(),
            pins: vec!["c1:2".into(), "c2:1".into()],
        }],
    );
    place(&mut project, "c1", 0.0, 0.0);
    place(&mut project, "c2", 300.0, 0.0);

    let sheet = build_sheet(&project, &graphics());

    assert_eq!(sheet.wires.len(), 1);
    let points = &sheet.wires[0].points;
    // Starts on R1 pin 2 (80, 20) and ends on R2 pin 1 (320, 20).
    assert_eq!(points.first().copied(), Some(Point { x: 80.0, y: 20.0 }));
    assert_eq!(points.last().copied(), Some(Point { x: 320.0, y: 20.0 }));
}

#[test]
fn crossing_wires_of_different_nets_are_allowed() {
    let sheet = sheet_of(
        vec![
            wire("A-1", "A", &[(0.0, 50.0), (200.0, 50.0)]),
            wire("B-1", "B", &[(100.0, 0.0), (100.0, 200.0)]),
        ],
        vec![(0.0, 50.0), (200.0, 50.0), (100.0, 0.0), (100.0, 200.0)],
    );

    let issues = run_sheet_check(&sheet);
    assert!(
        !codes(&issues).contains(&"ERC_WIRE_OVERLAP"),
        "a crossing is not an overlap: {:?}",
        codes(&issues)
    );
}

#[test]
fn wires_of_different_nets_sharing_a_straight_run_are_an_error() {
    let sheet = sheet_of(
        vec![
            wire("A-1", "A", &[(0.0, 50.0), (200.0, 50.0)]),
            wire("B-1", "B", &[(80.0, 50.0), (300.0, 50.0)]),
        ],
        vec![(0.0, 50.0), (200.0, 50.0), (80.0, 50.0), (300.0, 50.0)],
    );

    let issues = run_sheet_check(&sheet);
    let overlap = issues
        .iter()
        .find(|issue| issue.code == "ERC_WIRE_OVERLAP")
        .expect("overlapping run should be reported");
    assert!(overlap.message.contains('A') && overlap.message.contains('B'));
    assert_eq!(overlap.location.as_ref().and_then(|l| l.y), Some(50.0));
}

#[test]
fn parallel_wires_that_stay_apart_are_fine() {
    let sheet = sheet_of(
        vec![
            wire("A-1", "A", &[(0.0, 50.0), (200.0, 50.0)]),
            wire("B-1", "B", &[(0.0, 70.0), (200.0, 70.0)]),
        ],
        vec![(0.0, 50.0), (200.0, 50.0), (0.0, 70.0), (200.0, 70.0)],
    );

    assert!(!codes(&run_sheet_check(&sheet)).contains(&"ERC_WIRE_OVERLAP"));
}

#[test]
fn two_wires_between_the_same_points_are_reported_once() {
    let sheet = sheet_of(
        vec![
            wire("A-1", "A", &[(0.0, 0.0), (100.0, 0.0)]),
            wire("B-1", "B", &[(0.0, 0.0), (100.0, 0.0)]),
        ],
        vec![(0.0, 0.0), (100.0, 0.0)],
    );

    let issues = run_sheet_check(&sheet);
    let duplicates: Vec<_> = issues
        .iter()
        .filter(|issue| issue.code == "ERC_DUPLICATE_WIRE")
        .collect();
    assert_eq!(duplicates.len(), 1);
    assert!(duplicates[0].message.contains("A and B"));
}

#[test]
fn a_wire_end_off_every_pin_is_reported() {
    let sheet = sheet_of(
        vec![wire("A-1", "A", &[(0.0, 0.0), (100.0, 0.0)])],
        vec![(0.0, 0.0)],
    );

    let issues = run_sheet_check(&sheet);
    let dangling: Vec<_> = issues
        .iter()
        .filter(|issue| issue.code == "ERC_DANGLING_WIRE_END")
        .collect();
    assert_eq!(dangling.len(), 1, "only the loose end should be reported");
    assert_eq!(dangling[0].location.as_ref().and_then(|l| l.x), Some(100.0));
}

#[test]
fn a_wire_ending_on_another_wire_of_its_net_is_a_junction() {
    let sheet = sheet_of(
        vec![
            wire("A-1", "A", &[(0.0, 0.0), (200.0, 0.0)]),
            wire("A-2", "A", &[(100.0, 0.0), (100.0, 80.0)]),
        ],
        vec![(0.0, 0.0), (200.0, 0.0), (100.0, 80.0)],
    );

    assert!(!codes(&run_sheet_check(&sheet)).contains(&"ERC_DANGLING_WIRE_END"));
}

#[test]
fn a_wire_cutting_across_a_symbol_is_reported() {
    let mut sheet = sheet_of(
        vec![wire("A-1", "A", &[(-100.0, 30.0), (300.0, 30.0)])],
        vec![(-100.0, 30.0), (300.0, 30.0)],
    );
    sheet.components.push(SheetComponent {
        view_id: "c1".into(),
        id: "c1".into(),
        refdes: "R1".into(),
        layout: component_layout(Some(&two_pin_symbol("Device:R")), Some("Device:R")),
        placement: Some(SymbolPlacement {
            x: 60.0,
            y: 0.0,
            rotation: 0.0,
        }),
        bounds: Some(BoundsBox {
            left: 60.0,
            right: 180.0,
            top: 0.0,
            bottom: 60.0,
        }),
        is_power_port: false,
    });

    let issues = run_sheet_check(&sheet);
    let crossing = issues
        .iter()
        .find(|issue| issue.code == "ERC_WIRE_THROUGH_SYMBOL")
        .expect("a wire crossing the symbol body should be reported");
    assert!(crossing.message.contains("R1"));
}

#[test]
fn a_component_the_library_has_no_symbol_for_is_an_error() {
    let mut project = project_with(vec![component("c1", "R1")], vec![]);
    place(&mut project, "c1", 0.0, 0.0);

    let sheet = build_sheet(&project, &HashMap::new());
    let issues = run_sheet_check(&sheet);

    assert!(codes(&issues).contains(&"ERC_SYMBOL_MISSING"));
}

#[test]
fn a_component_that_is_not_placed_is_reported() {
    let project = project_with(vec![component("c1", "R1")], vec![]);
    let sheet = build_sheet(&project, &graphics());

    assert!(codes(&run_sheet_check(&sheet)).contains(&"ERC_COMPONENT_NOT_PLACED"));
}

#[test]
fn overlapping_symbols_are_reported() {
    let mut project = project_with(vec![component("c1", "R1"), component("c2", "R2")], vec![]);
    place(&mut project, "c1", 0.0, 0.0);
    place(&mut project, "c2", 20.0, 10.0);

    let sheet = build_sheet(&project, &graphics());
    let issues = run_sheet_check(&sheet);

    let overlap = issues
        .iter()
        .find(|issue| issue.code == "ERC_SYMBOL_OVERLAP")
        .expect("symbols on top of each other should be reported");
    assert!(overlap.message.contains("R1") && overlap.message.contains("R2"));
}

#[test]
fn unwired_pins_use_the_symbols_own_pin_numbers() {
    let mut project = project_with(
        vec![component("c1", "R1")],
        vec![Net {
            name: "N1".into(),
            pins: vec!["c1:1".into()],
        }],
    );
    place(&mut project, "c1", 0.0, 0.0);

    let sheet = build_sheet(&project, &graphics());
    let mut context = ValidationContext::default();
    context
        .pin_numbers
        .insert("c1".into(), vec!["1".into(), "2".into()]);

    let mut issues = run_erc_with_context(&project, &context).issues;
    locate_issues(&sheet, &mut issues);

    let unconnected: Vec<_> = issues
        .iter()
        .filter(|issue| issue.code == "ERC_UNCONNECTED_PIN")
        .collect();
    assert_eq!(unconnected.len(), 1, "only pin 2 is open");
    let location = unconnected[0].location.as_ref().expect("located");
    assert_eq!(location.pin.as_deref(), Some("c1:2"));
    // Pin 2 of the symbol, at the placement origin.
    assert_eq!((location.x, location.y), (Some(80.0), Some(20.0)));
}

#[test]
fn netlist_issues_without_geometry_keep_their_reference() {
    let project = project_with(vec![component("c1", "R1")], vec![]);
    let sheet = build_sheet(&project, &graphics());

    let mut issues = vec![ValidationIssue {
        detail: None,
        code: "ERC_UNCONNECTED_COMPONENT".into(),
        severity: core_rs::ValidationSeverity::Warning,
        message: "R1 is not connected".into(),
        hint: None,
        location: Some(IssueLocation::component("c1")),
    }];
    locate_issues(&sheet, &mut issues);

    let location = issues[0].location.as_ref().expect("kept");
    assert_eq!(location.component_id.as_deref(), Some("c1"));
    // Unplaced, so there is nowhere to point at yet.
    assert_eq!(location.x, None);
}

/// A one-pin power port, as `power.kicad_sym` draws one: the pin sits at the
/// origin with no lead, and the glyph hangs below it.
fn power_port_symbol(net: &str) -> SymbolGraphic {
    SymbolGraphic {
        name: format!("power_{}", net.to_lowercase()),
        symbol_name: Some(net.to_string()),
        reference: Some("#PWR".to_string()),
        footprint: None,
        primitives: vec![SymbolPrimitive::Polyline {
            points: vec![[0.0, 0.0], [0.0, -1.27], [1.27, -1.27]],
        }],
        pins: vec![SymbolPin {
            x: 0.0,
            y: 0.0,
            angle: 270.0,
            length: 0.0,
            number: "1".to_string(),
            name: None,
            pin_type: None,
        }],
        units: vec![],
    }
}

fn graphics_with_power() -> HashMap<String, SymbolGraphic> {
    HashMap::from([
        ("Device:R".to_string(), two_pin_symbol("Device:R")),
        ("power_gnd".to_string(), power_port_symbol("GND")),
    ])
}

fn power_component(id: &str, refdes: &str) -> Component {
    Component {
        id: id.to_string(),
        refdes: refdes.to_string(),
        value: "GND".to_string(),
        footprint_ref: None,
        symbol_ref: Some("power_gnd".to_string()),
    }
}

#[test]
fn a_power_port_is_recognised_by_its_designator_not_its_ref() {
    // The regression this guards: a component points at a library id, so the
    // old test for a "power:" prefix on symbol_ref never matched and every rail
    // was drawn as wires.
    let port = power_port_symbol("GND");
    assert!(super::is_power_symbol(Some(&port)));
    assert!(!super::is_power_symbol(Some(&two_pin_symbol("Device:R"))));
    assert!(!super::is_power_symbol(None));
}

#[test]
fn a_power_ports_net_name_survives_slugification() {
    // "+3V3" slugs to "3v3", so the id cannot be the source of the rail name.
    let mut port = power_port_symbol("+3V3");
    port.name = "power_3v3".to_string();
    assert_eq!(super::power_net_name(&port).as_deref(), Some("+3V3"));
}

#[test]
fn a_rail_reaching_a_power_port_is_labelled_at_every_other_pin() {
    let mut project = project_with(
        vec![
            component("c1", "R1"),
            component("c2", "R2"),
            power_component("pwr1", "#PWR01"),
        ],
        vec![Net {
            name: "GND".into(),
            pins: vec!["c1:2".into(), "c2:1".into(), "pwr1:1".into()],
        }],
    );
    place(&mut project, "c1", 0.0, 0.0);
    place(&mut project, "c2", 300.0, 0.0);
    place(&mut project, "pwr1", 600.0, 0.0);

    let sheet = build_sheet(&project, &graphics_with_power());

    // No wire crosses the sheet for the rail...
    assert!(
        sheet.wires.is_empty(),
        "rail drawn as wires: {:?}",
        sheet.wires.len()
    );
    // ...and the two ordinary pins each say what they are on. The port itself
    // is its own label, so it gets none.
    let pins: Vec<&str> = sheet
        .labels
        .iter()
        .map(|label| label.pin.as_str())
        .collect();
    assert_eq!(pins, vec!["c1:2", "c2:1"]);
    assert!(sheet.labels.iter().all(|label| label.net == "GND"));
}

#[test]
fn a_label_leaves_its_pin_along_the_pin() {
    let mut project = project_with(
        vec![component("c1", "R1"), power_component("pwr1", "#PWR01")],
        vec![Net {
            name: "GND".into(),
            pins: vec!["c1:1".into(), "c1:2".into(), "pwr1:1".into()],
        }],
    );
    place(&mut project, "c1", 0.0, 0.0);
    place(&mut project, "pwr1", 400.0, 0.0);

    let sheet = build_sheet(&project, &graphics_with_power());

    let left = sheet
        .labels
        .iter()
        .find(|label| label.pin == "c1:1")
        .expect("pin 1");
    let right = sheet
        .labels
        .iter()
        .find(|label| label.pin == "c1:2")
        .expect("pin 2");
    // Pin 1 points left out of the symbol, pin 2 points right: the stubs run
    // the same way, so neither crosses the body between them.
    assert_eq!((left.dx, left.dy), (-1.0, 0.0));
    assert_eq!((right.dx, right.dy), (1.0, 0.0));
    assert_eq!((left.pin_x, left.pin_y), (20.0, 20.0));
    assert_eq!((left.x, left.y), (20.0 - super::LABEL_STUB, 20.0));
    assert_eq!((right.x, right.y), (80.0 + super::LABEL_STUB, 20.0));
}

#[test]
fn a_net_marked_label_is_drawn_as_labels_without_any_power_port() {
    let mut project = project_with(
        vec![component("c1", "R1"), component("c2", "R2")],
        vec![Net {
            name: "RESET".into(),
            pins: vec!["c1:2".into(), "c2:1".into()],
        }],
    );
    place(&mut project, "c1", 0.0, 0.0);
    place(&mut project, "c2", 300.0, 0.0);

    // Same design, drawn two ways: only the layout differs.
    let wired = build_sheet(&project, &graphics());
    assert_eq!(wired.wires.len(), 1);
    assert!(wired.labels.is_empty());

    project
        .schematic
        .layout
        .label_nets
        .insert("RESET".to_string());
    let labelled = build_sheet(&project, &graphics());
    assert!(labelled.wires.is_empty());
    assert_eq!(labelled.labels.len(), 2);
}

#[test]
fn an_operator_moved_label_keeps_its_position() {
    let mut project = project_with(
        vec![component("c1", "R1"), component("c2", "R2")],
        vec![Net {
            name: "RESET".into(),
            pins: vec!["c1:2".into(), "c2:1".into()],
        }],
    );
    place(&mut project, "c1", 0.0, 0.0);
    place(&mut project, "c2", 300.0, 0.0);
    project
        .schematic
        .layout
        .label_nets
        .insert("RESET".to_string());
    project.schematic.layout.labels.insert(
        "label:RESET:c1:2".to_string(),
        core_rs::WirePoint { x: 140.0, y: -40.0 },
    );

    let sheet = build_sheet(&project, &graphics());

    let moved = sheet
        .labels
        .iter()
        .find(|label| label.pin == "c1:2")
        .expect("labelled");
    assert_eq!((moved.x, moved.y), (140.0, -40.0));
    // The stub still starts on the pin, so the connection stays drawn.
    assert_eq!((moved.pin_x, moved.pin_y), (80.0, 20.0));

    // And it gets there in horizontal and vertical runs. A label dragged off
    // its pin's axis used to be joined by one diagonal line, which is not how a
    // schematic is wired.
    let points = &moved.points;
    assert_eq!(points.first().map(|p| (p.x, p.y)), Some((80.0, 20.0)));
    assert_eq!(points.last().map(|p| (p.x, p.y)), Some((140.0, -40.0)));
    assert!(
        points.len() >= 3,
        "an off-axis label needs a corner: {points:?}"
    );
    for pair in points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        assert!(
            (a.x - b.x).abs() < 1e-9 || (a.y - b.y).abs() < 1e-9,
            "every run of a label stub is axis-aligned, got {a:?} -> {b:?}",
        );
    }
    // The first run leaves along the pin rather than turning on top of it.
    assert_eq!(
        points[0].y, points[1].y,
        "a rightward pin leaves horizontally"
    );
    assert!(
        points[1].x >= 80.0 + crate::sheet::LABEL_STUB,
        "the corner clears the pin",
    );
}

/// A label still sitting where the sheet put it is one straight run — the
/// orthogonal routing must not introduce corners that were never needed.
#[test]
fn an_untouched_label_is_drawn_as_a_single_straight_stub() {
    let mut project = project_with(
        vec![component("c1", "R1"), component("c2", "R2")],
        vec![Net {
            name: "RESET".into(),
            pins: vec!["c1:2".into(), "c2:1".into()],
        }],
    );
    place(&mut project, "c1", 0.0, 0.0);
    place(&mut project, "c2", 300.0, 0.0);
    project
        .schematic
        .layout
        .label_nets
        .insert("RESET".to_string());

    let sheet = build_sheet(&project, &graphics());
    let label = sheet
        .labels
        .iter()
        .find(|label| label.pin == "c1:2")
        .expect("labelled");

    assert_eq!(
        label.points.len(),
        2,
        "no corner is needed: {:?}",
        label.points
    );
    assert_eq!(
        label.points.last().map(|p| (p.x, p.y)),
        Some((label.x, label.y)),
        "the stub ends where the text is anchored",
    );
}

// ── Zoning and readability ───────────────────────────────────────────────

fn wide_symbol(pins: usize) -> SymbolGraphic {
    SymbolGraphic {
        name: "MCU:Big".to_string(),
        symbol_name: Some("Big".to_string()),
        reference: Some("U".to_string()),
        footprint: None,
        primitives: vec![SymbolPrimitive::Rectangle {
            x1: -10.0,
            y1: -10.0,
            x2: 10.0,
            y2: 10.0,
        }],
        pins: (0..pins)
            .map(|index| SymbolPin {
                x: -12.0,
                y: 8.0 - index as f64 * 2.54,
                angle: 0.0,
                length: 2.0,
                number: (index + 1).to_string(),
                name: Some(format!("P{}", index)),
                pin_type: None,
            })
            .collect(),
        units: vec![],
    }
}

fn part(id: &str, refdes: &str, symbol: &str) -> Component {
    Component {
        id: id.to_string(),
        refdes: refdes.to_string(),
        value: String::new(),
        footprint_ref: None,
        symbol_ref: Some(symbol.to_string()),
    }
}

/// A board with the shape every board has: a supply, a chip, its bypass caps,
/// a signal resistor and an outward-facing connector.
fn small_board() -> (Project, HashMap<String, SymbolGraphic>) {
    let graphics = HashMap::from([
        ("Device:R".to_string(), two_pin_symbol("Device:R")),
        ("MCU:Big".to_string(), wide_symbol(12)),
        ("power_gnd".to_string(), power_port_symbol("GND")),
    ]);
    let project = project_with(
        vec![
            part("u1", "U1", "MCU:Big"),
            part("c1", "C1", "Device:R"),
            part("c2", "C2", "Device:R"),
            part("r1", "R1", "Device:R"),
            part("j1", "J1", "Device:R"),
            part("j2", "J2", "Device:R"),
            power_component("pwr1", "#PWR01"),
        ],
        vec![
            Net {
                name: "+3V3".into(),
                pins: vec!["j1:1".into(), "u1:1".into(), "c1:1".into(), "c2:1".into()],
            },
            Net {
                name: "GND".into(),
                pins: vec![
                    "j1:2".into(),
                    "u1:2".into(),
                    "c1:2".into(),
                    "c2:2".into(),
                    "pwr1:1".into(),
                ],
            },
            Net {
                name: "TX".into(),
                pins: vec!["u1:3".into(), "r1:1".into()],
            },
            Net {
                name: "TX_OUT".into(),
                pins: vec!["r1:2".into(), "j2:1".into()],
            },
        ],
    );
    (project, graphics)
}

#[test]
fn the_rails_a_power_port_exists_for_are_recognised_by_name() {
    // Every name here has a port in the library. A rail the library can place
    // but the rules do not know is one drawn as wires across the whole sheet.
    for rail in [
        "GND", "PGND", "AGND", "DGND", "VSSA", "VSS", "VCC", "VDD", "VBUS", "VIN", "VOUT", "VBAT",
        "AVDD", "AVCC", "VM", "+3V3", "-12V",
    ] {
        assert!(
            super::arrange::is_rail_net(rail),
            "{rail} should be treated as a rail"
        );
    }
    for signal in ["MOTOR_U", "ISNS_U_RAW", "REF_MID", "DRV_IN1"] {
        assert!(
            !super::arrange::is_rail_net(signal),
            "{signal} is a signal, not a rail"
        );
    }
}

#[test]
fn each_kind_of_part_lands_in_its_own_zone() {
    let (project, graphics) = small_board();
    let zones = super::arrange::component_zones(&project, &graphics);

    use super::arrange::Zone;
    assert_eq!(zones["u1"], Zone::Ic);
    // Caps with both ends on rails are bypass, not signal.
    assert_eq!(zones["c1"], Zone::Decoupling);
    assert_eq!(zones["c2"], Zone::Decoupling);
    // A connector carrying nothing but rails is the power entry...
    assert_eq!(zones["j1"], Zone::Power);
    // ...one carrying a signal is not.
    assert_eq!(zones["j2"], Zone::Connector);
    assert_eq!(zones["r1"], Zone::Passive);
    assert_eq!(zones["pwr1"], Zone::Power);
}

#[test]
fn small_u_regulator_is_an_ic_but_transistors_remain_passives() {
    use super::arrange::{component_zones, Zone};
    let (mut project, mut graphics) = small_board();
    graphics.insert("regulator".into(), wide_symbol(6));
    graphics.insert("transistor".into(), wide_symbol(3));
    project
        .schematic
        .components
        .push(part("u2", "U2", "regulator"));
    project
        .schematic
        .components
        .push(part("q1", "Q1", "transistor"));
    let zones = component_zones(&project, &graphics);
    assert_eq!(zones["u2"], Zone::Ic);
    assert_eq!(zones["q1"], Zone::Passive);
}

#[test]
fn six_pin_regulator_counts_for_bypass_distance() {
    let (mut project, mut graphics) = small_board();
    graphics.insert("regulator".into(), wide_symbol(6));
    project
        .schematic
        .components
        .push(part("u2", "U2", "regulator"));
    place(&mut project, "u1", 2000.0, 2000.0);
    place(&mut project, "u2", 300.0, 100.0);
    place(&mut project, "c1", 100.0, 100.0);
    place(&mut project, "c2", 100.0, 260.0);
    let codes = readability_codes(&project, &graphics);
    assert!(
        !codes.iter().any(|c| c == "SCH_DECOUPLING_NOT_NEAR_IC"),
        "{codes:?}"
    );
    place(&mut project, "u2", 1500.0, 1500.0);
    assert!(readability_codes(&project, &graphics)
        .iter()
        .any(|c| c == "SCH_DECOUPLING_NOT_NEAR_IC"));
}

#[test]
fn unsigned_voltage_rails_classify_bypass_caps_without_swallowing_control_signals() {
    use super::arrange::{component_zones, is_rail_net, Zone};

    for rail in ["3V3", "1V8", "5V", "12V", " 3v3 "] {
        let (mut project, graphics) = small_board();
        project.schematic.nets[0].name = rail.into();
        let zones = component_zones(&project, &graphics);
        assert!(is_rail_net(rail), "{rail}");
        assert_eq!(zones["c1"], Zone::Decoupling, "{rail}");
        assert_eq!(zones["c2"], Zone::Decoupling, "{rail}");
        assert_eq!(zones["j1"], Zone::Power, "{rail}");
    }
    for signal in ["3V3_EN", "5V_SENSE", "1V8_PGOOD", "V3", "3V3V", "3V3.0"] {
        let (mut project, graphics) = small_board();
        project.schematic.nets[0].name = signal.into();
        let zones = component_zones(&project, &graphics);
        assert!(!is_rail_net(signal), "{signal}");
        assert_eq!(zones["c1"], Zone::Passive, "{signal}");
        assert_eq!(zones["j1"], Zone::Connector, "{signal}");
    }
}

#[test]
fn zones_are_laid_out_left_to_right_without_overlapping() {
    let (project, graphics) = small_board();
    let options = super::arrange::ArrangeOptions {
        replace: true,
        ..Default::default()
    };
    let arranged = super::arrange::arrange(&project, &graphics, &options);

    assert_eq!(
        arranged.placements.len(),
        project.schematic.components.len()
    );

    // Power, then decoupling, then the ICs: the order a reader expects.
    let order: Vec<&str> = arranged.zones.iter().map(|zone| zone.label).collect();
    assert_eq!(
        order,
        vec!["Power", "Decoupling", "ICs", "Passives", "Connectors"]
    );
    for pair in arranged.zones.windows(2) {
        assert!(
            pair[0].right < pair[1].left,
            "{} runs into {}",
            pair[0].label,
            pair[1].label
        );
    }

    // And nothing sits on anything else.
    let mut project = project.clone();
    project.schematic.layout.components = arranged.placements.clone();
    let sheet = build_sheet(&project, &graphics);
    let overlaps: Vec<&ValidationIssue> = run_sheet_check(&sheet)
        .iter()
        .filter(|issue| issue.code == "ERC_SYMBOL_OVERLAP")
        .cloned()
        .collect::<Vec<_>>()
        .leak()
        .iter()
        .collect();
    assert!(overlaps.is_empty(), "{:?}", overlaps);
}

#[test]
fn arranging_again_leaves_placed_parts_alone_and_never_stacks_on_them() {
    let (mut project, graphics) = small_board();
    // U1 was put somewhere by hand, well away from where zoning would put it.
    place(&mut project, "u1", 900.0, 900.0);

    let arranged = super::arrange::arrange(
        &project,
        &graphics,
        &super::arrange::ArrangeOptions::default(),
    );

    assert_eq!(arranged.kept, 1);
    assert_eq!(
        (arranged.placements["u1"].x, arranged.placements["u1"].y),
        (900.0, 900.0)
    );

    let mut project = project.clone();
    project.schematic.layout.components = arranged.placements.clone();
    let sheet = build_sheet(&project, &graphics);
    let overlaps: Vec<String> = run_sheet_check(&sheet)
        .into_iter()
        .filter(|issue| issue.code == "ERC_SYMBOL_OVERLAP")
        .map(|issue| issue.message)
        .collect();
    assert!(overlaps.is_empty(), "{:?}", overlaps);
}

fn readability_codes(project: &Project, graphics: &HashMap<String, SymbolGraphic>) -> Vec<String> {
    let sheet = build_sheet(project, graphics);
    super::check::run_readability_check(project, graphics, &sheet)
        .into_iter()
        .map(|issue| issue.code)
        .collect()
}

#[test]
fn a_rail_with_long_wires_is_reported_and_labelling_it_clears_the_report() {
    let (mut project, graphics) = small_board();
    let arranged = super::arrange::arrange(
        &project,
        &graphics,
        &super::arrange::ArrangeOptions {
            replace: true,
            ..Default::default()
        },
    );
    project.schematic.layout.components = arranged.placements;

    // +3V3 has no power port, so it is still drawn as wires across the sheet.
    assert!(readability_codes(&project, &graphics)
        .iter()
        .any(|code| code == "SCH_NET_SHOULD_BE_LABELED"));

    project
        .schematic
        .layout
        .label_nets
        .insert("+3V3".to_string());
    let sheet = build_sheet(&project, &graphics);
    let still_flagged: Vec<String> =
        super::check::run_readability_check(&project, &graphics, &sheet)
            .into_iter()
            .filter(|issue| issue.code == "SCH_NET_SHOULD_BE_LABELED")
            .map(|issue| issue.message)
            .collect();
    assert!(
        !still_flagged.iter().any(|message| message.contains("+3V3")),
        "labelling the rail should settle it: {still_flagged:?}"
    );
}

#[test]
fn local_rail_and_high_fanout_wires_do_not_require_labels() {
    for name in ["+3V3", "GND", "ENABLE"] {
        let mut project = project_with(
            (1..=6)
                .map(|i| component(&format!("r{i}"), &format!("R{i}")))
                .collect(),
            vec![Net {
                name: name.into(),
                pins: (1..=6).map(|i| format!("r{i}:1")).collect(),
            }],
        );
        // Six local connections on a rail or signal must not be turned into
        // isolated labels just because the global net reaches many pins.
        for i in 1..=6 {
            place(
                &mut project,
                &format!("r{i}"),
                100.0,
                100.0 + i as f64 * 40.0,
            );
        }
        let sheet = build_sheet(&project, &graphics());
        assert_eq!(sheet.wires.len(), 5, "{name}: fixture must contain wires");
        let issues = super::check::run_readability_check(&project, &graphics(), &sheet);
        assert!(
            !issues
                .iter()
                .any(|issue| issue.code == "SCH_NET_SHOULD_BE_LABELED"),
            "{name}: {issues:?}"
        );
    }
}

#[test]
fn a_short_two_pin_signal_is_left_as_a_wire() {
    // The rule has to cut both ways, or it degenerates into "label everything",
    // which is just as hard to read: a reader follows R1-D1 by its shape, and
    // replacing that with two names makes them look both up for nothing.
    let mut project = project_with(
        vec![component("r1", "R1"), component("d1", "D1")],
        vec![Net {
            name: "LED_A".into(),
            pins: vec!["r1:2".into(), "d1:1".into()],
        }],
    );
    place(&mut project, "r1", 100.0, 100.0);
    place(&mut project, "d1", 260.0, 100.0);

    let codes = readability_codes(&project, &graphics());
    assert!(
        !codes.iter().any(|code| code == "SCH_NET_SHOULD_BE_LABELED"),
        "{codes:?}"
    );
}

#[test]
fn a_signal_stretched_across_the_sheet_is_reported_however_few_pins_it_has() {
    let mut project = project_with(
        vec![component("r1", "R1"), component("d1", "D1")],
        vec![Net {
            name: "LED_A".into(),
            pins: vec!["r1:2".into(), "d1:1".into()],
        }],
    );
    place(&mut project, "r1", 100.0, 100.0);
    place(&mut project, "d1", 1400.0, 900.0);

    let codes = readability_codes(&project, &graphics());
    assert!(
        codes.iter().any(|code| code == "SCH_NET_SHOULD_BE_LABELED"),
        "{codes:?}"
    );
}

#[test]
fn a_power_port_wired_to_the_wrong_rail_is_an_error() {
    let (mut project, graphics) = small_board();
    // The GND glyph, moved onto the 3V3 net: the drawing now says one thing and
    // the netlist another.
    for net in project.schematic.nets.iter_mut() {
        net.pins.retain(|pin| pin != "pwr1:1");
    }
    project.schematic.nets[0].pins.push("pwr1:1".into());
    place(&mut project, "pwr1", 0.0, 0.0);

    let codes = readability_codes(&project, &graphics);
    assert!(
        codes
            .iter()
            .any(|code| code == "ERC_POWER_PORT_NET_MISMATCH"),
        "{:?}",
        codes
    );
}

#[test]
fn a_bypass_cap_stranded_across_the_sheet_is_reported() {
    let (mut project, graphics) = small_board();
    let arranged = super::arrange::arrange(
        &project,
        &graphics,
        &super::arrange::ArrangeOptions {
            replace: true,
            ..Default::default()
        },
    );
    project.schematic.layout.components = arranged.placements;

    place(&mut project, "c1", 4000.0, 4000.0);
    assert!(readability_codes(&project, &graphics)
        .iter()
        .any(|code| code == "SCH_DECOUPLING_NOT_NEAR_IC"));
}

#[test]
fn a_functional_block_can_mix_component_roles() {
    let (mut project, graphics) = small_board();
    place(&mut project, "u1", 300.0, 100.0);
    let initial = build_sheet(&project, &graphics);
    let bounds = initial
        .components
        .iter()
        .find(|c| c.id == "u1")
        .unwrap()
        .bounds
        .unwrap();
    // Caps straddle their IC without overlapping it. Their combined role
    // envelope contains the IC; that is a useful block, not a mixing defect.
    place(&mut project, "c1", bounds.left - 150.0, bounds.top - 50.0);
    place(
        &mut project,
        "c2",
        bounds.right + 50.0,
        bounds.bottom + 50.0,
    );
    let sheet = build_sheet(&project, &graphics);
    assert!(!run_sheet_check(&sheet)
        .iter()
        .any(|issue| issue.code == "ERC_SYMBOL_OVERLAP"));
    let codes = readability_codes(&project, &graphics);
    assert!(
        !codes
            .iter()
            .any(|code| code == "SCH_ZONE_MIXED" || code == "SCH_DECOUPLING_NOT_NEAR_IC"),
        "{codes:?}"
    );
}

#[test]
fn an_arranged_sheet_passes_the_placement_rules_it_is_judged_by() {
    // The arranger and the checker have to agree, or the tool that is supposed
    // to produce a clean sheet hands back one the design check complains about,
    // and there is nothing the caller can do about it. This caught exactly that:
    // the decoupling zone was a full zone gap from the ICs, and the rule was
    // measuring centre to centre.
    let (mut project, graphics) = small_board();
    let arranged = super::arrange::arrange(
        &project,
        &graphics,
        &super::arrange::ArrangeOptions {
            replace: true,
            ..Default::default()
        },
    );
    project.schematic.layout.components = arranged.placements;

    let placement_codes: Vec<String> = readability_codes(&project, &graphics)
        .into_iter()
        .filter(|code| code == "SCH_DECOUPLING_NOT_NEAR_IC" || code == "SCH_ZONE_MIXED")
        .collect();
    assert!(placement_codes.is_empty(), "{placement_codes:?}");
}

#[test]
fn a_wire_nowhere_near_a_symbol_is_not_reported_as_crossing_it() {
    // Found on a real board: a 60-unit wire between two passives on the right
    // of the sheet was reported as running across the MCU on the left, because
    // the segment/box clip accepted a segment that leaves the box's slab before
    // it enters it.
    let mut project = project_with(
        vec![
            component("r1", "R1"),
            component("d1", "D1"),
            part("u1", "U1", "MCU:Big"),
        ],
        vec![Net {
            name: "LED_A".into(),
            pins: vec!["r1:2".into(), "d1:2".into()],
        }],
    );
    place(&mut project, "u1", 660.0, 100.0);
    place(&mut project, "r1", 1220.0, 200.0);
    place(&mut project, "d1", 1220.0, 100.0);

    let graphics = HashMap::from([
        ("Device:R".to_string(), two_pin_symbol("Device:R")),
        ("MCU:Big".to_string(), wide_symbol(12)),
    ]);
    let sheet = build_sheet(&project, &graphics);
    let crossings: Vec<String> = run_sheet_check(&sheet)
        .into_iter()
        .filter(|issue| issue.code == "ERC_WIRE_THROUGH_SYMBOL")
        .map(|issue| issue.message)
        .collect();
    assert!(crossings.is_empty(), "{crossings:?}");
}

#[test]
fn a_wire_that_really_does_cut_through_a_symbol_is_still_reported() {
    let mut project = project_with(
        vec![
            component("r1", "R1"),
            component("d1", "D1"),
            part("u1", "U1", "MCU:Big"),
        ],
        vec![Net {
            name: "LED_A".into(),
            pins: vec!["r1:2".into(), "d1:1".into()],
        }],
    );
    // One passive either side of the IC, so the straight run goes through it.
    place(&mut project, "u1", 400.0, 80.0);
    place(&mut project, "r1", 100.0, 200.0);
    place(&mut project, "d1", 900.0, 200.0);

    let graphics = HashMap::from([
        ("Device:R".to_string(), two_pin_symbol("Device:R")),
        ("MCU:Big".to_string(), wide_symbol(12)),
    ]);
    let sheet = build_sheet(&project, &graphics);
    let crossings: Vec<String> = run_sheet_check(&sheet)
        .into_iter()
        .filter(|issue| issue.code == "ERC_WIRE_THROUGH_SYMBOL")
        .map(|issue| issue.message)
        .collect();
    assert_eq!(crossings.len(), 1, "{crossings:?}");
}

// ---- freezing the drawn geometry into the project -------------------------
//
// The editor is moving to wires as figures, with the netlist derived from where
// they run. That needs the geometry to exist first, and existing projects hold
// only which endpoints were joined. These cover the one-time freeze.

#[test]
fn freezing_stores_exactly_the_line_the_sheet_draws() {
    let mut project = project_with(
        vec![component("c1", "R1"), component("c2", "R2")],
        vec![Net {
            name: "N1".into(),
            pins: vec!["c1:2".into(), "c2:1".into()],
        }],
    );
    place(&mut project, "c1", 0.0, 0.0);
    place(&mut project, "c2", 300.0, 0.0);

    let drawn: Vec<Point> = build_sheet(&project, &graphics()).wires[0].points.clone();
    assert!(super::migrate::freeze_wires(&mut project, &graphics()));

    let stored = &project.schematic.layout.wires;
    assert_eq!(stored.len(), 1, "one drawn line, one stored wire");
    let frozen: Vec<Point> = stored[0]
        .points
        .iter()
        .map(|point| Point {
            x: point.x,
            y: point.y,
        })
        .collect();
    assert_eq!(frozen, drawn, "the drawing must not move by a pixel");
    assert!(project.schematic.layout.routes.is_empty());
    assert!(project.schematic.layout.wire_links.is_empty());
    let top = &project.schematic.modules[&project.schematic.top_module_id].layout;
    assert!(top.routes.is_empty());
    assert!(top.wire_links.is_empty());
}

#[test]
fn freezing_preserves_authored_geometry_while_retiring_legacy_links() {
    let mut project = project_with(
        vec![component("c1", "R1"), component("c2", "R2")],
        vec![Net {
            name: "N1".into(),
            pins: vec!["c1:2".into(), "c2:1".into()],
        }],
    );
    place(&mut project, "c1", 0.0, 0.0);
    place(&mut project, "c2", 300.0, 0.0);

    // A line the operator drew by hand, nothing like what the router would pick.
    let drawn_by_hand = vec![core_rs::SchematicWire {
        id: "wire-hand".into(),
        points: vec![
            core_rs::WirePoint { x: 80.0, y: 20.0 },
            core_rs::WirePoint { x: 80.0, y: 400.0 },
            core_rs::WirePoint { x: 320.0, y: 400.0 },
            core_rs::WirePoint { x: 320.0, y: 20.0 },
        ],
    }];
    project.schematic.layout.wires = drawn_by_hand.clone();

    assert!(
        super::migrate::freeze_wires(&mut project, &graphics()),
        "legacy links still have to be retired even when geometry is already present"
    );
    assert_eq!(project.schematic.layout.wires, drawn_by_hand);
    assert!(project.schematic.layout.wire_links.is_empty());
    assert!(!super::migrate::freeze_wires(&mut project, &graphics()));
}

#[test]
fn freezing_turns_legacy_label_stubs_into_labels_and_authored_wires() {
    let mut project = project_with(
        vec![component("c1", "R1"), component("c2", "R2")],
        vec![Net {
            name: "RESET".into(),
            pins: vec!["c1:2".into(), "c2:1".into()],
        }],
    );
    place(&mut project, "c1", 0.0, 0.0);
    place(&mut project, "c2", 300.0, 0.0);
    project
        .schematic
        .layout
        .label_nets
        .insert("RESET".to_string());
    // One moved label and one default stub prove that migration preserves both
    // the exact visible path and the default pin-outward path.
    project.schematic.layout.labels.insert(
        "label:RESET:c1:2".to_string(),
        core_rs::WirePoint { x: 140.0, y: -40.0 },
    );

    assert!(super::migrate::freeze_wires(&mut project, &graphics()));
    let layout = &project.schematic.layout;
    assert!(layout.label_nets.is_empty());
    assert!(layout.labels.keys().all(|key| key.starts_with("netlabel:")));
    assert_eq!(layout.labels.len(), 2);
    assert_eq!(layout.wires.len(), 2);
    assert!(layout
        .wires
        .iter()
        .all(|wire| wire.id.starts_with("legacy-label:")));
    assert!(layout.wires.iter().any(|wire| {
        wire.points
            .last()
            .is_some_and(|point| (point.x, point.y) == (140.0, -40.0))
    }));

    // The former stubs are no longer a second sheet rendering path. They come
    // back as the exact saved wire geometry, so the editor can select/delete
    // either connection like any wire.
    let sheet = build_sheet(&project, &graphics());
    assert!(sheet.labels.is_empty());
    assert_eq!(sheet.wires.len(), 2);
    assert!(!super::migrate::freeze_wires(&mut project, &graphics()));
}

#[test]
fn stored_wire_geometry_is_drawn_as_is_not_rerouted_from_the_netlist() {
    let mut project = project_with(
        vec![component("c1", "R1"), component("c2", "R2")],
        vec![Net {
            name: "SENSE".into(),
            pins: vec!["c1:2".into(), "c2:1".into()],
        }],
    );
    place(&mut project, "c1", 0.0, 0.0);
    place(&mut project, "c2", 300.0, 0.0);
    let sheet = build_sheet(&project, &graphics());
    let left = sheet.pin("c1:2").unwrap();
    let right = sheet.pin("c2:1").unwrap();
    let points = vec![
        core_rs::WirePoint {
            x: left.x,
            y: left.y,
        },
        core_rs::WirePoint {
            x: left.x,
            y: 280.0,
        },
        core_rs::WirePoint {
            x: right.x,
            y: 280.0,
        },
        core_rs::WirePoint {
            x: right.x,
            y: right.y,
        },
    ];
    project.schematic.layout.wires = vec![core_rs::SchematicWire {
        id: "wire-user-route".into(),
        points: points.clone(),
    }];

    let drawn = build_sheet(&project, &graphics());
    assert_eq!(drawn.wires.len(), 1);
    assert_eq!(drawn.wires[0].key, "wire-user-route");
    assert!(drawn.wires[0].authored);
    assert_eq!(
        drawn.wires[0].points,
        points
            .iter()
            .map(|point| Point {
                x: point.x,
                y: point.y
            })
            .collect::<Vec<_>>(),
        "stored points must reach the canvas unchanged"
    );
    assert_eq!(drawn.wires[0].name, "SENSE");
}

#[test]
fn freezing_is_idempotent() {
    let mut project = project_with(
        vec![component("c1", "R1"), component("c2", "R2")],
        vec![Net {
            name: "N1".into(),
            pins: vec!["c1:2".into(), "c2:1".into()],
        }],
    );
    place(&mut project, "c1", 0.0, 0.0);
    place(&mut project, "c2", 300.0, 0.0);

    assert!(super::migrate::freeze_wires(&mut project, &graphics()));
    let once = project.schematic.layout.wires.clone();
    assert!(!super::migrate::freeze_wires(&mut project, &graphics()));
    assert_eq!(project.schematic.layout.wires, once);
}

#[test]
fn a_sheet_with_nothing_drawn_freezes_nothing() {
    let mut project = project_with(vec![component("c1", "R1")], vec![]);
    place(&mut project, "c1", 0.0, 0.0);

    assert!(!super::migrate::freeze_wires(&mut project, &graphics()));
    assert!(project.schematic.layout.wires.is_empty());
}

// ---- reading the netlist off the drawing ----------------------------------

use super::connectivity::{derive_nets, persisted_nets, PlacedLabel};
use std::collections::BTreeSet;

fn drawn(id: &str, points: &[(f64, f64)]) -> core_rs::SchematicWire {
    core_rs::SchematicWire {
        id: id.into(),
        points: points
            .iter()
            .map(|(x, y)| core_rs::WirePoint { x: *x, y: *y })
            .collect(),
    }
}

fn pin_at(token: &str, x: f64, y: f64) -> SheetPin {
    SheetPin {
        token: token.into(),
        x,
        y,
    }
}

/// The pins of each net, as sets, ignoring what the nets are called. This is the
/// part that has to survive: names are settled separately, because adopting a
/// derived netlist must not rename the nets a board's traces are keyed by.
fn partition(nets: &[Net]) -> BTreeSet<BTreeSet<String>> {
    nets.iter()
        .filter(|net| !net.pins.is_empty())
        .map(|net| net.pins.iter().cloned().collect())
        .collect()
}

fn one_net(tokens: &[&str]) -> BTreeSet<BTreeSet<String>> {
    let mut out = BTreeSet::new();
    out.insert(tokens.iter().map(|token| token.to_string()).collect());
    out
}

#[test]
fn a_line_between_two_pins_puts_them_on_one_net() {
    let nets = derive_nets(
        &[pin_at("c1:2", 80.0, 20.0), pin_at("c2:1", 320.0, 20.0)],
        &[drawn("w1", &[(80.0, 20.0), (320.0, 20.0)])],
        &[],
    );
    assert_eq!(partition(&nets), one_net(&["c1:2", "c2:1"]));
}

#[test]
fn two_lines_meeting_end_to_end_are_one_net() {
    let nets = derive_nets(
        &[pin_at("c1:2", 0.0, 0.0), pin_at("c2:1", 200.0, 100.0)],
        &[
            drawn("w1", &[(0.0, 0.0), (100.0, 0.0)]),
            drawn("w2", &[(100.0, 0.0), (200.0, 100.0)]),
        ],
        &[],
    );
    assert_eq!(partition(&nets), one_net(&["c1:2", "c2:1"]));
}

#[test]
fn a_line_ending_on_another_line_joins_it() {
    // A T: the second line stops in the middle of the first.
    let nets = derive_nets(
        &[
            pin_at("c1:1", 0.0, 0.0),
            pin_at("c2:1", 200.0, 0.0),
            pin_at("c3:1", 100.0, 80.0),
        ],
        &[
            drawn("w1", &[(0.0, 0.0), (200.0, 0.0)]),
            drawn("w2", &[(100.0, 0.0), (100.0, 80.0)]),
        ],
        &[],
    );
    assert_eq!(partition(&nets), one_net(&["c1:1", "c2:1", "c3:1"]));
}

#[test]
fn two_lines_merely_crossing_are_two_nets() {
    // An X: neither line ends on the other. On paper this reads as one passing
    // over the other, and it has to read the same here — a schematic that
    // connects things at a crossing is unreadable.
    let nets = derive_nets(
        &[
            pin_at("c1:1", 0.0, 50.0),
            pin_at("c2:1", 200.0, 50.0),
            pin_at("c3:1", 100.0, 0.0),
            pin_at("c4:1", 100.0, 200.0),
        ],
        &[
            drawn("w1", &[(0.0, 50.0), (200.0, 50.0)]),
            drawn("w2", &[(100.0, 0.0), (100.0, 200.0)]),
        ],
        &[],
    );
    let mut expected = BTreeSet::new();
    expected.insert(
        ["c1:1".to_string(), "c2:1".to_string()]
            .into_iter()
            .collect(),
    );
    expected.insert(
        ["c3:1".to_string(), "c4:1".to_string()]
            .into_iter()
            .collect(),
    );
    assert_eq!(partition(&nets), expected);
}

#[test]
fn a_following_wire_end_crossing_a_through_wire_does_not_join_it() {
    // This is the shape made when a component is dragged with one of its
    // attached wire ends. The moving pin and its endpoint land on another
    // wire's run. It must remain a crossing: the moved component keeps its
    // wire, but the net it crossed is not silently shorted.
    let nets = derive_nets(
        &[
            pin_at("left:1", 0.0, 100.0),
            pin_at("right:1", 200.0, 100.0),
            pin_at("moved:1", 100.0, 0.0),
            pin_at("moved:2", 100.0, 100.0),
        ],
        &[
            drawn("through", &[(0.0, 100.0), (200.0, 100.0)]),
            drawn("following", &[(100.0, 0.0), (100.0, 100.0)]),
        ],
        &[],
    );
    let mut expected = BTreeSet::new();
    expected.insert(
        ["left:1".to_string(), "right:1".to_string()]
            .into_iter()
            .collect(),
    );
    expected.insert(
        ["moved:1".to_string(), "moved:2".to_string()]
            .into_iter()
            .collect(),
    );
    assert_eq!(partition(&nets), expected);
}

#[test]
fn a_line_drawn_over_a_pin_connects_it() {
    // The pin sits part-way along the run rather than at either end.
    let nets = derive_nets(
        &[
            pin_at("c1:1", 0.0, 0.0),
            pin_at("c2:1", 100.0, 0.0),
            pin_at("c3:1", 200.0, 0.0),
        ],
        &[drawn("w1", &[(0.0, 0.0), (200.0, 0.0)])],
        &[],
    );
    assert_eq!(partition(&nets), one_net(&["c1:1", "c2:1", "c3:1"]));
}

#[test]
fn the_same_name_in_two_places_is_one_net_without_a_line() {
    let nets = derive_nets(
        &[pin_at("c1:1", 0.0, 0.0), pin_at("c2:1", 500.0, 400.0)],
        &[],
        &[
            PlacedLabel {
                net: "VCC".into(),
                at: Point { x: 0.0, y: 0.0 },
            },
            PlacedLabel {
                net: "VCC".into(),
                at: Point { x: 500.0, y: 400.0 },
            },
        ],
    );
    assert_eq!(partition(&nets), one_net(&["c1:1", "c2:1"]));
    assert_eq!(
        nets.iter().map(|net| net.name.as_str()).collect::<Vec<_>>(),
        vec!["VCC"]
    );
}

#[test]
fn a_name_on_the_net_is_the_nets_name() {
    let named = derive_nets(
        &[pin_at("c1:2", 80.0, 20.0), pin_at("c2:1", 320.0, 20.0)],
        &[drawn("w1", &[(80.0, 20.0), (320.0, 20.0)])],
        &[PlacedLabel {
            net: "SDA".into(),
            at: Point { x: 200.0, y: 20.0 },
        }],
    );
    assert_eq!(named[0].name, "SDA");

    // Without one the name is derived from the drawing, so the same sheet always
    // reads as the same netlist.
    let unnamed = derive_nets(
        &[pin_at("c1:2", 80.0, 20.0), pin_at("c2:1", 320.0, 20.0)],
        &[drawn("w1", &[(80.0, 20.0), (320.0, 20.0)])],
        &[],
    );
    assert_eq!(unnamed[0].name, "Net-(c1-2)");
}

#[test]
fn adopting_geometry_preserves_an_existing_board_net_name() {
    let pins = [pin_at("c1:2", 80.0, 20.0), pin_at("c2:1", 320.0, 20.0)];
    let wires = [drawn("w1", &[(80.0, 20.0), (320.0, 20.0)])];
    let nets = persisted_nets(
        &pins,
        &wires,
        &[],
        &[Net {
            name: "SENSOR_IN".into(),
            pins: vec!["c1:2".into(), "c2:1".into()],
        }],
    );

    assert_eq!(nets.len(), 1);
    assert_eq!(nets[0].name, "SENSOR_IN");
}

#[test]
fn adopting_a_dangling_wire_leaves_the_pin_off_the_netlist() {
    let nets = persisted_nets(
        &[pin_at("c1:2", 80.0, 20.0)],
        &[drawn("w1", &[(80.0, 20.0), (200.0, 20.0)])],
        &[],
        &[],
    );

    assert!(
        nets.is_empty(),
        "the loose end is geometry, not a one-pin net"
    );
}

#[test]
fn a_drawn_label_renames_the_geometry_even_when_a_legacy_name_exists() {
    let pins = [pin_at("c1:2", 80.0, 20.0), pin_at("c2:1", 320.0, 20.0)];
    let wires = [drawn("w1", &[(80.0, 20.0), (320.0, 20.0)])];
    let nets = persisted_nets(
        &pins,
        &wires,
        &[PlacedLabel {
            net: "SDA".into(),
            at: Point { x: 200.0, y: 20.0 },
        }],
        &[Net {
            name: "NET1".into(),
            pins: vec!["c1:2".into(), "c2:1".into()],
        }],
    );

    assert_eq!(nets[0].name, "SDA");
}

#[test]
fn what_the_project_stores_and_what_the_drawing_says_agree() {
    // The check that decides whether the netlist can be derived at all: freeze a
    // project's drawn lines, read the netlist back off them, and see the same
    // pins on the same nets.
    let mut project = project_with(
        vec![
            component("c1", "R1"),
            component("c2", "R2"),
            component("c3", "R3"),
        ],
        vec![
            Net {
                name: "N1".into(),
                pins: vec!["c1:2".into(), "c2:1".into()],
            },
            Net {
                name: "N2".into(),
                pins: vec!["c2:2".into(), "c3:1".into()],
            },
        ],
    );
    place(&mut project, "c1", 0.0, 0.0);
    place(&mut project, "c2", 300.0, 0.0);
    place(&mut project, "c3", 600.0, 0.0);

    let sheet = build_sheet(&project, &graphics());
    assert!(super::migrate::freeze_wires(&mut project, &graphics()));

    let derived = derive_nets(&sheet.pins, &project.schematic.layout.wires, &[]);

    // Every net the project stored is read back off the drawing, pin for pin.
    let joined: BTreeSet<BTreeSet<String>> = partition(&derived)
        .into_iter()
        .filter(|pins| pins.len() > 1)
        .collect();
    assert_eq!(joined, partition(&project.schematic.nets));

    // And the drawing says more than the project stored: a pin joined to
    // nothing is on a net of its own, the way KiCad gives every pin a net. The
    // stored model simply had no entry for those, which is why adopting this
    // (G3) has to decide what ERC's dangling-pin rule reads.
    let alone: BTreeSet<BTreeSet<String>> = partition(&derived)
        .into_iter()
        .filter(|pins| pins.len() == 1)
        .flatten()
        .map(|pin| [pin].into_iter().collect())
        .collect();
    assert_eq!(
        alone,
        ["c1:1", "c3:2"]
            .into_iter()
            .map(|pin| [pin.to_string()].into_iter().collect())
            .collect::<BTreeSet<BTreeSet<String>>>()
    );
}

#[test]
fn functional_blocks_keep_mixed_roles_together_and_preserve_placed_parts() {
    use super::functional::{arrange_functional, FunctionalBlock};
    let (mut project, graphics) = small_board();
    let blocks = vec![
        FunctionalBlock {
            name: "Power".into(),
            component_ids: vec!["j1".into(), "pwr1".into()],
        },
        FunctionalBlock {
            name: "Control".into(),
            component_ids: vec![
                "u1".into(),
                "c1".into(),
                "c2".into(),
                "r1".into(),
                "j2".into(),
            ],
        },
    ];
    let options = super::arrange::ArrangeOptions::default();
    let arranged = arrange_functional(&project, &graphics, &options, &blocks).unwrap();
    assert_eq!(arranged.blocks.len(), 2);
    assert!(arranged.zones.is_empty());
    project.schematic.layout.components = arranged.placements;
    let sheet = build_sheet(&project, &graphics);
    assert!(!run_sheet_check(&sheet)
        .iter()
        .any(|issue| issue.code == "ERC_SYMBOL_OVERLAP"));
    for block in &arranged.blocks {
        for id in &block.component_ids {
            let p = &project.schematic.layout.components[id];
            assert!(
                p.x >= block.left && p.x <= block.right && p.y >= block.top && p.y <= block.bottom
            );
        }
    }
    // A second call must not rearrange authored placement.
    project
        .schematic
        .layout
        .components
        .get_mut("j1")
        .unwrap()
        .rotation = 90.0;
    let before = serde_json::to_value(&project.schematic.layout.components).unwrap();
    let again = arrange_functional(&project, &graphics, &options, &blocks).unwrap();
    assert_eq!(again.kept, 7);
    assert_eq!(serde_json::to_value(&again.placements).unwrap(), before);
}

#[test]
fn functional_blocks_reject_missing_duplicate_and_unknown_components() {
    use super::functional::{arrange_functional, FunctionalBlock};
    let project = project_with(vec![component("r1", "R1"), component("r2", "R2")], vec![]);
    let options = super::arrange::ArrangeOptions::default();
    for ids in [vec!["r1"], vec!["r1", "r1", "r2"], vec!["r1", "missing"]] {
        let blocks = [FunctionalBlock {
            name: "Filter".into(),
            component_ids: ids.into_iter().map(String::from).collect(),
        }];
        assert!(arrange_functional(&project, &graphics(), &options, &blocks).is_err());
    }
    assert!(project.schematic.layout.components.is_empty());
}

#[test]
fn functional_blocks_wrap_at_page_width_and_avoid_rotated_existing_parts() {
    use super::functional::{arrange_functional, FunctionalBlock};
    let mut project = project_with(
        (1..=6)
            .map(|i| component(&format!("r{i}"), &format!("R{i}")))
            .collect(),
        vec![],
    );
    project.schematic.layout.page = Some(core_rs::SchematicPage {
        name: "Small".into(),
        width_mm: 80.0,
        height_mm: 210.0,
    });
    place(&mut project, "r1", 100.0, 100.0);
    project
        .schematic
        .layout
        .components
        .get_mut("r1")
        .unwrap()
        .rotation = 90.0;
    let blocks: Vec<_> = (1..=3)
        .map(|i| FunctionalBlock {
            name: format!("Function {i}"),
            component_ids: vec![format!("r{}", i * 2 - 1), format!("r{}", i * 2)],
        })
        .collect();
    let arranged = arrange_functional(&project, &graphics(), &Default::default(), &blocks).unwrap();
    assert_eq!(arranged.kept, 1);
    assert!(arranged.blocks[2].top > arranged.blocks[1].top);
    project.schematic.layout.components = arranged.placements;
    let issues = run_sheet_check(&build_sheet(&project, &graphics()));
    assert!(
        !issues.iter().any(|i| i.code == "ERC_SYMBOL_OVERLAP"),
        "{issues:?}"
    );
}

#[test]
fn page_complexity_counts_unplaced_parts_and_is_not_hidden_by_labels() {
    let mut project = project_with(
        (1..=41)
            .map(|i| component(&format!("r{i}"), &format!("R{i}")))
            .collect(),
        vec![],
    );
    let codes = readability_codes(&project, &graphics());
    assert!(codes.iter().any(|code| code == "SCH_SHEET_COMPLEXITY"));
    project.schematic.layout.label_nets.insert("GND".into());
    assert!(readability_codes(&project, &graphics())
        .iter()
        .any(|c| c == "SCH_SHEET_COMPLEXITY"));
    project.schematic.components.pop();
    assert!(!readability_codes(&project, &graphics())
        .iter()
        .any(|c| c == "SCH_SHEET_COMPLEXITY"));
}

#[test]
fn page_boundary_check_uses_paper_dimensions_and_respects_unbounded_sheets() {
    let mut project = project_with(vec![component("r1", "R1")], vec![]);
    place(&mut project, "r1", 100.0, 100.0);
    assert!(!readability_codes(&project, &graphics())
        .iter()
        .any(|c| c == "SCH_DRAWING_OUTSIDE_PAGE"));
    place(&mut project, "r1", 4000.0, 100.0);
    assert!(readability_codes(&project, &graphics())
        .iter()
        .any(|c| c == "SCH_DRAWING_OUTSIDE_PAGE"));
    project.schematic.layout.page = None;
    assert!(!readability_codes(&project, &graphics())
        .iter()
        .any(|c| c == "SCH_DRAWING_OUTSIDE_PAGE"));
}

#[test]
fn page_complexity_also_reviews_high_pin_count_on_a_small_component_count() {
    let project = project_with(vec![part("u1", "U1", "MCU:Big")], vec![]);
    let graphics = HashMap::from([("MCU:Big".to_string(), wide_symbol(201))]);
    assert!(readability_codes(&project, &graphics)
        .iter()
        .any(|c| c == "SCH_SHEET_COMPLEXITY"));
}

#[test]
fn review_wire_names_follow_pinless_trunks_without_joining_crossings() {
    use super::connectivity::resolved_wire_names;
    let pins = vec![
        pin_at("a:1", 0.0, 40.0),
        pin_at("b:1", 100.0, 40.0),
        pin_at("c:1", 50.0, -40.0),
        pin_at("d:1", 50.0, 60.0),
    ];
    let wires = vec![
        drawn("trunk", &[(-20.0, 0.0), (120.0, 0.0)]),
        drawn("a", &[(0.0, 40.0), (0.0, 0.0)]),
        drawn("b", &[(100.0, 40.0), (100.0, 0.0)]),
        drawn("cross", &[(50.0, -40.0), (50.0, 60.0)]),
    ];
    let previous = vec![
        Net {
            name: "A".into(),
            pins: vec!["a:1".into(), "b:1".into()],
        },
        Net {
            name: "B".into(),
            pins: vec!["c:1".into(), "d:1".into()],
        },
    ];
    assert_eq!(
        resolved_wire_names(&pins, &wires, &[], &previous),
        vec!["A", "A", "A", "B"]
    );
    let names = resolved_wire_names(&pins, &wires, &[], &previous);
    let sheet = sheet_of(
        wires
            .iter()
            .zip(names)
            .map(|(w, name)| {
                wire(
                    &w.id,
                    &name,
                    &w.points.iter().map(|p| (p.x, p.y)).collect::<Vec<_>>(),
                )
            })
            .collect(),
        vec![],
    );
    let dto = super::sheet_dto(&sheet);
    assert_eq!(
        dto.junctions.len(),
        2,
        "both branches on a pinless trunk get junction dots"
    );
    assert!(
        !dto.junctions.iter().any(|j| (j.x - 50.0).abs() < 0.5),
        "foreign mid/mid crossing must have no dot"
    );
}

#[test]
fn review_near_miss_pin_still_reports_dangling_end() {
    let sheet = sheet_of(
        vec![wire("a", "A", &[(0.0, 0.0), (99.0, 0.0)])],
        vec![(0.0, 0.0), (100.0, 0.0)],
    );
    assert_eq!(
        run_sheet_check(&sheet)
            .iter()
            .filter(|i| i.code == "ERC_DANGLING_WIRE_END")
            .count(),
        1
    );
}
