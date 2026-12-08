//! KiCad project rules (`.kicad_pro`, `.kicad_dru`): what is applied, what
//! blocks fabrication, and the DRC checks the imported rules drive.
use crate::ComponentFootprint;
use core_rs::{Project, ViaKind};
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

const STACKUP: &str = r#"(layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))"#;

fn board(copper: &str) -> String {
    format!(
        r#"(kicad_pcb (version 20260206) (generator "pcbnew") {STACKUP}
      (footprint "T:P" (layer "F.Cu") (at 0 0) (property "Reference" "J1")
        (pad "1" smd rect (at 0 0) (size 0.6 0.6) (layers "F.Cu") (net "A"))
        (pad "2" smd rect (at 10 0) (size 0.6 0.6) (layers "F.Cu") (net "B")))
      {copper})"#
    )
}

fn pro(classes: &str, patterns: &str) -> String {
    format!(
        r#"{{"board":{{"design_settings":{{"rules":{{"min_clearance":0.1,"min_track_width":0.08,"min_hole_clearance":0.2,"min_hole_to_hole":0.25,"min_via_diameter":0.4,"min_through_hole_diameter":0.2,"min_microvia_diameter":0.25,"min_microvia_drill":0.1,"min_via_annular_width":0.07,"min_copper_edge_clearance":0.5,"min_text_height":0.8}},"rule_severities":{{}}}}}},
        "net_settings":{{"classes":[{{"name":"Default","priority":2147483647,"clearance":0.1,"track_width":0.2,"via_diameter":0.5,"via_drill":0.2}}{classes}],"netclass_patterns":[{patterns}]}}}}"#
    )
}

fn codes(p: &Project) -> Vec<(String, bool)> {
    p.import_report
        .as_ref()
        .unwrap()
        .findings
        .iter()
        .map(|f| (f.code.clone(), f.blocks_fabrication))
        .collect()
}

fn drc(p: &Project) -> Vec<core_rs::ValidationIssue> {
    let library = library(p);
    let mut issues = crate::common::drc::board_copper_drc_uncapped(p, &library);
    issues.extend(crate::common::drc::board_manufacturing_drc(p, &library));
    issues
}

fn count(issues: &[core_rs::ValidationIssue], code: &str) -> usize {
    issues.iter().filter(|i| i.code == code).count()
}

#[test]
fn global_custom_width_drives_routing_floor_and_manufacturing_check() {
    let copper = r#"(segment (start 0 0) (end 1 0) (width 0.155) (layer "F.Cu") (net "A"))
        (segment (start 1 0) (end 2 0) (width 0.25) (layer "F.Cu") (net "A"))"#;
    let rules = r#"(version 1) (rule "fabrication" (constraint track_width (min 250um)))"#;
    let p = crate::kicad_import::read_with_project(&board(copper), Some(&pro("", "")), Some(rules))
        .unwrap();
    assert_eq!(p.design_rules.min_track_width, 2.5);
    assert_eq!(p.design_rules.default_track_width, 2.5);
    assert_eq!(count(&drc(&p), "BOARD_TRACK_TOO_THIN"), 1);
    assert!(!codes(&p).contains(&("PROJECT_RULE_UNSUPPORTED".into(), true)));
}

#[test]
fn explicit_custom_width_can_replace_a_preset_but_cannot_lower_an_authored_floor() {
    let rule = r#"(rule "fine" (constraint track_width (min 0.1mm)))"#;
    let p = crate::kicad_import::read_with_project(&board(""), None, Some(rule)).unwrap();
    assert_eq!(p.design_rules.min_track_width, 1.0);
    let pcb = board("").replace("(layers (0", "(setup (trace_min 0.17)) (layers (0");
    for pro in [
        None,
        Some(r#"{"board":{"design_settings":{"rules":{"min_track_width":0}}}}"#),
    ] {
        let p = crate::kicad_import::read_with_project(&pcb, pro, Some(rule)).unwrap();
        assert!((p.design_rules.min_track_width - 1.7).abs() < 1e-9);
        assert!(codes(&p).contains(&("PROJECT_RULE_UNSUPPORTED".into(), true)));
    }
}

#[test]
fn qualified_or_overridden_custom_width_is_not_a_global_minimum() {
    let global = r#"(rule "global" (constraint track_width (min 0.3mm)))"#;
    let scoped =
        r#"(rule "bus" (condition "A.NetClass == 'USB'") (constraint track_width (min 0.1mm)))"#;
    for rules in [
        format!("{global} {scoped}"),
        scoped.to_owned(),
        r#"(rule "front" (layer "F.Cu") (constraint track_width (min 0.3mm)))"#.into(),
        r#"(rule "range" (constraint track_width (min 0.3mm) (max 0.5mm)))"#.into(),
    ] {
        let p =
            crate::kicad_import::read_with_project(&board(""), Some(&pro("", "")), Some(&rules))
                .unwrap();
        assert_eq!(p.design_rules.min_track_width, 0.8);
        assert!(codes(&p).contains(&("PROJECT_RULE_UNSUPPORTED".into(), true)));
    }
}

#[test]
fn project_rules_set_board_minimums_net_classes_and_routing_defaults() {
    let p = crate::kicad_import::read_with_project(
        &board(""),
        Some(&pro(
            r#",{"name":"Fast","priority":0,"clearance":0.2,"track_width":0.1}"#,
            r#"{"netclass":"Fast","pattern":"B*"}"#,
        )),
        None,
    )
    .unwrap();
    let r = &p.design_rules;
    assert_eq!(
        (r.min_clearance, r.min_track_width, r.min_edge_clearance),
        (1.0, 0.8, 5.0)
    );
    assert_eq!(
        (r.min_hole_clearance, r.min_via_hole_clearance),
        (Some(2.0), 2.5)
    );
    assert_eq!(
        (
            r.default_track_width,
            r.default_via_diameter,
            r.default_via_drill
        ),
        (2.0, 5.0, 2.0)
    );
    assert_eq!(r.net_class_value(Some("B"), |c| c.clearance), Some(2.0));
    assert_eq!(r.net_class_value(Some("A"), |c| c.clearance), Some(1.0));
    let micro = r
        .via_size_rules
        .iter()
        .find(|v| v.via_kinds == vec![ViaKind::Micro])
        .unwrap();
    assert_eq!(
        (micro.min_diameter, micro.min_drill),
        (Some(2.5), Some(1.0))
    );
    let found = codes(&p);
    assert!(
        found.contains(&("PROJECT_RULES_IMPORTED".into(), false)),
        "{found:?}"
    );
    assert!(!found
        .iter()
        .any(|(c, _)| c == "PROJECT_RULES_PARTIAL" || c == "PROJECT_RULE_UNSUPPORTED"));
    let settings = p.import_report.unwrap().source_settings.unwrap();
    assert!(settings["project_rules"]["informational"]
        .to_string()
        .contains("min_text_height"));
}

#[test]
fn a_rule_without_an_exact_equivalent_is_kept_and_blocks_fabrication() {
    let dru = r#"(version 1)
# comment
(rule "via ring" (condition "A.Type == 'Via'") (constraint annular_width (min 0.08mm)))
(rule "netclass gap" (condition "A.NetClass == 'Fast'") (constraint clearance (min 0.3mm)))
(rule "outer only" (layer outer) (condition "A.Type == 'Via'") (constraint via_diameter (min 0.5mm)))"#;
    let p =
        crate::kicad_import::read_with_project(&board(""), Some(&pro("", "")), Some(dru)).unwrap();
    let found = codes(&p);
    assert!(
        found.contains(&("PROJECT_RULE_UNSUPPORTED".into(), true)),
        "{found:?}"
    );
    let report = p.import_report.as_ref().unwrap();
    let unsupported =
        report.source_settings.as_ref().unwrap()["project_rules"]["unsupported"].to_string();
    assert!(
        unsupported.contains("netclass gap") && unsupported.contains("outer only"),
        "{unsupported}"
    );
    assert!(!unsupported.contains("via ring"));
    let ring = p
        .design_rules
        .via_size_rules
        .iter()
        .find(|r| r.name == "via ring")
        .unwrap();
    assert_eq!(
        (ring.via_kinds.len(), ring.min_annular_width),
        (0, Some(0.8))
    );
    // Unsupported rules reach the fabrication gate.
    assert!(crate::common::fabrication_gate::configuration_issues(&p)
        .iter()
        .any(
            |i| i.code == "MFG_IMPORT_INCOMPLETE" && i.message.contains("PROJECT_RULE_UNSUPPORTED")
        ));
}

#[test]
fn a_custom_via_to_track_rule_and_net_class_clearance_drive_drc() {
    // Through via (net A, 0.4 mm land) beside a 0.1 mm net-B track on In1.
    let copper = r#"(via (at 5 0) (size 0.4) (drill 0.2) (layers "F.Cu" "B.Cu") (net "A"))
        (segment (start 5.38 -1) (end 5.38 1) (width 0.1) (layer "In1.Cu") (net "B"))"#;
    let rule = r#"(version 1) (rule "via-track" (condition "A.Type == 'Via' && (B.Type == 'Track' || B.Type == 'Arc')") (constraint clearance (min 0.15mm)))"#;
    let plain =
        crate::kicad_import::read_with_project(&board(copper), Some(&pro("", "")), None).unwrap();
    // Land gap 0.38 - 0.2 - 0.05 = 0.13 mm: passes 0.1, fails the 0.15 custom rule.
    assert_eq!(count(&drc(&plain), "BOARD_VIA_TRACK_CLEARANCE"), 0);
    let ruled =
        crate::kicad_import::read_with_project(&board(copper), Some(&pro("", "")), Some(rule))
            .unwrap();
    assert_eq!(ruled.design_rules.min_via_track_clearance, 1.5);
    assert_eq!(count(&drc(&ruled), "BOARD_VIA_TRACK_CLEARANCE"), 1);
    // A 0.2 mm net class on B raises the same pair without any custom rule.
    let classed = crate::kicad_import::read_with_project(
        &board(copper),
        Some(&pro(
            r#",{"name":"Wide","clearance":0.2}"#,
            r#"{"netclass":"Wide","pattern":"B"}"#,
        )),
        None,
    )
    .unwrap();
    let issues = drc(&classed);
    let found = issues
        .iter()
        .find(|i| i.code == "BOARD_VIA_TRACK_CLEARANCE")
        .unwrap();
    let c = found.detail.as_ref().unwrap().collision.as_ref().unwrap();
    assert_eq!(
        (c.required_gap_mm, c.rule.as_deref()),
        (Some(0.2), Some("net_class_clearance"))
    );
}

#[test]
fn hole_clearance_reaches_only_the_layers_a_hole_passes_through() {
    // Microvia F.Cu-In1 (net A, hole 0.1). Net B track 0.19 mm from the hole
    // edge on In1 is a violation; the same track on In2 is not.
    let micro =
        r#"(via micro (at 5 0) (size 0.25) (drill 0.1) (layers "F.Cu" "In1.Cu") (net "A"))"#;
    let track = |layer: &str| {
        format!(r#"(segment (start 5.29 -1) (end 5.29 1) (width 0.1) (layer "{layer}") (net "B"))"#)
    };
    let hit = crate::kicad_import::read_with_project(
        &board(&format!("{micro} {}", track("In1.Cu"))),
        Some(&pro("", "")),
        None,
    )
    .unwrap();
    let issues = drc(&hit);
    assert_eq!(count(&issues, "BOARD_HOLE_CLEARANCE"), 1);
    let c = issues
        .iter()
        .find(|i| i.code == "BOARD_HOLE_CLEARANCE")
        .unwrap()
        .detail
        .as_ref()
        .unwrap()
        .collision
        .clone()
        .unwrap();
    assert!((c.actual_gap_mm - 0.19).abs() < 1e-6, "{}", c.actual_gap_mm);
    let miss = crate::kicad_import::read_with_project(
        &board(&format!("{micro} {}", track("In2.Cu"))),
        Some(&pro("", "")),
        None,
    )
    .unwrap();
    assert_eq!(count(&drc(&miss), "BOARD_HOLE_CLEARANCE"), 0);
    // Without an imported hole rule, native projects are never checked.
    let native =
        crate::kicad_import::read_with_text(&board(&format!("{micro} {}", track("In1.Cu"))))
            .unwrap();
    assert_eq!(count(&drc(&native), "BOARD_HOLE_CLEARANCE"), 0);
}

#[test]
fn via_size_rules_apply_per_via_type() {
    let copper = r#"(via micro (at 5 0) (size 0.22) (drill 0.1) (layers "F.Cu" "In1.Cu") (net "A"))
        (via (at 8 0) (size 0.5) (drill 0.2) (layers "F.Cu" "B.Cu") (net "A"))"#;
    let p =
        crate::kicad_import::read_with_project(&board(copper), Some(&pro("", "")), None).unwrap();
    let issues = drc(&p);
    let sizes: Vec<_> = issues
        .iter()
        .filter(|i| i.code == "BOARD_VIA_SIZE_RULE")
        .map(|i| i.message.clone())
        .collect();
    // 0.22 mm microvia land is below 0.25 mm; its 0.06 mm ring is below 0.07 mm.
    assert_eq!(sizes.len(), 2, "{sizes:?}");
    assert!(sizes.iter().all(|m| m.contains("ki-")));
    assert!(sizes.iter().any(|m| m.contains("board setup: microvia")));
}

#[test]
fn stacked_microvias_meet_with_the_land_size_of_their_shared_layer() {
    // Both nominal 0.3 mm, but only 0.2 mm on the shared In1. Centre 0.35 mm
    // apart: nominal gap 0.05 mm (fails 0.1), real In1 gap 0.15 mm (passes).
    let copper = r#"(via micro (at 5 0) (size 0.3) (drill 0.1) (layers "F.Cu" "In1.Cu") (padstack (mode custom) (layer "In1.Cu" (size 0.2))) (net "A"))
        (via micro (at 5.35 0) (size 0.3) (drill 0.1) (layers "In1.Cu" "In2.Cu") (padstack (mode custom) (layer "In1.Cu" (size 0.2))) (net "B"))"#;
    let p =
        crate::kicad_import::read_with_project(&board(copper), Some(&pro("", "")), None).unwrap();
    let issues = drc(&p);
    assert_eq!(
        count(&issues, "BOARD_VIA_VIA_CLEARANCE"),
        0,
        "{:?}",
        issues.iter().map(|i| &i.message).collect::<Vec<_>>()
    );
}

#[test]
fn rules_are_applied_before_native_zone_fills_are_fingerprinted() {
    let source = include_str!("../fixtures/docker-smoke.kicad_pcb");
    let p = crate::kicad_import::read_with_project(source, Some(&pro("", "")), None).unwrap();
    assert_eq!(p.design_rules.min_clearance, 1.0);
    assert!(crate::common::imported_zones::valid(&p));
    assert!(!crate::common::fabrication_gate::configuration_issues(&p)
        .iter()
        .any(|i| i.code == "MFG_IMPORTED_ZONE_FILL_STALE"));
}
