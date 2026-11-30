//! Electrical conflicts that can be corrected by moving a footprint before routing.
use crate::common::footprint::GerberFlash;
use crate::common::measurements::{land_gap, Copper};
use crate::common::pad_geometry::Land;
use core_rs::{
    DesignRulesConfig, IssueCollision, IssueDetail, IssueLocation, IssueObject, ValidationIssue,
    ValidationSeverity,
};

pub(super) fn pad_conflicts(
    rules: &DesignRulesConfig,
    pads: &[(GerberFlash, bool)],
) -> Vec<ValidationIssue> {
    let classes = rules.net_class_clearances(pads.iter().filter_map(|(pad, _)| pad.net.as_deref()));
    let max_gap = rules
        .net_classes
        .iter()
        .filter_map(|c| c.clearance)
        .fold(rules.min_clearance, f64::max);
    // A bounding circle encloses each rotated land. Sweep its x extent to
    // avoid running exact geometry on every pair on large imported boards.
    let mut lands: Vec<_> = pads
        .iter()
        .filter(|(p, _)| {
            !p.npth && matches!(p.shape.as_str(), "rect" | "circle" | "oval" | "roundrect" | "right_triangle")
        })
        .map(|(p, back)| (p, *back, p.w.hypot(p.h) / 2.0, Land::from_pad(p)))
        .collect();
    lands.sort_by(|a, b| (a.0.cx - a.2).total_cmp(&(b.0.cx - b.2)));
    let object = |p: &GerberFlash| IssueObject {
        kind: "pad".into(),
        part_id: p.component_path.clone(),
        pad: Some(format!("{}.{}", p.refdes, p.pin)),
        net_name: p.net.clone(),
        ..Default::default()
    };
    let mut issues = Vec::new();
    for (i, &(a, back_a, ra, land_a)) in lands.iter().enumerate() {
        for &(b, back_b, rb, land_b) in &lands[i + 1..] {
            if b.cx - rb > a.cx + ra + max_gap {
                break;
            }
            if (a.cy - b.cy).abs() > ra + rb + max_gap
                || (back_a != back_b && !a.plated && !b.plated)
                || (a.refdes == b.refdes && a.component_path == b.component_path)
                || (a.net.is_some() && a.net == b.net)
            {
                continue;
            }
            let required = classes.between(rules.min_clearance, a.net.as_deref(), b.net.as_deref());
            let gap = land_gap::<Copper, Copper>(land_a, land_b).canvas();
            if gap > 0.0 && gap + 1e-6 >= required {
                continue;
            }
            let layer = if !a.plated { back_a } else { back_b };
            let layer = if layer { "back_copper" } else { "front_copper" };
            issues.push(ValidationIssue {
                code: "BOARD_PLACEMENT_PAD_CLEARANCE".into(),
                severity: ValidationSeverity::Error,
                message: format!(
                    "Pads {}.{} and {}.{} on {} have {:.4} mm clearance (required {:.4} mm)",
                    a.refdes,
                    a.pin,
                    b.refdes,
                    b.pin,
                    layer,
                    gap / 10.0,
                    required / 10.0
                ),
                hint: Some(
                    "Move or rotate an unlocked footprint, then recheck the pad clearance.".into(),
                ),
                location: Some(IssueLocation::default().with_point(a.cx, a.cy)),
                detail: Some(IssueDetail {
                    collision: Some(IssueCollision {
                        kind: "pad_pad".into(),
                        layer: Some(layer.into()),
                        subject: object(a),
                        other: object(b),
                        actual_gap_mm: gap / 10.0,
                        required_gap_mm: Some(required / 10.0),
                        rule: Some(
                            if required > rules.min_clearance {
                                "net_class_clearance"
                            } else {
                                "min_clearance"
                            }
                            .into(),
                        ),
                        nearest_points: None,
                    }),
                    requirements: Vec::new(),
                }),
            });
        }
    }
    issues
}

