//! Where a design stands in the six-stage board workflow
//! (`mcp-server/skills/air-eda-board-workflow`): schematic, board rules,
//! placement, BGA fanout, routing, release.
//!
//! Every check already exists; this report sorts their issues into the stage
//! whose gate they belong to, so an agent can tell a placement failure from an
//! expected "not routed yet" and resume at the earliest stage whose gate
//! fails. Each issue code belongs to exactly one stage; a code nobody has
//! mapped falls into the release stage, so nothing is ever dropped.
#[path = "design_stage/placement.rs"]
mod placement;

use crate::auth::State;
use crate::common::footprint::{resolve_board_pads, BoardPad};
use crate::manufacturing_status::{manufacturing_status_from, StageStatus};
use crate::projects::{board_design_check_issues, project_validation_report};
use crate::{project_revision, AppState, ErrorResponse};
use axum::{
    extract::{Path, Query},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use core_rs::{Project, ValidationIssue, ValidationSeverity};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StageId {
    Schematic,
    Rules,
    Placement,
    Fanout,
    Routing,
    Release,
}

const ORDER: [StageId; 6] = [
    StageId::Schematic,
    StageId::Rules,
    StageId::Placement,
    StageId::Fanout,
    StageId::Routing,
    StageId::Release,
];

impl StageId {
    fn number(self) -> usize {
        ORDER.iter().position(|s| *s == self).unwrap() + 1
    }
    fn label(self) -> &'static str {
        match self {
            StageId::Schematic => "Schematic",
            StageId::Rules => "Board rules and constraints",
            StageId::Placement => "Part placement",
            StageId::Fanout => "BGA and fine-pitch fanout",
            StageId::Routing => "Routing",
            StageId::Release => "DRC, DFM and release",
        }
    }
}

/// The stage whose gate an issue belongs to.
pub(crate) fn stage_of(issue: &ValidationIssue) -> StageId {
    let code = issue.code.as_str();
    let interpart_pads = || {
        let collision = issue
            .detail
            .as_ref()
            .and_then(|detail| detail.collision.as_ref());
        collision.is_some_and(|c| {
            c.subject.kind == "pad"
                && c.other.kind == "pad"
                && c.subject.part_id.is_some()
                && c.other.part_id.is_some()
                && c.subject.part_id != c.other.part_id
        })
    };
    let on_copper = issue
        .location
        .as_ref()
        .is_some_and(|l| l.trace_id.is_some() || l.via_id.is_some());
    match code {
        _ if code.starts_with("ERC_")
            || code.starts_with("SCH_")
            || code.starts_with("HIER_")
            || code.starts_with("DRC_") =>
        {
            StageId::Schematic
        }
        "BOARD_DESIGN_RULES_LAYER_MISMATCH"
        | "BOARD_FABRICATION_PROFILE_INVALID"
        | "MFG_HDI_STACKUP_REQUIRED"
        | "MFG_STACKUP_INVALID"
        | "HDI_LAYER_COUNT" => StageId::Rules,
        _ if code.starts_with("PROJECT_RULE") || code.starts_with("PHYSICAL_STACKUP_") => {
            StageId::Rules
        }
        // Copper that crosses the edge or a keep-out is a routing problem; a
        // part that does is a placement problem.
        // A drill-to-pad or pad-spacing violation between two footprints
        // can be corrected before routing. The same codes also cover vias
        // and features within one footprint, which belong to other stages.
        "DFM_PAD_SPACING" | "BOARD_HOLE_CLEARANCE" if interpart_pads() => StageId::Placement,
        "BOARD_EDGE_CLEARANCE" | "BOARD_KEEPOUT_VIOLATION" if on_copper => StageId::Routing,
        "BOARD_EDGE_CLEARANCE"
        | "BOARD_KEEPOUT_VIOLATION"
        | "BOARD_COMPONENT_NOT_PLACED"
        | "BOARD_PART_UNKNOWN_COMPONENT"
        | "BOARD_DUPLICATE_PART_ID"
        | "BOARD_DUPLICATE_COMPONENT_REALIZATION"
        | "BOARD_PART_FOOTPRINT_MISSING"
        | "BOARD_PART_INVALID_LAYER"
        | "BOARD_PART_OVERLAP"
        | "BOARD_COMPONENT_HEIGHT"
        | "BOARD_COMPONENT_HEIGHT_UNVERIFIED"
        | "BOARD_PLACEMENT_PAD_CLEARANCE"
        | "BOARD_PAD_EDGE_CLEARANCE"
        | "BOARD_PAD_OUTSIDE_OUTLINE"
        | "BOARD_OUTLINE_INVALID"
        | "BOARD_PLACEMENT_GROUP_SPREAD" => StageId::Placement,
        "DFM_VIA_IN_PAD_PROCESS"
        | "DFM_VIA_IN_PAD_TOLERANCE"
        | "HDI_VIA_DEPTH"
        | "HDI_VIA_SPAN"
        | "HDI_VIA_SIZE"
        | "HDI_VIA_FINISH"
        | "MFG_HDI_VIA_PROCESS"
        | "DFM_VIA_TO_PAD"
        | "DFM_VIA_ANNULAR_RING"
        | "BOARD_VIA_SIZE_RULE"
        | "BOARD_VIA_DRILL_TOO_LARGE" => StageId::Fanout,
        _ if code.starts_with("BOARD_SILK_") => StageId::Release,
        _ if code.starts_with("SIGPAIR_") || code.starts_with("POWER_") => StageId::Routing,
        _ if code.starts_with("BOARD_") && code.ends_with("_CLEARANCE") => StageId::Routing,
        "BOARD_NET_UNROUTED"
        | "BOARD_SHORT"
        | "BOARD_COPPER_SHORT"
        | "BOARD_VIA_SHORT"
        | "BOARD_TRACK_TOO_THIN"
        | "BOARD_TRACE_NONPOSITIVE_WIDTH"
        | "BOARD_COPPER_OUTSIDE_OUTLINE"
        | "BOARD_VIA_OUTSIDE_OUTLINE"
        | "BOARD_CONNECTIVITY_REGRESSION"
        | "BOARD_REDUNDANT_BRANCH"
        | "DFM_DANGLING_TRACE"
        | "DFM_POUR_ONLY_STUB"
        | "DFM_POUR_NECK"
        | "DFM_POUR_NECK_UNCHECKED"
        | "DFM_TRACE_SPACING" => StageId::Routing,
        _ => StageId::Release,
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct WorkflowStage {
    id: StageId,
    number: usize,
    label: &'static str,
    status: StageStatus,
    reason: String,
    errors: BTreeMap<String, usize>,
    warnings: BTreeMap<String, usize>,
    /// Errors first, then warnings; capped unless this stage was requested.
    issues: Vec<ValidationIssue>,
    issues_omitted: usize,
    evidence: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_action: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct DesignStageReport {
    project_id: String,
    revision: String,
    /// The earliest stage whose gate fails; work resumes here. None when no
    /// gate fails.
    current_stage: Option<StageId>,
    /// Stages that pass but still have warnings or open decisions.
    attention: Vec<StageId>,
    /// True only when every stage is pass or not_applicable.
    complete: bool,
    stages: Vec<WorkflowStage>,
}

const ISSUE_CAP: usize = 20;

fn counts(issues: &[&ValidationIssue], severity: ValidationSeverity) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    for issue in issues.iter().filter(|i| same(&i.severity, &severity)) {
        *out.entry(issue.code.clone()).or_insert(0) += 1;
    }
    out
}

fn same(a: &ValidationSeverity, b: &ValidationSeverity) -> bool {
    std::mem::discriminant(a) == std::mem::discriminant(b)
}

fn total(map: &BTreeMap<String, usize>) -> usize {
    map.values().sum()
}

struct Verdict {
    status: StageStatus,
    reason: String,
    evidence: Value,
    next_action: Option<String>,
}

fn verdict(status: StageStatus, reason: impl Into<String>, next: Option<&str>) -> Verdict {
    Verdict {
        status,
        reason: reason.into(),
        evidence: Value::Null,
        next_action: next.map(str::to_string),
    }
}

/// Errors fail a stage; warnings alone leave it unverified, as in the
/// manufacturing status.
fn from_issues(
    errors: &BTreeMap<String, usize>,
    warnings: &BTreeMap<String, usize>,
    fix: &str,
) -> Verdict {
    let (e, w) = (total(errors), total(warnings));
    if e > 0 {
        verdict(
            StageStatus::Fail,
            format!("{e} error(s) belong to this stage"),
            Some(fix),
        )
    } else if w > 0 {
        verdict(
            StageStatus::Unverified,
            format!("no errors; {w} warning(s) need a fix or a written reason"),
            Some("Fix each warning or record why it is acceptable"),
        )
    } else {
        verdict(StageStatus::Pass, "no issues belong to this stage", None)
    }
}

// ── Stage 2: likely differential pairs without a constraint ───────────

const PAIR_SUFFIXES: [(&str, &str); 4] = [("DP", "DM"), ("DP", "DN"), ("P", "N"), ("+", "-")];

/// Net pairs whose names read as a differential pair (USB_DP/USB_DM,
/// ETH_TX_P/ETH_TX_N, LVDS+/LVDS-) and that no saved constraint covers.
pub(crate) fn unconstrained_pairs(
    nets: &BTreeSet<String>,
    project: &Project,
) -> Vec<(String, String)> {
    let constrained: HashSet<String> = project
        .board
        .diff_pair_constraints
        .iter()
        .flat_map(|c| [c.plus_net.to_uppercase(), c.minus_net.to_uppercase()])
        .collect();
    let by_upper: HashMap<String, &String> = nets.iter().map(|n| (n.to_uppercase(), n)).collect();
    let mut pairs = Vec::new();
    let mut seen = HashSet::new();
    for net in nets {
        let upper = net.to_uppercase();
        for (plus, minus) in PAIR_SUFFIXES {
            let Some(base) = upper.strip_suffix(plus) else {
                continue;
            };
            if base.trim_end_matches('_').len() < 2 {
                continue;
            }
            let mate = format!("{base}{minus}");
            let Some(mate_name) = by_upper.get(&mate) else {
                continue;
            };
            if constrained.contains(&upper)
                || constrained.contains(&mate)
                || !seen.insert(upper.clone())
            {
                break;
            }
            seen.insert(mate);
            pairs.push((net.clone(), (*mate_name).clone()));
            break;
        }
    }
    pairs
}

fn rules_stage(
    project: &Project,
    errors: &BTreeMap<String, usize>,
    warnings: &BTreeMap<String, usize>,
    nets: &BTreeSet<String>,
) -> Verdict {
    let rules = &project.design_rules;
    let pairs = unconstrained_pairs(nets, project);
    let mut v = from_issues(
        errors,
        warnings,
        "Check saved layer count and stack data before matching the profile (list_fabrication_profiles, update_design_rules_config)",
    );
    if v.status == StageStatus::Pass && !pairs.is_empty() {
        v = verdict(
            StageStatus::Unverified,
            format!(
                "{} net pair(s) are named like differential pairs but have no constraint",
                pairs.len()
            ),
            Some("If they are differential, set_diff_pair_constraint from the interface's spec; otherwise record why with add_design_rule"),
        );
    }
    v.evidence = json!({
        "preset": rules.preset,
        "board_layer_count": project.board.layer_count,
        "fabrication_profile": rules.fabrication_profile,
        "via_in_pad_plan": rules.via_in_pad_plan,
        "physical_stackup_supplied": project.board.stackup.is_some(),
        "diff_pair_constraints": project.board.diff_pair_constraints.len(),
        "net_settings": project.board.net_settings.len(),
        "unconstrained_pair_candidates": pairs.iter().take(40).map(|(p, n)| json!([p, n])).collect::<Vec<_>>(),
    });
    v
}

// ── Stage 4: BGA escapes ──────────────────────────────────────────────

/// A ball-grid pin name: one to three letters, then a one- or two-digit
/// column ("A1", "AB12").
pub(crate) fn is_ball_name(pin: &str) -> bool {
    let letters = pin.chars().take_while(|c| c.is_ascii_uppercase()).count();
    let digits = &pin[letters..];
    (1..=3).contains(&letters)
        && (1..=2).contains(&digits.len())
        && digits.chars().all(|c| c.is_ascii_digit())
}

#[derive(Debug, Serialize, PartialEq)]
pub(crate) struct BgaFanout {
    refdes: String,
    balls: usize,
    pitch_mm: f64,
    /// Balls on a net that reaches another pad.
    connected_balls: usize,
    escaped_balls: usize,
    via_in_pad: usize,
    /// Connected balls that no same-net track or via land touches (first 16).
    /// A ball fed only by a pour on its own layer is listed too.
    unescaped: Vec<String>,
    unescaped_count: usize,
}

fn segment_distance(px: f64, py: f64, a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 {
        (((px - a.0) * dx + (py - a.1) * dy) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (px - (a.0 + t * dx)).hypot(py - (a.1 + t * dy))
}

fn copper_layer(side: &str) -> &'static str {
    if side == "back" {
        "back_copper"
    } else {
        "front_copper"
    }
}

/// One ball of a ball-grid package and whether copper already escapes it.
pub(crate) struct BallState<'a> {
    pub(crate) pad: &'a BoardPad,
    /// On a net that reaches another pad.
    pub(crate) connected: bool,
    pub(crate) escaped: bool,
    pub(crate) via_in_pad: bool,
}

pub(crate) struct BgaPackage<'a> {
    pub(crate) refdes: String,
    /// Smallest ball-centre spacing, canvas units.
    pub(crate) pitch: f64,
    pub(crate) balls: Vec<BallState<'a>>,
}

/// Every ball-grid package on the board: 16 or more SMD pads, at least 80 %
/// of them named like grid balls ("A1", "AB12").
pub(crate) fn bga_packages<'a>(project: &Project, pads: &'a [BoardPad]) -> Vec<BgaPackage<'a>> {
    let mut net_pads: HashMap<&str, usize> = HashMap::new();
    for pad in pads {
        if let Some(net) = pad.net.as_deref() {
            *net_pads.entry(net).or_insert(0) += 1;
        }
    }
    let mut traces: HashMap<&str, Vec<&core_rs::BoardTrace>> = HashMap::new();
    for t in &project.board.traces {
        if let Some(net) = t.net_name.as_deref() {
            traces.entry(net).or_default().push(t);
        }
    }
    let mut vias: HashMap<&str, Vec<&core_rs::BoardVia>> = HashMap::new();
    for v in &project.board.vias {
        if let Some(net) = v.net_name.as_deref() {
            vias.entry(net).or_default().push(v);
        }
    }
    let mut parts: BTreeMap<&str, Vec<&BoardPad>> = BTreeMap::new();
    for pad in pads {
        parts
            .entry(pad.component_id.as_str())
            .or_default()
            .push(pad);
    }
    let mut out = Vec::new();
    for balls in parts.values() {
        let named = balls.iter().filter(|p| is_ball_name(&p.pin)).count();
        if balls.len() < 16 || balls.iter().any(|p| p.plated) || named * 5 < balls.len() * 4 {
            continue;
        }
        let mut pitch = f64::INFINITY;
        for (i, a) in balls.iter().enumerate() {
            for b in &balls[i + 1..] {
                let d = (a.cx - b.cx).hypot(a.cy - b.cy);
                if d > 1e-6 {
                    pitch = pitch.min(d);
                }
            }
        }
        let mut states = Vec::with_capacity(balls.len());
        for ball in balls {
            let mut state = BallState {
                pad: ball,
                connected: false,
                escaped: false,
                via_in_pad: false,
            };
            let Some(net) = ball.net.as_deref() else {
                states.push(state);
                continue;
            };
            if net_pads.get(net).copied().unwrap_or(0) < 2 {
                states.push(state);
                continue;
            }
            state.connected = true;
            // Copper touches the ball when it reaches within the ball's
            // radius: a via land centred off the ball (an offset via-in-pad,
            // common in KiCad HDI boards) or a track body crossing it counts.
            let radius = ball.w.max(ball.h) / 2.0;
            let layer = copper_layer(&ball.side);
            let distance = |x: f64, y: f64| (x - ball.cx).hypot(y - ball.cy);
            let same_net_vias = vias.get(net).map(Vec::as_slice).unwrap_or_default();
            let via_here = same_net_vias.iter().any(|v| {
                v.connects_layer(layer)
                    && distance(v.x, v.y) <= radius + v.diameter_on(layer) / 2.0 + 1e-6
            });
            let trace_here = traces.get(net).is_some_and(|ts| {
                ts.iter().any(|t| {
                    t.layer == layer
                        && segment_distance(ball.cx, ball.cy, (t.x1, t.y1), (t.x2, t.y2))
                            <= radius + t.width / 2.0 + 1e-6
                })
            });
            state.via_in_pad = same_net_vias
                .iter()
                .any(|v| v.connects_layer(layer) && distance(v.x, v.y) <= radius);
            state.escaped = via_here || trace_here;
            states.push(state);
        }
        out.push(BgaPackage {
            refdes: balls[0].refdes.clone(),
            pitch,
            balls: states,
        });
    }
    out
}

pub(crate) fn bga_fanout(project: &Project, pads: &[BoardPad]) -> Vec<BgaFanout> {
    bga_packages(project, pads)
        .into_iter()
        .map(|package| {
            let connected: Vec<_> = package.balls.iter().filter(|b| b.connected).collect();
            let mut unescaped: Vec<String> = connected
                .iter()
                .filter(|b| !b.escaped)
                .map(|b| b.pad.pin.clone())
                .collect();
            unescaped.sort();
            let unescaped_count = unescaped.len();
            unescaped.truncate(16);
            BgaFanout {
                refdes: package.refdes,
                balls: package.balls.len(),
                pitch_mm: (package.pitch / 10.0 * 1000.0).round() / 1000.0,
                connected_balls: connected.len(),
                escaped_balls: connected.iter().filter(|b| b.escaped).count(),
                via_in_pad: connected.iter().filter(|b| b.via_in_pad).count(),
                unescaped,
                unescaped_count,
            }
        })
        .collect()
}

fn fanout_stage(
    bgas: &[BgaFanout],
    errors: &BTreeMap<String, usize>,
    warnings: &BTreeMap<String, usize>,
) -> Verdict {
    let unescaped: usize = bgas.iter().map(|b| b.unescaped_count).sum();
    let mut v = if bgas.is_empty() && total(errors) + total(warnings) == 0 {
        verdict(
            StageStatus::NotApplicable,
            "no ball-grid package on the board",
            None,
        )
    } else if unescaped > 0 {
        verdict(
            StageStatus::Fail,
            format!("{unescaped} connected BGA ball(s) have no escape trace or via yet"),
            Some("Fan out each BGA before other routing: dogbone or via-in-pad by pitch (skill://air-eda-board-workflow/references/bga-fanout.md)"),
        )
    } else if errors.contains_key("DFM_VIA_IN_PAD_PROCESS") || warnings.contains_key("DFM_VIA_IN_PAD_PROCESS") {
        verdict(
            StageStatus::Fail,
            "via-in-pad geometry or saved treatment does not meet the process requirements",
            Some("Inspect get_via_in_pad_processes, check same-net containment and filling, then correct the geometry or via_in_pad_plan"),
        )
    } else {
        from_issues(
            errors,
            warnings,
            "Fix the listed via and annular-ring issues around the fanout",
        )
    };
    v.evidence = json!({ "bga": bgas });
    v
}

// ── Stages 3 and 5: not started ───────────────────────────────────────

fn placement_stage(
    project: &Project,
    errors: &BTreeMap<String, usize>,
    warnings: &BTreeMap<String, usize>,
) -> Verdict {
    let mut v = if project.board.parts.is_empty() {
        verdict(
            StageStatus::Fail,
            "no part is placed on the board yet",
            Some("sync_board_from_schematic, set the outline, place and lock connectors and holes, then auto_place_parts"),
        )
    } else {
        from_issues(errors, warnings, "Move parts so the listed placement issues clear (preview_part_move when copper is attached)")
    };
    v.evidence = json!({
        "parts": project.board.parts.len(),
        "locked_parts": project.board.parts.iter().filter(|p| p.lock.is_some()).count(),
        "placement_groups": project.board.placement_groups.len(),
        "not_routed_yet_is_expected": true,
    });
    v
}

fn routing_stage(
    project: &Project,
    errors: &BTreeMap<String, usize>,
    warnings: &BTreeMap<String, usize>,
) -> Verdict {
    let board = &project.board;
    let copper = board.traces.len() + board.vias.len() + board.zones.len();
    let mut v = if copper == 0 && errors.contains_key("BOARD_NET_UNROUTED") {
        verdict(
            StageStatus::Fail,
            "routing has not started",
            Some("Route critical-first: planes, differential pairs, equal-length groups, then auto_route the rest"),
        )
    } else {
        from_issues(errors, warnings, "Route the unrouted nets and fix the listed copper issues; prove each differential pair with run_board_integrity_check")
    };
    v.evidence = json!({
        "traces": board.traces.len(),
        "vias": board.vias.len(),
        "pours": board.zones.len(),
        "diff_pair_constraints": board.diff_pair_constraints.len(),
    });
    v
}

/// Remove issues both checks report (the validation report repeats the board
/// copper and manufacturing checks).
fn merged(validation: &[ValidationIssue], board: &[ValidationIssue]) -> Vec<ValidationIssue> {
    let mut seen = HashSet::new();
    validation
        .iter()
        .chain(board)
        .filter(|i| {
            let key =
                serde_json::to_string(&(&i.code, &i.message, &i.location)).unwrap_or_default();
            seen.insert(key)
        })
        .cloned()
        .collect()
}

pub(crate) async fn design_stage_report(
    state: &AppState,
    project: &Project,
    requested: Option<StageId>,
) -> DesignStageReport {
    let validation = project_validation_report(state, project).await.issues;
    let library = state.project_footprints(project).await;
    let board = board_design_check_issues(project, &library, &state.paths.root);
    let pads = resolve_board_pads(project, &library);
    let placement_issues = placement::pad_conflicts(
        &project.design_rules,
        &crate::common::footprint::collect_part_pad_flashes(project, &library),
    );
    drop(library);
    let nets: BTreeSet<String> = pads.iter().filter_map(|p| p.net.clone()).collect();
    let bgas = bga_fanout(project, &pads);
    let manufacturing = manufacturing_status_from(state, project, &validation, &board).await;

    let mut issues = merged(&validation, &board);
    issues.extend(placement_issues);
    let mut by_stage: BTreeMap<StageId, Vec<&ValidationIssue>> = BTreeMap::new();
    for issue in &issues {
        by_stage.entry(stage_of(issue)).or_default().push(issue);
    }

    let mut stages = Vec::new();
    for id in ORDER {
        let mut list = by_stage.remove(&id).unwrap_or_default();
        list.sort_by_key(|i| match i.severity {
            ValidationSeverity::Error => 0,
            ValidationSeverity::Warning => 1,
            _ => 2,
        });
        let errors = counts(&list, ValidationSeverity::Error);
        let warnings = counts(&list, ValidationSeverity::Warning);
        let v = match id {
            StageId::Schematic
                if project.schematic.components.is_empty()
                    && project.schematic.modules.values().all(|m| m.components.is_empty()) =>
            {
                verdict(
                StageStatus::Fail,
                "the schematic has no parts yet",
                Some("Plan pages with get_hierarchy, add parts after get_library_part, then wire with connect_nets"),
            )
            }
            StageId::Schematic => from_issues(&errors, &warnings, "Fix the ERC errors (run_design_check per module, run_validation)"),
            StageId::Rules => rules_stage(project, &errors, &warnings, &nets),
            StageId::Placement => placement_stage(project, &errors, &warnings),
            StageId::Fanout => fanout_stage(&bgas, &errors, &warnings),
            StageId::Routing => routing_stage(project, &errors, &warnings),
            StageId::Release => {
                let failing: Vec<_> = manufacturing.stages.iter().filter(|s| s.status == StageStatus::Fail).map(|s| s.id).collect();
                let open: Vec<_> = manufacturing.stages.iter().filter(|s| s.status == StageStatus::Unverified).map(|s| s.id).collect();
                let mut v = if total(&errors) > 0 {
                    from_issues(&errors, &warnings, "Fix the listed release blockers; export_gerber lists them all")
                } else if !failing.is_empty() {
                    verdict(StageStatus::Fail, format!("manufacturing status fails: {}", failing.join(", ")), Some("See get_manufacturing_status for each failing stage's next action"))
                } else if !open.is_empty() || total(&warnings) > 0 {
                    verdict(StageStatus::Unverified, format!("still unverified: {}", open.join(", ")), Some("Report each unverified manufacturing stage to the user as it is"))
                } else {
                    verdict(StageStatus::Pass, "every manufacturing stage passes", None)
                };
                v.evidence = json!({
                    "manufacturing_status": manufacturing.stages.iter().map(|s| json!({"id": s.id, "status": s.status})).collect::<Vec<_>>(),
                });
                v
            }
        };
        let shown = list
            .iter()
            .filter(|i| !matches!(i.severity, ValidationSeverity::Info))
            .count();
        let cap = if requested == Some(id) {
            usize::MAX
        } else if requested.is_some() {
            0
        } else {
            ISSUE_CAP
        };
        let issues: Vec<ValidationIssue> = list
            .iter()
            .filter(|i| !matches!(i.severity, ValidationSeverity::Info))
            .take(cap)
            .map(|i| (*i).clone())
            .collect();
        stages.push(WorkflowStage {
            id,
            number: id.number(),
            label: id.label(),
            status: v.status,
            reason: v.reason,
            errors,
            warnings,
            issues_omitted: shown - issues.len(),
            issues,
            evidence: v.evidence,
            next_action: v.next_action,
        });
    }
    let current_stage = stages
        .iter()
        .find(|s| s.status == StageStatus::Fail)
        .map(|s| s.id);
    let attention = stages
        .iter()
        .filter(|s| s.status == StageStatus::Unverified)
        .map(|s| s.id)
        .collect();
    DesignStageReport {
        project_id: project.id.clone(),
        revision: project_revision(project).to_string(),
        current_stage,
        attention,
        complete: stages
            .iter()
            .all(|s| matches!(s.status, StageStatus::Pass | StageStatus::NotApplicable)),
        stages,
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct DesignStageQuery {
    stage: Option<StageId>,
}

/// GET /api/v1/projects/:id/design-stage?stage=placement
pub(crate) async fn get_design_stage(
    Path(id): Path<String>,
    Query(query): Query<DesignStageQuery>,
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
    Json(design_stage_report(&state, &project, query.stage).await).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_rs::IssueLocation;

    fn issue(code: &str, location: Option<IssueLocation>) -> ValidationIssue {
        ValidationIssue {
            code: code.into(),
            severity: ValidationSeverity::Error,
            message: code.into(),
            hint: None,
            location,
            detail: None,
        }
    }

    #[test]
    fn each_code_lands_in_its_gate_and_unknown_codes_fall_into_release() {
        let at = |code| stage_of(&issue(code, None));
        assert_eq!(at("ERC_UNCONNECTED_PIN"), StageId::Schematic);
        assert_eq!(at("DRC_COMPONENT_FOOTPRINT_MISSING"), StageId::Schematic);
        assert_eq!(at("BOARD_DESIGN_RULES_LAYER_MISMATCH"), StageId::Rules);
        assert_eq!(at("BOARD_PART_OVERLAP"), StageId::Placement);
        assert_eq!(at("BOARD_PAD_EDGE_CLEARANCE"), StageId::Placement);
        assert_eq!(at("BOARD_COMPONENT_HEIGHT"), StageId::Placement);
        assert_eq!(at("BOARD_COMPONENT_HEIGHT_UNVERIFIED"), StageId::Placement);
        assert_eq!(at("DFM_VIA_IN_PAD_PROCESS"), StageId::Fanout);
        assert_eq!(at("DFM_VIA_IN_PAD_TOLERANCE"), StageId::Fanout);
        assert_eq!(at("HDI_VIA_DEPTH"), StageId::Fanout);
        assert_eq!(at("BOARD_FABRICATION_PROFILE_INVALID"), StageId::Rules);
        let unresolved = BTreeMap::from([("DFM_VIA_IN_PAD_PROCESS".to_string(), 1)]);
        assert_eq!(fanout_stage(&[], &BTreeMap::new(), &unresolved).status, StageStatus::Fail);
        assert_eq!(at("BOARD_NET_UNROUTED"), StageId::Routing);
        assert_eq!(at("BOARD_VIA_PAD_CLEARANCE"), StageId::Routing);
        assert_eq!(at("SIGPAIR_SKEW_EXCEEDED"), StageId::Routing);
        assert_eq!(at("BOARD_SILK_EDGE"), StageId::Release);
        assert_eq!(at("BOARD_SILK_HOLE_CLEARANCE"), StageId::Release);
        assert_eq!(at("MFG_CRITICAL_PART_UNVERIFIED"), StageId::Release);
        assert_eq!(at("SOMETHING_NEW"), StageId::Release);
    }

    #[test]
    fn only_interpart_pad_collisions_move_to_placement() {
        for code in ["DFM_PAD_SPACING", "BOARD_HOLE_CLEARANCE"] {
            for (kind, owner, expected) in [
                ("pad", "top/C1", true),
                ("pad", "top/U1", false),
                ("via", "top/C1", false),
            ] {
                let mut finding = issue(code, None);
                finding.detail = Some(
                    serde_json::from_value(json!({
                        "collision": {
                            "kind": "pad_spacing", "actual_gap_mm": 0.08,
                            "subject": {"kind": "pad", "part_id": "top/U1"},
                            "other": {"kind": kind, "part_id": owner}
                        }
                    }))
                    .unwrap(),
                );
                assert_eq!(stage_of(&finding) == StageId::Placement, expected);
            }
        }
    }

    #[test]
    fn edge_and_keepout_follow_the_object_that_breaks_them() {
        let part = IssueLocation {
            part_id: Some("U1".into()),
            ..IssueLocation::default()
        };
        let trace = IssueLocation {
            trace_id: Some("t1".into()),
            ..IssueLocation::default()
        };
        assert_eq!(
            stage_of(&issue("BOARD_EDGE_CLEARANCE", Some(part.clone()))),
            StageId::Placement
        );
        assert_eq!(
            stage_of(&issue("BOARD_EDGE_CLEARANCE", Some(trace.clone()))),
            StageId::Routing
        );
        assert_eq!(
            stage_of(&issue("BOARD_KEEPOUT_VIOLATION", Some(part))),
            StageId::Placement
        );
        assert_eq!(
            stage_of(&issue("BOARD_KEEPOUT_VIOLATION", Some(trace))),
            StageId::Routing
        );
    }

    #[test]
    fn ball_names_are_letters_then_a_column() {
        for name in ["A1", "AB12", "Y9", "AAA3"] {
            assert!(is_ball_name(name), "{name}");
        }
        for name in ["1", "VCC", "A123", "a1", "EP", "A1B"] {
            assert!(!is_ball_name(name), "{name}");
        }
    }

    #[test]
    fn named_pairs_without_a_constraint_are_found_once() {
        let mut project = Project::default();
        let nets: BTreeSet<String> = [
            "USB_DP", "USB_DM", "ETH_TXP", "ETH_TXN", "LVDS+", "LVDS-", "VCC", "GND", "SW_P",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        let pairs = unconstrained_pairs(&nets, &project);
        assert_eq!(
            pairs,
            vec![
                ("ETH_TXP".to_string(), "ETH_TXN".to_string()),
                ("LVDS+".to_string(), "LVDS-".to_string()),
                ("USB_DP".to_string(), "USB_DM".to_string()),
            ]
        );
        project
            .board
            .diff_pair_constraints
            .push(core_rs::BoardDiffPairConstraint {
                id: "usb".into(),
                plus_net: "USB_DP".into(),
                minus_net: "USB_DM".into(),
                ..serde_json::from_value(
                    json!({"id":"x","plus_net":"a","minus_net":"b","spacing":1.0}),
                )
                .unwrap()
            });
        assert_eq!(unconstrained_pairs(&nets, &project).len(), 2);
    }

    fn ball(pin: &str, x: f64, y: f64, net: Option<&str>) -> BoardPad {
        BoardPad {
            angle: 0.0,
            shape: "circle".into(),
            roundrect_rratio: 0.0,
            refdes: "U1".into(),
            component_id: "u1".into(),
            component_path: None,
            pin: pin.into(),
            net: net.map(str::to_string),
            cx: x,
            cy: y,
            w: 4.0,
            h: 4.0,
            part_cx: 0.0,
            part_cy: 0.0,
            side: "front".into(),
            plated: false,
            round: true,
        }
    }

    #[test]
    fn a_ball_counts_as_escaped_by_a_trace_end_or_a_via_on_its_pad() {
        // A 4 x 4 grid at 0.8 mm pitch; every ball has a net shared with a
        // second pad (R1) except D4, which is alone on its net.
        let mut pads = Vec::new();
        let mut mates = Vec::new();
        for (r, row) in ["A", "B", "C", "D"].iter().enumerate() {
            for c in 1..=4 {
                let pin = format!("{row}{c}");
                let net = if pin == "D4" {
                    "NC_D4".to_string()
                } else {
                    format!("N_{pin}")
                };
                pads.push(ball(&pin, c as f64 * 8.0, r as f64 * 8.0, Some(&net)));
                if pin != "D4" {
                    let mut mate = ball("1", 100.0, 100.0, Some(&net));
                    mate.component_id = "r1".into();
                    mates.push(mate);
                }
            }
        }
        pads.extend(mates);
        let mut project = Project::default();
        // A1 escapes by a top trace, B2 by a via in its pad, C1 by a via
        // beside it whose land overlaps the ball; C3's trace is on the wrong
        // layer and C2's via starts below the top, so neither counts.
        project.board.traces.push(serde_json::from_value(json!({"id":"t1","layer":"front_copper","width":1.0,"net_name":"N_A1","x1":8.0,"y1":0.0,"x2":12.0,"y2":4.0})).unwrap());
        project.board.traces.push(serde_json::from_value(json!({"id":"t2","layer":"back_copper","width":1.0,"net_name":"N_C3","x1":24.0,"y1":16.0,"x2":28.0,"y2":20.0})).unwrap());
        project.board.vias.push(
            serde_json::from_value(
                json!({"id":"v1","x":16.0,"y":8.0,"diameter":3.0,"drill":1.5,"net_name":"N_B2"}),
            )
            .unwrap(),
        );
        project.board.vias.push(
            serde_json::from_value(
                json!({"id":"v2","x":11.0,"y":16.0,"diameter":2.5,"drill":1.0,"net_name":"N_C1"}),
            )
            .unwrap(),
        );
        project.board.vias.push(
            serde_json::from_value(
                json!({"id":"v3","x":16.0,"y":16.0,"diameter":2.5,"drill":1.0,"net_name":"N_C2",
            "stack":{"kind":"micro","start_layer":"in1_copper","end_layer":"in2_copper"}}),
            )
            .unwrap(),
        );
        let bgas = bga_fanout(&project, &pads);
        assert_eq!(bgas.len(), 1, "R1's pads are not a BGA");
        let u1 = &bgas[0];
        assert_eq!(
            (
                u1.balls,
                u1.connected_balls,
                u1.escaped_balls,
                u1.via_in_pad
            ),
            (16, 15, 3, 1)
        );
        assert_eq!(u1.pitch_mm, 0.8);
        assert_eq!(u1.unescaped_count, 12);
        assert!(u1.unescaped.contains(&"C3".to_string()));
        assert!(u1.unescaped.contains(&"C2".to_string()));
        assert!(!u1.unescaped.contains(&"C1".to_string()));
        assert!(!u1.unescaped.contains(&"D4".to_string()));
    }
}
