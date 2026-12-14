use super::copper_graphics::*;
use crate::ComponentFootprint;
use core_rs::*;
use serde_json::json;
use std::collections::HashMap;

fn fixture() -> (Project, HashMap<String, ComponentFootprint>) {
    let p = crate::kicad_import::read_with_text(
        r#"(kicad_pcb (version 20171130)
      (net 1 A) (net 2 B)
      (module J (layer F.Cu) (at 10 20) (fp_text reference J1) (fp_text value "0R(Board_Mounted)")
        (pad 1 smd rect (at -1 0) (size 1 1) (layers F.Cu) (net 1 A))
        (pad 2 smd rect (at 1 0) (size 1 1) (layers F.Cu) (net 2 B))
        (fp_line (start -1 0) (end 1 0) (layer F.Cu) (width 0.2))))"#,
    )
    .unwrap();
    let library = p
        .library
        .footprints
        .iter()
        .map(|(id, fp)| {
            (
                id.clone(),
                ComponentFootprint {
                    footprint_model: Some(serde_json::from_value(fp.clone()).unwrap()),
                    ..Default::default()
                },
            )
        })
        .collect();
    (p, library)
}

#[test]
fn copper_graphics_follow_owner_transform_and_survive_archive_and_editor_sync() {
    let (mut p, lib) = fixture();
    let original = resolved(&p, &lib);
    assert_eq!(original.len(), 1);
    assert_eq!(
        [
            original[0].x1,
            original[0].y1,
            original[0].x2,
            original[0].y2
        ],
        [90., 200., 110., 200.]
    );
    assert_eq!(original[0].net_name, None);
    p.board.parts[0].x += 30.;
    p.board.parts[0].y += 40.;
    p.board.parts[0].rotation = 90.;
    let t = resolved(&p, &lib).remove(0);
    assert_eq!([t.x1, t.y1, t.x2, t.y2], [130., 230., 130., 250.]);
    p.board.parts[0].flipped = true;
    p.board.parts[0].layer = "back".into();
    let t = resolved(&p, &lib).remove(0);
    assert_eq!([t.x1, t.y1, t.x2, t.y2], [130., 250., 130., 230.]);
    assert_eq!(t.layer, "back_copper");
    let files = crate::project_archive::project_files(&p).unwrap();
    let loaded = crate::project_archive::files_project(&files).unwrap();
    assert_eq!(loaded.board.copper_graphics, p.board.copper_graphics);
    let mut incoming = p.board.clone();
    incoming.copper_graphics.clear();
    assert!(crate::board_sync::board_sync_operations(&p.board, &incoming).is_empty());
    let model = crate::board::build_board_render_model(&loaded, &lib);
    assert_eq!(
        serde_json::to_value(&model.copper_graphics[0].trace).unwrap(),
        serde_json::to_value(t).unwrap()
    );
}

#[test]
fn unassigned_copper_is_a_real_drc_obstacle_but_never_a_named_net_connection() {
    let (mut p, lib) = fixture();
    let before = serde_json::to_value(super::connectivity::board_connectivity(&p, &lib)).unwrap();
    let id = p.board.copper_graphics[0].id.clone();
    p.board.traces.push(BoardTrace {
        bulge: 0.0,
        id: "crossing".into(),
        layer: "front_copper".into(),
        net_name: Some("foreign".into()),
        width: 2.,
        x1: 100.,
        y1: 190.,
        x2: 100.,
        y2: 210.,
    });
    p.board.vias.push(
        serde_json::from_value(
            json!({"id":"unassigned-via","x":100.,"y":200.,"diameter":3.,"drill":1.}),
        )
        .unwrap(),
    );
    let issues = super::drc::board_copper_drc_uncapped(&p, &lib);
    let short = |kind| {
        issues.iter().any(|i| {
            matches!(i.code.as_str(), "BOARD_COPPER_SHORT" | "BOARD_VIA_SHORT")
                && i.detail
                    .as_ref()
                    .and_then(|d| d.collision.as_ref())
                    .is_some_and(|c| {
                        c.kind == kind && serde_json::to_string(c).unwrap().contains(&id)
                    })
        })
    };
    assert!(short("track_track"));
    assert!(short("track_pad"));
    assert!(short("via_track"));
    assert_eq!(
        before,
        serde_json::to_value(super::connectivity::board_connectivity(&p, &lib)).unwrap()
    );
    let issues = super::fabrication_gate::configuration_issues(&p);
    assert!(issues
        .iter()
        .any(|i| i.code == "MFG_COPPER_GRAPHIC_UNREVIEWED"
            && super::fabrication_gate::blocks_fabrication(i)));
    let mut bad = p.clone();
    bad.board.copper_graphics[0].owner_part_id = "absent".into();
    assert!(validation_issues(&bad)
        .iter()
        .any(|i| i.code == "MFG_COPPER_GRAPHIC_INVALID"));
}

#[test]
fn copper_graphic_export_geometry_is_exact_and_release_stays_blocked() {
    let (p, lib) = fixture();
    let files = crate::export::generate_gerber_files_with_process(&p, &lib, None);
    let mut bare = p.clone();
    bare.board.copper_graphics.clear();
    let old = crate::export::generate_gerber_files_with_process(&bare, &lib, None);
    for (name, file) in &files {
        if name.ends_with(".gtl") {
            assert_eq!(
                file.matches("D01*").count(),
                old[name].matches("D01*").count() + 1
            );
        } else {
            assert_eq!(file, &old[name], "{name}");
        }
    }
    let archive = crate::project_archive::project_files(&p).unwrap();
    let loaded = crate::project_archive::files_project(&archive).unwrap();
    assert_eq!(
        files,
        crate::export::generate_gerber_files_with_process(&loaded, &lib, None)
    );
    let fingerprint = super::imported_zones::board_fingerprint(&p);
    let mut changed = p.clone();
    changed.board.copper_graphics[0].width += 0.1;
    assert_ne!(
        fingerprint,
        super::imported_zones::board_fingerprint(&changed)
    );
    let mut legacy_json = serde_json::to_value(&p).unwrap();
    legacy_json["board"]
        .as_object_mut()
        .unwrap()
        .remove("copper_graphics");
    let legacy: Project = serde_json::from_value(legacy_json).unwrap();
    assert!(legacy.board.copper_graphics.is_empty());
    let id = p.board.copper_graphics[0].id.clone();
    let trace = resolved(&p, &lib).remove(0);
    let mut changed = p.clone();
    let cs:ChangeSet=serde_json::from_value(json!({"id":"collision","author":"test","created_at":"","operations":[{"op":"add_trace","trace":trace}]})).unwrap();
    assert!(apply_changeset(&mut changed, &cs)
        .unwrap_err()
        .to_string()
        .contains(&id));
}

#[test]
fn retained_copper_blocks_router_grid_without_blocking_the_other_side() {
    let (mut p, lib) = fixture();
    p.board.copper_graphics[0].start = [10., 40.];
    p.board.copper_graphics[0].end = [30., 40.];
    let mut bare = p.clone();
    bare.board.copper_graphics.clear();
    let grid = |p: &Project, layer, index| {
        crate::auto_router::build_route_grid(p, &lib, &[], None, layer, index, 2, &[])
    };
    assert!(!grid(&bare, "front_copper", 0).is_blocked_at(100., 230.));
    assert!(grid(&p, "front_copper", 0).is_blocked_at(100., 230.));
    assert!(!grid(&p, "back_copper", 1).is_blocked_at(100., 230.));
}
