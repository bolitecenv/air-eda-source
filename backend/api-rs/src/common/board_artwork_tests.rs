use super::board_artwork::*;
use crate::{
    board::{build_board_silk, build_project_mask, MaskOpening},
    common::board_graphics::{authored_silk_drc, mask_gap},
};
use core_rs::{BoardText, Project};
use std::collections::HashMap;

fn text(id: &str, layer: &str, hidden: bool) -> BoardText {
    serde_json::from_value(serde_json::json!({
        "id":id,"text":"A","shown_text":"A","layer":layer,"position":[20,20],
        "rotation":90,"size":[10,10],"thickness":0.2,"mirrored":true,"bold":false,
        "italic":false,"hidden":hidden,"horizontal_justify":-1,"vertical_justify":0,
        "role":"user","geometry_engine":"fixture", "strokes":[{"width":0.2,"points":[[20,20],[30,20],[30,30]]}]
    })).unwrap()
}

#[test]
fn overlapping_mask_openings_form_a_union_with_real_islands() {
    let rect = |x, y, w, h| MaskOpening::Rect { x, y, w, h };
    let regions = mask_union(&[rect(0., 0., 10., 10.), rect(5., 0., 10., 10.)]);
    assert_eq!(regions.len(), 1);
    assert!(regions[0].holes.is_empty());
    let area = |ring: &Vec<[f64; 2]>| {
        ring.iter()
            .zip(ring.iter().cycle().skip(1))
            .take(ring.len())
            .map(|(a, b)| a[0] * b[1] - a[1] * b[0])
            .sum::<f64>()
            .abs()
            / 2.
    };
    assert_eq!(area(&regions[0].outline), 150.);
    let ring = mask_union(&[
        rect(0., 0., 10., 2.),
        rect(0., 8., 10., 2.),
        rect(0., 0., 2., 10.),
        rect(8., 0., 2., 10.),
    ]);
    assert_eq!(ring.len(), 1);
    assert_eq!(ring[0].holes.len(), 1);
    assert_eq!(area(&ring[0].outline) - area(&ring[0].holes[0]), 64.);
}

#[test]
fn polygon_mask_clipping_keeps_both_printable_ends_with_clearance() {
    let project = Project::new("mask-clip");
    let mask = vec![crate::board::RenderMask {
        side: "front".into(),
        regions: vec![],
        openings: vec![MaskOpening::Polygon {
            points: vec![[40., 45.], [50., 45.], [50., 55.], [40., 55.]],
        }],
    }];
    let pieces = crate::common::board_graphics::clip_library_silk_segment(
        &project.board,
        &mask,
        "front",
        &[[0., 0.], [100., 0.], [100., 100.], [0., 100.]],
        [[10., 50.], [90., 50.]],
        1.5,
        crate::common::board_graphics::SilkClearances {
            mask: 1.5,
            edge: 2.,
        },
    );
    assert_eq!(pieces.len(), 2);
    assert_eq!(pieces[0][0], [10., 50.]);
    assert_eq!(pieces[1][1], [90., 50.]);
    for piece in pieces {
        assert!(mask_gap(&mask, "front", piece[0], piece[1], 1.5) >= 1.5);
    }
}

#[test]
fn portable_text_and_masks_share_render_drc_export_and_archive_geometry() {
    let mut p = Project::new("artwork");
    p.board.texts = vec![
        text("silk", "front_silkscreen", false),
        text("hidden", "back_silkscreen", true),
        text("mask-text", "back_mask", false),
    ];
    p.board.texts[0].strokes[0].width = 2.;
    p.board.mask_graphics.push(core_rs::BoardMaskGraphic {
        id: "opening".into(),
        side: "front".into(),
        owner_part_id: None,
        points: vec![[19., 19.], [25., 19.], [25., 25.], [19., 25.], [19., 19.]],
        filled: true,
        width: 0.,
    });
    let library = HashMap::new();
    let silk = build_board_silk(&p, &library, &[]);
    assert_eq!(silk.len(), 1);
    assert_eq!(silk[0].points, p.board.texts[0].strokes[0].points);
    let mask = build_project_mask(&p, &library, &[]);
    assert!(mask_gap(&mask, "front", [20., 20.], [30., 20.], 0.2) < 0.);
    assert!(mask_gap(&mask, "back", [20., 20.], [30., 20.], 0.2) < 0.);
    assert!(authored_silk_drc(&p, &library)
        .iter()
        .any(|i| i.code == "BOARD_SILK_MASK_CLEARANCE"));
    assert!(validation_issues(&p).is_empty());
    let files = crate::export::generate_gerber_files_with_process(&p, &library, None);
    let file = |suffix: &str| {
        files
            .iter()
            .find(|(name, _)| name.ends_with(suffix))
            .unwrap()
            .1
    };
    assert!(file(".gto").contains("C,0.2000"));
    assert_eq!(file(".gto").matches("D01*").count(), 2);
    assert!(
        !files.keys().any(|n| n.ends_with(".gbo")),
        "hidden text is retained but never fabricated"
    );
    assert!(file(".gts").contains("G36*"));
    assert!(
        file(".gbs").contains("C,0.0200"),
        "do not thicken imported text to a fallback width"
    );
    let archive = crate::project_archive::project_files(&p).unwrap();
    let loaded = crate::project_archive::files_project(&archive).unwrap();
    assert_eq!(loaded.board.texts, p.board.texts);
    assert_eq!(loaded.board.mask_graphics, p.board.mask_graphics);
    assert_eq!(
        crate::export::generate_gerber_files_with_process(&loaded, &library, None),
        files
    );
    let mut incoming = p.board.clone();
    incoming.mask_graphics.clear();
    assert!(
        crate::board_sync::board_sync_operations(&p.board, &incoming).is_empty(),
        "board mirrors must preserve server-owned mask graphics"
    );
    // Text is editable now: an explicit empty list is a removal, whereas an
    // omitted field is preserved at the HTTP boundary (board_updates tests).
    incoming.texts.clear();
    let operations = crate::board_sync::board_sync_operations(&p.board, &incoming);
    assert!(
        matches!(operations.as_slice(), [core_rs::ChangeSetOperation::SetBoardTexts { texts }] if texts.is_empty())
    );
    p.board.texts[0].strokes.clear();
    assert!(validation_issues(&p)
        .iter()
        .any(|i| i.code == "MFG_ARTWORK_INVALID"));
}

#[test]
fn attached_artwork_follows_live_part_transform_and_side() {
    let mut p=crate::kicad_import::read("(kicad_pcb (module Test (layer F.Cu) (at 10 20) (fp_text reference U1 (at 0 0) (layer F.SilkS)) (pad 1 smd rect (at 0 0) (size 1 1) (layers F.Cu F.Mask))))").unwrap();
    let library = p
        .library
        .footprints
        .iter()
        .map(|(key, value)| {
            (
                key.clone(),
                crate::ComponentFootprint {
                    footprint_ref: Some(key.clone()),
                    footprint_model: crate::footprint_model_from_json(value),
                    ..Default::default()
                },
            )
        })
        .collect();
    let mut t = text("owned", "front_silkscreen", false);
    t.owner_part_id = Some(p.board.parts[0].id.clone());
    let original = text_strokes(&p, &library, &t);
    p.board.parts[0].x += 17.;
    p.board.parts[0].y -= 9.;
    let moved = text_strokes(&p, &library, &t);
    assert_eq!(
        moved[0].points[0],
        [
            original[0].points[0][0] + 17.,
            original[0].points[0][1] - 9.
        ]
    );
    p.board.parts[0].rotation = 90.;
    p.board.parts[0].flipped = true;
    p.board.parts[0].layer = "back".into();
    let g =
        crate::common::footprint::resolve_part_geometry(&p.board.parts[0].footprint_ref, &library)
            .unwrap();
    let xy =
        crate::common::geometry::transform_footprint_point(g.width, g.height, 90., true, 20., 20.);
    assert_eq!(
        text_strokes(&p, &library, &t)[0].points[0],
        [p.board.parts[0].x + xy.0, p.board.parts[0].y + xy.1]
    );
    assert_eq!(
        physical_layer(&p, t.owner_part_id.as_deref(), &t.layer),
        "back_silkscreen"
    );
    t.role = "reference".into();
    t.hidden = true;
    p.board.texts.push(t);
    assert!(
        !crate::board::render_board_svg(&p, &library)
            .svg
            .contains("<text "),
        "native hidden references must not be replaced by invented SVG labels"
    );
    p.board.texts.clear();
    p.board.parts[0].refdes = "<&>".into();
    assert!(crate::board::render_board_svg(&p, &library)
        .svg
        .contains("&lt;&amp;&gt;"));
}
