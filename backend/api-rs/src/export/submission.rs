//! Submission artifacts are derived from the same immutable project as the CAM files.
use super::*;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

type Files = BTreeMap<String, String>;

pub(super) fn verify(project: &Project, files: &Files) -> Result<(), String> {
    let layers = project.board.layer_count;
    if project.board.outline.is_none() || layers < 2 {
        return Err("A routed outline and copper stack are required".into());
    }
    for index in 0..layers {
        let attr = format!("%TF.FileFunction,{}*%", copper_file_function(index, layers));
        if files.values().filter(|data| data.contains(&attr)).count() != 1 {
            return Err(format!("Missing or duplicate copper file L{}", index + 1));
        }
    }
    let mut expected = BTreeMap::<(usize, usize), BTreeMap<String, usize>>::new();
    for via in project.board.vias.iter().filter(|v| !v.is_through()) {
        let (a, b) = via.layer_span();
        *expected
            .entry((a + 1, b.min(layers - 1) + 1))
            .or_default()
            .entry(format!("{:.4}", via.drill / 10.))
            .or_default() += 1;
    }
    for ((a, b), diameters) in expected {
        let tag = format!("TF.FileFunction,Plated,{a},{b},");
        let mut matches = files.values().filter(|data| data.contains(&tag));
        let data = matches
            .next()
            .ok_or_else(|| format!("Missing drill file L{a}-L{b}"))?;
        let mut tools = BTreeMap::new();
        let mut hits = BTreeMap::new();
        let mut active = None;
        for line in data.lines() {
            if let Some(tool) = line.strip_prefix('T') {
                if let Some((id, size)) = tool.split_once('C') {
                    tools.insert(id, size);
                } else {
                    active = tools.get(tool).copied();
                }
            } else if line.starts_with('X') {
                let size = active.ok_or("Drill hit without selected tool")?;
                *hits.entry(size.to_string()).or_insert(0usize) += 1;
            }
        }
        if hits != diameters || matches.next().is_some() || !data.trim_end().ends_with("M30") {
            return Err(format!("Drill file mismatch L{a}-L{b}"));
        }
    }
    Ok(())
}

pub(super) fn documents(project: &Project, checked: &[ValidationIssue], files: &Files) -> Files {
    let rules = &project.design_rules;
    let layers = project.board.layer_count;
    let core = rules.hdi_core(layers);
    let mut pairs = BTreeMap::new();
    for via in &project.board.vias {
        let (a, b) = via.layer_span();
        let key = (
            a + 1,
            b.min(layers - 1) + 1,
            format!("{:.4}", via.drill / 10.),
            format!("{:.4}", via.diameter / 10.),
            via.is_through(),
        );
        *pairs.entry(key).or_insert(0usize) += 1;
    }
    let mut spec=format!("# PCB fabrication requirements\n\nCopper layers: {layers}\nMinimum track / clearance: {:.4} / {:.4} mm\nVia-in-pad process: {}\n",
        rules.min_track_width/10.,rules.min_clearance/10.,serde_json::to_value(rules.via_in_pad_plan).unwrap());
    if let Some(um) = project.board.stencil_thickness_um {
        spec.push_str(&format!("Assembly stencil thickness: {um} µm. Use supplied paste apertures without additional shrink.\n"));
    }
    if let Some(profile) = rules.fabrication_profile {
        spec.push_str(&format!("FR-4 · {} · {}\n", rules.preset, profile.finish.name()));
        if let Some(t) = profile.thickness_mm {
            spec.push_str(&format!("Finished thickness: {t} mm\n"));
        }
    }
    if let Some(mm) = rules.via_in_pad_tolerance_mm {
        spec.push_str(&format!(
            "Radial via-in-pad registration and hole radius budget: {mm:.4} mm\n"
        ));
    }
    if let Some((a, b)) = core {
        spec.push_str(&format!("HDI build-up: {a}+{}+{a}, ENIG.\n", b - a + 1));
        if project.board.stackup.is_none() {
            spec.push_str("Build-up requirements only. No physical stackup or impedance calculation is supplied.\n");
        }
        spec.push_str("Laser dielectric: 0.050–0.127 mm, no thicker than the corresponding drill diameter. Core dielectric: at least 0.300 mm.\n");
    }
    if let Some(stack) = &project.board.stackup {
        spec.push_str(&format!(
            "\nPhysical stackup (mm)\n\n```json\n{}\n```\n",
            serde_json::to_string_pretty(stack).unwrap()
        ));
    }
    spec.push_str(
        "\n| Span | Drill mm | Nominal land mm | Count | Via process |\n|---|---:|---:|---:|---|\n",
    );
    for ((a, b, d, land, through), count) in pairs {
        let process = if through {
            "Through"
        } else if core == Some((a - 1, b - 1)) {
            "Mechanical, resin fill and copper cap"
        } else if core.is_some() {
            "Laser, copper fill and planarization"
        } else {
            "Partial span"
        };
        spec.push_str(&format!(
            "| L{a}–L{b} | {d} | {land} | {count} | {process} |\n"
        ));
    }
    let mut by_code = BTreeMap::new();
    for i in checked {
        *by_code.entry(&i.code).or_insert(0usize) += 1;
    }
    let report = json!({"status":"ready_for_submission","project":project.id,
        "revision":crate::project_revision(project).to_string(),
        "checks":{"board_drc":"pass","manufacturing_dfm":"pass","outline":"pass","copper_layers":"pass","partial_span_drill_counts_and_diameters":"pass"},
        "fabrication_profile":rules.fabrication_profile,"rules":{"assembly_checks":rules.jlcdfm_assembly_checks,"hdi_steps":rules.hdi_steps,"via_in_pad_plan":rules.via_in_pad_plan,"via_in_pad_tolerance_mm":rules.via_in_pad_tolerance_mm},
        "physical_stackup_supplied":project.board.stackup.is_some(),"cam_files":files.len(),"findings_by_code":by_code,
        "advisories":checked.iter().filter(|i|!matches!(i.severity,ValidationSeverity::Info)).collect::<Vec<_>>()});
    let mut docs = Files::from([
        ("fabrication-requirements.md".into(), spec),
        (
            "board-inspection.json".into(),
            serde_json::to_string_pretty(&report).unwrap(),
        ),
    ]);
    let sums = files
        .iter()
        .chain(&docs)
        .map(|(name, content)| format!("{:x}  {name}\n", Sha256::digest(content.as_bytes())))
        .collect::<String>();
    docs.insert("SHA256SUMS".into(), sums);
    docs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_copper_or_wrong_drill_size_block_submission() {
        let mut project = Project::new("submission");
        project.board.layer_count = 4;
        project.board.outline = Some(core_rs::BoardOutline::Circle {
            center: [100., 200.],
            radius: 90.,
        });
        project.board.vias.push(serde_json::from_value(json!({
            "id":"via","x":100.,"y":200.,"net_name":"A","drill":0.75,"diameter":2.25,
            "stack":{"kind":"micro","start_layer":"in2_copper","end_layer":"back_copper","filling":true,"capping":true}
        })).unwrap());
        let mut files = generate_gerber_files(&project, &Default::default());
        verify(&project, &files).unwrap();
        let mut missing = files.clone();
        missing.retain(|name, _| !name.ends_with(".gtl"));
        assert!(verify(&project, &missing).is_err());
        let drill = files
            .values_mut()
            .find(|s| s.contains("Plated,3,4,"))
            .unwrap();
        *drill = drill.replace("C0.0750", "C0.1000");
        assert!(verify(&project, &files).is_err());
    }
}
