//! Manufacturing readiness as separate stages, never one "ready" flag.
//!
//! The Gerber gate, the sourcing plan and the design checks each answer a
//! different question; folding them into one boolean let a passing Gerber gate
//! read as "ready to build" while stock and assembly rotation were never
//! checked. Each stage here is `pass`, `fail`, `unverified` or
//! `not_applicable`, and `unverified` is never counted as either of the others.
use crate::auth::State;
use crate::projects::{board_design_check_issues, project_validation_report};
use crate::routes::components::critical_part_review;
use crate::{project_revision, AppState, ErrorResponse};
use axum::{
    extract::Path,
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use core_rs::{Project, ValidationIssue, ValidationSeverity};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StageStatus {
    Pass,
    Fail,
    Unverified,
    NotApplicable,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct Stage {
    pub(crate) id: &'static str,
    pub(crate) label: &'static str,
    pub(crate) status: StageStatus,
    pub(crate) reason: String,
    pub(crate) evidence: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) next_action: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct ManufacturingStatus {
    pub(crate) project_id: String,
    pub(crate) revision: String,
    /// True only when every stage is `pass` or `not_applicable`.
    pub(crate) ready_to_order: bool,
    pub(crate) counts: BTreeMap<&'static str, usize>,
    pub(crate) stages: Vec<Stage>,
}

fn code_counts<'a>(issues: impl Iterator<Item = &'a ValidationIssue>) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for issue in issues {
        *counts.entry(issue.code.clone()).or_insert(0) += 1;
    }
    counts
}

fn is_error(issue: &ValidationIssue) -> bool {
    matches!(issue.severity, ValidationSeverity::Error)
}

fn is_warning(issue: &ValidationIssue) -> bool {
    matches!(issue.severity, ValidationSeverity::Warning)
}

/// Critical-part evidence has its own stage; keep it out of the design checks
/// so one missing datasheet revision is not reported twice as two failures.
#[cfg(test)]
const CRITICAL_PART_CODE: &str = "MFG_CRITICAL_PART_UNVERIFIED";
const CRITICAL_PART_PREFIX: &str = "MFG_CRITICAL_PART_";

fn design_stage(validation: &[ValidationIssue], board: &[ValidationIssue]) -> Stage {
    let relevant = |issue: &&ValidationIssue| !issue.code.starts_with(CRITICAL_PART_PREFIX);
    let validation: Vec<_> = validation.iter().filter(relevant).collect();
    let board: Vec<_> = board.iter().filter(relevant).collect();
    let errors = validation
        .iter()
        .chain(&board)
        .filter(|issue| is_error(issue))
        .count();
    let warnings = validation
        .iter()
        .chain(&board)
        .filter(|issue| is_warning(issue))
        .count();
    let evidence = json!({
        "validation": {
            "errors": code_counts(validation.iter().copied().filter(|issue| is_error(issue))),
            "warnings": code_counts(validation.iter().copied().filter(|issue| is_warning(issue))),
        },
        "board_design_check": {
            "errors": code_counts(board.iter().copied().filter(|issue| is_error(issue))),
            "warnings": code_counts(board.iter().copied().filter(|issue| is_warning(issue))),
        },
    });
    let (status, reason, next_action) = if errors > 0 {
        (
            StageStatus::Fail,
            format!("{errors} design-check error(s) outside critical-part evidence"),
            Some(
                "Run run_validation and run_board_design_check and fix the listed errors"
                    .to_string(),
            ),
        )
    } else if warnings > 0 {
        (
            StageStatus::Unverified,
            format!("no errors; {warnings} warning(s) still need a documented disposition"),
            Some("Fix each warning or record why it is acceptable".to_string()),
        )
    } else {
        (
            StageStatus::Pass,
            "ERC/DRC and board design check report no errors or warnings".to_string(),
            None,
        )
    };
    Stage {
        id: "design_checks",
        label: "Schematic and routing checks",
        status,
        reason,
        evidence,
        next_action,
    }
}

fn critical_parts_stage(critical_count: usize, issues: &[ValidationIssue]) -> Stage {
    let parts: Vec<Value> = issues
        .iter()
        .map(|issue| {
            json!({
                "component": issue.location.as_ref().and_then(|location| location.component_id.clone()),
                "message": issue.message,
                "requirements": issue.detail.as_ref().map(|detail| detail.requirements.clone()).unwrap_or_default(),
            })
        })
        .collect();
    let failed = issues.iter().any(|issue| {
        issue.detail.as_ref().is_some_and(|detail| {
            detail
                .requirements
                .iter()
                .any(|requirement| requirement.actual_value.as_deref() == Some("failed"))
        })
    });
    let (status, reason, next_action) = if critical_count == 0 {
        (
            StageStatus::NotApplicable,
            "no part is marked critical".to_string(),
            None,
        )
    } else if failed {
        (
            StageStatus::Fail,
            "a critical part's pin map or footprint review is recorded as failed".to_string(),
            Some(
                "Correct the part against its primary source, then record the review again"
                    .to_string(),
            ),
        )
    } else if !issues.is_empty() {
        let unstructured = issues.iter().filter(|issue| !is_error(issue)).count();
        let incomplete = issues.len() - unstructured;
        (
            StageStatus::Unverified,
            match (incomplete, unstructured) {
                (0, n) => format!("{n} of {critical_count} critical part(s) are verified only in prose, without per-document evidence"),
                (n, 0) => format!("{n} of {critical_count} critical part(s) lack complete primary-source evidence"),
                (n, m) => format!("{n} of {critical_count} critical part(s) lack complete evidence; {m} more are verified only in prose"),
            },
            Some("Record the pin table, package drawing and land pattern with record_part_evidence".to_string()),
        )
    } else {
        (
            StageStatus::Pass,
            format!("all {critical_count} critical part(s) carry reviewed evidence"),
            None,
        )
    };
    Stage {
        id: "critical_part_evidence",
        label: "Critical-part primary-source evidence",
        status,
        reason,
        evidence: json!({ "critical_parts": critical_count, "unverified": parts }),
        next_action,
    }
}

fn fabrication_stage(pth: Result<(), String>, board: &[ValidationIssue]) -> Stage {
    let process_acceptance = crate::common::fabrication_gate::via_process_acceptance(board);
    let blockers: Vec<_> = board
        .iter()
        .filter(|issue| crate::common::fabrication_gate::blocks_fabrication(issue))
        .collect();
    let (status, reason, next_action) = if let Err(error) = &pth {
        (
            StageStatus::Fail,
            format!("Gerber export blocked: {error}"),
            Some("Fix the plated-through-hole drill metadata".to_string()),
        )
    } else if !blockers.is_empty() {
        (
            StageStatus::Fail,
            format!(
                "Gerber export blocked by {} unresolved board/DFM blocker(s)",
                blockers.len()
            ),
            Some("Clear the blockers; export_gerber lists each one".to_string()),
        )
    } else {
        (
            StageStatus::Pass,
            if process_acceptance.designer_accepted > 0
                && process_acceptance.manufacturer_confirmation_pending > 0
            {
                format!("Gerber/Excellon export gate passes with {} designer-accepted process finding(s); manufacturer confirmation remains unverified", process_acceptance.designer_accepted)
            } else {
                "Gerber/Excellon export gate passes".to_string()
            },
            None,
        )
    };
    Stage {
        id: "fabrication_files",
        label: "PCB fabrication files",
        status,
        reason,
        evidence: json!({
            "pth_drill_gate": pth.err(),
            "blockers": code_counts(blockers.into_iter()),
            "via_process_acceptance": process_acceptance,
        }),
        next_action,
    }
}

fn sourcing_stages(sourcing: Result<Value, String>) -> [Stage; 3] {
    let view = match sourcing {
        Ok(view) => view,
        Err(error) => {
            let unavailable = |id, label| Stage {
                id,
                label,
                status: StageStatus::Unverified,
                reason: format!("sourcing view unavailable: {error}"),
                evidence: Value::Null,
                next_action: Some(
                    "Fix the schematic issue reported by get_project_sourcing".to_string(),
                ),
            };
            return [
                unavailable("bom_mapping", "BOM supplier mapping"),
                unavailable("inventory_and_price", "Stock and price"),
                unavailable("assembly_orientation", "Assembly rotation and polarity"),
            ];
        }
    };
    let summary = &view["summary"];
    let count = |key: &str| summary[key].as_u64().unwrap_or(0);
    let (selected, pending, stale, orphaned, hand, not_assembled) = (
        count("selected"),
        count("pending"),
        count("stale"),
        count("orphaned"),
        count("hand"),
        count("not_assembled"),
    );
    let assembled = count("front_assembly") + count("back_assembly");
    let (bom_status, bom_reason, bom_next) = if selected + pending + stale + hand + not_assembled
        == 0
    {
        (
            StageStatus::NotApplicable,
            "no physical component needs sourcing".to_string(),
            None,
        )
    } else if stale > 0 {
        (
            StageStatus::Fail,
            format!("{stale} supplier selection(s) no longer fit their component"),
            Some("Re-select the stale parts in the sourcing plan".to_string()),
        )
    } else if pending > 0 || orphaned > 0 || selected == 0 {
        (
            StageStatus::Unverified,
            format!(
                "{pending} part(s) without a supplier selection, {orphaned} orphaned selection(s)"
            ),
            Some("Complete the sourcing plan with set_project_sourcing".to_string()),
        )
    } else {
        (
            StageStatus::Pass,
            format!("{selected} part(s) mapped to catalog entries, {hand} hand-assembled, {not_assembled} excluded as not assembled"),
            None,
        )
    };
    let bom = Stage {
        id: "bom_mapping",
        label: "BOM supplier mapping",
        status: bom_status,
        reason: bom_reason,
        evidence: json!({
            "summary": summary,
            "catalog_revision": view["catalog_revision"],
        }),
        next_action: bom_next,
    };
    let none_assembled = assembled == 0;
    let inventory = Stage {
        id: "inventory_and_price",
        label: "Stock and price",
        status: if none_assembled {
            StageStatus::NotApplicable
        } else {
            StageStatus::Unverified
        },
        reason: if none_assembled {
            "no part is assigned to supplier assembly".to_string()
        } else {
            "catalog entries are not live stock: availability and price are not fetched".to_string()
        },
        evidence: json!({
            "inventory_status": view["inventory_status"],
            "price_status": view["price_status"],
            "board_quantity": view["board_quantity"],
        }),
        next_action: (!none_assembled)
            .then(|| "Confirm stock and price for the order quantity at the supplier".to_string()),
    };
    let orientation = Stage {
        id: "assembly_orientation",
        label: "Assembly rotation and polarity",
        status: if none_assembled { StageStatus::NotApplicable } else { StageStatus::Unverified },
        reason: if none_assembled {
            "no part is assigned to supplier assembly".to_string()
        } else {
            format!("{assembled} placed part(s): footprint zero-rotation is not cross-checked against the supplier's assembly models")
        },
        evidence: json!({
            "front_assembly": count("front_assembly"),
            "back_assembly": count("back_assembly"),
            "unplaced": count("unplaced"),
        }),
        next_action: (!none_assembled).then(|| {
            "Check pin 1 and polarity of every assembled part in the supplier's placement preview".to_string()
        }),
    };
    [bom, inventory, orientation]
}

fn pcba_assembly_stage(pcba: &crate::pcba_check::PcbaCheckReport) -> Stage {
    if !pcba.applicable {
        return Stage {
            id: "pcba_assembly",
            label: "PCBA assembly checks",
            status: StageStatus::NotApplicable,
            reason: "no assembled SMD/PCBA part on the board".to_string(),
            evidence: json!({ "profile": pcba.profile, "summary": pcba.summary }),
            next_action: None,
        };
    }
    let error_codes = code_counts(
        pcba.issues
            .iter()
            .filter(|issue| is_error(issue)),
    );
    let warning_codes = code_counts(
        pcba.issues
            .iter()
            .filter(|issue| is_warning(issue)),
    );
    let info_codes = code_counts(
        pcba.issues
            .iter()
            .filter(|issue| matches!(issue.severity, ValidationSeverity::Info)),
    );
    let (status, reason, next_action) = if pcba.summary.errors > 0 {
        (
            StageStatus::Fail,
            format!("{} PCBA error(s) and {} warning(s) found", pcba.summary.errors, pcba.summary.warnings),
            Some("Run run_pcba_check and resolve all PCBA errors before SMT ordering".to_string()),
        )
    } else if pcba.summary.warnings > 0 {
        (
            StageStatus::Unverified,
            format!("no PCBA errors; {} PCBA warning(s) require assembly review", pcba.summary.warnings),
            Some("Run run_pcba_check to inspect orientation, edge, mask dam, screw-head, or tombstone warnings".to_string()),
        )
    } else {
        (
            StageStatus::Pass,
            format!(
                "all {} assembled part(s) pass PCBA checks (recommended service: {})",
                pcba.summary.assembled_count, pcba.summary.recommended_service
            ),
            None,
        )
    };
    Stage {
        id: "pcba_assembly",
        label: "PCBA assembly checks",
        status,
        reason,
        evidence: json!({
            "profile": pcba.profile,
            "summary": pcba.summary,
            "errors": error_codes,
            "warnings": warning_codes,
            "info": info_codes,
        }),
        next_action,
    }
}

fn refine_orientation_stage(stage: &mut Stage, pcba: &crate::pcba_check::PcbaCheckReport) {
    if stage.id != "assembly_orientation"
        || !pcba.applicable
        || pcba.summary.assembled_count == 0
        || stage.status == StageStatus::NotApplicable
    {
        return;
    }
    let verified = pcba.summary.verified_orientation_count;
    let unverified = pcba.summary.unverified_orientation_count;
    stage.evidence = json!({
        "front_assembly": pcba.summary.front_smt,
        "back_assembly": pcba.summary.back_smt,
        "assembled": pcba.summary.assembled_count,
        "verified": verified,
        "unverified": unverified,
        "polarized_unverified": pcba.summary.polarized_unverified_count,
        "non_polarized_unverified": pcba.summary.non_polarized_unverified_count,
    });
    if unverified == 0 {
        stage.status = StageStatus::Pass;
        stage.reason = format!(
            "all {} assembled part(s) carry verified JLCPCB/EasyEDA orientations",
            pcba.summary.assembled_count
        );
        stage.next_action = None;
    } else {
        stage.status = StageStatus::Unverified;
        stage.reason = format!(
            "{unverified} of {} assembled part(s) lack verified JLCPCB orientation ({} polarized)",
            pcba.summary.assembled_count, pcba.summary.polarized_unverified_count
        );
        stage.next_action = Some(
            "Run resolve_jlcpcb_orientations or verify pin 1 in supplier placement preview and record rotation_reviews".to_string(),
        );
    }
}

fn electrical_stage(project: &Project, paths: &[Value]) -> Stage {
    let empty = project.board.parts.is_empty();
    let base = |status, reason: String, next: Option<&str>| Stage {
        id: "electrical_thermal",
        label: "Current, voltage drop and thermal",
        status,
        reason,
        evidence: json!({ "power_paths": paths }),
        next_action: next.map(str::to_string),
    };
    if empty {
        return base(
            StageStatus::NotApplicable,
            "the board has no parts".into(),
            None,
        );
    }
    if paths.is_empty() {
        return base(
            StageStatus::Unverified,
            "no power path is recorded; connectivity and DRC do not establish current capacity".into(),
            Some("Record each high-current path with set_power_path (current, copper weight, temperature rise, drop)"),
        );
    }
    let status_of = |path: &Value| path["status"].as_str().unwrap_or("unverified").to_string();
    let failed: Vec<_> = paths.iter().filter(|p| status_of(p) == "fail").collect();
    let open: Vec<_> = paths
        .iter()
        .filter(|p| status_of(p) == "unverified")
        .collect();
    if !failed.is_empty() {
        base(
            StageStatus::Fail,
            format!(
                "{} power path(s) fail their current or drop conditions",
                failed.len()
            ),
            Some("Widen the listed necks or add copper, then re-check get_power_paths"),
        )
    } else if !open.is_empty() {
        base(
            StageStatus::Unverified,
            format!("{} power path(s) cannot be judged yet (missing conditions, pours or sense wiring)", open.len()),
            Some("Enter the missing conditions and resolve each 'unverified' item in get_power_paths"),
        )
    } else {
        base(
            StageStatus::Pass,
            format!("all {} power path(s) meet the IPC-2221 width and DC-drop estimate (not a thermal simulation)", paths.len()),
            None,
        )
    }
}

pub(crate) async fn manufacturing_status(
    state: &AppState,
    project: &Project,
) -> ManufacturingStatus {
    let validation = project_validation_report(state, project).await.issues;
    let library = state.project_footprints(project).await;
    let board = board_design_check_issues(project, &library, &state.paths.root);
    drop(library);
    manufacturing_status_from(state, project, &validation, &board).await
}

/// The same report from check results the caller already has, so the
/// design-stage report does not run every check twice.
pub(crate) async fn manufacturing_status_from(
    state: &AppState,
    project: &Project,
    validation: &[ValidationIssue],
    board: &[ValidationIssue],
) -> ManufacturingStatus {
    let library = state.project_footprints(project).await;
    let pth = crate::export::pth_drill_gate(project, &library);
    let power_paths = crate::power_paths::analyze(project, &library);
    let pcba = crate::pcba_check::run_pcba_check(
        project,
        &library,
        crate::pcba_check::PcbaProfile::JlcpcbEconomic,
    );
    drop(library);
    let (critical_count, critical_issues) = critical_part_review(project, &state.paths.root);
    let sourcing =
        crate::routes::sourcing::sourcing_view(project, &crate::routes::sourcing::catalog());

    let mut stages = vec![
        design_stage(validation, board),
        critical_parts_stage(critical_count, &critical_issues),
        fabrication_stage(pth, board),
    ];
    stages.extend(sourcing_stages(sourcing));
    for stage in &mut stages {
        refine_orientation_stage(stage, &pcba);
    }
    stages.push(electrical_stage(project, &power_paths));
    stages.push(pcba_assembly_stage(&pcba));

    let mut counts = BTreeMap::new();
    for stage in &stages {
        let key = match stage.status {
            StageStatus::Pass => "pass",
            StageStatus::Fail => "fail",
            StageStatus::Unverified => "unverified",
            StageStatus::NotApplicable => "not_applicable",
        };
        *counts.entry(key).or_insert(0) += 1;
    }
    ManufacturingStatus {
        project_id: project.id.clone(),
        revision: project_revision(project).to_string(),
        ready_to_order: stages
            .iter()
            .all(|stage| matches!(stage.status, StageStatus::Pass | StageStatus::NotApplicable)),
        counts,
        stages,
    }
}

/// GET /api/v1/projects/:id/manufacturing-status
pub(crate) async fn get_manufacturing_status(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Response {
    let project = state.projects.read().await.get(&id).cloned();
    let Some(project) = project else {
        return (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("project not found: {id}"),
            }),
        )
            .into_response();
    };
    Json(manufacturing_status(&state, &project).await).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_rs::{IssueDetail, IssueRequirement};

    fn issue(code: &str, severity: ValidationSeverity) -> ValidationIssue {
        ValidationIssue {
            code: code.to_string(),
            severity,
            message: code.to_string(),
            hint: None,
            location: None,
            detail: None,
        }
    }

    #[test]
    fn warnings_alone_are_unverified_not_pass() {
        let stage = design_stage(
            &[],
            &[issue("BOARD_COPPER_CLEARANCE", ValidationSeverity::Warning)],
        );
        assert_eq!(stage.status, StageStatus::Unverified);
    }

    #[test]
    fn critical_part_evidence_does_not_fail_the_design_stage_twice() {
        let critical = issue(CRITICAL_PART_CODE, ValidationSeverity::Error);
        let stage = design_stage(
            std::slice::from_ref(&critical),
            std::slice::from_ref(&critical),
        );
        assert_eq!(stage.status, StageStatus::Pass);
    }

    #[test]
    fn a_passing_gerber_gate_leaves_stock_and_rotation_unverified() {
        let fabrication = fabrication_stage(Ok(()), &[]);
        assert_eq!(fabrication.status, StageStatus::Pass);
        let [bom, inventory, orientation] = sourcing_stages(Ok(json!({
            "summary": { "selected": 105, "pending": 0, "stale": 0, "orphaned": 0, "hand": 9,
                         "front_assembly": 80, "back_assembly": 25, "unplaced": 0 },
            "inventory_status": "not_verified",
        })));
        assert_eq!(bom.status, StageStatus::Pass);
        assert_eq!(inventory.status, StageStatus::Unverified);
        assert_eq!(orientation.status, StageStatus::Unverified);
    }

    #[test]
    fn designer_release_keeps_manufacturer_confirmation_explicitly_pending() {
        let mut accepted = issue("DFM_VIA_IN_PAD_PROCESS", ValidationSeverity::Info);
        accepted.detail = Some(IssueDetail {
            collision: None,
            requirements: vec![
                IssueRequirement {
                    field: "dfm_process_approval".into(),
                    actual_value: None,
                    required_value: "via-in-pad-v1:test".into(),
                },
                IssueRequirement {
                    field: "dfm_owner_process_acceptance".into(),
                    actual_value: Some("test owner acceptance".into()),
                    required_value: "via-in-pad-v1:test".into(),
                },
            ],
        });
        let stage = fabrication_stage(Ok(()), &[accepted.clone()]);
        assert_eq!(stage.status, StageStatus::Pass);
        assert!(stage
            .reason
            .contains("manufacturer confirmation remains unverified"));
        assert_eq!(
            stage.evidence["via_process_acceptance"]["manufacturer_qualified"],
            0
        );
        assert_eq!(
            stage.evidence["via_process_acceptance"]["designer_accepted"],
            1
        );
        assert_eq!(
            stage.evidence["via_process_acceptance"]["manufacturer_confirmation_pending"],
            1
        );
        let blocked = fabrication_stage(
            Ok(()),
            &[
                accepted,
                issue("BOARD_COPPER_SHORT", ValidationSeverity::Error),
            ],
        );
        assert_eq!(blocked.status, StageStatus::Fail);
    }

    #[test]
    fn a_failed_review_is_fail_and_a_missing_one_is_unverified() {
        let with = |actual: Option<&str>| {
            let mut issue = issue(CRITICAL_PART_CODE, ValidationSeverity::Error);
            issue.detail = Some(IssueDetail {
                collision: None,
                requirements: vec![IssueRequirement {
                    field: "footprint_verification".into(),
                    actual_value: actual.map(str::to_string),
                    required_value: "verified".into(),
                }],
            });
            issue
        };
        assert_eq!(
            critical_parts_stage(1, &[with(Some("failed"))]).status,
            StageStatus::Fail
        );
        assert_eq!(
            critical_parts_stage(1, &[with(Some("pending"))]).status,
            StageStatus::Unverified
        );
        assert_eq!(
            critical_parts_stage(0, &[]).status,
            StageStatus::NotApplicable
        );
        assert_eq!(critical_parts_stage(2, &[]).status, StageStatus::Pass);
    }

    #[test]
    fn pcba_stage_and_orientation_stage_reflect_pcba_report() {
        let report = crate::pcba_check::PcbaCheckReport {
            project_id: "p".into(),
            profile: crate::pcba_check::PcbaProfile::JlcpcbEconomic,
            applicable: true,
            summary: crate::pcba_check::PcbaSummary {
                errors: 0,
                warnings: 0,
                info: 0,
                assembled_count: 3,
                front_smt: 3,
                back_smt: 0,
                unplaced_count: 0,
                verified_orientation_count: 3,
                unverified_orientation_count: 0,
                polarized_unverified_count: 0,
                non_polarized_unverified_count: 0,
                extended_unique_parts: 1,
                recommended_service: "economic",
            },
            issues: vec![],
        };
        let stage = pcba_assembly_stage(&report);
        assert_eq!(stage.status, StageStatus::Pass);

        let mut orient = Stage {
            id: "assembly_orientation",
            label: "Assembly rotation and polarity",
            status: StageStatus::Unverified,
            reason: "unverified".into(),
            evidence: Value::Null,
            next_action: Some("verify".into()),
        };
        refine_orientation_stage(&mut orient, &report);
        assert_eq!(orient.status, StageStatus::Pass);
        assert!(orient.next_action.is_none());
    }
}
