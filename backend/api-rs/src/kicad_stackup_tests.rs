//! Physical stackup: KiCad import, the fabrication gate, and the Gerber job
//! file that carries it to the fabricator.
use crate::ComponentFootprint;
use core_rs::{Project, StackupLayerKind};
use std::collections::HashMap;

fn library(project: &Project) -> HashMap<String, ComponentFootprint> {
    project
        .library
        .footprints
        .iter()
        .map(|(id, fp)| {
            (
                id.clone(),
                ComponentFootprint {
                    // The server's own parser, so checks see what the live API sees.
                    footprint_model: Some(crate::footprint_model_from_json(fp).unwrap()),
                    ..Default::default()
                },
            )
        })
        .collect()
}

fn dielectric(name: &str, kind: &str, t: f64, extra: &str) -> String {
    format!(
        r#"(layer "{name}" (type "{kind}") (thickness {t}) (material "FR4") (epsilon_r 4.1) (loss_tangent 0.02){extra})"#
    )
}

/// A 4-layer board; `middle` is the core between In1 and In2.
fn board(middle: &str, finish: &str) -> String {
    format!(
        r#"(kicad_pcb (version 20260206) (generator "pcbnew") (general (thickness 1.6))
      (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
      (setup (stackup
        (layer "F.SilkS" (type "Top Silk Screen"))
        (layer "F.Mask" (type "Top Solder Mask") (thickness 0.01))
        (layer "F.Cu" (type "copper") (thickness 0.035))
        {}
        (layer "In1.Cu" (type "copper") (thickness 0.035))
        {middle}
        (layer "In2.Cu" (type "copper") (thickness 0.035))
        {}
        (layer "B.Cu" (type "copper") (thickness 0.035))
        (layer "B.Mask" (type "Bottom Solder Mask") (thickness 0.01))
        {finish}))
      (gr_rect (start 0 0) (end 40 30) (stroke (width 0.1) (type default)) (fill none) (layer "Edge.Cuts"))
      (via (at 10 10) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net "A")))"#,
        dielectric("dielectric 1", "prepreg", 0.2104, ""),
        dielectric("dielectric 3", "prepreg", 0.2104, ""),
    )
}

fn core() -> String {
    dielectric("dielectric 2", "core", 1.0392, "")
}

fn findings(p: &Project) -> Vec<(String, bool)> {
    p.import_report
        .as_ref()
        .unwrap()
        .findings
        .iter()
        .map(|f| (f.code.clone(), f.blocks_fabrication))
        .collect()
}

#[test]
fn a_kicad_stackup_imports_layer_by_layer_and_survives_save_and_reload() {
    let p = crate::kicad_import::read_with_text(&board(
        &core(),
        r#"(copper_finish "ENIG") (dielectric_constraints yes) (edge_connector bevelled)"#,
    ))
    .unwrap();
    let s = p.board.stackup.as_ref().expect("stackup");
    assert_eq!(s.layers.len(), 10);
    assert_eq!(
        s.copper()
            .map(|l| l.copper_layer.clone().unwrap())
            .collect::<Vec<_>>(),
        core_rs::copper_layer_names(4)
    );
    assert_eq!(s.layers[5].kind, StackupLayerKind::Core);
    assert_eq!(
        (s.layers[5].epsilon_r, s.layers[5].material.as_deref()),
        (Some(4.1), Some("FR4"))
    );
    assert_eq!(
        (
            s.copper_finish.as_deref(),
            s.impedance_controlled,
            s.edge_connector_bevelled
        ),
        (Some("ENIG"), true, true)
    );
    assert!((s.laminated_thickness_mm() - 1.6).abs() < 1e-9);
    assert!(s.problems(4).is_empty());
    assert!(findings(&p).contains(&("PHYSICAL_STACKUP_IMPORTED".into(), false)));
    let reloaded: Project = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
    assert_eq!(reloaded.board.stackup, p.board.stackup);
}

#[test]
fn dielectric_sublayers_are_not_approximated() {
    let split = dielectric(
        "dielectric 2",
        "core",
        0.5,
        r#" addsublayer (thickness 0.565) (material "FR4") (epsilon_r 4.5)"#,
    );
    let p = crate::kicad_import::read_with_text(&board(&split, "")).unwrap();
    assert!(p.board.stackup.is_none());
    assert!(findings(&p).contains(&("PHYSICAL_STACKUP_UNSUPPORTED".into(), true)));
    assert!(crate::common::fabrication_gate::configuration_issues(&p)
        .iter()
        .any(|i| i.code == "MFG_IMPORT_INCOMPLETE" && i.message.contains("addsublayer")));
}

#[test]
fn a_stackup_that_no_longer_matches_the_layer_count_blocks_fabrication() {
    let mut p = crate::kicad_import::read_with_text(&board(&core(), "")).unwrap();
    assert!(!crate::common::fabrication_gate::configuration_issues(&p)
        .iter()
        .any(|i| i.code == "MFG_STACKUP_INVALID"));
    p.board.layer_count = 6;
    let issue = crate::common::fabrication_gate::configuration_issues(&p)
        .into_iter()
        .find(|i| i.code == "MFG_STACKUP_INVALID")
        .unwrap();
    assert!(issue.message.contains("do not match"), "{}", issue.message);
}

#[test]
fn the_gerber_job_file_carries_the_stackup_and_every_file_function() {
    let p = crate::kicad_import::read_with_text(&board(
        &core(),
        r#"(copper_finish "ENIG") (edge_connector yes)"#,
    ))
    .unwrap();
    let files = crate::export::generate_gerber_files(&p, &library(&p));
    let job: serde_json::Value =
        serde_json::from_str(&files[&format!("{}-job.gbrjob", p.id)]).unwrap();
    let general = &job["GeneralSpecs"];
    assert_eq!(
        (
            general["LayerNumber"].as_u64(),
            general["BoardThickness"].as_f64()
        ),
        (Some(4), Some(1.6))
    );
    assert_eq!(
        (general["Size"]["X"].as_f64(), general["Size"]["Y"].as_f64()),
        (Some(40.1), Some(30.1))
    );
    assert_eq!(
        (
            general["Finish"].as_str(),
            general["EdgeConnectorBevelled"].as_bool()
        ),
        (Some("ENIG"), Some(false))
    );
    assert!(general.get("ImpedanceControlled").is_none());
    let stack = job["MaterialStackup"].as_array().unwrap();
    let names: Vec<_> = stack.iter().map(|l| l["Name"].as_str().unwrap()).collect();
    assert_eq!(
        names[..4],
        ["Top Silk Screen", "Top Solder Mask", "F.Cu", "F.Cu/In1.Cu"]
    );
    // εr is a fabrication commitment only on an impedance-controlled stackup.
    assert!(stack[3].get("DielectricConstant").is_none());
    assert!(stack[5]["Notes"].as_str().unwrap().ends_with("core"));
    // Every Gerber and drill file is listed with its X2 function.
    let listed: Vec<_> = job["FilesAttributes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["Path"].as_str().unwrap().to_string())
        .collect();
    for name in files.keys().filter(|n| !n.ends_with(".gbrjob")) {
        assert!(listed.contains(name), "{name} missing from the job file");
    }
    // Identical boards give byte-identical job files (no creation date).
    assert_eq!(
        files,
        crate::export::generate_gerber_files(&p, &library(&p))
    );
    // A board without a stackup keeps its previous file set.
    let mut bare = p.clone();
    bare.board.stackup = None;
    assert!(
        !crate::export::generate_gerber_files(&bare, &library(&bare))
            .keys()
            .any(|n| n.ends_with(".gbrjob"))
    );
}

#[test]
fn impedance_controlled_stackups_state_their_dielectric_constants() {
    let p = crate::kicad_import::read_with_text(&board(&core(), "(dielectric_constraints yes)"))
        .unwrap();
    let files = crate::export::generate_gerber_files(&p, &library(&p));
    let job: serde_json::Value =
        serde_json::from_str(&files[&format!("{}-job.gbrjob", p.id)]).unwrap();
    assert_eq!(
        job["GeneralSpecs"]["ImpedanceControlled"].as_bool(),
        Some(true)
    );
    assert_eq!(
        job["MaterialStackup"][5]["DielectricConstant"].as_f64(),
        Some(4.1)
    );
    assert_eq!(
        job["MaterialStackup"][5]["LossTangent"].as_f64(),
        Some(0.02)
    );
}
