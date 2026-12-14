//! Existing connected-trace drag planner, extracted from the native API.
//! Candidates are advisory in WASM; native preview/apply owns validation and IDs.
use crate::interactive::Point as InteractiveRoutePoint;
use crate::layers::copper_layers;
use crate::Segment as InteractiveRouteSegment;
use core_rs::{
    BoardDiffPairConstraint, BoardTrace, BoardVia, ChangeSetOperation, DesignRulesConfig,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

mod arc;
mod anchored;
mod context;
mod endpoint;
mod retrace;
mod slide;

use context::{
    board_outline_polygon, build_scene, interactive_route_segments_on, keepouts_clear_segment,
    next_board_id, outline_clear_segment, own_copper_iter, quick_interactive_leg,
    straight_leg_is_clear_with, KeepoutCache, ResolvedInteractiveRoute, TerminalCopper,
    SEARCH_LIMIT, SHORT_SEGMENT,
};
use retrace::trim_middle_retrace;
pub use context::next_copper_id;
pub use slide::{
    drag_sliding_chain, drag_sliding_neighbour, SlidingChain, SlidingNeighbor,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Zone {
    pub net_name: String,
    pub layer: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Board {
    pub traces: Vec<BoardTrace>,
    pub vias: Vec<BoardVia>,
    pub zones: Vec<Zone>,
    pub layer_count: usize,
    pub diff_pair_constraints: Vec<BoardDiffPairConstraint>,
    pub outline: Option<Vec<[f64; 2]>>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Project {
    pub board: Board,
    pub design_rules: DesignRulesConfig,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoardPad {
    pub cx: f64,
    pub cy: f64,
    pub w: f64,
    pub h: f64,
    pub net: Option<String>,
    pub side: String,
    pub plated: bool,
    pub bounds: [f64; 4],
    pub land: crate::land::Land,
}
impl BoardPad {
    pub(crate) fn bounds(&self) -> [f64; 4] {
        self.bounds
    }
    pub(crate) fn land(&self) -> crate::land::Land {
        self.land
    }
    pub(crate) fn as_pad_copper(&self) -> crate::copper::PadCopper<'_> {
        crate::copper::PadCopper {
            land: self.land,
            cx: self.cx,
            cy: self.cy,
            w: self.w,
            h: self.h,
            side: &self.side,
            plated: self.plated,
            net: self.net.as_deref(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DragRouteRequest {
    pub traces: Vec<BoardTrace>,
    pub picked_id: String,
    pub grab_x: f64,
    pub grab_y: f64,
    pub cursor_x: f64,
    pub cursor_y: f64,
    #[serde(default)]
    pub drag_endpoint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Candidate {
    pub traces: Vec<BoardTrace>,
    pub removed_trace_ids: Vec<String>,
    pub quick_legs: usize,
    #[serde(skip)]
    pub operations: Vec<ChangeSetOperation>,
    #[serde(skip)]
    pub anchored: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Preview {
    pub traces: Vec<BoardTrace>,
    pub removed_trace_ids: Vec<String>,
    pub quick_legs: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    pub engine_build: String,
    pub project: Project,
    pub pads: Vec<BoardPad>,
    pub request: DragRouteRequest,
}
impl Snapshot {
    pub fn preview(&self, x: f64, y: f64) -> Option<Preview> {
        if self.engine_build != crate::ENGINE_BUILD || !x.is_finite() || !y.is_finite() {
            return None;
        }
        let mut request = self.request.clone();
        request.cursor_x = x;
        request.cursor_y = y;
        match compute(&self.project, &self.pads, &request, Some(500_000)) {
            Ok(c) => Some(Preview {
                traces: c.traces,
                removed_trace_ids: c.removed_trace_ids,
                quick_legs: c.quick_legs,
                error: None,
            }),
            Err(e) if e == SEARCH_LIMIT => None,
            Err(e) => Some(Preview {
                traces: vec![],
                removed_trace_ids: vec![],
                quick_legs: 0,
                error: Some(e),
            }),
        }
    }
}

pub fn point_segment_distance(x: f64, y: f64, trace: &BoardTrace) -> f64 {
    let dx = trace.x2 - trace.x1;
    let dy = trace.y2 - trace.y1;
    let length_squared = dx * dx + dy * dy;
    if length_squared <= f64::EPSILON {
        return (x - trace.x1).hypot(y - trace.y1);
    }
    let t = (((x - trace.x1) * dx + (y - trace.y1) * dy) / length_squared).clamp(0.0, 1.0);
    (x - (trace.x1 + t * dx)).hypot(y - (trace.y1 + t * dy))
}

pub fn validate(project: &Project, request: &DragRouteRequest) -> Result<(), String> {
    if request.traces.is_empty()
        || request.traces.len() > 64
        || ![
            request.grab_x,
            request.grab_y,
            request.cursor_x,
            request.cursor_y,
        ]
        .iter()
        .all(|v| v.is_finite())
    {
        return Err("invalid drag route request".into());
    }
    let mut ids = BTreeSet::new();
    for input in &request.traces {
        if !ids.insert(input.id.clone()) {
            return Err("duplicate trace id".into());
        }
        let Some(saved) = project.board.traces.iter().find(|t| t.id == input.id) else {
            return Err("trace no longer exists".into());
        };
        if saved.layer != input.layer
            || saved.net_name != input.net_name
            || saved.bulge != input.bulge
            || saved.width != input.width
            || saved.x1 != input.x1
            || saved.y1 != input.y1
            || saved.x2 != input.x2
            || saved.y2 != input.y2
            || saved.net_name.is_none()
        {
            return Err("trace changed since drag started".into());
        }
    }
    let Some(picked) = request.traces.iter().find(|t| t.id == request.picked_id) else {
        return Err("picked trace is not selected".into());
    };
    let (vx, vy) = (picked.x2 - picked.x1, picked.y2 - picked.y1);
    let len2 = vx * vx + vy * vy;
    if len2 < 1e-10 || !copper_layers(project.board.layer_count).contains(&picked.layer) {
        return Err("selected trace is not routable copper".into());
    }
    Ok(())
}

pub fn compute(
    project: &Project,
    pads: &[BoardPad],
    request: &DragRouteRequest,
    max_cells: Option<usize>,
) -> Result<Candidate, String> {
    validate(project, request)?;
    let ids: BTreeSet<String> = request.traces.iter().map(|t| t.id.clone()).collect();
    let picked = request
        .traces
        .iter()
        .find(|t| t.id == request.picked_id)
        .unwrap();
    let (vx, vy) = (picked.x2 - picked.x1, picked.y2 - picked.y1);
    let len2 = vx * vx + vy * vy;
    let fraction = (((request.grab_x - picked.x1) * vx + (request.grab_y - picked.y1) * vy) / len2)
        .clamp(0.0, 1.0);
    let delta = (
        request.cursor_x - request.grab_x,
        request.cursor_y - request.grab_y,
    );
    if request.drag_endpoint.is_none() && request.traces.len() == 1 && picked.bulge == 0. {
        if let Some(result) = anchored::drag(
            project, pads, picked, (request.grab_x, request.grab_y), delta,
        ) {
            return result;
        }
    }
    if arc::touches_arc(project,request) {
        return arc::drag(project,pads,request,picked,delta);
    }
    if request.drag_endpoint.is_some() {
        return endpoint::endpoint_drag(project, request, picked, pads, max_cells);
    }
    match compute_slide_drag(
        project,
        pads,
        request,
        max_cells,
        picked,
        &ids,
        (vx, vy),
        len2,
        fraction,
        delta,
        false,
    ) {
        Ok(candidate) => Ok(candidate),
        Err(first_err) => {
            if request.traces.len() == 1 {
                if let Some(clamped_delta) =
                    find_clamped_slide_delta(project, pads, picked, &ids, fraction, delta)
                {
                    if let Ok(candidate) = compute_slide_drag(
                        project,
                        pads,
                        request,
                        max_cells,
                        picked,
                        &ids,
                        (vx, vy),
                        len2,
                        fraction,
                        clamped_delta,
                        false,
                    ) {
                        return Ok(candidate);
                    }
                }
            }
            compute_slide_drag(
                project,
                pads,
                request,
                max_cells,
                picked,
                &ids,
                (vx, vy),
                len2,
                fraction,
                delta,
                true,
            )
            .or(Err(first_err))
        }
    }
}

fn has_outside_short_segment(segs: &[BoardTrace], terminals: &TerminalCopper<'_>) -> bool {
    segs.iter().any(|s| {
        let a = (s.x1, s.y1);
        let b = (s.x2, s.y2);
        (b.0 - a.0).hypot(b.1 - a.1) < SHORT_SEGMENT - 1e-6 && !terminals.segment_inside(a, b)
    })
}

/// Compute a 45° chamfered middle segment when a fixed endpoint sits on a terminal
/// pad or via, avoiding a 90° sideways stub across the pad.
#[allow(clippy::too_many_arguments)]
fn terminal_chamfered_full(
    trace: &BoardTrace,
    terminals: &TerminalCopper<'_>,
    left_is_none: bool,
    right_is_none: bool,
    translated: ((f64, f64), (f64, f64)),
    full: ((f64, f64), (f64, f64)),
    perp_delta: (f64, f64),
) -> Option<((f64, f64), (f64, f64))> {
    let (tx, ty) = (trace.x2 - trace.x1, trace.y2 - trace.y1);
    let norm = tx.hypot(ty);
    let perp_norm = perp_delta.0.hypot(perp_delta.1);
    if norm < 1e-5 || perp_norm <= 1e-6 {
        return None;
    }
    let (ux, uy) = (tx / norm, ty / norm);
    let left_fixed = left_is_none && terminals.point_touches((trace.x1, trace.y1), trace.width);
    let right_fixed = right_is_none && terminals.point_touches((trace.x2, trace.y2), trace.width);
    if !left_fixed && !right_fixed {
        return None;
    }
    let diag_len = perp_norm * std::f64::consts::SQRT_2;
    let left_pt = if left_fixed {
        let pt = (
            translated.0 .0 + perp_norm * ux,
            translated.0 .1 + perp_norm * uy,
        );
        if diag_len >= SHORT_SEGMENT - 1e-6 || terminals.segment_inside((trace.x1, trace.y1), pt) {
            pt
        } else {
            full.0
        }
    } else {
        full.0
    };
    let right_pt = if right_fixed {
        let pt = (
            translated.1 .0 - perp_norm * ux,
            translated.1 .1 - perp_norm * uy,
        );
        if diag_len >= SHORT_SEGMENT - 1e-6 || terminals.segment_inside((trace.x2, trace.y2), pt) {
            pt
        } else {
            full.1
        }
    } else {
        full.1
    };
    if (left_pt.0 - full.0 .0).hypot(left_pt.1 - full.0 .1) < 1e-6
        && (right_pt.0 - full.1 .0).hypot(right_pt.1 - full.1 .1) < 1e-6
    {
        return None;
    }
    let signed_len = (right_pt.0 - left_pt.0) * ux + (right_pt.1 - left_pt.1) * uy;
    (signed_len >= SHORT_SEGMENT - 1e-6).then_some((left_pt, right_pt))
}

/// Merge collinear adjacent output segments created during a drag when their
/// shared vertex has no terminal pad/via or branching trace.
fn merge_collinear_traces(
    segs: &mut Vec<BoardTrace>,
    working_traces: &[BoardTrace],
    terminals: &TerminalCopper<'_>,
) {
    loop {
        let mut merged = false;
        'outer: for i in 0..segs.len() {
            for j in (i + 1)..segs.len() {
                let a = &segs[i];
                let b = &segs[j];
                if a.layer != b.layer
                    || a.net_name != b.net_name
                    || (a.width - b.width).abs() >= 1e-9
                {
                    continue;
                }
                let a_pts = [(a.x1, a.y1), (a.x2, a.y2)];
                let b_pts = [(b.x1, b.y1), (b.x2, b.y2)];
                for (ai, &ap) in a_pts.iter().enumerate() {
                    for (bi, &bp) in b_pts.iter().enumerate() {
                        if (ap.0 - bp.0).hypot(ap.1 - bp.1) >= 1e-6 {
                            continue;
                        }
                        let other_a = a_pts[1 - ai];
                        let other_b = b_pts[1 - bi];
                        let Some(ua) = context::unit_vec(other_a.0 - ap.0, other_a.1 - ap.1) else {
                            continue;
                        };
                        let Some(ub) = context::unit_vec(other_b.0 - bp.0, other_b.1 - bp.1) else {
                            continue;
                        };
                        if ua.0 * ub.0 + ua.1 * ub.1 > -1.0 + 1e-6 {
                            continue;
                        }
                        if terminals.point_touches(ap, a.width) {
                            continue;
                        }
                        let other_local_touches = segs.iter().enumerate().any(|(k, seg)| {
                            k != i
                                && k != j
                                && seg.layer == a.layer
                                && seg.net_name == a.net_name
                                && point_segment_distance(ap.0, ap.1, seg)
                                    <= (a.width + seg.width) / 2.0 + 1e-6
                        });
                        if other_local_touches {
                            continue;
                        }
                        let external_touches = working_traces.iter().any(|t| {
                            t.layer == a.layer
                                && t.net_name == a.net_name
                                && point_segment_distance(ap.0, ap.1, t)
                                    <= (a.width + t.width) / 2.0 + 1e-6
                        });
                        if external_touches {
                            continue;
                        }
                        segs[i].x1 = other_a.0;
                        segs[i].y1 = other_a.1;
                        segs[i].x2 = other_b.0;
                        segs[i].y2 = other_b.1;
                        segs.remove(j);
                        merged = true;
                        break 'outer;
                    }
                }
            }
        }
        if !merged {
            break;
        }
    }
}

/// Merge collinear output segments among themselves and absorb collinear
/// untouched board neighbors when the shared vertex has no terminal or branch.
fn merge_collinear_with_board(
    segs: &mut Vec<BoardTrace>,
    working_traces: &mut Vec<BoardTrace>,
    operations: &mut Vec<ChangeSetOperation>,
    terminals: &TerminalCopper<'_>,
) {
    loop {
        merge_collinear_traces(segs, working_traces, terminals);
        let mut merged_board = false;
        'outer: for i in 0..segs.len() {
            for j in 0..working_traces.len() {
                let seg = &segs[i];
                let ext = &working_traces[j];
                if seg.layer != ext.layer
                    || seg.net_name != ext.net_name
                    || (seg.width - ext.width).abs() >= 1e-9
                {
                    continue;
                }
                let s_pts = [(seg.x1, seg.y1), (seg.x2, seg.y2)];
                let e_pts = [(ext.x1, ext.y1), (ext.x2, ext.y2)];
                for (si, &sp) in s_pts.iter().enumerate() {
                    for (ei, &ep) in e_pts.iter().enumerate() {
                        if (sp.0 - ep.0).hypot(sp.1 - ep.1) >= 1e-6 {
                            continue;
                        }
                        let other_s = s_pts[1 - si];
                        let other_e = e_pts[1 - ei];
                        let Some(us) = context::unit_vec(other_s.0 - sp.0, other_s.1 - sp.1)
                        else {
                            continue;
                        };
                        let Some(ue) = context::unit_vec(other_e.0 - ep.0, other_e.1 - ep.1)
                        else {
                            continue;
                        };
                        if us.0 * ue.0 + us.1 * ue.1 > -1.0 + 1e-6 {
                            continue;
                        }
                        if terminals.point_touches(sp, seg.width) {
                            continue;
                        }
                        let other_local_touches = segs.iter().enumerate().any(|(k, other)| {
                            k != i
                                && other.layer == seg.layer
                                && other.net_name == seg.net_name
                                && point_segment_distance(sp.0, sp.1, other)
                                    <= (seg.width + other.width) / 2.0 + 1e-6
                        });
                        if other_local_touches {
                            continue;
                        }
                        let other_board_touches =
                            working_traces.iter().enumerate().any(|(m, other)| {
                                m != j
                                    && other.layer == seg.layer
                                    && other.net_name == seg.net_name
                                    && point_segment_distance(sp.0, sp.1, other)
                                        <= (seg.width + other.width) / 2.0 + 1e-6
                            });
                        if other_board_touches {
                            continue;
                        }
                        segs[i].x1 = other_s.0;
                        segs[i].y1 = other_s.1;
                        segs[i].x2 = other_e.0;
                        segs[i].y2 = other_e.1;
                        let removed = working_traces.remove(j);
                        operations.push(ChangeSetOperation::RemoveTrace {
                            trace_id: removed.id,
                        });
                        merged_board = true;
                        break 'outer;
                    }
                }
            }
        }
        if !merged_board {
            break;
        }
    }
}

/// Find the furthest perpendicular slide fraction in `(0, 1)` that stays clear
/// of foreign obstacles, board outline, and own copper while maintaining a
/// connected non-short segment (hugging obstacle clearance instead of failing).
fn find_clamped_slide_delta(
    project: &Project,
    pads: &[BoardPad],
    picked: &BoardTrace,
    ids: &BTreeSet<String>,
    fraction: f64,
    delta: (f64, f64),
) -> Option<(f64, f64)> {
    let net = picked.net_name.as_deref()?;
    let (tx, ty) = (picked.x2 - picked.x1, picked.y2 - picked.y1);
    let norm = tx.hypot(ty);
    if norm < 1e-5 {
        return None;
    }
    let (ux, uy) = (tx / norm, ty / norm);
    let along = (delta.0 * tx + delta.1 * ty) / (norm * norm);
    let perp = (delta.0 - along * tx, delta.1 - along * ty);
    let perp_norm = perp.0.hypot(perp.1);
    if perp_norm <= 1e-4 {
        return None;
    }

    let terminals = TerminalCopper::new(project, pads, net, &picked.layer);
    let mut keepouts = KeepoutCache::default();
    let outline = board_outline_polygon(&project.board);
    let edge = picked.width / 2.0 + project.design_rules.min_edge_clearance;

    let mut probe_clear = |alpha: f64| -> bool {
        let trial_delta = (perp.0 * alpha, perp.1 * alpha);
        let left = slide::drag_sliding_chain_cached(
            project,
            pads,
            &terminals,
            &mut keepouts,
            ids,
            picked,
            (picked.x1, picked.y1),
            trial_delta,
        );
        let right = slide::drag_sliding_chain_cached(
            project,
            pads,
            &terminals,
            &mut keepouts,
            ids,
            picked,
            (picked.x2, picked.y2),
            trial_delta,
        );
        if left.is_none() && right.is_none() {
            return false;
        }
        if left
            .as_ref()
            .zip(right.as_ref())
            .is_some_and(|(a, b)| a.0.iter().any(|t| b.0.iter().any(|u| u.id == t.id)))
        {
            return false;
        }
        let translated = (
            (picked.x1 + trial_delta.0, picked.y1 + trial_delta.1),
            (picked.x2 + trial_delta.0, picked.y2 + trial_delta.1),
        );
        let full = (
            left.as_ref().map_or(translated.0, |p| p.2),
            right.as_ref().map_or(translated.1, |p| p.2),
        );
        let signed_len = ((full.1 .0 - full.0 .0) * tx + (full.1 .1 - full.0 .1) * ty) / norm;
        if signed_len < SHORT_SEGMENT - 1e-6 {
            return false;
        }
        let chamfered_full = terminal_chamfered_full(
            picked,
            &terminals,
            left.is_none(),
            right.is_none(),
            translated,
            full,
            trial_delta,
        );

        let is_removed = |id: &str| {
            ids.contains(id)
                || left.as_ref().is_some_and(|l| l.0.iter().any(|o| o.id == id))
                || right
                    .as_ref()
                    .is_some_and(|r| r.0.iter().any(|o| o.id == id))
        };

        let remaining_own = |extra_width: Option<f64>| {
            project
                .board
                .traces
                .iter()
                .filter(|t| {
                    !is_removed(&t.id)
                        && t.layer == picked.layer
                        && t.net_name.as_deref() == Some(net)
                })
                .map(|t| crate::OwnCopper {
                    a: (t.x1, t.y1),
                    b: (t.x2, t.y2),
                    radius: (t.width + extra_width.unwrap_or(picked.width)) / 2.0,
                })
                .collect::<Vec<_>>()
        };
        let middle_segment_ok =
            |mk: &[(crate::CopperShape, f64)], a: (f64, f64), b: (f64, f64)| -> bool {
                let own = remaining_own(None);
                keepouts_clear_segment(mk, a, b)
                    && outline_clear_segment(outline.as_ref(), edge, a, b)
                    && crate::segment_clears_own_copper(own, a, b, |da, db, radius| {
                        (da <= radius + 1e-6, db <= radius + 1e-6)
                    })
            };

        let candidate_full = chamfered_full.unwrap_or(full);
        let full_middle_ok = {
            let mk = keepouts.get_or_collect(project, pads, net, &picked.layer, picked.width);
            middle_segment_ok(mk, candidate_full.0, candidate_full.1)
        };
        if full_middle_ok {
            let mut full_legs_ok = true;
            for (chain, orig_end, end) in [
                (left.as_ref(), (picked.x1, picked.y1), candidate_full.0),
                (right.as_ref(), (picked.x2, picked.y2), candidate_full.1),
            ] {
                match chain {
                    Some(c) => {
                        if !c.4 && (c.1 .0 - end.0).hypot(c.1 .1 - end.1) >= 1e-6 {
                            let leg_width = c.3;
                            let leg_edge = leg_width / 2.0 + project.design_rules.min_edge_clearance;
                            let leg_keepouts = keepouts.get_or_collect(
                                project,
                                pads,
                                net,
                                &picked.layer,
                                leg_width,
                            );
                            let mut own = remaining_own(Some(leg_width));
                            own.push(crate::OwnCopper {
                                a: candidate_full.0,
                                b: candidate_full.1,
                                radius: (picked.width + leg_width) / 2.0,
                            });
                            if !straight_leg_is_clear_with(
                                leg_keepouts,
                                outline.as_ref(),
                                leg_edge,
                                own,
                                c.1,
                                end,
                            ) {
                                full_legs_ok = false;
                                break;
                            }
                        }
                    }
                    None => {
                        if (orig_end.0 - end.0).hypot(orig_end.1 - end.1) >= 1e-6 {
                            let leg_keepouts = keepouts.get_or_collect(
                                project,
                                pads,
                                net,
                                &picked.layer,
                                picked.width,
                            );
                            let mut leg_scene =
                                build_scene(leg_keepouts, project, net, &picked.layer, picked.width);
                            let mut own = remaining_own(None);
                            own.push(crate::OwnCopper {
                                a: candidate_full.0,
                                b: candidate_full.1,
                                radius: picked.width,
                            });
                            leg_scene.own_copper = own;
                            if quick_interactive_leg(&leg_scene, &terminals, orig_end, end).is_none()
                            {
                                full_legs_ok = false;
                                break;
                            }
                        }
                    }
                }
            }
            if full_legs_ok {
                return true;
            }
        }

        // Candidate 2: local anchor window so a segment can jog around a partial
        // obstacle (such as a via near one end) while hugging along its clear span.
        let waypoint = (
            picked.x1 + fraction * tx + trial_delta.0,
            picked.y1 + fraction * ty + trial_delta.1,
        );
        let full_vec = (full.1 .0 - full.0 .0, full.1 .1 - full.0 .1);
        let full_len2 = full_vec.0 * full_vec.0 + full_vec.1 * full_vec.1;
        let anchor = if full_len2 > 1e-10 {
            let s = (((waypoint.0 - full.0 .0) * full_vec.0
                + (waypoint.1 - full.0 .1) * full_vec.1)
                / full_len2)
                .clamp(0.0, 1.0);
            (full.0 .0 + s * full_vec.0, full.0 .1 + s * full_vec.1)
        } else {
            waypoint
        };
        let full_len = (full.1 .0 - full.0 .0) * ux + (full.1 .1 - full.0 .1) * uy;
        let anchor_s = (anchor.0 - full.0 .0) * ux + (anchor.1 - full.0 .1) * uy;
        let local_window = |center_s: f64| -> Option<((f64, f64), (f64, f64))> {
            let half = (SHORT_SEGMENT / 2.0).max(1.5);
            let s0 = (center_s - half).max(0.0);
            let s1 = (center_s + half).min(full_len);
            (s1 - s0 >= SHORT_SEGMENT - 1e-6).then_some((
                (full.0 .0 + s0 * ux, full.0 .1 + s0 * uy),
                (full.0 .0 + s1 * ux, full.0 .1 + s1 * uy),
            ))
        };
        let mut window_clear = |win_start: (f64, f64), win_end: (f64, f64)| -> bool {
            let win_middle_ok = {
                let mk = keepouts.get_or_collect(project, pads, net, &picked.layer, picked.width);
                middle_segment_ok(mk, win_start, win_end)
            };
            if !win_middle_ok {
                return false;
            }
            for (start, target, leg_width) in [
                (
                    left.as_ref().map_or((picked.x1, picked.y1), |p| p.1),
                    win_start,
                    left.as_ref().map_or(picked.width, |p| p.3),
                ),
                (
                    right.as_ref().map_or((picked.x2, picked.y2), |p| p.1),
                    win_end,
                    right.as_ref().map_or(picked.width, |p| p.3),
                ),
            ] {
                if (start.0 - target.0).hypot(start.1 - target.1) < 1e-6 {
                    continue;
                }
                let leg_keepouts =
                    keepouts.get_or_collect(project, pads, net, &picked.layer, leg_width);
                let mut leg_scene =
                    build_scene(leg_keepouts, project, net, &picked.layer, leg_width);
                let mut own = remaining_own(Some(leg_width));
                own.push(crate::OwnCopper {
                    a: win_start,
                    b: win_end,
                    radius: (picked.width + leg_width) / 2.0,
                });
                leg_scene.own_copper = own;
                if quick_interactive_leg(&leg_scene, &terminals, start, target).is_none() {
                    return false;
                }
            }
            true
        };
        if let Some((win_start, win_end)) = local_window(anchor_s) {
            if window_clear(win_start, win_end) {
                return true;
            }
        }
        let mid_s = 0.5 * full_len;
        if (mid_s - anchor_s).abs() > 1e-3 {
            if let Some((win_start, win_end)) = local_window(mid_s) {
                if window_clear(win_start, win_end) {
                    return true;
                }
            }
        }
        false
    };

    let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
    for _ in 0..14 {
        let mid = 0.5 * (lo + hi);
        if probe_clear(mid) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    if lo <= 1e-4 {
        return None;
    }
    let backoff = (0.02 / perp_norm).min(lo * 0.25);
    let safe_alpha = lo - backoff;
    if safe_alpha <= 1e-4 {
        return None;
    }
    Some((perp.0 * safe_alpha, perp.1 * safe_alpha))
}

#[allow(clippy::too_many_arguments)]
fn compute_slide_drag(
    project: &Project,
    pads: &[BoardPad],
    request: &DragRouteRequest,
    max_cells: Option<usize>,
    picked: &BoardTrace,
    ids: &BTreeSet<String>,
    (vx, vy): (f64, f64),
    len2: f64,
    fraction: f64,
    delta: (f64, f64),
    allow_astar: bool,
) -> Result<Candidate, String> {
    let mut operations: Vec<ChangeSetOperation> = request
        .traces
        .iter()
        .map(|trace| ChangeSetOperation::RemoveTrace {
            trace_id: trace.id.clone(),
        })
        .collect();
    let mut working = project.clone();
    working.board.traces.retain(|t| !ids.contains(&t.id));
    let mut keepouts = KeepoutCache::default();
    let outline = board_outline_polygon(&working.board);
    let mut output = Vec::new();
    let mut quick_legs = 0usize;
    for trace in &request.traces {
        let (tx, ty) = (trace.x2 - trace.x1, trace.y2 - trace.y1);
        let norm = tx.hypot(ty);
        if trace.layer != picked.layer
            || norm < 1e-5
            || (vx * ty - vy * tx).abs() > 1e-5 * len2.sqrt() * norm
        {
            return Err("select parallel traces on the same layer".into());
        }
        let t = if vx * tx + vy * ty >= 0.0 {
            fraction
        } else {
            1.0 - fraction
        };
        let along_delta = (delta.0 * tx + delta.1 * ty) / (norm * norm);
        let perp_delta = (delta.0 - along_delta * tx, delta.1 - along_delta * ty);
        let waypoint = (
            trace.x1 + t * tx + perp_delta.0,
            trace.y1 + t * ty + perp_delta.1,
        );
        let net = trace.net_name.as_ref().unwrap();
        let terminals = TerminalCopper::new(project, pads, net, &trace.layer);
        let mut left = slide::drag_sliding_chain_cached(
            project,
            pads,
            &terminals,
            &mut keepouts,
            &ids,
            trace,
            (trace.x1, trace.y1),
            delta,
        );
        let mut right = slide::drag_sliding_chain_cached(
            project,
            pads,
            &terminals,
            &mut keepouts,
            &ids,
            trace,
            (trace.x2, trace.y2),
            delta,
        );
        if left
            .as_ref()
            .zip(right.as_ref())
            .is_some_and(|(a, b)| a.0.iter().any(|t| b.0.iter().any(|u| u.id == t.id)))
        {
            left = None;
            right = None;
        }
        let translated = (
            (trace.x1 + perp_delta.0, trace.y1 + perp_delta.1),
            (trace.x2 + perp_delta.0, trace.y2 + perp_delta.1),
        );
        let moved = (
            left.as_ref().map_or(translated.0, |p| p.2),
            right.as_ref().map_or(translated.1, |p| p.2),
        );
        let signed_len = ((moved.1 .0 - moved.0 .0) * tx + (moved.1 .1 - moved.0 .1) * ty) / norm;
        if request.traces.len() == 1 && signed_len < SHORT_SEGMENT - 1e-6 {
            if let (Some(l), Some(r)) = (left.as_ref(), right.as_ref()) {
                if slide::try_collapse_short_middle(
                    &mut working,
                    pads,
                    &terminals,
                    &mut keepouts,
                    &mut operations,
                    &mut output,
                    trace,
                    l,
                    r,
                ) {
                    continue;
                }
            }
        }
        // Keep the moved segment only when it preserves the original direction.
        if signed_len <= 1e-6 {
            left = None;
            right = None;
        }
        for neighbour in [left.as_ref(), right.as_ref()].into_iter().flatten() {
            for old in &neighbour.0 {
                if !working.board.traces.iter().any(|t| t.id == old.id) {
                    return Err("adjacent track is shared by dragged members".into());
                }
                working.board.traces.retain(|t| t.id != old.id);
                operations.push(ChangeSetOperation::RemoveTrace {
                    trace_id: old.id.clone(),
                });
            }
        }
        let edge = trace.width / 2.0 + working.design_rules.min_edge_clearance;
        let full = (
            left.as_ref().map_or(translated.0, |p| p.2),
            right.as_ref().map_or(translated.1, |p| p.2),
        );
        let full_vec = (full.1 .0 - full.0 .0, full.1 .1 - full.0 .1);
        let full_len2 = full_vec.0 * full_vec.0 + full_vec.1 * full_vec.1;
        let anchor = if full_len2 > 1e-10 {
            let s = (((waypoint.0 - full.0 .0) * full_vec.0
                + (waypoint.1 - full.0 .1) * full_vec.1)
                / full_len2)
                .clamp(0.0, 1.0);
            (full.0 .0 + s * full_vec.0, full.0 .1 + s * full_vec.1)
        } else {
            waypoint
        };
        let mut fallback_halves = Vec::with_capacity(4);
        if norm >= SHORT_SEGMENT {
            fallback_halves.push((SHORT_SEGMENT / 2.0) / norm);
        }
        fallback_halves.extend([0.375, 0.2, 0.05]);
        let fallbacks = fallback_halves
            .into_iter()
            .filter(|half| {
                half * 2.0 * norm >= SHORT_SEGMENT - 1e-6 || norm < SHORT_SEGMENT - 1e-6
            })
            .map(|half| {
                (
                    (anchor.0 - half * tx, anchor.1 - half * ty),
                    (anchor.0 + half * tx, anchor.1 + half * ty),
                )
            });
        let mid_fallback = (norm >= SHORT_SEGMENT).then(|| {
            let (ux, uy) = (tx / norm, ty / norm);
            let full_len = full_vec.0 * ux + full_vec.1 * uy;
            let mid_s = 0.5 * full_len;
            let half = (SHORT_SEGMENT / 2.0).max(1.5);
            let s0 = (mid_s - half).max(0.0);
            let s1 = (mid_s + half).min(full_len);
            (
                (full.0 .0 + s0 * ux, full.0 .1 + s0 * uy),
                (full.0 .0 + s1 * ux, full.0 .1 + s1 * uy),
            )
        }).filter(|(a, b)| (b.0 - a.0).hypot(b.1 - a.1) >= SHORT_SEGMENT - 1e-6);
        let chamfered_full = terminal_chamfered_full(
            trace,
            &terminals,
            left.is_none(),
            right.is_none(),
            translated,
            full,
            perp_delta,
        );
        let first_candidate = chamfered_full.into_iter().chain(
            chamfered_full
                .is_none()
                .then_some(full),
        );
        let saved_traces_len = working.board.traces.len();
        let mut chosen_segs: Option<Vec<BoardTrace>> = None;
        for (middle_start, middle_end) in first_candidate.chain(fallbacks).chain(mid_fallback) {
            working.board.traces.truncate(saved_traces_len);
            let is_middle_clear = {
                let cached_middle_keepouts =
                    keepouts.get_or_collect(&working, pads, net, &trace.layer, trace.width);
                keepouts_clear_segment(cached_middle_keepouts, middle_start, middle_end)
                    && outline_clear_segment(outline.as_ref(), edge, middle_start, middle_end)
                    && crate::segment_clears_own_copper(
                        own_copper_iter(&working.board.traces, net, &trace.layer, trace.width),
                        middle_start,
                        middle_end,
                        |da, db, radius| (da <= radius + 1e-6, db <= radius + 1e-6),
                    )
            };
            if !is_middle_clear {
                continue;
            }
            let middle = BoardTrace {
                bulge: 0.0,
                id: next_board_id(&working.board, "drag-trace"),
                layer: trace.layer.clone(),
                width: trace.width,
                net_name: trace.net_name.clone(),
                x1: middle_start.0,
                y1: middle_start.1,
                x2: middle_end.0,
                y2: middle_end.1,
            };
            let temp_middle_id = middle.id.clone();
            working.board.traces.push(middle.clone());
            let mut trace_segs = vec![middle];
            let mut candidate_ok = true;
            let mut candidate_quick_legs = 0usize;
            for (start, target, leg_width, reuse, slid_collinear) in [
                (
                    left.as_ref().map_or((trace.x1, trace.y1), |p| p.1),
                    middle_start,
                    left.as_ref().map_or(trace.width, |p| p.3),
                    left.as_ref().is_some_and(|p| {
                        p.4 && (p.2 .0 - middle_start.0).hypot(p.2 .1 - middle_start.1) < 1e-6
                    }),
                    left.as_ref()
                        .is_some_and(|p| (p.2 .0 - middle_start.0).hypot(p.2 .1 - middle_start.1) < 1e-6),
                ),
                (
                    right.as_ref().map_or((trace.x2, trace.y2), |p| p.1),
                    middle_end,
                    right.as_ref().map_or(trace.width, |p| p.3),
                    right.as_ref().is_some_and(|p| {
                        p.4 && (p.2 .0 - middle_end.0).hypot(p.2 .1 - middle_end.1) < 1e-6
                    }),
                    right
                        .as_ref()
                        .is_some_and(|p| (p.2 .0 - middle_end.0).hypot(p.2 .1 - middle_end.1) < 1e-6),
                ),
            ] {
                if (start.0 - target.0).hypot(start.1 - target.1) < 1e-6 {
                    continue;
                }
                let leg_keepouts =
                    keepouts.get_or_collect(&working, pads, net, &trace.layer, leg_width);
                let leg_scene = build_scene(leg_keepouts, &working, net, &trace.layer, leg_width);
                let mut resolved = ResolvedInteractiveRoute {
                    start: InteractiveRoutePoint {
                        x: start.0,
                        y: start.1,
                    },
                    end: InteractiveRoutePoint {
                        x: target.0,
                        y: target.1,
                    },
                    endpoint_pad_centres: terminals.pads_touching(start, leg_width),
                };
                // This is a strict subsegment of already-valid copper, so keep its
                // exact shape instead of introducing grid-snap elbows and stubs.
                let mut segments = if reuse {
                    vec![InteractiveRouteSegment {
                        bulge: 0.0,
                        x1: start.0,
                        y1: start.1,
                        x2: target.0,
                        y2: target.1,
                    }]
                } else if let Some(direct) = slid_collinear
                    .then(|| {
                        crate::leg_through_candidates_with_exempt(
                            &leg_scene,
                            start,
                            target,
                            vec![vec![start, target]],
                            |a, b| terminals.segment_inside(a, b),
                        )
                        .into_iter()
                        .next()
                    })
                    .flatten()
                {
                    candidate_quick_legs += 1;
                    direct
                } else if let Some(fast) =
                    quick_interactive_leg(&leg_scene, &terminals, start, target)
                {
                    candidate_quick_legs += 1;
                    fast
                } else if allow_astar {
                    match interactive_route_segments_on(
                        &leg_scene,
                        pads,
                        &mut resolved,
                        true,
                        true,
                        max_cells,
                    )? {
                        Some((searched, true)) => searched,
                        _ => {
                            candidate_ok = false;
                            break;
                        }
                    }
                } else {
                    candidate_ok = false;
                    break;
                };
                if segments.is_empty()
                    || (resolved.end.x - target.0).hypot(resolved.end.y - target.1) > 1e-6
                {
                    candidate_ok = false;
                    break;
                }
                // A grid connector can land just inside the dragged middle, then
                // retrace to its off-grid endpoint. Trim both to the shared vertex
                // before assigning IDs, so native DRC never sees contained copper.
                if (leg_width - trace.width).abs() < 1e-9
                    && trim_middle_retrace(&mut trace_segs[0], &mut segments)
                {
                    let revised = &trace_segs[0];
                    if let Some(saved) = working
                        .board
                        .traces
                        .iter_mut()
                        .find(|t| t.id == temp_middle_id)
                    {
                        *saved = revised.clone();
                    }
                }
                for segment in segments {
                    let replacement = BoardTrace {
                        bulge: 0.0,
                        id: next_board_id(&working.board, "drag-trace"),
                        layer: trace.layer.clone(),
                        width: leg_width,
                        net_name: trace.net_name.clone(),
                        x1: segment.x1,
                        y1: segment.y1,
                        x2: segment.x2,
                        y2: segment.y2,
                    };
                    working.board.traces.push(replacement.clone());
                    trace_segs.push(replacement);
                }
            }
            if !candidate_ok {
                continue;
            }
            working.board.traces.truncate(saved_traces_len);
            merge_collinear_traces(&mut trace_segs, &working.board.traces, &terminals);
            if !allow_astar && has_outside_short_segment(&trace_segs, &terminals) {
                continue;
            }
            quick_legs += candidate_quick_legs;
            chosen_segs = Some(trace_segs);
            break;
        }
        working.board.traces.truncate(saved_traces_len);
        let Some(mut trace_segs) = chosen_segs else {
            return Err(format!("no clear dragged segment for {net}"));
        };
        merge_collinear_with_board(
            &mut trace_segs,
            &mut working.board.traces,
            &mut operations,
            &terminals,
        );
        for mut final_seg in trace_segs {
            final_seg.id = next_board_id(&working.board, "drag-trace");
            working.board.traces.push(final_seg.clone());
            operations.push(ChangeSetOperation::AddTrace {
                trace: final_seg.clone(),
            });
            output.push(final_seg);
        }
    }
    let removed_trace_ids = operations
        .iter()
        .filter_map(|op| match op {
            ChangeSetOperation::RemoveTrace { trace_id } => Some(trace_id.clone()),
            _ => None,
        })
        .collect();
    Ok(Candidate {
            anchored: false,
        traces: output,
        removed_trace_ids,
        operations,
        quick_legs,
    })
}
