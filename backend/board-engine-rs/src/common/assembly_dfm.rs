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
    if let Some(steps) = project.design_rules.hdi_steps {
        geometry.as_array_mut().unwrap().push(serde_json::json!({
            "hdi_steps": steps, "stackup": project.board.stackup,
            "via_pad_gap": project.design_rules.min_via_pad_clearance
        }));
    }
    if p.angle.abs() > 1e-9 {
        geometry
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({"land_angle":p.angle}));
    }
    format!("via-in-pad-v1:{}", geometry)
}

/// Group only the manufacturing operation. Land geometry, location, net
/// identity and all independent electrical and spacing checks stay per site.
fn process_scope(project: &Project, via: &core_rs::BoardVia, side: &str, process: &str) -> String {
    use sha2::{Digest, Sha256};
    let rules = &project.design_rules;
    let input = serde_json::json!([
        project.id,
        project.board.layer_count,
        project.board.stackup,
        rules.preset,
        rules.hdi_steps,
        rules.min_via_pad_clearance,
        process,
        side,
        via.drill,
        via.diameter,
        via.stack
    ]);
    format!(
        "via-in-pad-process-v1:{:x}",
        Sha256::digest(input.to_string().as_bytes())
    )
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

fn check_land_processes(
    project: &Project,
    pads: &[(GerberFlash, bool)],
    issues: &mut Vec<ValidationIssue>,
) {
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
            // An approved fill process cannot override a registration failure.
            if enclosed {
                if let Some(budget) = project.design_rules.via_in_pad_tolerance_mm {
                    let margin = measurement.containment_margin().canvas() / 10.;
                    if margin + EPS / 10. < budget {
                        issues.push(ValidationIssue {
                            code: "DFM_VIA_IN_PAD_TOLERANCE".into(),
                            severity: ValidationSeverity::Error,
                            message: format!("{} on {}.{} has {:.5} mm drill containment margin, below the {:.5} mm radial budget", via.id, p.refdes, p.pin, margin, budget),
                            hint: Some("Recenter the drill or adjust the pad and check supplier registration and drill tolerances.".into()),
                            location: Some(IssueLocation::default().with_via(&via.id).with_point(via.x, via.y)),
                            detail: Some(IssueDetail { collision: None, requirements: vec![core_rs::IssueRequirement {
                                field: "via_in_pad_tolerance_mm".into(), actual_value: Some(margin.to_string()), required_value: budget.to_string(),
                            }] }),
                        });
                    }
                }
            }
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
                let laser = via
                    .stack
                    .as_ref()
                    .is_some_and(|s| s.kind == core_rs::ViaKind::Micro);
                let process = if laser {
                    "copper_filled_planarized"
                } else {
                    "epoxy_filled_capped"
                };
                if laser {
                    issue.hint=Some("Confirm copper filling, planarization, ENIG and adjacent land clearance for this laser via and stackup.".into());
                }
                let key = process_geometry_key(project, via, p, side);
                let same_net = via
                    .net_name
                    .as_ref()
                    .is_some_and(|n| !n.trim().is_empty() && p.net.as_ref() == Some(n));
                let filled = via
                    .stack
                    .as_ref()
                    .is_some_and(|s| s.filling == Some(true) && s.capping == Some(true));
                let within_budget = project.design_rules.via_in_pad_tolerance_mm.is_none_or(|budget| {
                    measurement.containment_margin().canvas() / 10. + EPS / 10. >= budget
                });
                let eligible = enclosed && same_net && filled && within_budget;
                let planned = project.design_rules.via_in_pad_plan.covers(laser);
                let scope = process_scope(project, via, side, process);
                let matches_key = |k: &str| k == key || (eligible && planned && k == scope);
                let approved = project.design_rules.dfm_process_approvals.iter().find(|a| {
                    matches_key(&a.geometry_key)
                        && matches!(a.process, core_rs::DfmViaProcess::CopperFilledPlanarized)
                            == laser
                        && !a.evidence.trim().is_empty()
                        && !a.reviewed_by.trim().is_empty()
                });
                let accepted = project
                    .design_rules
                    .dfm_owner_process_acceptances
                    .iter()
                    .find(|a| {
                        matches_key(&a.geometry_key)
                            && matches!(a.process, core_rs::DfmViaProcess::CopperFilledPlanarized)
                                == laser
                            && !a.reason.trim().is_empty()
                            && !a.accepted_by.trim().is_empty()
                    });
                let detail = issue.detail.as_mut().unwrap();
                // The first requirement remains the legacy exact-site key.

                detail.requirements.push(core_rs::IssueRequirement {
                    field: "dfm_process_approval".into(),
                    actual_value: approved
                        .map(|a| format!("{process}; {}; {}", a.reviewed_by, a.evidence)),
                    required_value: key.clone(),
                });
                let relation = if !enclosed {
                    "partial"
                } else if !same_net {
                    "net"
                } else if !filled {
                    "treatment"
                } else if !within_budget {
                    "tolerance"
                } else {
                    "contained"
                };
                detail.requirements.push(core_rs::IssueRequirement {
                    field: "via_in_pad_process".into(),
                    actual_value: Some(relation.into()),
                    required_value: serde_json::json!({
                        "process":process, "drill_mm": via.drill/10.0, "land_mm":via.diameter/10.0,
                        "stack": via.stack, "side": side, "planned": planned,
                    })
                    .to_string(),
                });
                if eligible && planned {
                    detail.requirements.push(core_rs::IssueRequirement {
                        field: "dfm_process_scope".into(),
                        actual_value: (approved.is_some_and(|a| a.geometry_key == scope)
                            || accepted.is_some_and(|a| a.geometry_key == scope))
                        .then(|| scope.clone()),
                        required_value: scope,
                    });
                }
                if let Some(acceptance) = accepted {
                    detail.requirements.push(core_rs::IssueRequirement {
                        field: "dfm_owner_process_acceptance".into(),
                        actual_value: Some(format!(
                            "{process}; {}; {}",
                            acceptance.accepted_by, acceptance.reason
                        )),
                        required_value: key,
                    });
                }
                // Submission is based on the specified process and current geometry.
                // Preserve historical records for archive compatibility only.
                if eligible && planned {
                    issue.severity = ValidationSeverity::Info;
                    issue.message = "Via-in-pad geometry matches the specified process".into();
                    issue.hint = None;
                } else if eligible {
                    issue.message = "Specify the matching via-in-pad process in design rules".into();
                    issue.hint = Some(format!("Required process: {process}"));
                } else {
                    issue.message = format!("Via-in-pad geometry or filling is incompatible ({relation})");
                    issue.hint = Some("Check drill containment, tolerance, pad net, filling and capping.".into());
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
    check_land_processes(project, &pads, &mut issues);
    // Evaluate final emitted silk, not library strokes that the effective board
    // policy already clips. Include THT holes and both physical board sides.
    let resolved = resolve_board_pads(project, library);
    let mut width_findings: std::collections::BTreeMap<
        (String, String),
        (f64, IssueObject, Option<IssueLocation>),
    > = std::collections::BTreeMap::new();
    let mut clearance_findings: std::collections::BTreeMap<
        (
            &'static str,
            String,
            String,
            String,
            Option<String>,
            Option<String>,
            Option<String>,
        ),
        (
            f64,
            &'static str,
            IssueObject,
            IssueObject,
            Option<IssueLocation>,
        ),
    > = std::collections::BTreeMap::new();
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
            width_findings
                .entry((s.side.clone(), s.part_id.clone()))
                .and_modify(|e| {
                    if s.width < e.0 {
                        *e = (s.width, obj.clone(), loc.clone());
                    }
                })
                .or_insert((s.width, obj.clone(), loc.clone()));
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
            let seg_loc = Some(
                IssueLocation::default()
                    .with_point((ab[0][0] + ab[1][0]) / 2.0, (ab[0][1] + ab[1][1]) / 2.0),
            );
            for (code, label, (gap, other)) in [
                ("DFM_SILK_PAD", "Silkscreen to copper pad", nearest_pad),
                ("DFM_SILK_HOLE", "Silkscreen to physical hole", nearest_hole),
            ] {
                let minimum = if code == "DFM_SILK_PAD" { 1.5 } else { 1.8 };
                if gap < minimum - EPS {
                    let key = (
                        code,
                        s.side.clone(),
                        s.part_id.clone(),
                        other.kind.clone(),
                        other.id.clone(),
                        other.part_id.clone(),
                        other.pad.clone(),
                    );
                    clearance_findings
                        .entry(key)
                        .and_modify(|e| {
                            if gap < e.0 {
                                *e = (gap, label, obj.clone(), other.clone(), seg_loc.clone());
                            }
                        })
                        .or_insert((gap, label, obj.clone(), other, seg_loc.clone()));
                }
            }
        }
    }
    for ((side, _), (width, obj, loc)) in width_findings {
        issues.push(advisory(
            DfmCheck {
                code: "DFM_SILK_WIDTH",
                label: "Silkscreen width",
                hint: "JLCPCB minimum line width is 0.15 mm. Preserve readable text and orientation marks.",
            },
            [obj, IssueObject::default()],
            Some(&side),
            width,
            1.0,
            1.5,
            loc,
        ));
    }
    for ((code, side, _, _, _, _, _), (gap, label, obj, other, loc)) in clearance_findings {
        let minimum = if code == "DFM_SILK_PAD" { 1.5 } else { 1.8 };
        let finding = advisory(
            DfmCheck {
                code,
                label,
                hint: "JLCPCB pad-to-silkscreen minimum is 0.15 mm. Hole-to-legend spacing is a readability recommendation, not a copper clearance. Preserve required markings.",
            },
            [obj, other],
            Some(&side),
            gap,
            minimum,
            minimum,
            loc,
        );
        issues.push(if code == "DFM_SILK_HOLE" {
            recommendation(finding)
        } else {
            finding
        });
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
    fn radial_budget_uses_hole_edge_and_includes_the_boundary() {
        let mut p = Project::new("drill margin");
        p.board.vias.push(serde_json::from_value(serde_json::json!({
            "id":"v","x":0.0,"y":2.0,"net_name":"GND","diameter":2.25,"drill":1.0
        })).unwrap());
        for (budget, expected) in [(None, false), (Some(0.05), false), (Some(0.051), true)] {
            p.design_rules.via_in_pad_tolerance_mm = budget;
            let mut issues = Vec::new();
            check_land_processes(&p, &[(pad("rect"), false)], &mut issues);
            assert_eq!(issues.iter().any(|i| i.code == "DFM_VIA_IN_PAD_TOLERANCE"), expected);
            assert!(issues.iter().any(|i| i.code == "DFM_VIA_IN_PAD_PROCESS"));
        }
    }

    #[test]
    fn process_scope_is_opt_in_and_never_covers_partial_or_wrong_net_sites() {
        use core_rs::model::ViaInPadPlan;
        let mut p = Project::new("via-test");
        p.board.layer_count = 8;
        p.board.vias.push(
            serde_json::from_value(serde_json::json!({
                "id":"v1", "x":0.0, "y":0.0, "net_name":"GND", "diameter":2.25, "drill":0.75,
                "stack":{"kind":"micro", "start_layer":"front_copper", "end_layer":"in1_copper",
                    "filling":true, "capping":true}
            }))
            .unwrap(),
        );
        let check = |project: &Project| {
            let mut issues = Vec::new();
            check_land_processes(project, &[(pad("rect"), false)], &mut issues);
            issues.remove(0)
        };
        let scope = |i: ValidationIssue| {
            i.detail
                .unwrap()
                .requirements
                .into_iter()
                .find(|r| r.field == "dfm_process_scope")
                .map(|r| r.required_value)
        };
        assert!(scope(check(&p)).is_none());
        p.design_rules.via_in_pad_plan = ViaInPadPlan::CopperFilledPlanarized;
        assert!(matches!(check(&p).severity, ValidationSeverity::Info));
        let key = scope(check(&p)).unwrap();
        p.design_rules
            .dfm_owner_process_acceptances
            .push(core_rs::DfmOwnerProcessAcceptance {
                geometry_key: key.clone(),
                process: core_rs::DfmViaProcess::CopperFilledPlanarized,
                accepted_by: "test".into(),
                reason: "synthetic test".into(),
            });
        assert!(p.design_rules.validate().is_ok());
        p.board.vias[0].id = "v2".into();
        p.board.vias[0].x = 1.0;
        assert!(matches!(check(&p).severity, ValidationSeverity::Info));
        for variation in 0..8 {
            let mut q = p.clone();
            match variation {
                0 => q.board.vias[0].x = 5.0,
                1 => q.board.vias[0].net_name = Some("other".into()),
                2 => q.board.vias[0].drill = 1.0,
                3 => q.board.vias[0].stack.as_mut().unwrap().capping = None,
                4 => q.board.stackup = Some(Default::default()),
                5 => q.design_rules.via_in_pad_plan = ViaInPadPlan::EpoxyFilledCapped,
                6 => q.id.push('x'),
                _ => q.board.vias[0].stack.as_mut().unwrap().end_layer = "in2_copper".into(),
            }
            let finding = check(&q);
            assert_eq!(matches!(finding.severity, ValidationSeverity::Warning),
                matches!(variation, 0 | 1 | 3 | 5), "variation {variation}");
            assert!(!finding.detail.unwrap().requirements.iter().any(|r|
                r.field == "dfm_owner_process_acceptance" && r.actual_value.is_some()));

        }
        p.design_rules.dfm_owner_process_acceptances.clear();
        p.design_rules
            .dfm_process_approvals
            .push(core_rs::DfmProcessApproval {
                geometry_key: key,
                process: core_rs::DfmViaProcess::CopperFilledPlanarized,
                reviewed_by: "test".into(),
                evidence: "synthetic test".into(),
            });
        assert!(matches!(check(&p).severity, ValidationSeverity::Info));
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

    #[test]
    fn silkscreen_policy_defaults_and_deduplicates_per_segment() {
        use crate::common::footprint::KicadSilkDto;
        use crate::library_state::{FootprintBody, FootprintModel, FootprintPad};
        use core_rs::{BoardPart, BoardSilkscreenPolicy, BoardTrace};

        let mut p = Project::new("silk");
        p.design_rules.jlcdfm_assembly_checks = true;
        p.board.soldermask_expansion = Some(0.0);
        p.board.parts.push(BoardPart {
            id: "part-u1".into(),
            component_id: "u1".into(),
            component_path: None,
            source_key: None,
            refdes: "U1".into(),
            footprint_ref: "FP_SILK".into(),
            x: 0.0,
            y: 0.0,
            layer: "front".into(),
            rotation: 0.0,
            flipped: false,
            lock: None,
        });
        // Pad spans [-5, 5] x [-3, 3]. A 2-segment polyline at y = 4.8 with
        // width 1.2 has gap = (4.8 - 0.6) - 3.0 = 1.2 (0.12 mm < 0.15 mm).
        let mut lib = HashMap::new();
        lib.insert(
            "FP_SILK".into(),
            ComponentFootprint {
                id: "FP_SILK".into(),
                supplier: String::new(),
                supplier_part_number: String::new(),
                manufacturer: None,
                mpn: None,
                symbol_ref: None,
                footprint_ref: Some("FP_SILK".into()),
                model_3d_ref: None,
                footprint_model: Some(FootprintModel {
                    width: 20.0,
                    height: 12.0,
                    body: FootprintBody {
                        x: 0.0,
                        y: 0.0,
                        width: 20.0,
                        height: 12.0,
                        round: None,
                    },
                    pads: vec![FootprintPad {
                        pin: "1".into(),
                        x: 5.0,
                        y: 3.0,
                        width: 10.0,
                        height: 6.0,
                        round: Some(false),
                        shape: Some("rect".into()),
                        angle: None,
                        roundrect_rratio: None,
                        plated_through: Some(false),
                        hole_diameter: None,
                        hole_shape: None,
                        hole_width: None,
                        hole_height: None,
                        opposite_side: None,
                    }],
                    silk: vec![KicadSilkDto {
                        side: "front".into(),
                        width: 1.2,
                        points: vec![[0.0, 10.8], [10.0, 10.8], [20.0, 10.8]],
                    }],
                }),
                pins: Vec::new(),
                added_at: String::new(),
                origin: None,
                ..Default::default()
            },
        );

        // With jlcdfm_assembly_checks = true and no explicit policy, default policy
        // widens and clips the footprint silkscreen so no DFM_SILK_* issues fire.
        let default_issues = assembly_dfm_issues(&p, &lib);
        assert!(
            !default_issues
                .iter()
                .any(|i| i.code == "DFM_SILK_PAD" || i.code == "DFM_SILK_WIDTH"),
            "unexpected DFM silk issues: {default_issues:?}"
        );

        // With an explicit tighter policy, the 2-segment polyline violates
        // 0.15 mm width and pad clearance, deduplicated to 1 issue per code/target.
        p.board.silkscreen_policy = Some(BoardSilkscreenPolicy {
            min_line_width: 1.0,
            mask_clearance: 1.0,
            edge_clearance: 2.0,
        });
        let issues = assembly_dfm_issues(&p, &lib);
        assert_eq!(
            issues.iter().filter(|i| i.code == "DFM_SILK_WIDTH").count(),
            1
        );
        assert_eq!(
            issues.iter().filter(|i| i.code == "DFM_SILK_PAD").count(),
            1
        );

        // Authored silkscreen traces crossing a pad still trigger DRC checks.
        p.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: "silk-1".into(),
            layer: "silkscreen".into(),
            width: 1.5,
            net_name: None,
            x1: -2.0,
            y1: 0.0,
            x2: 2.0,
            y2: 0.0,
        });
        assert!(!crate::common::board_graphics::authored_silk_drc(&p, &lib).is_empty());
    }
}
