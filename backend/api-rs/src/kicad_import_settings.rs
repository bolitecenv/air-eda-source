//! Retain board-authored setup; only apply explicit supported numeric rules.
use super::{atom, encode, find_child, required_number, SExpr};
use core_rs::{CadImportFinding, CadImportReport, Project};
use serde_json::json;
use std::collections::BTreeMap;
pub(super) fn enrich(
    p: &mut Project,
    report: &mut CadImportReport,
    nodes: &[SExpr],
) -> Result<(), String> {
    let Some(setup) = find_child(nodes, "setup") else {
        return Ok(());
    };
    let mut applied = BTreeMap::new();
    for (key, field) in [
        ("trace_clearance", "min_clearance"),
        ("trace_min", "min_track_width"),
        ("last_trace_width", "default_track_width"),
        ("via_size", "default_via_diameter"),
        ("via_drill", "default_via_drill"),
        ("via_min_size", "min_via_diameter"),
        ("via_min_drill", "min_via_drill"),
        ("zone_clearance", "default_pour_clearance"),
    ] {
        if find_child(setup, key).is_some() {
            let v = required_number(setup, key, 1)?;
            if v <= 0. {
                return Err(format!("Invalid source setup {key}"));
            }
            applied.insert(field.to_string(), v * 10.);
        }
    }
    let mut rules = serde_json::to_value(&p.design_rules).unwrap();
    for (key, value) in &applied {
        rules[key] = json!(value);
    }
    // KiCad's general clearance applies to different-net tracks, pads and vias.
    if let Some(c) = applied.get("min_clearance") {
        for k in [
            "min_via_clearance",
            "min_via_track_clearance",
            "min_via_pad_clearance",
        ] {
            rules[k] = json!(c);
        }
    }
    rules["preset"] = json!(format!(
        "KiCad source ({} copper layers; partial rules)",
        p.board.layer_count
    ));
    let candidate: core_rs::DesignRulesConfig =
        serde_json::from_value(rules).map_err(|e| e.to_string())?;
    candidate.validate().map_err(|e| e.to_string())?;
    p.design_rules = candidate;
    if find_child(setup, "pad_to_mask_clearance").is_some() {
        let v = required_number(setup, "pad_to_mask_clearance", 1)?;
        if v < 0. {
            return Err("Negative source mask expansion is unsupported".into());
        }
        p.board.soldermask_expansion = Some(v * 10.);
        applied.insert("board.soldermask_expansion".into(), v * 10.);
    }
    let layer_names = find_child(nodes, "layers")
        .map(|l| {
            l.iter()
                .filter_map(SExpr::as_list)
                .filter_map(|l| {
                    let name = l.get(1).map(atom)?;
                    name.ends_with(".Cu").then_some(name.to_string())
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let classes=nodes.iter().filter_map(SExpr::as_list).filter(|n|n.first().map(atom)==Some("net_class")).map(|n|json!({"name":n.get(1).map(atom).unwrap_or(""),"definition":encode(&SExpr::List(n.to_vec()))})).collect::<Vec<_>>();
    let thickness = find_child(nodes, "general")
        .and_then(|g| find_child(g, "thickness"))
        .and_then(|g| g.get(1))
        .map(atom)
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v > 0.);
    let stackup = find_child(setup, "stackup").map(|n| encode(&SExpr::List(n.to_vec())));
    report
        .findings
        .retain(|f| !f.code.starts_with("PHYSICAL_STACKUP"));
    if let Some(node) = find_child(setup, "stackup") {
        match super::stackup::parse(node, thickness) {
            Ok(parsed) => {
                let problems = parsed.problems(p.board.layer_count);
                report.findings.push(CadImportFinding {
                    code: "PHYSICAL_STACKUP_IMPORTED".into(),
                    count: parsed.layers.len(),
                    message: format!(
                        "物理スタックアップを取り込みました（{}層、積層厚 {:.3} mm）。{}",
                        parsed.layers.len(),
                        parsed.laminated_thickness_mm(),
                        if problems.is_empty() { "銅箔層の順序と誘電体の構成は基板と一致しています。".to_string() } else { format!("不整合: {}", problems.join(" / ")) }
                    ),
                    blocks_fabrication: false,
                });
                p.board.stackup = Some(parsed);
            }
            Err(unsupported) => report.findings.push(CadImportFinding {
                code: "PHYSICAL_STACKUP_UNSUPPORTED".into(),
                count: unsupported.len(),
                message: format!("物理スタックアップに表現できない項目があるため取り込んでいません（元の定義は保持）: {}", unsupported.join(" / ")),
                blocks_fabrication: true,
            }),
        }
    }
    report.source_settings = Some(
        json!({"status":"partial","units":"canvas (10 = 1 mm)","board_thickness_mm":thickness,"copper_layers":layer_names,"setup_definition":encode(&SExpr::List(setup.to_vec())),"stackup_definition":stackup,"net_classes":classes,"applied_rules":applied,"unapplied_settings":["Net-class overrides and external project/custom rules are retained for review, not enforced.","The physical stackup is imported as board.stackup when every layer maps exactly; see the PHYSICAL_STACKUP_* finding.","Board-edge and drilled-hole spacing remain AIR-eda defaults where absent from this board."]}),
    );
    report
        .findings
        .retain(|f| f.code != "PROJECT_RULES_NOT_IMPORTED");
    report.findings.push(CadImportFinding{code:"PROJECT_RULES_PARTIAL".into(),count:1,message:"基板内の明示された配線幅・間隔・ビア・ゾーン・マスク設定を反映しました。層順・基板厚・元設定・ネットクラスを保持しています。外部プロジェクトルール（.kicad_pro / .kicad_dru）とネットクラス個別条件は未適用のため製造確認が必要です。".into(),blocks_fabrication:true});
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn explicit_legacy_settings_map_without_inventing_external_stackup_or_rules() {
        let board = r#"(kicad_pcb (version 20171130) (general (thickness 1.6)) (layers (0 F.Cu signal) (1 In1.Cu signal) (2 In2.Cu signal) (31 B.Cu signal))
  (setup (last_trace_width 0.127) (trace_clearance 0.10668) (trace_min 0.1066) (via_size 0.327) (via_drill 0.2) (via_min_size 0.327) (via_min_drill 0.2) (zone_clearance 0.254) (pad_to_mask_clearance 0.0508))
  (net_class Default "original" (clearance 0.10668))
  (module T:R (layer F.Cu) (at 10 10) (fp_text reference R1) (fp_text value 1k) (pad 1 smd rect (at 0 0) (size 1 1) (layers F.Cu))))"#;
        let p = super::super::read(board).unwrap();
        assert_eq!(p.design_rules.min_track_width, 1.066);
        assert!((p.design_rules.min_clearance - 1.0668).abs() < 1e-9);
        assert_eq!(p.board.soldermask_expansion, Some(0.508));
        assert!(p.design_rules.validate().is_ok());
        let r = p.import_report.unwrap();
        assert!(r
            .findings
            .iter()
            .any(|f| f.code == "PROJECT_RULES_PARTIAL" && f.blocks_fabrication));
        let s = r.source_settings.unwrap();
        assert_eq!(s["board_thickness_mm"], 1.6);
        assert!(s["stackup_definition"].is_null());
        assert_eq!(s["copper_layers"].as_array().unwrap().len(), 4);
        assert!(s["net_classes"][0]["definition"]
            .as_str()
            .unwrap()
            .contains("original"));
    }
}
