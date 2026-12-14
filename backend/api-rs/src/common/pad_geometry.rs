// HTTP compatibility surface; algorithms live in board-engine-rs.
pub(crate) use board_engine_rs::common::pad_geometry::*;

#[cfg(test)]
mod upstream_audit {
    #[test]
    #[ignore = "real upstream board and KiCad effective-pad polygon audit; set KICAD_IMPORT_BOARD and KICAD_NATIVE_PAD_AUDIT"]
    fn upstream_rotated_pad_contours_match_native_kicad() {
        let source = std::fs::read_to_string(std::env::var("KICAD_IMPORT_BOARD").unwrap()).unwrap();
        let p = crate::kicad_import::read(&source).unwrap();
        let library = p
            .library
            .footprints
            .iter()
            .map(|(k, v)| {
                (
                    k.clone(),
                    crate::ComponentFootprint {
                        footprint_model: crate::footprint_model_from_json(v),
                        ..Default::default()
                    },
                )
            })
            .collect();
        let pads = crate::common::footprint::collect_part_pad_flashes(&p, &library);
        let native: Vec<serde_json::Value> = serde_json::from_str(
            &std::fs::read_to_string(std::env::var("KICAD_NATIVE_PAD_AUDIT").unwrap()).unwrap(),
        )
        .unwrap();
        let mut max_error = 0f64;
        for n in native {
            let x = n["x"].as_f64().unwrap();
            let y = n["y"].as_f64().unwrap();
            let f = &pads
                .iter()
                .find(|(p, _)| {
                    p.refdes == "ANT2" && (p.cx - x).abs() < 0.0001 && (p.cy - y).abs() < 0.0001
                })
                .unwrap()
                .0;
            let c = crate::common::pour_geometry::land_contour(f);
            assert_eq!(c.len(), 4);
            for q in n["corners"].as_array().unwrap() {
                let a = q[0].as_f64().unwrap();
                let b = q[1].as_f64().unwrap();
                let e = c
                    .iter()
                    .map(|p| (p.x as f64 / 1000. - a).hypot(p.y as f64 / 1000. - b))
                    .fold(f64::INFINITY, f64::min);
                max_error = max_error.max(e);
                assert!(e < 0.001, "native mismatch {e}");
            }
        }
        assert_eq!(pads.iter().filter(|(p, _)| p.angle.abs() > 1e-9).count(), 3);
        eprintln!(
            "3 ANT2 rectangles / 12 native corners matched; max fabrication-grid error = {} mm",
            max_error / 10.
        );
    }
}

#[cfg(test)]
mod pipeline_tests {
    #[test]
    fn rotated_land_drives_drc_connectivity_mask_svg_and_gerber() {
        let board = r#"(kicad_pcb (version 20171130) (net 1 P) (net 2 X) (module T:R (at 0 0) (layer F.Cu) (fp_text reference R1) (fp_text value 1k) (pad 1 smd rect (at 0 0 45) (size 2 0.4) (layers F.Cu) (net 1 P))))"#;
        let mut p = crate::kicad_import::read(board).unwrap();
        let library = p
            .library
            .footprints
            .iter()
            .map(|(k, v)| {
                (
                    k.clone(),
                    crate::ComponentFootprint {
                        footprint_model: crate::footprint_model_from_json(v),
                        ..Default::default()
                    },
                )
            })
            .collect();
        let pad = crate::common::footprint::resolve_board_pads(&p, &library).remove(0);
        assert_eq!(pad.angle, 135.);
        assert!(pad.land().point_sdf(7., -7.) < 0.);
        assert!(pad.land().point_sdf(8., 0.) > 2.);
        p.board.traces.push(core_rs::BoardTrace {
            bulge: 0.0,
            id: "probe".into(),
            layer: "front_copper".into(),
            net_name: Some("X".into()),
            x1: 8.,
            y1: 0.,
            x2: 8.,
            y2: 0.5,
            width: 0.2,
        });
        assert!(!crate::common::drc::board_copper_drc(&p, &library)
            .iter()
            .any(|i| i.code == "BOARD_COPPER_SHORT" || i.code == "BOARD_TRACE_PAD_CLEARANCE"));
        p.board.traces[0].x1 = 7.;
        p.board.traces[0].x2 = 7.;
        p.board.traces[0].y1 = -7.;
        p.board.traces[0].y2 = -7.5;
        assert!(crate::common::drc::board_copper_drc(&p, &library)
            .iter()
            .any(|i| i.code == "BOARD_COPPER_SHORT"));
        p.board.traces.clear();
        let model = crate::board::build_board_render_model(&p, &library);
        assert!(matches!(
            &model.mask[0].openings[0],
            crate::board::MaskOpening::Polygon { .. }
        ));
        assert!(crate::board::render_board_svg(&p, &library)
            .svg
            .contains("<polygon"));
        let files = crate::export::generate_gerber_files_with_process(&p, &library, None);
        for end in ["F_Cu.gtl", "F_Mask.gts"] {
            let file = &files[&format!("kicad-import-{end}")];
            assert_eq!(file.matches("G36*").count(), 1);
            assert!(!file.contains("D03*"));
        }
    }
}
