//! Shared release policy: the editor may retain warnings while fabrication may not.
use core_rs::{
    IssueDetail, IssueLocation, IssueRequirement, Project, ValidationIssue, ValidationSeverity,
};

/// Findings are counted per via/land/side, not as unique physical vias.
#[derive(Debug, Default, serde::Serialize)]
pub(crate) struct ViaProcessAcceptanceSummary {
    pub findings: usize,
    pub unresolved: usize,
    pub process_specified: usize,
}

pub(crate) fn via_process_acceptance(issues: &[ValidationIssue]) -> ViaProcessAcceptanceSummary {
    let mut summary = ViaProcessAcceptanceSummary::default();
    for issue in issues.iter().filter(|i| i.code == "DFM_VIA_IN_PAD_PROCESS") {
        summary.findings += 1;
        let specified = issue.detail.as_ref().is_some_and(|d| {
            d.requirements
                .iter()
                .any(|r| r.field == "dfm_process_scope")
        }) && matches!(issue.severity, ValidationSeverity::Info);
        summary.process_specified += usize::from(specified);
        summary.unresolved += usize::from(!matches!(issue.severity, ValidationSeverity::Info));
    }
    summary
}

/// Partial-span vias are drilled per layer pair. A span naming a layer the
/// stackup no longer has (for example after reducing the layer count) has no
/// drill file to land in, so it blocks; valid spans only need the fabricator
/// to quote the sequential-lamination stackup, which stays a warning.
fn via_span_issues(project: &Project) -> Vec<ValidationIssue> {
    let layers = crate::auto_router::copper_layers(project.board.layer_count);
    let number = |name: &str| layers.iter().position(|l| l == name).map(|i| i + 1);
    let mut invalid = Vec::new();
    // (holes, filled+capped, smallest drill in canvas units)
    let mut pairs = std::collections::BTreeMap::<(usize, usize), (usize, usize, f64)>::new();
    for via in &project.board.vias {
        let Some(stack) = via.stack.as_ref().filter(|_| !via.is_through()) else {
            continue;
        };
        match (number(&stack.start_layer), number(&stack.end_layer)) {
            (Some(a), Some(b)) if a != b => {
                let row = pairs
                    .entry((a.min(b), a.max(b)))
                    .or_insert((0, 0, f64::INFINITY));
                row.0 += 1;
                row.2 = row.2.min(via.drill);
                row.1 += usize::from(stack.filling == Some(true) && stack.capping == Some(true));
            }
            _ => invalid.push(via),
        }
    }
    let mut issues = Vec::new();
    if let Some(first) = invalid.first() {
        let spans: std::collections::BTreeSet<String> = invalid
            .iter()
            .filter_map(|v| v.stack.as_ref())
            .map(|s| format!("{}-{}", s.start_layer, s.end_layer))
            .collect();
        issues.push(ValidationIssue {
            code: "MFG_VIA_SPAN_INVALID".into(),
            severity: ValidationSeverity::Error,
            message: format!(
                "{} vias span layers outside the {}-layer stackup ({})",
                invalid.len(),
                layers.len(),
                spans.into_iter().collect::<Vec<_>>().join(", ")
            ),
            hint: Some("Restore the layer count or move these vias to existing layers; no drill file can hold a hole between missing layers.".into()),
            location: Some(IssueLocation::default().with_via(&first.id).with_point(first.x, first.y)),
            detail: None,
        });
    }
    if !pairs.is_empty() {
        let total: usize = pairs.values().map(|row| row.0).sum();
        let summary = pairs
            .iter()
            .map(|((a, b), (count, filled, drill))| {
                // With a stackup, state the drilled dielectric depth and the
                // worst aspect ratio (depth / smallest drill) for the quote.
                let depth = project.board.stackup.as_ref().and_then(|s| {
                    s.dielectric_between_mm(&layers[a - 1], &layers[b - 1])
                });
                match depth {
                    Some(depth) if *drill > 0.0 => format!(
                        "L{a}-L{b} {count} ({filled} filled+capped; {depth:.3} mm deep, aspect {:.2}:1)",
                        depth / (drill / 10.0)
                    ),
                    _ => format!("L{a}-L{b} {count} ({filled} filled+capped)"),
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        issues.push(ValidationIssue {
            code: "MFG_HDI_VIA_PROCESS".into(),
            severity: if project.design_rules.hdi_steps.is_some() && pairs.values().all(|(count, filled, _)| count == filled) {
                ValidationSeverity::Info
            } else { ValidationSeverity::Warning },
            message: format!("{total} blind/buried/micro vias are drilled per layer pair: {summary}"),
            hint: Some("Each layer pair has its own Excellon file. Include the build-up and filling requirements in the submission.".into()),
            location: None,
            detail: None,
        });
    }
    issues
}

pub(crate) fn configuration_issues(project: &Project) -> Vec<ValidationIssue> {
    let mut issues = crate::common::board_artwork::validation_issues(project);
    issues.extend(crate::common::copper_graphics::validation_issues(project));
    issues.extend(crate::common::imported_zones::validation_issues(project));
    if let Some(report) = &project.import_report {
        for finding in report.findings.iter().filter(|f| f.blocks_fabrication) {
            issues.push(ValidationIssue {
                code: "MFG_IMPORT_INCOMPLETE".into(), severity: ValidationSeverity::Error,
                message: format!("{} ({} items): {}",finding.code,finding.count,finding.message),
                hint: Some("Resolve the source-import fidelity gap before fabrication. The import report is preserved in project archives.".into()),location:None,detail:None,
            });
        }
    }
    issues.extend(via_span_issues(project));
    if project.design_rules.hdi_steps.is_some() {
        let stack = project.board.stackup.as_ref();
        let requirements = stack.is_none()
            && project.design_rules.hdi_enig_requirements
            && project
                .design_rules
                .hdi_core(project.board.layer_count)
                .is_some();
        if !requirements
            && !stack
                .and_then(|s| s.copper_finish.as_deref())
                .is_some_and(|f| f.eq_ignore_ascii_case("ENIG"))
        {
            issues.push(ValidationIssue {
                code:"MFG_HDI_STACKUP_REQUIRED".into(), severity:ValidationSeverity::Error,
                message:"Specify HDI build-up requirements with ENIG or provide a valid ENIG stackup".into(),
                hint:Some("Select the ENIG requirements in design rules. A supplied physical stackup must itself specify ENIG.".into()),
                location:None,detail:None,
            });
        }
    }
    if let Some(stackup) = &project.board.stackup {
        let problems = stackup.problems(project.board.layer_count);
        if !problems.is_empty() {
            issues.push(ValidationIssue {
                code: "MFG_STACKUP_INVALID".into(),
                severity: ValidationSeverity::Error,
                message: format!("The board stackup cannot be built as declared: {}", problems.join("; ")),
                hint: Some("Correct the stackup (or restore the layer count) so every copper layer appears once, in order, with dielectric between neighbours; the Gerber job file carries this stackup to the fabricator.".into()),
                location: None,
                detail: None,
            });
        }
    }
    if !project.design_rules.jlcdfm_assembly_checks {
        issues.push(ValidationIssue {
            code: "DFM_CHECKS_DISABLED".into(), severity: ValidationSeverity::Warning,
        message: "Manufacturing/assembly DFM checks are disabled; fabrication export is blocked".into(),
        hint: Some("Enable jlcdfm_assembly_checks in the saved design rules and resolve the resulting geometry and process findings. Preview export remains available for review.".into()),
        location: None,
        detail: Some(IssueDetail { collision: None, requirements: vec![IssueRequirement {
            field: "design_rules.jlcdfm_assembly_checks".into(), actual_value: Some("false".into()), required_value: "true".into(),
        }] }),
    });
    }
    issues
}

/// Do not weaken electrical errors or promote every unrelated advisory blindly.
pub(crate) fn blocks_fabrication(i: &ValidationIssue) -> bool {
    matches!(i.severity, ValidationSeverity::Error)
        || (matches!(i.severity, ValidationSeverity::Warning)
            && (i.code.starts_with("DFM_")
                || matches!(
                    i.code.as_str(),
                    "BOARD_DESIGN_RULES_LAYER_MISMATCH"
                        | "BOARD_COPPER_CLEARANCE"
                        | "BOARD_TRACE_PAD_CLEARANCE"
                        | "BOARD_VIA_PAD_CLEARANCE"
                        | "BOARD_VIA_TRACK_CLEARANCE"
                        | "BOARD_VIA_VIA_CLEARANCE"
                        | "BOARD_EDGE_CLEARANCE"
                        | "BOARD_TRACK_TOO_THIN"
                        | "BOARD_PART_OVERLAP"
                )))
}

pub(crate) fn recorded_via_process(
    issues: &[ValidationIssue],
) -> Option<crate::export::GerberViaProcess> {
    issues
        .iter()
        .any(|i| {
            i.code == "DFM_VIA_IN_PAD_PROCESS"
                && matches!(i.severity, ValidationSeverity::Info)
                && !i.detail.as_ref().is_some_and(|d| {
                    d.requirements.iter().any(|r| {
                        (r.field == "via_in_pad_process"
                            && serde_json::from_str::<serde_json::Value>(&r.required_value)
                                .is_ok_and(|spec| spec["process"] == "copper_filled_planarized"))
                            || r.actual_value
                                .as_deref()
                                .is_some_and(|v| v.starts_with("copper_filled_planarized;"))
                    })
                })
        })
        .then_some(crate::export::GerberViaProcess::EpoxyFilledCapped)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn issue(code: &str, severity: ValidationSeverity) -> ValidationIssue {
        ValidationIssue {
            code: code.into(),
            severity,
            message: String::new(),
            hint: None,
            location: None,
            detail: None,
        }
    }
    #[test]
    fn explicit_hdi_requirements_do_not_override_invalid_physical_data() {
        let mut p = Project::new("submission");
        p.board.layer_count = 8;
        p.design_rules = core_rs::DesignRulesConfig::jlcpcb_hdi(3);
        let missing = |p: &Project| {
            configuration_issues(p)
                .iter()
                .any(|i| i.code == "MFG_HDI_STACKUP_REQUIRED")
        };
        assert!(missing(&p));
        p.design_rules.hdi_enig_requirements = true;
        assert!(!missing(&p));
        assert!(p.board.stackup.is_none());
        p.board.stackup = Some(Default::default());
        assert!(missing(&p));
        assert!(configuration_issues(&p)
            .iter()
            .any(|i| i.code == "MFG_STACKUP_INVALID"));
    }
    #[test]
    fn unresolved_dfm_and_manufacturing_warnings_block_but_recorded_process_does_not() {
        for code in [
            "DFM_CHECKS_DISABLED",
            "BOARD_DESIGN_RULES_LAYER_MISMATCH",
            "DFM_POUR_NECK",
            "DFM_POUR_NECK_UNCHECKED",
            "DFM_TRACE_SPACING",
            "DFM_VIA_IN_PAD_PROCESS",
            "BOARD_TRACE_PAD_CLEARANCE",
            "BOARD_TRACK_TOO_THIN",
        ] {
            assert!(blocks_fabrication(&issue(
                code,
                ValidationSeverity::Warning
            )));
        }
        assert!(!blocks_fabrication(&issue(
            "DFM_VIA_IN_PAD_PROCESS",
            ValidationSeverity::Info
        )));
        assert!(blocks_fabrication(&issue(
            "BOARD_COPPER_SHORT",
            ValidationSeverity::Error
        )));
        assert!(!blocks_fabrication(&issue(
            "BOARD_PLACEMENT_GROUP_SPREAD",
            ValidationSeverity::Warning
        )));
    }
}
