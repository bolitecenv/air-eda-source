//! Pre-drill copper-neck screening, not annular-ring or thermal qualification.
//! A declared zone width and electrical connectivity do not bound the width of
//! its clipped copper. Compare surviving physical anchors after erosion of the
//! union of pours, pads, tracks and via lands (including same-net reinforcements).
use super::{footprint::GerberFlash, pour_geometry::CopperRegion};
use core_rs::{
    IssueDetail, IssueLocation, IssueRequirement, Project, ValidationIssue, ValidationSeverity,
};
use std::collections::BTreeMap;

/// Radius on the fabrication grid for testing a minimum-width copper neck.
pub(crate) fn minimum_neck_radius_mm(minimum_width_canvas: f64) -> f64 {
    // Allow four grid units for quantization of the two rounded boundaries.
    (minimum_width_canvas / 10.0 - 0.0004) / 2.0
}

pub fn issues(
    project: &Project,
    pads: &[(GerberFlash, bool)],
    pours: &[CopperRegion],
    copper: &[CopperRegion],
) -> Vec<ValidationIssue> {
    let minimum_mm = project.design_rules.min_track_width / 10.0;
    let radius = minimum_neck_radius_mm(project.design_rules.min_track_width);
    if !radius.is_finite() || radius <= 0.0 {
        return vec![];
    }
    let mut out = Vec::new();
    for region in copper {
        if !pours
            .iter()
            .any(|p| p.net_name == region.net_name && p.layer == region.layer)
        {
            continue;
        }
        let mut anchors = Vec::new();
        for (p, back) in pads {
            if p.npth || p.net.as_deref() != Some(region.net_name.as_str()) {
                continue;
            }
            if !p.plated && region.layer != if *back { "back_copper" } else { "front_copper" } {
                continue;
            }
            if region.contains_anchor(p.cx, p.cy) {
                anchors.push((
                    format!(
                        "{}:{}",
                        p.component_path.as_deref().unwrap_or(&p.refdes),
                        p.pin
                    ),
                    p.cx,
                    p.cy,
                ));
            }
        }
        for v in &project.board.vias {
            if v.net_name.as_deref() == Some(region.net_name.as_str())
                && v.connects_layer(&region.layer)
                && region.contains_anchor(v.x, v.y)
            {
                anchors.push((format!("via:{}", v.id), v.x, v.y));
            }
        }
        if anchors.len() < 2 {
            continue;
        }
        anchors.sort_by(|a, b| a.0.cmp(&b.0));
        let eroded = match region.eroded(radius) {
            Ok(v) => v,
            Err(error) => {
                out.push(ValidationIssue {
                    code: "DFM_POUR_NECK_UNCHECKED".into(),
                    severity: ValidationSeverity::Warning,
                    message: format!(
                        "Copper neck check unavailable on {} {}: {error}",
                        region.net_name, region.layer
                    ),
                    hint: Some("Resolve the geometry range failure before fabrication.".into()),
                    location: None,
                    detail: None,
                });
                continue;
            }
        };
        let mut groups = BTreeMap::<usize, Vec<String>>::new();
        for (key, x, y) in &anchors {
            if let Some(i) = eroded.iter().position(|r| r.contains_anchor(*x, *y)) {
                groups.entry(i).or_default().push(key.clone());
            }
        }
        // A disappeared small land is not proof of a separating pour neck.
        // Require surviving physical endpoints on at least two separate islands.
        if groups.len() < 2 {
            continue;
        }
        let mut groups: Vec<_> = groups.into_values().collect();
        groups.sort();
        let witness = anchors.iter().find(|a| a.0 == groups[0][0]).unwrap();
        out.push(ValidationIssue {
            code:"DFM_POUR_NECK".into(),severity:ValidationSeverity::Warning,
            message:format!("{} {}: copper joining physical pad/via anchors separates below the {:.4} mm minimum-width probe ({} surviving groups)",region.net_name,region.layer,minimum_mm,groups.len()),
            hint:Some("Inspect the clipped pour and all same-layer copper; widen the narrow connection. This is a pre-drill geometric check, not an annular-ring measurement, net disconnection, or current rating. Intentional necks/thermal spokes require review; no automatic exemption.".into()),
            location:Some(IssueLocation::net(&region.net_name).with_point(witness.1,witness.2)),
            detail:Some(IssueDetail { collision:None,requirements:vec![
                IssueRequirement {field:"layer".into(),actual_value:Some(region.layer.clone()),required_value:region.layer.clone()},
                IssueRequirement {field:"copper_neck_minimum_mm".into(),actual_value:None,required_value:minimum_mm.to_string()},
                IssueRequirement {field:"separated_anchor_groups".into(),actual_value:Some(serde_json::to_string(&groups).unwrap()),required_value:"one connected group at minimum width".into()},
            ]}),
        });
    }
    out
}
