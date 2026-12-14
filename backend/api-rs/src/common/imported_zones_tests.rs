use super::imported_zones::*;
use core_rs::{CopperShape, ImportedZoneFill, ImportedZoneFills, Project};
use std::collections::HashMap;

fn rect(x: f64, y: f64, w: f64, h: f64) -> Vec<[f64; 2]> {
    vec![[x, y], [x + w, y], [x + w, y + h], [x, y + h]]
}
fn fixture() -> Project {
    let mut p = Project::new("source-pour");
    p.board.zones.push(serde_json::from_value(serde_json::json!({"id":"zone","layer":"front_copper","net_name":"GND","outline":rect(0.,0.,100.,100.),"clearance":2.,"thermal_relief":true,"spoke_width":7.62})).unwrap());
    let zones = vec![ImportedZoneFill {
        zone_id: "zone".into(),
        priority: 3,
        min_thickness: 2.54,
        thermal_gap: 5.08,
        spoke_width: 7.62,
        pad_connection: "thermal".into(),
        fill_mode: "solid".into(),
        filled: true,
        boundary: vec![CopperShape {
            outline: rect(0., 0., 100., 100.),
            holes: vec![],
        }],
        regions: vec![CopperShape {
            outline: rect(0., 0., 100., 100.),
            holes: vec![rect(20., 20., 60., 60.)],
        }],
        source_definition: "source".into(),
    }];
    p.board.imported_zone_fills = Some(ImportedZoneFills {
        source_sha256: "test".into(),
        engine: "fixture".into(),
        board_fingerprint: board_fingerprint(&p),
        geometry_sha256: geometry_hash(&zones),
        zones,
    });
    p
}

#[test]
fn native_copper_holes_are_shared_by_render_connectivity_and_gerber() {
    let p = fixture();
    let library = HashMap::new();
    assert!(validation_issues(&p).is_empty());
    let model = crate::board::build_board_render_model(&p, &library);
    assert_eq!(model.pours[0].regions.as_ref().unwrap()[0].holes.len(), 1);
    assert!(model.pours[0].spokes.is_empty() && model.pours[0].knockouts.is_empty());
    let regions = super::pour_geometry::resolved_copper_regions(&p, &library);
    assert_eq!(regions.len(), 1);
    assert!(regions[0].contains_anchor(10., 10.));
    assert!(!regions[0].contains_anchor(50., 50.));
    let shapes =
        super::pour_geometry::filled_pour_shapes(&model.pours[0], &|x| x / 10., &|y| y / 10.);
    let area = shapes
        .iter()
        .flatten()
        .map(|r| super::pour_geometry::contour_area2(r))
        .sum::<i128>()
        .abs();
    assert_eq!(area, 2 * 6400 * 1000000);
    let svg = crate::board::render_board_svg(&p, &library).svg;
    assert!(svg.contains("fill-rule=\"evenodd\""));
    let files = crate::export::generate_gerber_files_with_process(&p, &library, None);
    let front = files.iter().find(|(n, _)| n.ends_with(".gtl")).unwrap().1;
    assert_eq!(front.matches("G36*").count(), 2);
    assert!(front.contains("%LPC*%"));
    let mut mirror = p.board.clone();
    mirror.imported_zone_fills = None;
    assert!(crate::board_sync::board_sync_operations(&p.board, &mirror).is_empty());
}

#[test]
fn source_fill_invalidates_on_copper_settings_rules_pads_and_keepouts_but_not_legend() {
    let p = fixture();
    let stale = |p: &Project| {
        assert!(validation_issues(p)
            .iter()
            .any(|i| i.code == "MFG_IMPORTED_ZONE_FILL_STALE"))
    };
    let mut changed = p.clone();
    changed.board.zones[0].spoke_width += 1.;
    stale(&changed);
    let mut changed = p.clone();
    changed.design_rules.min_clearance += 1.;
    stale(&changed);
    let mut changed = p.clone();
    changed.board.vias.push(core_rs::BoardVia {
        id: "v".into(),
        x: 50.,
        y: 50.,
        diameter: 6.,
        drill: 3.,
        net_name: Some("GND".into()),
        stack: None,
    });
    stale(&changed);
    let mut changed = p.clone();
    changed.library.footprints.insert(
        "test".into(),
        serde_json::json!({"width":1,"height":1,"pads":[{"x":1}]}),
    );
    stale(&changed);
    let model = crate::board::build_board_render_model(&changed, &HashMap::new());
    assert!(model.pours[0].fill_stale);
    assert!(model.pours[0].regions.as_ref().unwrap().is_empty());
    assert!(super::pour_geometry::resolved_copper_regions(&changed, &HashMap::new()).is_empty());
    let mut changed = p.clone();
    changed.name = "renamed".into();
    changed.board.traces.push(core_rs::BoardTrace {
        bulge: 0.0,
        id: "legend".into(),
        layer: "front_silkscreen".into(),
        net_name: None,
        width: 2.,
        x1: 1.,
        y1: 1.,
        x2: 5.,
        y2: 1.,
    });
    assert!(valid(&changed));
    changed.board.imported_zone_fills.as_mut().unwrap().zones[0].regions[0]
        .holes
        .clear();
    assert!(validation_issues(&changed)
        .iter()
        .any(|i| i.code == "MFG_IMPORTED_ZONE_FILL_INVALID"));
}

#[test]
fn physical_fingerprint_survives_equivalent_json_number_spellings() {
    let mut p = fixture();
    p.library.footprints.insert(
        "part".into(),
        serde_json::json!({"width":5.0,"height":6.0,"pads":[{"x":-0.0,"width":2.0}]}),
    );
    let before = board_fingerprint(&p);
    p.library.footprints.insert(
        "part".into(),
        serde_json::json!({"width":5,"height":6,"pads":[{"x":0,"width":2}]}),
    );
    assert_eq!(board_fingerprint(&p), before);
}

#[test]
fn zone_drc_respects_holes_islands_and_containment() {
    let p = fixture();
    let a = &p.board.imported_zone_fills.as_ref().unwrap().zones[0].regions;
    let b = vec![CopperShape {
        outline: rect(40., 40., 20., 20.),
        holes: vec![],
    }];
    assert!(!overlaps(a, &b));
    assert!(clearance_gap(a, &b, 3.) > 3.);
    let near = vec![CopperShape {
        outline: rect(21., 40., 10., 10.),
        holes: vec![],
    }];
    assert!((clearance_gap(a, &near, 3.) - 1.).abs() < 1e-9);
    let overlapping = vec![CopperShape {
        outline: rect(19., 40., 10., 10.),
        holes: vec![],
    }];
    assert_eq!(clearance_gap(a, &overlapping, 3.), 0.);
    let nested = vec![CopperShape {
        outline: rect(2., 2., 2., 2.),
        holes: vec![],
    }];
    assert!(overlaps(a, &nested));
}

#[test]
fn board_drc_does_not_confuse_source_boundaries_with_copper() {
    let mut p = fixture();
    p.board.parts.push(serde_json::from_value(serde_json::json!({"id":"part","component_id":"part","refdes":"U1","footprint_ref":"none","x":0,"y":0})).unwrap());
    let mut second = p.board.zones[0].clone();
    second.id = "vcc".into();
    second.net_name = "VCC".into();
    p.board.zones.push(second);
    p.board.keepouts.push(serde_json::from_value(serde_json::json!({"id":"keepout","layers":["front_copper"],"outline":rect(25.,25.,5.,5.),"forbid_pours":true})).unwrap());
    let mut second = p.board.imported_zone_fills.as_ref().unwrap().zones[0].clone();
    second.zone_id = "vcc".into();
    second.priority = 4;
    second.regions = vec![CopperShape {
        outline: rect(40., 40., 20., 20.),
        holes: vec![],
    }];
    p.board
        .imported_zone_fills
        .as_mut()
        .unwrap()
        .zones
        .push(second);
    let rebind = |p: &mut Project| {
        let fingerprint = board_fingerprint(p);
        let s = p.board.imported_zone_fills.as_mut().unwrap();
        s.board_fingerprint = fingerprint;
        s.geometry_sha256 = geometry_hash(&s.zones);
    };
    rebind(&mut p);
    assert!(!super::drc::board_copper_drc(&p, &HashMap::new())
        .iter()
        .any(|i| i.code == "BOARD_ZONE_CLEARANCE"));
    assert!(!super::drc::design_intent_drc(&p, &HashMap::new())
        .iter()
        .any(|i| i.code == "BOARD_KEEPOUT_VIOLATION"));
    p.board.imported_zone_fills.as_mut().unwrap().zones[1].regions[0].outline =
        rect(21., 40., 10., 10.);
    rebind(&mut p);
    assert!(super::drc::board_copper_drc(&p, &HashMap::new())
        .iter()
        .any(|i| i.code == "BOARD_ZONE_CLEARANCE"));
}
