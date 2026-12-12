//! Manufacturing minima and assembly recommendations are distinct.
//! These checks require explicit profile activation before fabrication export.
//! They are not a clone of JLC's undocumented grouping or
//! acceptance logic. Saved copper rules apply to same-net slits as well, and a
//! Gerber via-process attribute is NOT proof of a filled/capped production hole.
use super::footprint::{collect_part_pad_flashes, resolve_board_pads, GerberFlash};
use super::measurements::{self as measure, Copper, Drill, Silkscreen};
use crate::ComponentFootprint;
use core_rs::{
    IssueCollision, IssueDetail, IssueLocation, IssueObject, Project, ValidationIssue,
    ValidationSeverity,
};
use std::collections::HashMap;

#[path = "dfm_geometry.rs"]
pub mod geometry;

const EPS: f64 = 1e-6;

use super::pad_geometry::Land;

fn pad_object(p: &GerberFlash) -> IssueObject {
    IssueObject {
        kind: "pad".into(),
        part_id: p.component_path.clone(),
        pad: Some(format!("{}.{}", p.refdes, p.pin)),
        net_name: p.net.clone(),
        ..Default::default()
    }
}

struct DfmCheck<'a> {
    code: &'a str,
    label: &'a str,
    hint: &'a str,
}

fn advisory(
    DfmCheck { code, label, hint }: DfmCheck<'_>,
    [a, b]: [IssueObject; 2],
    layer: Option<&str>,
    gap: f64,
    danger: f64,
    good: f64,
    location: Option<IssueLocation>,
) -> ValidationIssue {
    let band = if gap < danger - EPS {
        "Danger"
    } else {
        "Warning"
    };
    ValidationIssue { code:code.into(), severity:ValidationSeverity::Warning,
        message:format!("{label}: {gap:.4} mm (calibrated DFM {band} band; design target >= {good:.3} mm)",
            gap=gap/10.0,good=good/10.0),
        hint:Some(format!("{hint} Calibrated 2026-10; separate from electrical DRC; unresolved manufacturing findings block fabrication export. External acceptance is a separate check.")),
        location, detail:Some(IssueDetail { requirements:vec![], collision:Some(IssueCollision {
            kind:code.to_lowercase(),layer:layer.map(str::to_string),subject:a,other:b,
            actual_gap_mm:gap/10.0,required_gap_mm:Some(good/10.0),
            rule:Some("jlcdfm_assembly_checks_2026_10".into()),nearest_points:None,
        }) }) }
}

/// Layout/assembly preferences are visible information, not fabrication limits.
/// In particular, a generic DFM tool's green band is not a supplier minimum.
fn recommendation(mut issue: ValidationIssue) -> ValidationIssue {
    issue.severity = ValidationSeverity::Info;
    let collision = issue.detail.as_ref().and_then(|d| d.collision.as_ref());
    if let Some(c) = collision {
        issue.message = format!(
            "{}: {:.4} mm; recommended >= {:.4} mm (not a fabrication minimum)",
            issue.code,
            c.actual_gap_mm,
            c.required_gap_mm.unwrap_or(0.0)
        );
    }
    issue.hint = Some("Optional layout/assembly review. This recommendation does not block bare-board fabrication. Electrical clearances, physical holes and via-in-pad process confirmation are checked independently.".into());
    issue
}

fn process_geometry_key(
    project: &Project,
    via: &core_rs::BoardVia,
    p: &GerberFlash,
    side: &str,
) -> String {
    // Exact values, not rounded display coordinates. Library/placement/net changes invalidate it.
    let mut geometry = serde_json::json!([
        project.id,
        project.board.layer_count,
        via,
        p.component_path,
        p.refdes,
        p.pin,
        p.net,
        side,
        p.cx,
        p.cy,
        p.w,
        p.h,
        p.shape,
        p.roundrect_rratio,
        p.plated,
        p.npth,
        p.hole_width,
        p.hole_height,
        p.hole_angle
    ]);
    if p.angle.abs() > 1e-9 {
        geometry
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({"land_angle":p.angle}));
    }
    format!("via-in-pad-v1:{}", geometry)
}

pub use geometry::PourEntry;

/// Trace ends whose only same-net contact is a pour, by the exact rule
/// `DFM_DANGLING_TRACE` uses to accept a pour as a destination.
pub fn pour_entries(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    pours: &[crate::board::RenderPour],
) -> Vec<PourEntry> {
    let pads = collect_part_pad_flashes(project, library);
    geometry::pour_entries(project, &pads, pours)
}

pub fn assembly_dfm_issues(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
) -> Vec<ValidationIssue> {
    if !project.design_rules.jlcdfm_assembly_checks {
        return vec![];
    }
    let pads = collect_part_pad_flashes(project, library);
    let mut issues = geometry::geometry_issues(project, library, &pads);
    for (p, back) in pads
        .iter()
        .filter(|(p, _)| !p.npth && !p.plated && !p.mechanical)
    {
        let land = Land::from_pad(p);
        let side = if *back { "back_copper" } else { "front_copper" };
        for via in &project.board.vias {
            if !via.connects_layer(side) {
                continue;
            }
            let measurement = measure::land_round::<Copper, Drill>(land, [via.x, via.y], via.drill);
            let gap = measurement.signed_gap().canvas();
            if gap >= 1.6 - EPS {
                continue;
            }
            let enclosed = measurement.contained(EPS);
            let intersects_land = gap < -EPS;
            // Fully enclosed holes are inconsistently recognized by JLCDFM.
            // Keep them visible as process requirements, never silently pass.
            let (code, label, hint) = if enclosed || intersects_land {
                ("DFM_VIA_IN_PAD_PROCESS","Via contained in SMD land",
                 "Confirm epoxy filling, planarization and copper capping in the manufacturing order; tenting alone is not equivalent. External non-detection is not an exemption.")
            } else {
                ("DFM_VIA_TO_PAD","Via drill edge to SMD copper edge",
                 "The 0.16 mm green-band target is an assembly preference, not a universal JLCPCB fabrication minimum. Copper and drill clearances remain independently enforced.")
            };
            let mut issue = advisory(
                DfmCheck { code, label, hint },
                [
                    IssueObject {
                        kind: "via".into(),
                        id: Some(via.id.clone()),
                        net_name: via.net_name.clone(),
                        ..Default::default()
                    },
                    pad_object(p),
                ],
                Some(side),
                gap.max(0.0),
                1.0,
                1.6,
                Some(
                    IssueLocation::default()
                        .with_via(&via.id)
                        .with_point(via.x, via.y),
                ),
            );
            if enclosed || intersects_land {
                issue.message=if enclosed {
                    "Via hole is fully inside an SMD land; filled/capped process requires verification"
                } else {
                    "Via hole partially overlaps an SMD land; filled/capped process requires verification"
                }.into();
                let key = process_geometry_key(project, via, p, side);
                let approved = project.design_rules.dfm_process_approvals.iter().find(|a| {
                    a.geometry_key == key
                        && !a.evidence.trim().is_empty()
                        && !a.reviewed_by.trim().is_empty()
                });
                let accepted = project
                    .design_rules
                    .dfm_owner_process_acceptances
                    .iter()
                    .find(|a| {
                        a.geometry_key == key
                            && !a.reason.trim().is_empty()
                            && !a.accepted_by.trim().is_empty()
                    });
                let detail = issue.detail.as_mut().unwrap();
                detail.requirements.push(core_rs::IssueRequirement {
                    field: "dfm_process_approval".into(),
                    actual_value: approved
                        .map(|a| format!("epoxy_filled_capped; {}; {}", a.reviewed_by, a.evidence)),
                    required_value: key.clone(),
                });
                if let Some(acceptance) = accepted {
                    detail.requirements.push(core_rs::IssueRequirement {
                        field: "dfm_owner_process_acceptance".into(),
                        actual_value: Some(format!(
                            "epoxy_filled_capped; {}; {}",
                            acceptance.accepted_by, acceptance.reason
                        )),
                        required_value: key,
                    });
                }
                if approved.is_some() {
                    issue.severity = ValidationSeverity::Info;
                    issue.message = "Via-in-pad filled/capped process qualification recorded for this exact geometry".into();
                } else if accepted.is_some() {
                    issue.severity = ValidationSeverity::Info;
                    issue.message = "Via-in-pad POFV accepted by designer for this exact geometry; manufacturer confirmation is not recorded".into();
                    issue.hint = Some("Designer acceptance permits fabrication export for this process finding only. Epoxy filling, planarization and copper capping remain required. Manufacturer qualification remains unverified; copper/drill clearances, annular rings, connectivity and other manufacturing checks remain enforced.".into());
                }
            } else {
                issue = recommendation(issue);
            }
            issues.push(issue);
        }
        for (tht, _) in pads
            .iter()
            // Plated mounting lands also participate in the external THT
            // spacing check; a mechanical tag does not remove their copper.
            .filter(|(t, _)| t.plated && !t.npth)
        {
            let gap = measure::land_gap::<Copper, Copper>(land, Land::from_pad(tht))
                .canvas()
                .max(0.0);
            if gap < 31.0 - EPS {
                issues.push(recommendation(advisory(DfmCheck { code: "DFM_THT_TO_SMD", label: "THT to SMD copper edge", hint: "Target at least 3.10 mm pad-edge spacing on both sides, regardless of net. This assembly recommendation is not the bare-board copper minimum." }, [pad_object(tht), pad_object(p)], Some(side), gap, 20.3, 31.0, Some(IssueLocation::default().with_point(p.cx,p.cy)))));
            }
        }
    }
    // Evaluate final emitted silk, not library strokes that the explicit board
    // policy already clips. Include THT holes and both physical board sides.
    let resolved = resolve_board_pads(project, library);
    for s in crate::board::build_board_silk(project, library, &resolved) {
        let obj = IssueObject {
            kind: "silkscreen".into(),
            id: Some(s.part_id.clone()),
            ..Default::default()
        };
        let loc = s
            .points
            .first()
            .map(|p| IssueLocation::default().with_point(p[0], p[1]));
        if s.width < 1.5 - EPS {
            issues.push(advisory(DfmCheck { code: "DFM_SILK_WIDTH", label: "Silkscreen width", hint: "JLCPCB minimum line width is 0.15 mm. Preserve readable text and orientation marks." }, [obj.clone(), IssueObject::default()], Some(&s.side), s.width, 1.0, 1.5, loc.clone()));
        }
        for ab in s.points.windows(2) {
            let mut nearest_pad = (f64::INFINITY, IssueObject::default());
            let mut nearest_hole = (f64::INFINITY, IssueObject::default());
            for (p, back) in &pads {
                if !p.npth && (p.plated || *back == (s.side == "back")) {
                    let gap = measure::land_stroke_gap::<Copper, Silkscreen>(
                        Land::from_pad(p),
                        ab[0],
                        ab[1],
                        s.width,
                    )
                    .canvas();
                    if gap < nearest_pad.0 {
                        nearest_pad = (gap, pad_object(p));
                    }
                }
                if (p.plated || p.npth) && p.hole_width > 0.0 && p.hole_height > 0.0 {
                    let r = p.hole_width.min(p.hole_height) / 2.0;
                    let hole = Land {
                        right_triangle: false,
                        x: p.cx,
                        y: p.cy,
                        hx: p.hole_width / 2.0 - r,
                        hy: p.hole_height / 2.0 - r,
                        r,
                        angle: p.hole_angle
                            - if p.hole_height > p.hole_width {
                                90.
                            } else {
                                0.
                            },
                    };
                    let gap =
                        measure::land_stroke_gap::<Drill, Silkscreen>(hole, ab[0], ab[1], s.width)
                            .canvas();
                    if gap < nearest_hole.0 {
                        nearest_hole = (gap, pad_object(p));
                    }
                }
            }
            for v in &project.board.vias {
                let gap = measure::round_drill_silk_gap([v.x, v.y], v.drill, ab[0], ab[1], s.width)
                    .canvas();
                if gap < nearest_hole.0 {
                    nearest_hole = (
                        gap,
                        IssueObject {
                            kind: "via".into(),
                            id: Some(v.id.clone()),
                            ..Default::default()
                        },
                    );
                }
            }
            for (code, label, (gap, other)) in [
                ("DFM_SILK_PAD", "Silkscreen to copper pad", nearest_pad),
                ("DFM_SILK_HOLE", "Silkscreen to physical hole", nearest_hole),
            ] {
                let minimum = if code == "DFM_SILK_PAD" { 1.5 } else { 1.8 };
                if gap < minimum - EPS {
                    let finding = advisory(DfmCheck { code, label, hint: "JLCPCB pad-to-silkscreen minimum is 0.15 mm. Hole-to-legend spacing is a readability recommendation, not a copper clearance. Preserve required markings." }, [obj.clone(), other], Some(&s.side), gap, minimum, minimum, loc.clone());
                    issues.push(if code == "DFM_SILK_HOLE" {
                        recommendation(finding)
                    } else {
                        finding
                    });
                }
            }
        }
    }
    issues
}

#[cfg(test)]
mod tests {

    use super::*;

    fn pad(shape: &str) -> GerberFlash {
        GerberFlash {
            angle: 0.0,
            refdes: "U1".into(),
            component_path: Some("/top/c/u1".into()),
            pin: "1".into(),
            net: Some("GND".into()),
            mechanical: false,
            cx: 0.0,
            cy: 0.0,
            w: 10.0,
            h: 6.0,
            shape: shape.into(),
            roundrect_rratio: 0.25,
            plated: false,
            npth: false,
            hole_width: 0.0,
            hole_height: 0.0,
            hole_angle: 0.0,
        }
    }
    #[test]
    fn rounded_corner_uses_drill_not_annulus_or_bounding_box() {
        let p = Land::from_pad(&pad("roundrect"));
        let gap = p.point_sdf(6.0, 4.0) - 1.25;
        assert!((gap - (2.5_f64.hypot(2.5) - 2.75)).abs() < 1e-9);
        assert!(gap > 0.7); // Square bounding-box approximation would give 0.164.
        assert!(p.point_sdf(0.0, 0.0) + 1.25 < 0.0);
    }
    #[test]
    fn oval_circle_and_tht_pad_edge_geometry() {
        let oval = Land::from_pad(&pad("oval"));
        assert_eq!(oval.point_sdf(6.0, 0.0), 1.0);
        let circle = Land::from_pad(&pad("circle"));
        assert_eq!(circle.point_sdf(6.0, 0.0), 3.0);
        let mut second = pad("rect");
        second.cx = 40.5;
        assert_eq!(
            Land::from_pad(&pad("rect")).gap(Land::from_pad(&second)),
            30.5
        );
    }





    #[test]
    fn legacy_opt_out_and_serialization() {
        let mut p = Project::new("dfm");
        assert!(assembly_dfm_issues(&p, &HashMap::new()).is_empty());
        p.design_rules.jlcdfm_assembly_checks = true;
        let round: Project = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert!(round.design_rules.jlcdfm_assembly_checks);
    }
}
