use super::measurements::{self as measure, BoardEdge, Copper, StrokeKernel};
// Board-level copper DRC (clearance / shorts / placement overlap).
use crate::common::connectivity::{board_connectivity, BoardConnectivity};
use crate::common::footprint::*;
use crate::common::geometry::*;
use crate::ComponentFootprint;
use core_rs::{
    same_net, BoardTrace, BoardVia, ClearancePolicy, IssueCollision, IssueDetail, IssueLocation,
    IssueObject, Project, ValidationIssue, ValidationSeverity,
};
use route_preview_rs::via_clearance::{
    check_via_vs_outline, check_via_vs_pad, check_via_vs_track, check_via_vs_via,
    check_via_vs_via_drill, ViaViolationKind,
};
use std::collections::{BTreeSet, HashMap};

/// Geometry is calculated from f64 route offsets. Treat a sub-nanometre canvas
/// rounding residue as an exact constraint boundary, not a spacing violation.
const GEOMETRY_EPSILON: f64 = 1e-6;

mod hdi;
pub(crate) mod source_rules;

/// P2: copper clearance / short DRC over the placed board. Computed at the API
/// layer because it needs footprint pad geometry (core-rs can't see it). Checks
/// (1) same-layer copper track vs track of a different net,
/// (2) track vs a different-net pad on the same side,
/// (3) via vs track (any layer), (4) via vs pad, (5) via vs via,
/// (6) part courtyard (placement) overlap, (7) copper vs board edge.
/// Clearances come from `project.design_rules` (JLCPCB preset by default).
pub fn board_copper_drc(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
) -> Vec<ValidationIssue> {
    board_copper_drc_with_limit(project, library, 60)
}

/// Preview comparisons require complete fingerprints: a capped baseline can
/// otherwise hide an existing issue that reappears after a repair.
pub fn board_copper_drc_uncapped(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
) -> Vec<ValidationIssue> {
    board_copper_drc_with_limit(project, library, usize::MAX)
}

fn board_copper_drc_with_limit(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    cap: usize,
) -> Vec<ValidationIssue> {
    let linear = project.linear_copper();
    let project = linear.as_ref();
    let dr = &project.design_rules;
    let clearance = dr.min_clearance;
    let edge_clearance = dr.min_edge_clearance;
    let mut issues: Vec<ValidationIssue> = Vec::new();
    let board = &project.board;

    let is_copper = |layer: &str| {
        layer == "front_copper"
            || layer == "back_copper"
            || (layer.starts_with("in") && layer.ends_with("_copper"))
    };
    let graphics = super::copper_graphics::resolved(project, library);
    let copper: Vec<&BoardTrace> = board
        .traces
        .iter()
        .filter(|t| is_copper(&t.layer))
        .chain(graphics.iter())
        .collect();
    let vias: Vec<&BoardVia> = board.vias.iter().collect();
    let pads = resolve_board_pads(project, library);
    issues.extend(hdi::geometry(project, &pads));
    let part_ids: HashMap<&str, &str> = board
        .parts
        .iter()
        .map(|part| (part.refdes.as_str(), part.id.as_str()))
        .collect();
    // Imported net classes raise a pair's clearance to the larger class value;
    // a project without classes resolves every pair to the board-wide rule.
    let classes = dr.net_class_clearances(
        copper
            .iter()
            .filter_map(|t| t.net_name.as_deref())
            .chain(vias.iter().filter_map(|v| v.net_name.as_deref()))
            .chain(pads.iter().filter_map(|p| p.net.as_deref())),
    );
    let policy = ClearancePolicy::new(dr, classes);
    let rule_name = |base: f64, required: f64, name: &'static str| {
        if required > base {
            "net_class_clearance"
        } else {
            name
        }
    };

    // Copper zones on the same layer must neither overlap nor defeat either
    // zone's foreign-copper clearance.
    let imported_valid =
        board.imported_zone_fills.is_some() && super::imported_zones::valid(project);
    for (index, first) in board.zones.iter().enumerate() {
        for second in board.zones.iter().skip(index + 1) {
            if first.layer != second.layer || first.net_name == second.net_name {
                continue;
            }
            let required = first.clearance.max(second.clearance);
            let source = |id: &str| {
                board
                    .imported_zone_fills
                    .as_ref()
                    .and_then(|s| s.zones.iter().find(|s| s.zone_id == id))
            };
            let a = source(&first.id);
            let b = source(&second.id);
            let gap = if a.is_some() || b.is_some() {
                if !imported_valid {
                    continue;
                }
                let fallback_a = vec![core_rs::CopperShape {
                    outline: first.outline.clone(),
                    holes: vec![],
                }];
                let fallback_b = vec![core_rs::CopperShape {
                    outline: second.outline.clone(),
                    holes: vec![],
                }];
                super::imported_zones::clearance_gap(
                    a.map_or(&fallback_a, |s| &s.regions),
                    b.map_or(&fallback_b, |s| &s.regions),
                    required,
                )
            } else {
                polygon_gap(&first.outline, &second.outline)
            };
            if gap + GEOMETRY_EPSILON < required {
                issues.push(ValidationIssue {
                    detail: collision_detail(
                        "zone_zone",
                        Some(&first.layer),
                        zone_object(first),
                        zone_object(second),
                        gap,
                        Some(required),
                        Some("zone_clearance"),
                        None,
                    ),
                    code: "BOARD_ZONE_CLEARANCE".to_string(),
                    severity: ValidationSeverity::Error,
                    message: format!(
                        "Copper zones {} ({}) and {} ({}) are only {:.6} mm apart on {}",
                        first.id,
                        first.net_name,
                        second.id,
                        second.net_name,
                        gap / 10.0,
                        first.layer
                    ),
                    hint: Some(format!(
                        "Separate different-net zone copper by at least {:.6} mm",
                        required / 10.0
                    )),
                    location: first
                        .outline
                        .first()
                        .map(|point| IssueLocation::default().with_point(point[0], point[1])),
                });
            }
        }
    }

    // (1) track vs track, same layer, different net.
    // The widest edge gap any rule below can ask of a track pair.
    let widest_pair_spacing = board
        .diff_pair_constraints
        .iter()
        .map(|pair| pair.spacing)
        .fold(0.0_f64, f64::max);
    'outer1: for i in 0..copper.len() {
        for j in (i + 1)..copper.len() {
            let (t1, t2) = (copper[i], copper[j]);
            if t1.layer != t2.layer || same_net(t1.net_name.as_deref(), t2.net_name.as_deref()) {
                continue;
            }
            // Far apart for every rule: nothing to report. Still answer the
            // cap below exactly as a measured pair would.
            let limit = policy
                .classes()
                .between(clearance, t1.net_name.as_deref(), t2.net_name.as_deref())
                .max(widest_pair_spacing);
            if beyond_reach(
                box_gap(
                    segment_box([t1.x1, t1.y1], [t1.x2, t1.y2]),
                    segment_box([t2.x1, t2.y1], [t2.x2, t2.y2]),
                ) - (t1.width + t2.width) / 2.0,
                limit,
            ) {
                if issues.len() >= cap {
                    break 'outer1;
                }
                continue;
            }
            let gap = measure::stroke_pair(
                [t1.x1, t1.y1],
                [t1.x2, t1.y2],
                t1.width,
                [t2.x1, t2.y1],
                [t2.x2, t2.y2],
                t2.width,
                StrokeKernel::ScalarClearance,
            )
            .gap
            .canvas();
            let (clearance, _) =
                policy.track_track(t1.net_name.as_deref(), t2.net_name.as_deref(), &[]);
            let detail = |required: f64, rule: &str| {
                collision_detail(
                    "track_track",
                    Some(&t1.layer),
                    trace_object(t1),
                    trace_object(t2),
                    gap,
                    Some(required),
                    Some(rule),
                    Some(closest_points_segment_segment(
                        (t1.x1, t1.y1),
                        (t1.x2, t1.y2),
                        (t2.x1, t2.y1),
                        (t2.x2, t2.y2),
                    )),
                )
            };
            if gap <= 0.0 {
                issues.push(ValidationIssue {
                    detail: detail(clearance, "min_clearance"),
                    code: "BOARD_COPPER_SHORT".to_string(),
                    severity: ValidationSeverity::Error,
                    message: format!(
                        "Tracks of nets {} and {} touch/overlap on {}",
                        t1.net_name.as_deref().unwrap_or("?"),
                        t2.net_name.as_deref().unwrap_or("?"),
                        t1.layer
                    ),
                    hint: Some(
                        "Reroute or add a via/layer change to separate the nets".to_string(),
                    ),
                    location: Some(
                        IssueLocation::default()
                            .with_trace(&t1.id)
                            .with_point((t1.x1 + t1.x2) / 2.0, (t1.y1 + t1.y2) / 2.0),
                    ),
                });
            } else if let Some(pair) = project.board.diff_pair_constraints.iter().find(|pair| {
                (pair.plus_net == t1.net_name.as_deref().unwrap_or("")
                    && pair.minus_net == t2.net_name.as_deref().unwrap_or(""))
                    || (pair.minus_net == t1.net_name.as_deref().unwrap_or("")
                        && pair.plus_net == t2.net_name.as_deref().unwrap_or(""))
            }) {
                // Pair members are intentionally closer than ordinary different
                // nets. Never waive a touch above, but use their explicit
                // edge-to-edge constraint instead of generic clearance here.
                if gap + GEOMETRY_EPSILON < pair.spacing {
                    issues.push(ValidationIssue {
                        detail: detail(pair.spacing, "diff_pair_spacing"),
                        code: "BOARD_DIFF_PAIR_SPACING".to_string(),
                        severity: ValidationSeverity::Error,
                        message: format!(
                            "Differential pair {} members {} / {} are only {:.2} mm apart on {}",
                            pair.id,
                            t1.net_name.as_deref().unwrap_or("?"),
                            t2.net_name.as_deref().unwrap_or("?"),
                            gap / 10.0,
                            t1.layer,
                        ),
                        hint: Some(format!(
                            "Increase pair edge spacing to at least {:.2} mm",
                            pair.spacing / 10.0
                        )),
                        location: Some(
                            IssueLocation::default()
                                .with_trace(&t1.id)
                                .with_point((t1.x1 + t1.x2) / 2.0, (t1.y1 + t1.y2) / 2.0),
                        ),
                    });
                }
            } else if gap < clearance {
                issues.push(ValidationIssue {
                    detail: detail(
                        clearance,
                        rule_name(dr.min_clearance, clearance, "min_clearance"),
                    ),
                    code: "BOARD_COPPER_CLEARANCE".to_string(),
                    severity: ValidationSeverity::Warning,
                    message: format!(
                        "Tracks of nets {} and {} are only {:.2} mm apart on {}",
                        t1.net_name.as_deref().unwrap_or("?"),
                        t2.net_name.as_deref().unwrap_or("?"),
                        gap / 10.0,
                        t1.layer
                    ),
                    hint: Some(format!(
                        "Increase spacing to at least {:.2} mm",
                        clearance / 10.0
                    )),
                    location: Some(
                        IssueLocation::default()
                            .with_trace(&t1.id)
                            .with_point((t1.x1 + t1.x2) / 2.0, (t1.y1 + t1.y2) / 2.0),
                    ),
                });
            }
            if issues.len() >= cap {
                break 'outer1;
            }
        }
    }

    // (2) track vs a pad of a different net that exists on the trace's layer.
    // Outer layers see SMD + through-hole pads; inner layers see only
    // through-hole pads (SMD pads live on F.Cu / B.Cu only).
    // Each land lies within this circle: its rectangular core's half
    // diagonal plus its corner radius, around its centre.
    let pad_reach: Vec<([f64; 4], f64)> = pads
        .iter()
        .map(|pad| {
            let land = pad.land();
            let radius = land.hx.abs().hypot(land.hy.abs()) + land.r.abs();
            ([land.x, land.y, land.x, land.y], radius)
        })
        .collect();
    'outer2: for trace in &copper {
        let inner = trace.layer != "front_copper" && trace.layer != "back_copper";
        let trace_box = segment_box([trace.x1, trace.y1], [trace.x2, trace.y2]);
        for (pad, (centre, radius)) in pads.iter().zip(&pad_reach) {
            let pad_present = if inner {
                pad.plated
            } else {
                pad.on_side(if trace.layer == "back_copper" {
                    "back"
                } else {
                    "front"
                })
            };
            if !pad_present {
                continue;
            }
            if same_net(pad.net.as_deref(), trace.net_name.as_deref()) {
                continue; // same net: allowed to touch
            }
            let base = dr.pad_track_clearance(pad.plated);
            let clearance = policy.track_pad(trace.net_name.as_deref(), pad.net.as_deref(), pad.plated);
            if beyond_reach(
                box_gap(trace_box, *centre) - radius - trace.width / 2.0,
                clearance,
            ) {
                continue;
            }
            let gap = measure::land_stroke_gap::<Copper, Copper>(
                pad.land(),
                [trace.x1, trace.y1],
                [trace.x2, trace.y2],
                trace.width,
            )
            .canvas();
            // Pads have their own rule (`base` above): fabs allow a track
            // nearer an SMD pad than another track on some stackups, and want
            // more room from a plated through-hole.
            let detail = || {
                collision_detail(
                    "track_pad",
                    Some(&trace.layer),
                    trace_object(trace),
                    pad_object(pad, &part_ids),
                    gap,
                    Some(clearance),
                    Some(if clearance > base {
                        "net_class_clearance"
                    } else if pad.plated && dr.min_pth_track_clearance.is_some() {
                        "min_pth_track_clearance"
                    } else if dr.min_pad_track_clearance.is_some() {
                        "min_pad_track_clearance"
                    } else {
                        "min_clearance"
                    }),
                    Some(
                        pad.land()
                            .line_pair((trace.x1, trace.y1), (trace.x2, trace.y2)),
                    ),
                )
            };
            if gap <= 0.0 {
                issues.push(ValidationIssue {
                    detail: detail(),
                    code: "BOARD_COPPER_SHORT".to_string(),
                    severity: ValidationSeverity::Error,
                    message: format!(
                        "Track of net {} crosses pad {}.{} (net {})",
                        trace.net_name.as_deref().unwrap_or("?"),
                        pad.refdes,
                        pad.pin,
                        pad.net.as_deref().unwrap_or("-")
                    ),
                    hint: Some("Reroute the track clear of the pad".to_string()),
                    location: Some(
                        IssueLocation::default()
                            .with_trace(&trace.id)
                            .with_point(pad.cx, pad.cy),
                    ),
                });
                if issues.len() >= cap {
                    break 'outer2;
                }
            } else if gap + GEOMETRY_EPSILON < clearance {
                issues.push(ValidationIssue {
                    detail: detail(),
                    code: "BOARD_TRACE_PAD_CLEARANCE".to_string(),
                    severity: ValidationSeverity::Warning,
                    message: format!(
                        "Track of net {} is only {:.2} mm from pad {}.{} (net {}) on {}",
                        trace.net_name.as_deref().unwrap_or("?"),
                        gap / 10.0,
                        pad.refdes,
                        pad.pin,
                        pad.net.as_deref().unwrap_or("-"),
                        trace.layer,
                    ),
                    hint: Some(format!(
                        "Increase track-to-pad clearance to at least {:.2} mm",
                        clearance / 10.0
                    )),
                    location: Some(
                        IssueLocation::default()
                            .with_trace(&trace.id)
                            .with_point((trace.x1 + trace.x2) / 2.0, (trace.y1 + trace.y2) / 2.0),
                    ),
                });
                if issues.len() >= cap {
                    break 'outer2;
                }
            }
        }
    }

    // (3) via vs track: each via's barrel vs every copper trace on the same net
    //     (different-net only), on any copper layer.
    'outer_vt: for via in &vias {
        for trace in &copper {
            if same_net(via.net_name.as_deref(), trace.net_name.as_deref()) {
                continue;
            }
            // Blind, buried and micro vias have no copper outside their span.
            if !via.connects_layer(&trace.layer) {
                continue;
            }
            let via_track_clr = policy
                .via_track(via.net_name.as_deref(), trace.net_name.as_deref())
                .max(dr.via_trace_gap(via.diameter_on(&trace.layer), via.drill));
            if beyond_reach(
                box_gap(
                    [via.x, via.y, via.x, via.y],
                    segment_box([trace.x1, trace.y1], [trace.x2, trace.y2]),
                ) - via.diameter_on(&trace.layer) / 2.0
                    - trace.width / 2.0,
                via_track_clr,
            ) {
                if issues.len() >= cap {
                    break 'outer_vt;
                }
                continue;
            }
            let via_diam = via.diameter_on(&trace.layer);
            if let Some((kind, gap)) = check_via_vs_track(
                via.x,
                via.y,
                via_diam,
                trace.x1,
                trace.y1,
                trace.x2,
                trace.y2,
                trace.width,
                via_track_clr,
                false,
                0.0,
            ) {
                let on_trace = closest_point_on_segment(
                    (via.x, via.y),
                    (trace.x1, trace.y1),
                    (trace.x2, trace.y2),
                );
                let detail = collision_detail(
                    "via_track",
                    Some(&trace.layer),
                    via_object(via),
                    trace_object(trace),
                    gap,
                    Some(via_track_clr),
                    Some(rule_name(
                        dr.min_via_track_clearance,
                        via_track_clr,
                        "min_via_track_clearance",
                    )),
                    Some(((via.x, via.y), on_trace)),
                );
                match kind {
                    ViaViolationKind::TrackShort => issues.push(ValidationIssue {
                        detail,
                        code: "BOARD_VIA_SHORT".to_string(),
                        severity: ValidationSeverity::Error,
                        message: format!(
                            "Via of net {} touches track of net {} at ({:.0},{:.0})",
                            via.net_name.as_deref().unwrap_or("?"),
                            trace.net_name.as_deref().unwrap_or("?"),
                            via.x,
                            via.y
                        ),
                        hint: Some(
                            "Move the via or reroute the track to maintain clearance".to_string(),
                        ),
                        location: Some(
                            IssueLocation::default()
                                .with_via(&via.id)
                                .with_point(via.x, via.y),
                        ),
                    }),
                    ViaViolationKind::TrackClearance => issues.push(ValidationIssue {
                        detail,
                        code: "BOARD_VIA_TRACK_CLEARANCE".to_string(),
                        severity: ValidationSeverity::Warning,
                        message: format!(
                            "Via of net {} is only {:.2} mm from track of net {}",
                            via.net_name.as_deref().unwrap_or("?"),
                            gap / 10.0,
                            trace.net_name.as_deref().unwrap_or("?")
                        ),
                        hint: Some(format!(
                            "Increase via-to-track clearance to ≥ {:.2} mm",
                            via_track_clr / 10.0
                        )),
                        location: Some(
                            IssueLocation::default()
                                .with_via(&via.id)
                                .with_point(via.x, via.y),
                        ),
                    }),
                    _ => {}
                }
            }
            if issues.len() >= cap {
                break 'outer_vt;
            }
        }
    }

    // (4) via vs pad: each via vs every pad of a different net.
    'outer_vp: for via in &vias {
        for pad in &pads {
            if same_net(via.net_name.as_deref(), pad.net.as_deref()) {
                continue;
            }
            // An SMD land only meets a via that reaches its outer layer.
            let via_diameter = if pad.plated {
                via.max_diameter()
            } else {
                via.diameter_on(if pad.on_side("back") {
                    "back_copper"
                } else {
                    "front_copper"
                })
            };
            if via_diameter <= 0.0 {
                continue;
            }
            let via_pad_clr = policy.via_pad_for(
                via.net_name.as_deref(),
                pad.net.as_deref(),
                via.is_through(),
            );
            let pad_land = pad.land();
            if let Some((kind, gap)) = check_via_vs_pad(
                via.x,
                via.y,
                via_diameter,
                &pad_land.routing_land(),
                via_pad_clr,
                false,
                0.0,
            ) {
                let detail = collision_detail(
                    "via_pad",
                    None,
                    via_object(via),
                    pad_object(pad, &part_ids),
                    gap,
                    Some(via_pad_clr),
                    Some(rule_name(
                        dr.min_via_pad_clearance,
                        via_pad_clr,
                        "min_via_pad_clearance",
                    )),
                    Some(((via.x, via.y), pad_land.line_pair((via.x, via.y), (via.x, via.y)).1)),
                );
                match kind {
                    ViaViolationKind::PadShort => issues.push(ValidationIssue {
                        detail,
                        code: "BOARD_VIA_PAD_SHORT".to_string(),
                        severity: ValidationSeverity::Error,
                        message: format!(
                            "Via of net {} overlaps pad {}.{} (net {})",
                            via.net_name.as_deref().unwrap_or("?"),
                            pad.refdes,
                            pad.pin,
                            pad.net.as_deref().unwrap_or("-")
                        ),
                        hint: Some("Move the via away from the pad".to_string()),
                        location: Some(
                            IssueLocation::default()
                                .with_via(&via.id)
                                .with_point(via.x, via.y),
                        ),
                    }),
                    ViaViolationKind::PadClearance => issues.push(ValidationIssue {
                        detail,
                        code: "BOARD_VIA_PAD_CLEARANCE".to_string(),
                        severity: ValidationSeverity::Warning,
                        message: format!(
                            "Via of net {} is only {:.2} mm from pad {}.{}",
                            via.net_name.as_deref().unwrap_or("?"),
                            gap / 10.0,
                            pad.refdes,
                            pad.pin
                        ),
                        hint: Some(format!(
                            "Increase via-to-pad clearance to ≥ {:.2} mm",
                            via_pad_clr / 10.0
                        )),
                        location: Some(
                            IssueLocation::default()
                                .with_via(&via.id)
                                .with_point(via.x, via.y),
                        ),
                    }),
                    _ => {}
                }
            }
            if issues.len() >= cap {
                break 'outer_vp;
            }
        }
    }

    // (5) Via land edge-to-edge clearance applies regardless of net. Joining
    // same-net copper is not a short, but must not hide overlapping/too-close
    // independently drilled vias. Hole spacing is also checked separately.
    let copper_layer_names = core_rs::copper_layer_names(board.layer_count);
    'outer_vv: for i in 0..vias.len() {
        for j in (i + 1)..vias.len() {
            let (v1, v2) = (vias[i], vias[j]);
            let same = same_net(v1.net_name.as_deref(), v2.net_name.as_deref());
            // Vias on disjoint layer spans never meet. Same-net stacked
            // microvias share one land layer by design (holes are checked below).
            if !v1.shares_layer_with(v2) || (same && !v1.drill_overlaps(v2)) {
                continue;
            }
            let via_clearance = policy.via_via_copper(v1.net_name.as_deref(), v2.net_name.as_deref());
            // Lands meet only on layers both vias reach; a custom padstack can
            // be smaller there than its nominal size. Through vias keep their
            // single diameter, so their arithmetic is unchanged.
            let (d1, d2) = if v1.stack.is_none() && v2.stack.is_none() {
                (v1.diameter, v2.diameter)
            } else {
                v1.shared_layers(v2, &copper_layer_names)
                    .into_iter()
                    .map(|l| (v1.diameter_on(l), v2.diameter_on(l)))
                    .max_by(|a, b| (a.0 + a.1).total_cmp(&(b.0 + b.1)))
                    .unwrap_or((v1.diameter, v2.diameter))
            };
            if let Some((kind, gap)) = check_via_vs_via(
                v1.x,
                v1.y,
                d1,
                v2.x,
                v2.y,
                d2,
                via_clearance,
                GEOMETRY_EPSILON,
            ) {
                let detail = collision_detail(
                    "via_via",
                    None,
                    via_object(v1),
                    via_object(v2),
                    gap,
                    Some(via_clearance),
                    Some(rule_name(
                        dr.min_via_clearance,
                        via_clearance,
                        "min_via_clearance",
                    )),
                    Some(((v1.x, v1.y), (v2.x, v2.y))),
                );
                match kind {
                    ViaViolationKind::ViaShort => issues.push(ValidationIssue {
                        detail,
                        code: if same {
                            "BOARD_VIA_VIA_OVERLAP"
                        } else {
                            "BOARD_VIA_VIA_SHORT"
                        }
                        .to_string(),
                        severity: ValidationSeverity::Error,
                        message: if same {
                            format!(
                                "Same-net via lands {} and {} ({}) touch or overlap by {:.4} mm",
                                v1.id,
                                v2.id,
                                v1.net_name.as_deref().unwrap_or("?"),
                                -gap / 10.0
                            )
                        } else {
                            format!(
                                "Vias of nets {} and {} overlap at ({:.0},{:.0})",
                                v1.net_name.as_deref().unwrap_or("?"),
                                v2.net_name.as_deref().unwrap_or("?"),
                                (v1.x + v2.x) / 2.0,
                                (v1.y + v2.y) / 2.0
                            )
                        },
                        hint: Some("Move one via to separate the barrels".to_string()),
                        location: Some(
                            IssueLocation::default()
                                .with_via(&v1.id)
                                .with_point(v1.x, v1.y),
                        ),
                    }),
                    ViaViolationKind::ViaClearance => issues.push(ValidationIssue {
                        detail,
                        code: "BOARD_VIA_VIA_CLEARANCE".to_string(),
                        severity: ValidationSeverity::Warning,
                        message: format!(
                            "Vias of nets {} and {} are only {:.2} mm apart",
                            v1.net_name.as_deref().unwrap_or("?"),
                            v2.net_name.as_deref().unwrap_or("?"),
                            gap / 10.0
                        ),
                        hint: Some(format!(
                            "Increase via-to-via clearance to ≥ {:.2} mm",
                            via_clearance / 10.0
                        )),
                        location: Some(
                            IssueLocation::default()
                                .with_via(&v1.id)
                                .with_point(v1.x, v1.y),
                        ),
                    }),
                    _ => {}
                }
            }
            if issues.len() >= cap {
                break 'outer_vv;
            }
        }
    }

    // (6) part courtyard overlap (bad placement).
    let boxes: Vec<_> = board
        .parts
        .iter()
        .filter_map(|p| {
            let geom = resolve_part_geometry(&p.footprint_ref, library)?;
            let corners = resolved_courtyard_corners(p, &geom);
            let through = geom.pads.iter().any(|pad| pad.plated);
            Some((p, through, courtyard_bounds(&corners), corners))
        })
        .collect();
    'outer3: for i in 0..boxes.len() {
        for j in (i + 1)..boxes.len() {
            let (part_a, through_a, a, corners_a) = &boxes[i];
            let (part_b, through_b, b, corners_b) = &boxes[j];
            // SMD bodies on opposite faces do not share an assembly courtyard.
            // Keep through-hole parts conservative: their leads span the board.
            if part_a.layer != part_b.layer && !through_a && !through_b {
                continue;
            }
            let overlap = a.0 < b.2 && b.0 < a.2 && a.1 < b.3 && b.1 < a.3;
            if !overlap {
                continue;
            }
            if let Some(depth) = courtyard_penetration(corners_a, corners_b) {
                issues.push(ValidationIssue {
                    detail: collision_detail(
                        "courtyard",
                        None,
                        part_object(&part_a.id),
                        part_object(&part_b.id),
                        -depth,
                        None,
                        None,
                        None,
                    ),
                    code: "BOARD_PART_OVERLAP".to_string(),
                    severity: ValidationSeverity::Warning,
                    message: format!("Footprints {} and {} overlap", part_a.refdes, part_b.refdes),
                    hint: Some("Move one part so their courtyards do not intersect".to_string()),
                    location: Some(
                        IssueLocation::default()
                            .with_part(&part_a.id)
                            .with_point((a.0 + a.2) / 2.0, (a.1 + a.3) / 2.0),
                    ),
                });
                if issues.len() >= cap {
                    break 'outer3;
                }
            }
        }
    }

    // (7) copper vs board edge: copper must stay inside the outline and keep an
    // edge clearance (KiCad "copper-to-edge"). Outside = error; too close = warning.
    if let Some(outline) = board_outline_polygon(board) {
        // Native outline edits must also protect unrouted pads and vias.
        // Land/edge distances use the same rotated pad geometry as clearance DRC.
        if board.outline.is_some() {
            for pad in &pads {
                let gap = (0..outline.len())
                    .map(|i| {
                        measure::land_stroke_gap::<Copper, BoardEdge>(
                            pad.land(),
                            outline[i],
                            outline[(i + 1) % outline.len()],
                            0.,
                        )
                        .canvas()
                    })
                    .fold(f64::INFINITY, f64::min);
                let outside = !point_in_polygon(pad.cx, pad.cy, &outline) || gap <= 0.;
                if outside || gap < edge_clearance {
                    issues.push(ValidationIssue{detail:None,code:if outside{"BOARD_PAD_OUTSIDE_OUTLINE"}else{"BOARD_PAD_EDGE_CLEARANCE"}.into(),severity:if outside{ValidationSeverity::Error}else{ValidationSeverity::Warning},message:format!("Pad {}.{} is outside or too close to the board edge ({:.3} mm)",pad.refdes,pad.pin,gap/10.),hint:Some("Keep the pad inside the outline with the configured copper-to-edge clearance".into()),location:Some(IssueLocation::default().with_point(pad.cx,pad.cy))});
                }
            }
            for via in &vias {
                if let Some((kind, gap)) = check_via_vs_outline(
                    via.x,
                    via.y,
                    via.max_diameter(),
                    &outline,
                    edge_clearance,
                    0.0,
                ) {
                    let outside = matches!(kind, ViaViolationKind::OutsideOutline);
                    issues.push(ValidationIssue{detail:None,code:if outside{"BOARD_VIA_OUTSIDE_OUTLINE"}else{"BOARD_VIA_EDGE_CLEARANCE"}.into(),severity:if outside{ValidationSeverity::Error}else{ValidationSeverity::Warning},message:format!("Via {} is outside or too close to the board edge ({:.3} mm)",via.id,gap/10.),hint:Some("Keep the via inside the outline with the configured copper-to-edge clearance".into()),location:Some(IssueLocation::default().with_via(&via.id).with_point(via.x,via.y))});
                }
            }
        }
        'outer4: for trace in &copper {
            let a = (trace.x1, trace.y1);
            let b = (trace.x2, trace.y2);
            let outside =
                !point_in_polygon(a.0, a.1, &outline) || !point_in_polygon(b.0, b.1, &outline);
            let edge_detail = |gap: f64| {
                collision_detail(
                    "track_edge",
                    Some(&trace.layer),
                    trace_object(trace),
                    IssueObject {
                        kind: "board_edge".to_string(),
                        ..IssueObject::default()
                    },
                    gap,
                    Some(edge_clearance),
                    Some("min_edge_clearance"),
                    closest_points_segment_polygon_boundary(a, b, &outline),
                )
            };
            if outside {
                issues.push(ValidationIssue {
                    detail: edge_detail(
                        -(segment_polygon_boundary_distance(a, b, &outline) + trace.width / 2.0),
                    ),
                    code: "BOARD_COPPER_OUTSIDE_OUTLINE".to_string(),
                    severity: ValidationSeverity::Error,
                    message: format!(
                        "Track of net {} extends outside the board outline",
                        trace.net_name.as_deref().unwrap_or("?")
                    ),
                    hint: Some("Move the track inside the board edge".to_string()),
                    location: Some(
                        IssueLocation::default()
                            .with_trace(&trace.id)
                            .with_point((trace.x1 + trace.x2) / 2.0, (trace.y1 + trace.y2) / 2.0),
                    ),
                });
            } else {
                let gap = segment_polygon_boundary_distance(a, b, &outline) - trace.width / 2.0;
                if gap < edge_clearance {
                    issues.push(ValidationIssue {
                        detail: edge_detail(gap),
                        code: "BOARD_EDGE_CLEARANCE".to_string(),
                        severity: ValidationSeverity::Warning,
                        message: format!(
                            "Track of net {} is only {:.2} mm from the board edge",
                            trace.net_name.as_deref().unwrap_or("?"),
                            gap.max(0.0) / 10.0
                        ),
                        hint: Some(format!(
                            "Keep copper ≥ {:.2} mm from the board edge",
                            edge_clearance / 10.0
                        )),
                        location: Some(
                            IssueLocation::default().with_trace(&trace.id).with_point(
                                (trace.x1 + trace.x2) / 2.0,
                                (trace.y1 + trace.y2) / 2.0,
                            ),
                        ),
                    });
                }
            }
            if issues.len() >= cap {
                break 'outer4;
            }
        }
    }

    issues
}

fn trace_object(trace: &BoardTrace) -> IssueObject {
    IssueObject {
        kind: "trace".to_string(),
        id: Some(trace.id.clone()),
        net_name: trace.net_name.clone(),
        ..IssueObject::default()
    }
}

fn via_object(via: &BoardVia) -> IssueObject {
    IssueObject {
        kind: "via".to_string(),
        id: Some(via.id.clone()),
        net_name: via.net_name.clone(),
        ..IssueObject::default()
    }
}

fn pad_object(pad: &BoardPad, part_ids: &HashMap<&str, &str>) -> IssueObject {
    IssueObject {
        kind: "pad".to_string(),
        net_name: pad.net.clone(),
        part_id: part_ids.get(pad.refdes.as_str()).map(|id| id.to_string()),
        pad: Some(format!("{}.{}", pad.refdes, pad.pin)),
        ..IssueObject::default()
    }
}

fn part_object(part_id: &str) -> IssueObject {
    IssueObject {
        kind: "part".to_string(),
        id: Some(part_id.to_string()),
        part_id: Some(part_id.to_string()),
        ..IssueObject::default()
    }
}

fn zone_object(zone: &core_rs::BoardZone) -> IssueObject {
    IssueObject {
        kind: "zone".to_string(),
        id: Some(zone.id.clone()),
        net_name: Some(zone.net_name.clone()),
        ..IssueObject::default()
    }
}

/// Gaps arrive in canvas units (10 = 1 mm) and leave in mm, rounded to the
/// nanometre so float noise is stable without hiding sub-micrometre deficits
/// in imported copper (e.g. 0.253999 mm against a 0.254000 mm rule).
#[allow(clippy::too_many_arguments)]
fn collision_detail(
    kind: &str,
    layer: Option<&str>,
    subject: IssueObject,
    other: IssueObject,
    gap: f64,
    required: Option<f64>,
    rule: Option<&str>,
    nearest: Option<PointPair>,
) -> Option<IssueDetail> {
    let mm = |canvas: f64| (canvas / 10.0 * 1_000_000.0).round() / 1_000_000.0;
    let point = |p: (f64, f64)| {
        [
            (p.0 * 1000.0).round() / 1000.0,
            (p.1 * 1000.0).round() / 1000.0,
        ]
    };
    Some(IssueDetail {
        collision: Some(IssueCollision {
            kind: kind.to_string(),
            layer: layer.map(str::to_string),
            subject,
            other,
            actual_gap_mm: mm(gap),
            required_gap_mm: required.map(mm),
            rule: rule.map(str::to_string),
            nearest_points: nearest.map(|(a, b)| [point(a), point(b)]),
        }),
        requirements: Vec::new(),
    })
}

fn polygon_gap(first: &[[f64; 2]], second: &[[f64; 2]]) -> f64 {
    if first.len() < 3 || second.len() < 3 {
        return 0.0;
    }
    if first
        .iter()
        .any(|point| point_in_polygon(point[0], point[1], second))
        || second
            .iter()
            .any(|point| point_in_polygon(point[0], point[1], first))
    {
        return 0.0;
    }
    first
        .iter()
        .enumerate()
        .flat_map(|(first_index, first_start)| {
            let first_end = first[(first_index + 1) % first.len()];
            second
                .iter()
                .enumerate()
                .map(move |(second_index, second_start)| {
                    let second_end = second[(second_index + 1) % second.len()];
                    segment_segment_distance(
                        (first_start[0], first_start[1]),
                        (first_end[0], first_end[1]),
                        (second_start[0], second_start[1]),
                        (second_end[0], second_end[1]),
                    )
                })
        })
        .fold(f64::INFINITY, f64::min)
}

#[cfg(test)]
mod zone_tests {
    use super::*;
    use core_rs::{BoardPart, BoardZone};

    #[test]
    fn submicrometre_zone_deficit_is_visible_without_relaxing_the_rule() {
        let mut a = zone("a", "A", vec![[0., 0.], [10., 0.], [10., 10.], [0., 10.]]);
        let mut b = zone(
            "b",
            "B",
            vec![
                [12.539991, 0.],
                [22.539991, 0.],
                [22.539991, 10.],
                [12.539991, 10.],
            ],
        );
        a.clearance = 2.54;
        b.clearance = 2.54;
        let project = project_with_zones(vec![a, b]);
        let issues = board_copper_drc(&project, &HashMap::new());
        let issue = issues
            .iter()
            .find(|i| i.code == "BOARD_ZONE_CLEARANCE")
            .unwrap();
        let collision = issue.detail.as_ref().unwrap().collision.as_ref().unwrap();
        assert_eq!(collision.actual_gap_mm, 0.253999);
        assert_eq!(collision.required_gap_mm, Some(0.254));
        assert!(issue.message.contains("0.253999 mm"));
        assert!(issue.hint.as_ref().unwrap().contains("0.254000 mm"));
    }

    #[test]
    fn uncapped_copper_report_keeps_fingerprints_hidden_by_display_limit() {
        let mut project = project_with_zones(vec![]);
        project.board.traces = (0..13)
            .map(|i| BoardTrace {
                bulge: 0.0,
                id: format!("trace-{i}"),
                net_name: Some(format!("N{i}")),
                layer: "front_copper".into(),
                width: 2.0,
                x1: 100.0,
                y1: 100.0,
                x2: 110.0,
                y2: 100.0,
            })
            .collect();
        let capped = board_copper_drc(&project, &HashMap::new());
        let full = board_copper_drc_uncapped(&project, &HashMap::new());
        assert_eq!(capped.len(), 60);
        assert_eq!(
            full.iter()
                .filter(|i| i.code == "BOARD_COPPER_SHORT")
                .count(),
            78
        );
        assert_eq!(
            serde_json::to_value(&capped).unwrap(),
            serde_json::to_value(&full[..60]).unwrap()
        );
    }

    #[test]
    fn courtyard_overlap_distinguishes_board_faces() {
        let library = HashMap::from([(
            "cap".into(),
            ComponentFootprint {
                footprint_ref: Some("Test:Cap".into()),
                footprint_model: Some(crate::FootprintModel {
                    width: 25.0,
                    height: 16.0,
                    body: crate::FootprintBody {
                        x: 0.0,
                        y: 0.0,
                        width: 25.0,
                        height: 16.0,
                        round: None,
                    },
                    pads: vec![],
                    silk: vec![],
                }),
                ..Default::default()
            },
        )]);
        let mut p = project_with_zones(vec![]);
        p.board.parts[0].footprint_ref = "Test:Cap".into();
        let mut other = p.board.parts[0].clone();
        other.id = "back-cap".into();
        other.refdes = "C2".into();
        other.layer = "back".into();
        other.flipped = true;
        p.board.parts.push(other);
        assert!(!board_copper_drc(&p, &library)
            .iter()
            .any(|i| i.code == "BOARD_PART_OVERLAP"));
        p.board.parts[1].layer = "front".into();
        assert!(board_copper_drc(&p, &library)
            .iter()
            .any(|i| i.code == "BOARD_PART_OVERLAP"));

        // Two parallel, tilted packages can have overlapping world bounds
        // while their long sides touch or have a gap.
        let (sin, cos) = 35_f64.to_radians().sin_cos();
        let (x, y) = (p.board.parts[0].x, p.board.parts[0].y);
        for part in &mut p.board.parts {
            part.rotation = 35.;
        }
        for (spacing, overlap) in [(16.5, false), (16., false), (15.5, true)] {
            p.board.parts[1].x = x - sin * spacing;
            p.board.parts[1].y = y + cos * spacing;
            let issues = board_copper_drc(&p, &library);
            let issue = issues.iter().find(|i| i.code == "BOARD_PART_OVERLAP");
            assert_eq!(issue.is_some(), overlap);
            if let Some(issue) = issue {
                let collision = issue.detail.as_ref().unwrap().collision.as_ref().unwrap();
                assert_eq!(collision.actual_gap_mm, -0.05);
            }
        }
    }

    #[test]
    fn courtyard_ignores_canvas_render_margin_beyond_body_and_pads() {
        let mut library = HashMap::from([(
            "R_0603".into(),
            ComponentFootprint {
                footprint_ref: Some("Test:R_0603".into()),
                footprint_model: Some(crate::FootprintModel {
                    width: 34.5,
                    height: 19.5,
                    body: crate::FootprintBody {
                        x: 3.0,
                        y: 3.0,
                        width: 28.5,
                        height: 13.5,
                        round: None,
                    },
                    pads: vec![
                        crate::FootprintPad {
                            pin: "1".into(),
                            x: 5.0,
                            y: 5.0,
                            width: 8.0,
                            height: 9.5,
                            round: None,
                            shape: None,
                            angle: None,
                            roundrect_rratio: None,
                            plated_through: None,
                            hole_diameter: None,
                            hole_shape: None,
                            hole_width: None,
                            hole_height: None,
                            opposite_side: None,
                        },
                        crate::FootprintPad {
                            pin: "2".into(),
                            x: 21.5,
                            y: 5.0,
                            width: 8.0,
                            height: 9.5,
                            round: None,
                            shape: None,
                            angle: None,
                            roundrect_rratio: None,
                            plated_through: None,
                            hole_diameter: None,
                            hole_shape: None,
                            hole_width: None,
                            hole_height: None,
                            opposite_side: None,
                        },
                    ],
                    silk: vec![],
                }),
                ..Default::default()
            },
        )]);
        let mut p = project_with_zones(vec![]);
        p.board.parts[0].footprint_ref = "Test:R_0603".into();
        p.board.parts[0].x = 100.0;
        p.board.parts[0].y = 100.0;
        let mut other = p.board.parts[0].clone();
        other.id = "r2".into();
        other.refdes = "R2".into();
        other.x = 130.0;
        p.board.parts.push(other);

        // 30.0 canvas units apart: 34.5 render boxes would overlap by 0.45 mm,
        // but the 28.5 bodies leave a 0.15 mm gap.
        assert!(!board_copper_drc(&p, &library)
            .iter()
            .any(|i| i.code == "BOARD_PART_OVERLAP"));

        // 28.0 canvas units apart: 28.5 bodies overlap by 0.05 mm.
        p.board.parts[1].x = 128.0;
        let issues = board_copper_drc(&p, &library);
        let overlaps: Vec<_> = issues
            .iter()
            .filter(|i| i.code == "BOARD_PART_OVERLAP")
            .collect();
        assert_eq!(overlaps.len(), 1);
        assert_eq!(
            overlaps[0]
                .detail
                .as_ref()
                .unwrap()
                .collision
                .as_ref()
                .unwrap()
                .actual_gap_mm,
            -0.05
        );
        let _ = &mut library;
    }

    fn zone(id: &str, net: &str, outline: Vec<[f64; 2]>) -> BoardZone {
        BoardZone {
            id: id.to_string(),
            layer: "front_copper".to_string(),
            net_name: net.to_string(),
            outline,
            clearance: 2.0,
            edge_clearance: 2.0,
            thermal_relief: true,
            spoke_width: 2.5,
        }
    }

    fn project_with_zones(zones: Vec<BoardZone>) -> Project {
        let mut project = Project::default();
        project.board.parts.push(BoardPart {
            lock: None,
            id: "part".to_string(),
            component_id: "component".to_string(),
            component_path: None,
            source_key: None,
            refdes: "U1".to_string(),
            footprint_ref: "UNKNOWN".to_string(),
            x: 0.0,
            y: 0.0,
            layer: "front".to_string(),
            rotation: 0.0,
            flipped: false,
        });
        project.board.zones = zones;
        project
    }

    #[test]
    fn separate_different_net_zones_are_clean() {
        let project = project_with_zones(vec![
            zone(
                "a",
                "GND",
                vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]],
            ),
            zone(
                "b",
                "VCC",
                vec![[20.0, 0.0], [30.0, 0.0], [30.0, 10.0], [20.0, 10.0]],
            ),
        ]);
        assert!(!board_copper_drc(&project, &HashMap::new())
            .iter()
            .any(|issue| issue.code == "BOARD_ZONE_CLEARANCE"));
    }

    #[test]
    fn overlapping_or_near_different_net_zones_are_errors() {
        for outline in [
            vec![[8.0, 0.0], [18.0, 0.0], [18.0, 10.0], [8.0, 10.0]],
            vec![[11.0, 0.0], [21.0, 0.0], [21.0, 10.0], [11.0, 10.0]],
        ] {
            let project = project_with_zones(vec![
                zone(
                    "a",
                    "GND",
                    vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]],
                ),
                zone("b", "VCC", outline),
            ]);
            assert!(board_copper_drc(&project, &HashMap::new())
                .iter()
                .any(|issue| {
                    issue.code == "BOARD_ZONE_CLEARANCE"
                        && matches!(issue.severity, ValidationSeverity::Error)
                }));
        }
    }
}

/// Checks the electrical intent stored with explicit differential pairs.
pub fn diff_pair_constraint_drc(project: &Project) -> Vec<ValidationIssue> {
    let mut issues = Vec::new();
    // The legacy projection covers the top sheet, while hierarchical projects
    // keep their local nets on each module definition.  Board copper, however,
    // carries the resolved electrical name of every pin: a module-local net
    // used by several instances becomes occurrence-qualified
    // (`inst-ports34/A_TXP_C`).  Board constraints may name any of these
    // representations, so accept the union.
    let resolved = super::footprint::resolve_schematic_pin_nets(project);
    let declared: BTreeSet<&str> = project
        .schematic
        .nets
        .iter()
        .map(|net| net.name.as_str())
        .chain(
            project
                .schematic
                .modules
                .values()
                .flat_map(|module| module.nets.iter().map(|net| net.name.as_str())),
        )
        .chain(resolved.values().map(String::as_str))
        .collect();
    for pair in &project.board.diff_pair_constraints {
        if !declared.contains(pair.plus_net.as_str()) || !declared.contains(pair.minus_net.as_str())
        {
            issues.push(ValidationIssue {
                detail: None,
                code: "BOARD_DIFF_PAIR_NET_MISSING".into(),
                severity: ValidationSeverity::Error,
                message: format!(
                    "Differential pair {} references missing net(s) {} / {}",
                    pair.id, pair.plus_net, pair.minus_net
                ),
                hint: Some("Create the named nets or update the pair constraint".into()),
                location: None,
            });
            continue;
        }
        let length = |name: &str| {
            project
                .board
                .traces
                .iter()
                .filter(|trace| {
                    trace.net_name.as_deref() == Some(name) && trace.layer.ends_with("_copper")
                })
                .map(|trace| trace.length())
                .sum::<f64>()
        };
        let plus = length(&pair.plus_net);
        let minus = length(&pair.minus_net);
        if plus > 0.0 && minus > 0.0 && (plus - minus).abs() > pair.max_skew {
            issues.push(ValidationIssue {
                detail: None,
                code: "BOARD_DIFF_PAIR_SKEW".into(),
                severity: ValidationSeverity::Error,
                message: format!(
                    "Differential pair {} skew is {:.3} mm (limit {:.3} mm)",
                    pair.id,
                    (plus - minus).abs() / 10.0,
                    pair.max_skew / 10.0
                ),
                hint: Some("Length tune the shorter member of the pair".into()),
                location: None,
            });
        }
    }
    issues
}

/// Nets involved in any copper SHORT (track-track of different nets, or a track
/// crossing a foreign pad). Used to rip up and re-route the conflict cluster.
pub fn collect_shorting_nets(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
) -> BTreeSet<String> {
    let mut nets: BTreeSet<String> = BTreeSet::new();
    let board = &project.board;
    let is_copper = |l: &str| {
        l == "front_copper" || l == "back_copper" || (l.starts_with("in") && l.ends_with("_copper"))
    };
    let copper: Vec<&BoardTrace> = board
        .traces
        .iter()
        .filter(|t| is_copper(&t.layer) && t.net_name.is_some())
        .collect();

    // Track vs track (same layer, different net).
    for i in 0..copper.len() {
        for j in (i + 1)..copper.len() {
            let (t1, t2) = (copper[i], copper[j]);
            if t1.layer != t2.layer || (t1.net_name.is_some() && t1.net_name == t2.net_name) {
                continue;
            }
            let gap = measure::stroke_pair(
                [t1.x1, t1.y1],
                [t1.x2, t1.y2],
                t1.width,
                [t2.x1, t2.y1],
                [t2.x2, t2.y2],
                t2.width,
                StrokeKernel::ScalarClearance,
            )
            .gap
            .canvas();
            if gap <= 0.0 {
                if let Some(n) = &t1.net_name {
                    nets.insert(n.clone());
                }
                if let Some(n) = &t2.net_name {
                    nets.insert(n.clone());
                }
            }
        }
    }

    // Track vs foreign pad that exists on the trace's layer (inner = TH only).
    let pads = resolve_board_pads(project, library);
    for trace in &copper {
        let inner = trace.layer != "front_copper" && trace.layer != "back_copper";
        for pad in &pads {
            let pad_present = if inner {
                pad.plated
            } else {
                pad.on_side(if trace.layer == "back_copper" {
                    "back"
                } else {
                    "front"
                })
            };
            if !pad_present {
                continue;
            }
            if let (Some(pn), Some(tn)) = (&pad.net, &trace.net_name) {
                if pn == tn {
                    continue;
                }
            }
            let gap = measure::land_stroke_gap::<Copper, Copper>(
                pad.land(),
                [trace.x1, trace.y1],
                [trace.x2, trace.y2],
                trace.width,
            )
            .canvas();
            if gap <= 0.0 {
                if let Some(n) = &trace.net_name {
                    nets.insert(n.clone());
                }
                if let Some(n) = &pad.net {
                    nets.insert(n.clone());
                }
            }
        }
    }
    nets
}

/// Rules about how the board is manufactured and whether it is finished:
/// tracks thinner than the house minimum, and nets the copper does not fully
/// connect. Both used to be computed in the browser; they belong with the rest
/// of the board rules so the editor and an agent get the same verdict.
pub fn board_manufacturing_drc(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
) -> Vec<ValidationIssue> {
    board_manufacturing_drc_impl(project, library, None)
}

/// Reuse connectivity computed for this exact project/library snapshot. The
/// caller must not carry it across a copper, placement, or footprint change.
pub fn board_manufacturing_drc_with_connectivity(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    connectivity: &BoardConnectivity,
) -> Vec<ValidationIssue> {
    board_manufacturing_drc_impl(project, library, Some(connectivity))
}

fn board_manufacturing_drc_impl(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    connectivity: Option<&BoardConnectivity>,
) -> Vec<ValidationIssue> {
    let min_track_width = project.design_rules.min_track_width;
    const THIN_TRACK_CAP: usize = 40;
    const UNROUTED_NET_CAP: usize = 40;

    let mut issues = crate::common::board_graphics::authored_silk_drc(project, library);
    issues.extend(crate::common::assembly_dfm::assembly_dfm_issues(
        project, library,
    ));
    let board = &project.board;

    // Manufacturing spacing applies to drilled holes even when their copper
    // belongs to one net. Do not put this behind the electrical same-net
    // exemption or the parts-empty shortcut.

    for (i, first) in board.vias.iter().enumerate() {
        for second in board.vias.iter().skip(i + 1) {
            // Holes drilled through different dielectrics (a stacked microvia
            // over a buried via) cannot collide.
            if !first.drill_overlaps(second) {
                continue;
            }
            let hole_clearance = project.design_rules.via_hole_gap(same_net(
                first.net_name.as_deref(),
                second.net_name.as_deref(),
            ));
            let Some((_, gap)) = check_via_vs_via_drill(
                first.x,
                first.y,
                first.drill,
                second.x,
                second.y,
                second.drill,
                hole_clearance,
                GEOMETRY_EPSILON,
            ) else {
                continue;
            };
            issues.push(ValidationIssue {
                detail: collision_detail(
                    "via_hole_via_hole", None, via_object(first), via_object(second),
                    gap, Some(hole_clearance), Some("min_via_hole_clearance"),
                    Some(((first.x, first.y), (second.x, second.y))),
                ),
                code: "MFG_VIA_HOLE_CLEARANCE".into(),
                severity: ValidationSeverity::Error,
                message: format!(
                    "Drilled holes {} and {} have {:.4} mm edge spacing (minimum {:.3} mm)",
                    first.id, second.id, gap / 10.0, hole_clearance / 10.0,
                ),
                hint: Some("Merge redundant vias or move and reconnect them; same-net holes must also remain separated".into()),
                location: Some(IssueLocation::default().with_via(&first.id).with_point(first.x, first.y)),
            });
        }
    }

    // Hole-to-copper, per-via-type size and PTH annular rules (imported only).
    issues.extend(source_rules::issues(project, library));

    let is_copper = |layer: &str| {
        layer == "front_copper"
            || layer == "back_copper"
            || (layer.starts_with("in") && layer.ends_with("_copper"))
    };
    let mut thin_track_count = 0usize;
    for trace in board.traces.iter().filter(|t| is_copper(&t.layer)) {
        if trace.width >= min_track_width {
            continue;
        }
        issues.push(ValidationIssue {
            detail: None,
            code: "BOARD_TRACK_TOO_THIN".to_string(),
            severity: ValidationSeverity::Warning,
            message: format!(
                "Track{} is {:.2} mm wide, below the {:.2} mm minimum",
                trace
                    .net_name
                    .as_deref()
                    .map(|net| format!(" on net {}", net))
                    .unwrap_or_default(),
                trace.width / 10.0,
                min_track_width / 10.0
            ),
            hint: Some("Widen the track, or lower the minimum deliberately".to_string()),
            location: Some(
                IssueLocation::default()
                    .with_trace(&trace.id)
                    .with_point((trace.x1 + trace.x2) / 2.0, (trace.y1 + trace.y2) / 2.0),
            ),
        });
        thin_track_count += 1;
        if thin_track_count >= THIN_TRACK_CAP {
            break;
        }
    }

    if board.parts.is_empty() {
        return issues;
    }

    // Keep the standalone path lazy: empty boards return above without paying
    // for a connectivity calculation.
    let computed;
    let connectivity = match connectivity {
        Some(connectivity) => connectivity,
        None => {
            computed = board_connectivity(project, library);
            &computed
        }
    };
    let mut unrouted_net_count = 0usize;
    for net in &connectivity.nets {
        if net.completion >= 1.0 {
            continue;
        }
        let open = connectivity
            .open_connections
            .iter()
            .find(|item| item.net_name == net.net_name);
        issues.push(ValidationIssue {
            detail: None,
            code: "BOARD_NET_UNROUTED".to_string(),
            severity: ValidationSeverity::Error,
            message: format!(
                "Net {} is not fully routed ({}/{} connections)",
                net.net_name, net.connected_segments, net.required_segments
            ),
            hint: Some("Route the remaining connections, or pour a plane for the net".to_string()),
            location: Some(match open {
                Some(open) => IssueLocation::net(&net.net_name).with_point(
                    (open.from_x + open.to_x) / 2.0,
                    (open.from_y + open.to_y) / 2.0,
                ),
                None => IssueLocation::net(&net.net_name),
            }),
        });
        unrouted_net_count += 1;
        if unrouted_net_count >= UNROUTED_NET_CAP {
            break;
        }
    }

    issues
}

// ─── P6: resolved board pads endpoint ───

#[cfg(test)]
mod via_land_spacing_tests {
    use super::*;

    fn pair(net: Option<&str>, gap: f64) -> Project {
        let mut p = Project::default();
        p.board.vias = vec![
            BoardVia {
                id: "a".into(),
                x: 0.,
                y: 0.,
                diameter: 6.,
                drill: 3.,
                net_name: net.map(str::to_string),
                stack: None,
            },
            BoardVia {
                id: "b".into(),
                x: 6. + gap,
                y: 0.,
                diameter: 6.,
                drill: 3.,
                net_name: net.map(str::to_string),
                stack: None,
            },
        ];
        p
    }

    #[test]
    fn same_net_copper_is_checked_even_when_hole_spacing_passes() {
        for net in ["+5V_BOARD", "GND", "FPGA_INITN"] {
            let p = pair(Some(net), -1.);
            assert!(board_manufacturing_drc(&p, &HashMap::new()).is_empty());
            for issues in [
                board_copper_drc(&p, &HashMap::new()),
                board_copper_drc_uncapped(&p, &HashMap::new()),
            ] {
                assert_eq!(issues.len(), 1);
                assert_eq!(issues[0].code, "BOARD_VIA_VIA_OVERLAP");
                assert!(matches!(issues[0].severity, ValidationSeverity::Error));
                let c = issues[0]
                    .detail
                    .as_ref()
                    .unwrap()
                    .collision
                    .as_ref()
                    .unwrap();
                assert_eq!(c.subject.id.as_deref(), Some("a"));
                assert_eq!(c.other.id.as_deref(), Some("b"));
                assert_eq!(c.actual_gap_mm, -0.1);
                assert_eq!(c.required_gap_mm, Some(0.2));
            }
        }
    }

    #[test]
    fn configured_land_clearance_and_its_exact_boundary_apply_to_same_net() {
        let mut p = pair(Some("VCC"), 1.);
        let issues = board_copper_drc(&p, &HashMap::new());
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].code, "BOARD_VIA_VIA_CLEARANCE");
        p.board.vias[1].x = 8.;
        assert!(board_copper_drc(&p, &HashMap::new()).is_empty());
        p.design_rules.min_via_clearance = 2.5;
        assert_eq!(
            board_copper_drc(&p, &HashMap::new())[0].code,
            "BOARD_VIA_VIA_CLEARANCE"
        );
    }

    #[test]
    fn foreign_net_and_unassigned_overlaps_remain_shorts() {
        let mut p = pair(Some("VCC"), -1.);
        p.board.vias[1].net_name = Some("GND".into());
        assert_eq!(
            board_copper_drc(&p, &HashMap::new())[0].code,
            "BOARD_VIA_VIA_SHORT"
        );
        let p = pair(None, -1.);
        assert_eq!(
            board_copper_drc(&p, &HashMap::new())[0].code,
            "BOARD_VIA_VIA_SHORT"
        );
    }

    #[test]
    fn selected_three_via_pitch_reports_both_overlapping_pairs() {
        let mut p = pair(Some("+5V_BOARD"), -1.);
        p.board.vias.push(BoardVia {
            id: "c".into(),
            x: 10.,
            y: 0.,
            diameter: 6.,
            drill: 3.,
            net_name: Some("+5V_BOARD".into()),
            stack: None,
        });
        let issues = board_copper_drc(&p, &HashMap::new());
        assert_eq!(issues.len(), 2);
        assert!(issues.iter().all(|i| i.code == "BOARD_VIA_VIA_OVERLAP"));
    }
}

#[cfg(test)]
mod drill_spacing_tests {
    use super::*;

    fn pair(gap: f64, same_net: bool) -> Project {
        let mut p = Project::default();
        p.board.vias = vec![
            BoardVia {
                id: "a".into(),
                x: 0.0,
                y: 0.0,
                diameter: 4.5,
                drill: 2.5,
                net_name: Some("GND".into()),
                stack: None,
            },
            BoardVia {
                id: "b".into(),
                x: 2.5 + gap,
                y: 0.0,
                diameter: 4.5,
                drill: 2.5,
                net_name: Some(if same_net { "GND" } else { "VCC" }.into()),
                stack: None,
            },
        ];
        p
    }

    #[test]
    fn same_net_and_different_net_drills_have_manufacturing_spacing() {
        for same_net in [true, false] {
            for gap in [-1.0, 0.5, 1.999] {
                let issues = board_manufacturing_drc(&pair(gap, same_net), &HashMap::new());
                assert_eq!(issues.len(), 1);
                assert_eq!(issues[0].code, "MFG_VIA_HOLE_CLEARANCE");
                assert!(matches!(issues[0].severity, ValidationSeverity::Error));
                assert!(issues[0].detail.is_some());
            }
            assert!(board_manufacturing_drc(&pair(2.0, same_net), &HashMap::new()).is_empty());
        }
    }

    #[test]
    fn configured_hole_clearance_and_legacy_default_are_honored() {
        let mut p = pair(2.1, true);
        p.design_rules.min_via_hole_clearance = 2.5;
        assert_eq!(board_manufacturing_drc(&p, &HashMap::new()).len(), 1);
        let mut old = serde_json::to_value(&p).unwrap();
        old["design_rules"]
            .as_object_mut()
            .unwrap()
            .remove("min_via_hole_clearance");
        let restored: Project = serde_json::from_value(old).unwrap();
        assert_eq!(restored.design_rules.min_via_hole_clearance, 2.0);
        assert!(board_manufacturing_drc(&restored, &HashMap::new()).is_empty());
        p.design_rules.min_via_hole_clearance = -1.0;
        assert!(p.design_rules.validate().is_err());
    }

    #[test]
    fn unrouted_nets_are_not_truncated_by_thin_tracks_or_dfm_cap() {
        use crate::{FootprintBody, FootprintModel, FootprintPad};
        use core_rs::{BoardPart, Component, Net};

        let pad = |pin: &str, x: f64| FootprintPad {
            pin: pin.into(),
            x,
            y: 5.0,
            width: 6.0,
            height: 6.0,
            round: None,
            shape: Some("rect".into()),
            angle: None,
            roundrect_rratio: None,
            plated_through: Some(false),
            hole_diameter: None,
            hole_shape: None,
            hole_width: None,
            hole_height: None,
            opposite_side: None,
        };
        let library = HashMap::from([(
            "TEST_3PIN".into(),
            ComponentFootprint {
                footprint_ref: Some("TEST_3PIN".into()),
                footprint_model: Some(FootprintModel {
                    width: 40.0,
                    height: 16.0,
                    body: FootprintBody {
                        x: 2.0,
                        y: 2.0,
                        width: 36.0,
                        height: 12.0,
                        round: None,
                    },
                    pads: vec![pad("1", 5.0), pad("2", 17.0), pad("3", 29.0)],
                    silk: vec![],
                }),
                ..Default::default()
            },
        )]);

        let mut p = Project::new("unrouted-cap");
        for (id, refdes, x) in [("c1", "U1", 100.0), ("c2", "U2", 200.0)] {
            p.schematic.components.push(Component {
                id: id.into(),
                refdes: refdes.into(),
                value: "IC".into(),
                footprint_ref: Some("TEST_3PIN".into()),
                symbol_ref: None,
            });
            p.board.parts.push(BoardPart {
                id: format!("part-{id}"),
                component_id: id.into(),
                component_path: None,
                source_key: Some(format!("{id}@0")),
                refdes: refdes.into(),
                footprint_ref: "TEST_3PIN".into(),
                x,
                y: 100.0,
                layer: "front".into(),
                rotation: 0.0,
                flipped: false,
                lock: None,
            });
        }
        for (name, pin) in [("NET_A", "1"), ("NET_B", "2"), ("NET_C", "3")] {
            p.schematic.nets.push(Net {
                name: name.into(),
                pins: vec![format!("c1:{pin}"), format!("c2:{pin}")],
            });
        }
        p.schematic.synchronize_top_module_from_legacy_view();

        for i in 0..45 {
            let y = 10.0 + (i as f64) * 5.0;
            p.board.traces.push(BoardTrace {
                bulge: 0.0,
                id: format!("thin-{i}"),
                layer: "front_copper".into(),
                width: 0.5,
                net_name: None,
                x1: 10.0,
                y1: y,
                x2: 30.0,
                y2: y,
            });
        }

        let issues = board_manufacturing_drc(&p, &library);
        assert_eq!(
            issues
                .iter()
                .filter(|i| i.code == "BOARD_TRACK_TOO_THIN")
                .count(),
            40
        );
        assert_eq!(
            issues
                .iter()
                .filter(|i| i.code == "BOARD_NET_UNROUTED")
                .count(),
            3
        );
    }
}

#[cfg(test)]
mod diff_pair_tests {
    use super::*;
    use crate::{FootprintBody, FootprintModel, FootprintPad};
    use core_rs::{
        BoardDiffPairConstraint, BoardPart, BoardTrace, Component, HierarchicalNet, Net, Project,
    };

    fn pair() -> BoardDiffPairConstraint {
        BoardDiffPairConstraint {
            id: "usb".into(),
            plus_net: "USB_P".into(),
            minus_net: "USB_N".into(),
            target_impedance_ohms: 90.0,
            spacing: 2.0,
            max_skew: 5.0,
            length_tolerance: 0.0,
            reference_layer: None,
        }
    }
    #[test]
    fn hierarchical_pair_nets_are_recognized_and_skew_is_reported() {
        let mut project = Project::default();
        let top = project.schematic.top_module_id.clone();
        project.schematic.modules.get_mut(&top).unwrap().nets = vec![
            HierarchicalNet {
                name: "USB_P".into(),
                endpoints: vec![],
            },
            HierarchicalNet {
                name: "USB_N".into(),
                endpoints: vec![],
            },
        ];
        project.board.diff_pair_constraints.push(pair());
        assert!(diff_pair_constraint_drc(&project).is_empty());
        project.board.traces = vec![
            BoardTrace {
                bulge: 0.0,
                id: "p".into(),
                layer: "front_copper".into(),
                width: 2.0,
                net_name: Some("USB_P".into()),
                x1: 0.0,
                y1: 0.0,
                x2: 100.0,
                y2: 0.0,
            },
            BoardTrace {
                bulge: 0.0,
                id: "n".into(),
                layer: "front_copper".into(),
                width: 2.0,
                net_name: Some("USB_N".into()),
                x1: 0.0,
                y1: 0.0,
                x2: 20.0,
                y2: 0.0,
            },
        ];
        assert!(diff_pair_constraint_drc(&project)
            .iter()
            .any(|issue| issue.code == "BOARD_DIFF_PAIR_SKEW"));
    }
    #[test]
    fn instance_qualified_module_local_pair_nets_are_recognized() {
        use core_rs::{ModuleInstance, NetEndpoint, SchematicModule};
        let mut project = Project::default();
        let top_id = project.schematic.top_module_id.clone();
        let local = |name: &str, pin: &str| HierarchicalNet {
            name: name.into(),
            endpoints: vec![NetEndpoint::ComponentPin {
                component_id: "c1".into(),
                pin: pin.into(),
            }],
        };
        project.schematic.modules.insert(
            "ports".into(),
            SchematicModule {
                id: "ports".into(),
                name: "Ports".into(),
                interface_version: 1,
                description: None,
                ports: vec![],
                components: vec![Component {
                    id: "c1".into(),
                    refdes: "C1".into(),
                    value: "100n".into(),
                    footprint_ref: None,
                    symbol_ref: None,
                }],
                instances: vec![],
                nets: vec![local("TXP_C", "1"), local("TXN_C", "2")],
                layout: Default::default(),
            },
        );
        project
            .schematic
            .modules
            .get_mut(&top_id)
            .unwrap()
            .instances = ["inst-a", "inst-b"]
            .into_iter()
            .map(|id| ModuleInstance {
                id: id.into(),
                refdes: id.into(),
                module_id: "ports".into(),
                expected_interface_version: 1,
                parameters: Default::default(),
            })
            .collect();
        let resolved = crate::common::footprint::resolve_schematic_pin_nets(&project);
        assert!(resolved.values().any(|net| net == "inst-a/TXP_C"));
        let mut constraint = pair();
        constraint.plus_net = "inst-a/TXP_C".into();
        constraint.minus_net = "inst-a/TXN_C".into();
        project.board.diff_pair_constraints.push(constraint);
        assert!(!diff_pair_constraint_drc(&project)
            .iter()
            .any(|issue| issue.code == "BOARD_DIFF_PAIR_NET_MISSING"));
        // A name that resolves nowhere is still reported.
        project.board.diff_pair_constraints[0].minus_net = "inst-c/TXN_C".into();
        assert!(diff_pair_constraint_drc(&project)
            .iter()
            .any(|issue| issue.code == "BOARD_DIFF_PAIR_NET_MISSING"));
    }
    #[test]
    fn missing_pair_net_is_reported() {
        let mut project = Project::default();
        project.board.diff_pair_constraints.push(pair());
        assert!(diff_pair_constraint_drc(&project)
            .iter()
            .any(|issue| issue.code == "BOARD_DIFF_PAIR_NET_MISSING"));
    }

    fn board_part() -> BoardPart {
        BoardPart {
            lock: None,
            id: "part".into(),
            component_id: "component".into(),
            component_path: None,
            source_key: None,
            refdes: "U1".into(),
            footprint_ref: "UNKNOWN".into(),
            x: 0.0,
            y: 0.0,
            layer: "front".into(),
            rotation: 0.0,
            flipped: false,
        }
    }

    fn pad_library(plated_through: Option<bool>) -> HashMap<String, ComponentFootprint> {
        HashMap::from([(
            "test-pad".to_string(),
            ComponentFootprint {
                id: "test-pad".to_string(),
                footprint_ref: Some("TEST_PAD".to_string()),
                footprint_model: Some(FootprintModel {
                    width: 1_000.0,
                    height: 100.0,
                    body: FootprintBody {
                        x: 0.0,
                        y: 0.0,
                        width: 1_000.0,
                        height: 100.0,
                        round: None,
                    },
                    // World centre at (836,35) when the part is at the origin.
                    pads: vec![FootprintPad {
                        pin: "1".to_string(),
                        x: 833.0,
                        y: 33.8,
                        width: 6.0,
                        height: 2.4,
                        round: None,
                        shape: None,
                        angle: None,
                        roundrect_rratio: None,
                        plated_through,
                        hole_diameter: None,
                        hole_shape: None,
                        hole_width: None,
                        hole_height: None,
                        opposite_side: None,
                    }],
                    silk: vec![],
                }),
                ..Default::default()
            },
        )])
    }

    fn pad_project(pad_net: &str, trace_net: &str, layer: &str) -> Project {
        let mut project = Project::default();
        project.schematic.components.push(Component {
            id: "cmp-pad".to_string(),
            refdes: "J1".to_string(),
            value: "pad".to_string(),
            footprint_ref: Some("TEST_PAD".to_string()),
            symbol_ref: None,
        });
        project.schematic.nets.push(Net {
            name: pad_net.to_string(),
            pins: vec!["cmp-pad:1".to_string()],
        });
        project.schematic.synchronize_top_module_from_legacy_view();
        project.board.parts.push(BoardPart {
            lock: None,
            id: "part-pad".to_string(),
            component_id: "cmp-pad".to_string(),
            component_path: None,
            source_key: None,
            refdes: "J1".to_string(),
            footprint_ref: "TEST_PAD".to_string(),
            x: 0.0,
            y: 0.0,
            layer: "front".to_string(),
            rotation: 0.0,
            flipped: false,
        });
        project.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: "near-pad".to_string(),
            layer: layer.to_string(),
            width: 2.0,
            net_name: Some(trace_net.to_string()),
            x1: 836.0,
            y1: 40.0,
            x2: 850.0,
            y2: 30.0,
        });
        project
    }

    #[test]
    fn circle_pad_drc_preserves_bga_gap_and_rejects_real_violation() {
        let mut library = pad_library(None);
        let pad = &mut library
            .get_mut("test-pad")
            .unwrap()
            .footprint_model
            .as_mut()
            .unwrap()
            .pads[0];
        pad.x = -1.3;
        pad.y = -1.3;
        pad.width = 2.6;
        pad.height = 2.6;
        pad.shape = Some("circle".into());
        pad.round = None;
        let mut project = pad_project("PAD", "OTHER", "front_copper");
        project.board.traces.clear();
        project.design_rules.min_via_pad_clearance = 2.0;
        project.board.vias.push(BoardVia {
            id: "dogbone".into(),
            net_name: Some("OTHER".into()),
            x: 4.0,
            y: 4.0,
            diameter: 4.5,
            drill: 2.5,
            stack: None,
        });
        let pad_issues = |p: &Project, lib: &HashMap<String, ComponentFootprint>| {
            board_copper_drc(p, lib)
                .into_iter()
                .filter(|i| i.code.contains("VIA_PAD"))
                .collect::<Vec<_>>()
        };
        assert!(pad_issues(&project, &library).is_empty());
        project.board.vias[0].x = 3.5;
        assert!(!pad_issues(&project, &library).is_empty());
        project.board.vias[0].x = 4.0;
        library
            .get_mut("test-pad")
            .unwrap()
            .footprint_model
            .as_mut()
            .unwrap()
            .pads[0]
            .shape = Some("rect".into());
        assert!(!pad_issues(&project, &library).is_empty());
    }

    #[test]
    fn circle_pad_trace_drc_uses_radial_edge_and_reports_matching_witness() {
        let mut library = pad_library(None);
        let pad = &mut library
            .get_mut("test-pad")
            .unwrap()
            .footprint_model
            .as_mut()
            .unwrap()
            .pads[0];
        pad.x = -1.3;
        pad.y = -1.3;
        pad.width = 2.6;
        pad.height = 2.6;
        pad.shape = Some("circle".into());
        let mut project = pad_project("PAD", "OTHER", "front_copper");
        project.design_rules.min_pad_track_clearance = Some(2.0);
        let t = &mut project.board.traces[0];
        t.width = 1.5;
        t.x1 = 3.0;
        t.y1 = 3.0;
        t.x2 = 7.0;
        t.y2 = 7.0;
        assert!(!board_copper_drc(&project, &library)
            .iter()
            .any(|i| i.code == "BOARD_TRACE_PAD_CLEARANCE"));
        project.board.traces[0].x1 = 2.8;
        project.board.traces[0].y1 = 2.8;
        let issues = board_copper_drc(&project, &library);
        let collision = issues
            .iter()
            .find(|i| i.code == "BOARD_TRACE_PAD_CLEARANCE")
            .unwrap()
            .detail
            .as_ref()
            .unwrap()
            .collision
            .as_ref()
            .unwrap();
        let expected = ((2.8_f64).hypot(2.8) - 1.3 - 0.75) / 10.0;
        assert_eq!(
            collision.actual_gap_mm,
            (expected * 1_000_000.0).round() / 1_000_000.0
        );
        let nearest = collision.nearest_points.unwrap();
        assert_eq!(nearest[0], [2.8, 2.8]);
        assert_eq!(nearest[1], [0.919, 0.919]);
    }

    #[test]
    fn foreign_trace_near_pad_reports_clearance_not_short() {
        let project = pad_project("PAD_NET", "TRACE_NET", "front_copper");
        let issues = board_copper_drc(&project, &pad_library(None));
        let issue = issues
            .iter()
            .find(|issue| issue.code == "BOARD_TRACE_PAD_CLEARANCE")
            .unwrap();
        assert!(matches!(issue.severity, ValidationSeverity::Warning));
        assert!(issue.message.contains("only"));
        assert!(issue.message.contains("TRACE_NET"));
        assert!(issue.message.contains("J1.1 (net PAD_NET) on front_copper"));
        assert!(issue.hint.as_deref().unwrap().contains("0.15 mm"));
        assert!(!issues
            .iter()
            .any(|issue| issue.code == "BOARD_COPPER_SHORT"));
    }

    #[test]
    fn clearance_issues_name_the_counterpart_and_both_gaps() {
        let mut project = pad_project("PAD_NET", "TRACE_NET", "front_copper");
        let pad_issue = board_copper_drc(&project, &pad_library(None))
            .into_iter()
            .find(|issue| issue.code == "BOARD_TRACE_PAD_CLEARANCE")
            .unwrap();
        let collision = pad_issue.detail.unwrap().collision.unwrap();
        assert_eq!(collision.kind, "track_pad");
        assert_eq!(collision.subject.id.as_deref(), Some("near-pad"));
        assert_eq!(collision.other.pad.as_deref(), Some("J1.1"));
        assert_eq!(collision.other.part_id.as_deref(), Some("part-pad"));
        assert_eq!(collision.required_gap_mm, Some(0.15));
        assert!(collision.actual_gap_mm < 0.15);

        // A via on an inner-layer trace: the report names the trace, not just its net.
        project.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: "inner-gh".to_string(),
            layer: "in1_copper".to_string(),
            width: 2.0,
            net_name: Some("GH_A".to_string()),
            x1: 900.0,
            y1: 0.0,
            x2: 1000.0,
            y2: 0.0,
        });
        project.board.vias.push(BoardVia {
            id: "v-pwr".to_string(),
            x: 950.0,
            y: 5.0,
            diameter: 6.0,
            drill: 3.0,
            net_name: Some("VBUS".to_string()),
            stack: None,
        });
        let via_issue = board_copper_drc(&project, &pad_library(None))
            .into_iter()
            .find(|issue| issue.code == "BOARD_VIA_TRACK_CLEARANCE")
            .unwrap();
        let collision = via_issue.detail.unwrap().collision.unwrap();
        assert_eq!(collision.subject.id.as_deref(), Some("v-pwr"));
        assert_eq!(collision.other.id.as_deref(), Some("inner-gh"));
        assert_eq!(collision.layer.as_deref(), Some("in1_copper"));
        assert_eq!(collision.actual_gap_mm, 0.1);
        assert_eq!(collision.nearest_points, Some([[950.0, 5.0], [950.0, 0.0]]));
    }

    #[test]
    fn a_keepout_refuses_only_the_kinds_it_names() {
        let mut project = pad_project("PAD_NET", "TRACE_NET", "front_copper");
        let library = pad_library(None);
        let keepout =
            |forbid_parts: bool, forbid_traces: bool, layer: &str| core_rs::BoardKeepout {
                id: "ko".into(),
                outline: vec![[800.0, 0.0], [900.0, 0.0], [900.0, 80.0], [800.0, 80.0]],
                layers: vec![layer.into()],
                forbid_parts,
                forbid_traces,
                forbid_vias: false,
                forbid_pours: false,
                max_component_height_mm: None,
                reason: Some("sensor".into()),
            };
        let codes = |project: &Project| {
            design_intent_drc(project, &library)
                .into_iter()
                .map(|issue| issue.detail.unwrap().collision.unwrap().subject.kind)
                .collect::<Vec<_>>()
        };
        // Parts only: the footprint enters, the track through it is allowed.
        project.board.keepouts = vec![keepout(true, false, "front_copper")];
        assert_eq!(codes(&project), vec!["part"]);
        // Tracks only, on the front: now the track is the violation.
        project.board.keepouts = vec![keepout(false, true, "front_copper")];
        assert_eq!(codes(&project), vec!["trace"]);
        // The same keep-out on an inner layer leaves the front track alone.
        project.board.keepouts = vec![keepout(false, true, "in1_copper")];
        assert!(codes(&project).is_empty());
        // A back-side part keep-out ignores this front SMD part.
        project.board.keepouts = vec![keepout(true, false, "back_copper")];
        assert!(codes(&project).is_empty());
    }

    #[test]
    fn a_placement_group_that_spreads_too_far_is_reported() {
        let mut project = pad_project("PAD_NET", "TRACE_NET", "front_copper");
        let library = pad_library(None);
        let mut far = project.board.parts[0].clone();
        far.id = "part-far".into();
        far.refdes = "J2".into();
        far.y = 300.0; // 30 mm below
        project.board.parts.push(far);
        project.board.placement_groups = vec![core_rs::PlacementGroup {
            id: "g".into(),
            name: "connector pair".into(),
            part_ids: vec!["part-pad".into(), "part-far".into()],
            max_span_mm: Some(10.0),
        }];
        let issues = design_intent_drc(&project, &library);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].code, "BOARD_PLACEMENT_GROUP_SPREAD");
        assert_eq!(
            issues[0]
                .detail
                .as_ref()
                .unwrap()
                .collision
                .as_ref()
                .unwrap()
                .actual_gap_mm,
            30.0
        );
        project.board.placement_groups[0].max_span_mm = Some(40.0);
        assert!(design_intent_drc(&project, &library).is_empty());
    }

    #[test]
    fn trace_pad_clearance_boundary_is_tolerated() {
        let mut project = pad_project("PAD_NET", "TRACE_NET", "front_copper");
        // Pad top is 36.2 and trace radius is 1.0; this is exactly the rule gap.
        let boundary_y = 36.2 + 1.0 + project.design_rules.min_clearance;
        project.board.traces[0].y1 = boundary_y;
        project.board.traces[0].y2 = boundary_y;
        assert!(!board_copper_drc(&project, &pad_library(None))
            .iter()
            .any(|issue| issue.code == "BOARD_TRACE_PAD_CLEARANCE"));
    }

    #[test]
    fn pad_rules_judge_smd_and_plated_through_pads_separately() {
        // JLCPCB 4-layer: 0.1 mm to an SMD pad, 0.28 mm to a plated hole.
        let track_at = |gap: f64, plated: Option<bool>| {
            let mut project = pad_project("PAD_NET", "TRACE_NET", "front_copper");
            project.design_rules = core_rs::DesignRulesConfig::jlcpcb_four_layer();
            // Pad top is 36.2 and the track radius 1.0.
            let y = 36.2 + 1.0 + gap;
            project.board.traces[0].y1 = y;
            project.board.traces[0].y2 = y;
            board_copper_drc(&project, &pad_library(plated))
                .iter()
                .any(|issue| issue.code == "BOARD_TRACE_PAD_CLEARANCE")
        };
        // 0.12 mm clears an SMD pad under the fab's 0.1 mm rule...
        assert!(!track_at(1.2, None));
        assert!(track_at(0.8, None));
        // ...but not a plated through-hole pad, which needs 0.28 mm.
        assert!(track_at(1.2, Some(true)));
        assert!(!track_at(2.8, Some(true)));
    }

    #[test]
    fn same_net_trace_near_pad_is_allowed() {
        let project = pad_project("SHARED", "SHARED", "front_copper");
        assert!(!board_copper_drc(&project, &pad_library(None))
            .iter()
            .any(|issue| issue.code == "BOARD_TRACE_PAD_CLEARANCE"));
    }

    #[test]
    fn back_trace_ignores_front_only_smd_pad() {
        let project = pad_project("PAD_NET", "TRACE_NET", "back_copper");
        assert!(!board_copper_drc(&project, &pad_library(None))
            .iter()
            .any(|issue| issue.code == "BOARD_TRACE_PAD_CLEARANCE"));
    }

    #[test]
    fn saved_pair_uses_its_own_spacing_not_generic_clearance() {
        let mut project = Project::default();
        project.board.parts.push(board_part());
        project.board.diff_pair_constraints.push(pair()); // 2 canvas units
        project.board.traces = vec![
            BoardTrace {
                bulge: 0.0,
                id: "p".into(),
                layer: "front_copper".into(),
                width: 1.0,
                net_name: Some("USB_P".into()),
                x1: 0.0,
                y1: 0.0,
                x2: 100.0,
                y2: 0.0,
            },
            // centre spacing 3 => edge gap 2; below normal 2.5 clearance, but valid pair spacing
            BoardTrace {
                bulge: 0.0,
                id: "n".into(),
                layer: "front_copper".into(),
                width: 1.0,
                net_name: Some("USB_N".into()),
                x1: 0.0,
                y1: 3.0,
                x2: 100.0,
                y2: 3.0,
            },
        ];
        let issues = board_copper_drc(&project, &HashMap::new());
        assert!(!issues
            .iter()
            .any(|issue| issue.code == "BOARD_COPPER_CLEARANCE"));
        assert!(!issues
            .iter()
            .any(|issue| issue.code == "BOARD_DIFF_PAIR_SPACING"));
    }

    #[test]
    fn pair_spacing_boundary_tolerates_route_offset_rounding() {
        let mut project = Project::default();
        project.board.parts.push(board_part());
        project.board.diff_pair_constraints.push(pair());
        project.board.traces = vec![
            BoardTrace {
                bulge: 0.0,
                id: "p".into(),
                layer: "front_copper".into(),
                width: 1.0,
                net_name: Some("USB_P".into()),
                x1: 0.0,
                y1: 0.0,
                x2: 100.0,
                y2: 0.0,
            },
            // Route offsets can yield 1.9999999999 instead of the requested 2.0 canvas gap.
            BoardTrace {
                bulge: 0.0,
                id: "n".into(),
                layer: "front_copper".into(),
                width: 1.0,
                net_name: Some("USB_N".into()),
                x1: 0.0,
                y1: 2.999_999_999_9,
                x2: 100.0,
                y2: 2.999_999_999_9,
            },
        ];
        assert!(!board_copper_drc(&project, &HashMap::new())
            .iter()
            .any(|issue| issue.code == "BOARD_DIFF_PAIR_SPACING"));
    }

    #[test]
    fn saved_pair_spacing_is_a_dedicated_error_but_touch_is_still_short() {
        let mut project = Project::default();
        project.board.parts.push(board_part());
        project.board.diff_pair_constraints.push(pair());
        let trace = |id: &str, net: &str, y: f64| BoardTrace {
            bulge: 0.0,
            id: id.into(),
            layer: "front_copper".into(),
            width: 1.0,
            net_name: Some(net.into()),
            x1: 0.0,
            y1: y,
            x2: 100.0,
            y2: y,
        };
        project.board.traces = vec![trace("p", "USB_P", 0.0), trace("n", "USB_N", 2.5)];
        assert!(board_copper_drc(&project, &HashMap::new())
            .iter()
            .any(|i| i.code == "BOARD_DIFF_PAIR_SPACING"));
        project.board.traces[1] = trace("n", "USB_N", 1.0);
        assert!(board_copper_drc(&project, &HashMap::new())
            .iter()
            .any(|i| i.code == "BOARD_COPPER_SHORT"));
    }
}

/// Design-intent checks: keep-outs (each refusing only the kinds it names) and
/// placement groups that have spread wider than allowed. Errors, because a
/// keep-out is a recorded constraint, not a preference.
pub fn design_intent_drc(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
) -> Vec<ValidationIssue> {
    let board = &project.board;
    let mut issues = Vec::new();
    let keepout_object = |keepout: &core_rs::BoardKeepout| IssueObject {
        kind: "keepout".to_string(),
        id: Some(keepout.id.clone()),
        ..IssueObject::default()
    };
    let issue = |keepout: &core_rs::BoardKeepout,
                 what: &str,
                 subject: IssueObject,
                 layer: Option<&str>,
                 location: IssueLocation| {
        ValidationIssue {
        code: "BOARD_KEEPOUT_VIOLATION".to_string(),
        severity: ValidationSeverity::Error,
        message: format!(
            "{what} enters keep-out {}{}",
            keepout.id,
            keepout
                .reason
                .as_deref()
                .map(|reason| format!(" ({reason})"))
                .unwrap_or_default()
        ),
        hint: Some(
            "Move it out of the keep-out, or change the keep-out deliberately as a design-intent edit"
                .to_string(),
        ),
        location: Some(location),
        detail: Some(IssueDetail {
            collision: Some(IssueCollision {
                kind: "keepout".to_string(),
                layer: layer.map(str::to_string),
                subject,
                other: keepout_object(keepout),
                actual_gap_mm: 0.0,
                required_gap_mm: None,
                rule: Some("keepout".to_string()),
                nearest_points: None,
            }),
            requirements: Vec::new(),
        }),
    }
    };
    // Hashing the board to validate imported fills is costly; answer it once,
    // and only if some keep-out forbids pours.
    let imported_valid = std::cell::OnceCell::new();
    for keepout in &board.keepouts {
        let outline = &keepout.outline;
        let on_layer = |layer: &str| keepout.layers.iter().any(|l| l == layer);
        if keepout.forbid_parts {
            for part in &board.parts {
                let side_layer = if part.layer == "back" || part.flipped {
                    "back_copper"
                } else {
                    "front_copper"
                };
                let through = resolve_part_geometry(&part.footprint_ref, library)
                    .is_some_and(|geometry| geometry.pads.iter().any(|pad| pad.plated));
                if !(on_layer(side_layer) || through) {
                    continue;
                }
                let Some(b) = part_world_bbox(part, library) else {
                    continue;
                };
                let rect = [[b.0, b.1], [b.2, b.1], [b.2, b.3], [b.0, b.3]];
                if polygon_gap(&rect, outline) <= 0.0 {
                    issues.push(issue(
                        keepout,
                        &format!("Part {}", part.refdes),
                        IssueObject {
                            kind: "part".to_string(),
                            id: Some(part.id.clone()),
                            part_id: Some(part.id.clone()),
                            ..IssueObject::default()
                        },
                        Some(side_layer),
                        IssueLocation::default()
                            .with_part(&part.id)
                            .with_point((b.0 + b.2) / 2.0, (b.1 + b.3) / 2.0),
                    ));
                }
            }
        }
        if keepout.forbid_traces {
            for trace in board
                .traces
                .iter()
                .filter(|t| t.net_name.is_some() && on_layer(&t.layer))
            {
                let (a, b) = ((trace.x1, trace.y1), (trace.x2, trace.y2));
                let inside =
                    point_in_polygon(a.0, a.1, outline) || point_in_polygon(b.0, b.1, outline);
                if inside || segment_polygon_boundary_distance(a, b, outline) <= trace.width / 2.0 {
                    issues.push(issue(
                        keepout,
                        &format!("Track of net {}", trace.net_name.as_deref().unwrap_or("?")),
                        trace_object(trace),
                        Some(&trace.layer),
                        IssueLocation::default()
                            .with_trace(&trace.id)
                            .with_point((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0),
                    ));
                }
            }
        }
        if keepout.forbid_vias {
            for via in &board.vias {
                if point_in_polygon(via.x, via.y, outline)
                    || point_polygon_boundary_distance(via.x, via.y, outline) <= via.diameter / 2.0
                {
                    issues.push(issue(
                        keepout,
                        &format!("Via of net {}", via.net_name.as_deref().unwrap_or("?")),
                        via_object(via),
                        None,
                        IssueLocation::default()
                            .with_via(&via.id)
                            .with_point(via.x, via.y),
                    ));
                }
            }
        }
        if keepout.forbid_pours {
            let imported_valid = *imported_valid.get_or_init(|| {
                board.imported_zone_fills.is_some() && super::imported_zones::valid(project)
            });
            for zone in board.zones.iter().filter(|zone| on_layer(&zone.layer)) {
                let imported = board
                    .imported_zone_fills
                    .as_ref()
                    .and_then(|s| s.zones.iter().find(|s| s.zone_id == zone.id));
                let touches = if let Some(source) = imported {
                    imported_valid
                        && super::imported_zones::overlaps(
                            &source.regions,
                            &[core_rs::CopperShape {
                                outline: outline.to_vec(),
                                holes: vec![],
                            }],
                        )
                } else {
                    polygon_gap(&zone.outline, outline) <= 0.0
                };
                if touches {
                    issues.push(issue(
                        keepout,
                        &format!("Pour {} (net {})", zone.id, zone.net_name),
                        zone_object(zone),
                        Some(&zone.layer),
                        IssueLocation::default().with_net(&zone.net_name),
                    ));
                }
            }
        }
    }

    for group in &board.placement_groups {
        let Some(max_span) = group.max_span_mm else {
            continue;
        };
        let centres: Vec<(&core_rs::BoardPart, f64, f64)> = group
            .part_ids
            .iter()
            .filter_map(|id| board.parts.iter().find(|part| part.id == *id))
            .filter_map(|part| {
                let b = part_world_bbox(part, library)?;
                Some((part, (b.0 + b.2) / 2.0, (b.1 + b.3) / 2.0))
            })
            .collect();
        let mut widest: Option<(f64, &core_rs::BoardPart, &core_rs::BoardPart)> = None;
        for (i, first) in centres.iter().enumerate() {
            for second in &centres[i + 1..] {
                let span = (first.1 - second.1).hypot(first.2 - second.2) / 10.0;
                if widest.is_none_or(|(best, _, _)| span > best) {
                    widest = Some((span, first.0, second.0));
                }
            }
        }
        if let Some((span, a, b)) = widest.filter(|(span, _, _)| *span > max_span + 1e-9) {
            issues.push(ValidationIssue {
                code: "BOARD_PLACEMENT_GROUP_SPREAD".to_string(),
                severity: ValidationSeverity::Warning,
                message: format!(
                    "Placement group {} ({}) spans {:.2} mm between {} and {}; limit {:.2} mm",
                    group.id, group.name, span, a.refdes, b.refdes, max_span
                ),
                hint: Some("Bring the group's parts back together".to_string()),
                location: Some(IssueLocation::default().with_part(&a.id)),
                detail: Some(IssueDetail {
                    collision: Some(IssueCollision {
                        kind: "group_span".to_string(),
                        layer: None,
                        subject: part_object(&a.id),
                        other: part_object(&b.id),
                        actual_gap_mm: (span * 1000.0).round() / 1000.0,
                        required_gap_mm: Some(max_span),
                        rule: Some(format!("placement_group:{}", group.id)),
                        nearest_points: None,
                    }),
                    requirements: Vec::new(),
                }),
            });
        }
    }
    // Height limits: only a board that declares one resolves part models.
    if board
        .keepouts
        .iter()
        .any(|k| k.max_component_height_mm.is_some())
    {
        issues.extend(component_height_issues(project, library));
    }
    issues
}

/// Parts taller than a keep-out's `max_component_height_mm` on its side
/// (errors), and parts in such a zone whose height is not known (warnings).
/// Heights come from the parts' 3D models, bounded so they are never
/// understated; leads that pass through the board count on the far side.
fn component_height_issues(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
) -> Vec<ValidationIssue> {
    use crate::board::mechanical::{
        board_thickness_mm, resolve_part, shared_model_info, shared_model_library, ModelRef,
    };
    let models = shared_model_library();
    let thickness = board_thickness_mm(project);
    let mut info = |model: &ModelRef| match models {
        Some(lib) => shared_model_info(lib, model),
        None => Err("no 3D model library is configured".into()),
    };
    let mut issues = Vec::new();
    // Frame origin at canvas (0, 0): frame mm (x, y) is canvas (10x, -10y).
    let bodies: Vec<_> = project
        .board
        .parts
        .iter()
        .map(|part| {
            (
                part,
                resolve_part(part, library, models, &mut info, [0.0, 0.0], thickness),
            )
        })
        .collect();
    for keepout in &project.board.keepouts {
        let Some(limit) = keepout.max_component_height_mm else {
            continue;
        };
        let top = keepout.layers.iter().any(|l| l == "front_copper");
        let bottom = keepout.layers.iter().any(|l| l == "back_copper");
        let reason = keepout
            .reason
            .as_deref()
            .map(|r| format!(" ({r})"))
            .unwrap_or_default();
        for (part, body) in &bodies {
            let Some(body) = body else { continue };
            // The part's footprint and its model, whichever reaches further.
            let Some(mut b) = part_world_bbox(part, library) else {
                continue;
            };
            if let Some(w) = body.body_bounds {
                b = (
                    b.0.min(w[0][0] * 10.0),
                    b.1.min(-w[1][1] * 10.0),
                    b.2.max(w[1][0] * 10.0),
                    b.3.max(-w[0][1] * 10.0),
                );
            }
            let rect = [[b.0, b.1], [b.2, b.1], [b.2, b.3], [b.0, b.3]];
            if polygon_gap(&rect, &keepout.outline) > 0.0 {
                continue;
            }
            let through = body.protrusion.is_some()
                || resolve_part_geometry(&part.footprint_ref, library)
                    .is_some_and(|g| g.pads.iter().any(|pad| pad.plated && !pad.npth));
            // (side, height on that side): the body's own side, and the far
            // side for leads through the board.
            let mut checks = Vec::new();
            if (body.back && bottom) || (!body.back && top) {
                checks.push((if body.back { "bottom" } else { "top" }, body.height));
            }
            if through && ((body.back && top) || (!body.back && bottom)) {
                // Only a bounded model measures the leads; a declared body
                // height says nothing about the far side.
                let far = if (body.model.is_some() || body.parametric.is_some()) && body.body_bounds.is_some() {
                    Some(body.protrusion.unwrap_or(0.0))
                } else {
                    None
                };
                checks.push((if body.back { "top" } else { "bottom" }, far));
            }
            for (side, height) in checks {
                let location = IssueLocation::default()
                    .with_part(&part.id)
                    .with_point((b.0 + b.2) / 2.0, (b.1 + b.3) / 2.0);
                match height {
                    Some(h) if h > limit + 1e-6 => issues.push(ValidationIssue {
                        code: "BOARD_COMPONENT_HEIGHT".to_string(),
                        severity: ValidationSeverity::Error,
                        message: format!(
                            "Part {} reaches {h:.2} mm from the {side} face; keep-out {} allows {limit:.2} mm{reason}",
                            part.refdes, keepout.id
                        ),
                        hint: Some("Move the part out of the zone, choose a lower part, or change the limit deliberately".to_string()),
                        location: Some(location),
                        detail: None,
                    }),
                    Some(_) => {}
                    None => issues.push(ValidationIssue {
                        code: "BOARD_COMPONENT_HEIGHT_UNVERIFIED".to_string(),
                        severity: ValidationSeverity::Warning,
                        message: format!(
                            "Part {} is inside height limit {} ({limit:.2} mm on the {side}){reason}, but its height is unknown: {}",
                            part.refdes,
                            keepout.id,
                            if body.height.is_some() && side != (if body.back { "bottom" } else { "top" }) { "only a declared body height is known, not how far the leads reach" } else { body.model_note.as_deref().unwrap_or("no bounded 3D model") }
                        ),
                        hint: Some("Attach a 3D model or a datasheet height to the footprint (preview_footprint_model, then contribute_footprint_model)".to_string()),
                        location: Some(location),
                        detail: None,
                    }),
                }
            }
        }
    }
    issues
}

#[cfg(test)]
mod arc_tests {
    use super::*;
    #[test]
    fn copper_check_follows_the_sweep_instead_of_its_chord() {
        let mut p = Project::default();
        let arc = BoardTrace {
            id: "curve".into(),
            layer: "front_copper".into(),
            net_name: Some("A".into()),
            x1: 100.,
            y1: 100.,
            x2: 140.,
            y2: 100.,
            bulge: 1.,
            width: 1.,
        };
        let probe = BoardTrace {
            id: "probe".into(),
            net_name: Some("B".into()),
            x1: 120.,
            x2: 120.,
            y1: 98.,
            y2: 102.,
            bulge: 0.,
            ..arc.clone()
        };
        p.board.traces = vec![arc, probe];
        let lib = HashMap::new();
        assert!(board_copper_drc_uncapped(&p, &lib).is_empty());
        p.board.traces[1].y1 = 78.;
        p.board.traces[1].y2 = 82.;
        assert!(!board_copper_drc_uncapped(&p, &lib).is_empty());
    }
}
