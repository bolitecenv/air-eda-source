use super::context::{
    build_scene, internal_90_bends, interactive_route_segments_on, next_board_id,
    outside_short_segments, quick_interactive_leg, quick_interactive_leg_candidates,
    segments_collinear_overlap, touches_segment_interior, unit_vec, KeepoutCache,
    ResolvedInteractiveRoute, TerminalCopper, SEARCH_LIMIT, SHORT_SEGMENT,
};
use super::{point_segment_distance, BoardPad, Candidate, DragRouteRequest, Project};
use crate::geometry::{segment_rect_distance, segment_segment_distance};
use crate::interactive::Point as InteractiveRoutePoint;
use crate::Segment as InteractiveRouteSegment;
use core_rs::{BoardTrace, ChangeSetOperation};

type DualLegKey = (usize, usize, usize, usize, i64);

/// Follow and retract chained same-net terminal-interior stubs (wholly inside
/// pad/via copper) starting at `cur`, returning the retracted anchor point.
fn retract_terminal_stubs(
    project: &Project,
    terminals: &TerminalCopper<'_>,
    net: &str,
    layer: &str,
    removed: &mut Vec<String>,
    mut cur: (f64, f64),
    width: f64,
) -> (f64, f64) {
    for _ in 0..4 {
        if !terminals.point_inside(cur) {
            break;
        }
        let touching_cur: Vec<&BoardTrace> = project
            .board
            .traces
            .iter()
            .filter(|t| {
                !removed.contains(&t.id)
                    && t.layer == layer
                    && t.net_name.as_deref() == Some(net)
                    && point_segment_distance(cur.0, cur.1, t) <= (t.width + width) / 2.0 + 1e-6
            })
            .collect();
        if touching_cur.len() != 1 {
            break;
        }
        let stub = touching_cur[0];
        if (stub.width - width).abs() > 1e-6
            || !terminals.segment_inside((stub.x1, stub.y1), (stub.x2, stub.y2))
        {
            break;
        }
        let d1 = (stub.x1 - cur.0).hypot(stub.y1 - cur.1);
        let d2 = (stub.x2 - cur.0).hypot(stub.y2 - cur.1);
        let tol = (stub.width + width) / 2.0 + 1e-6;
        let (near, far) = if d1 <= tol && d1 <= d2 {
            ((stub.x1, stub.y1), (stub.x2, stub.y2))
        } else if d2 <= tol {
            ((stub.x2, stub.y2), (stub.x1, stub.y1))
        } else {
            break;
        };
        let length = (far.0 - near.0).hypot(far.1 - near.1);
        if length < 1e-6 {
            break;
        }
        let trim = (2.0 * stub.width + 1.0).min(length / 3.0);
        let inner_a = (
            near.0 + (far.0 - near.0) * trim / length,
            near.1 + (far.1 - near.1) * trim / length,
        );
        let inner_b = (
            far.0 - (far.0 - near.0) * trim / length,
            far.1 - (far.1 - near.1) * trim / length,
        );
        let interior_touched = project
            .board
            .traces
            .iter()
            .filter(|t| {
                !removed.contains(&t.id)
                    && t.id != stub.id
                    && t.layer == layer
                    && t.net_name.as_deref() == Some(net)
            })
            .any(|t| touches_segment_interior(near, far, inner_a, inner_b, stub.width, t));
        if interior_touched {
            break;
        }
        removed.push(stub.id.clone());
        cur = far;
    }
    cur
}

/// Find the furthest strictly-interior same-net contact point along `fixed -> join`
/// so endpoint dragging preserves existing connections to intermediate pads, vias,
/// or branches on `trace`.
fn find_interior_split_point(
    project: &Project,
    terminals: &TerminalCopper<'_>,
    trace: &BoardTrace,
    net: &str,
    fixed: (f64, f64),
    join: (f64, f64),
    neighbour_id: Option<&str>,
) -> Option<(f64, f64)> {
    let (dx, dy) = (join.0 - fixed.0, join.1 - fixed.1);
    let len2 = dx * dx + dy * dy;
    let len = len2.sqrt();
    if len <= 1e-5 {
        return None;
    }
    let half_w = trace.width / 2.0;
    let mut best_t: Option<f64> = None;
    let mut offer = |t: f64| {
        if t * len > 1e-5 && (1.0 - t) * len > 1e-5 && best_t.is_none_or(|b| t > b) {
            best_t = Some(t);
        }
    };
    let project_t = |pt: (f64, f64)| {
        (((pt.0 - fixed.0) * dx + (pt.1 - fixed.1) * dy) / len2).clamp(0.0, 1.0)
    };

    for &p in &terminals.pads {
        if p.land().point_sdf(fixed.0, fixed.1) <= half_w + 1e-6
            || p.land().point_sdf(join.0, join.1) <= half_w + 1e-6
        {
            continue;
        }
        let b = p.bounds();
        if segment_rect_distance(
            fixed,
            join,
            p.cx,
            p.cy,
            (b[2] - b[0]) / 2.0,
            (b[3] - b[1]) / 2.0,
        ) > half_w + 1e-6
        {
            continue;
        }
        let tc = project_t((p.cx, p.cy));
        let pc = (fixed.0 + tc * dx, fixed.1 + tc * dy);
        if p.land().point_sdf(pc.0, pc.1) <= half_w + 1e-6 {
            offer(tc);
        } else {
            for k in (1..=16).rev() {
                let tk = k as f64 / 17.0;
                let pk = (fixed.0 + tk * dx, fixed.1 + tk * dy);
                if p.land().point_sdf(pk.0, pk.1) <= half_w + 1e-6 {
                    offer(tk);
                    break;
                }
            }
        }
    }

    for &v in &terminals.vias {
        let r = v.diameter / 2.0 + half_w;
        if (v.x - fixed.0).hypot(v.y - fixed.1) <= r + 1e-6
            || (v.x - join.0).hypot(v.y - join.1) <= r + 1e-6
        {
            continue;
        }
        if crate::geometry::point_segment_distance(v.x, v.y, fixed.0, fixed.1, join.0, join.1)
            <= r + 1e-6
        {
            offer(project_t((v.x, v.y)));
        }
    }

    for other in &project.board.traces {
        if other.id == trace.id
            || neighbour_id == Some(other.id.as_str())
            || other.layer != trace.layer
            || other.net_name.as_deref() != Some(net)
        {
            continue;
        }
        let r = (other.width + trace.width) / 2.0;
        for ep in [(other.x1, other.y1), (other.x2, other.y2)] {
            if (ep.0 - fixed.0).hypot(ep.1 - fixed.1) <= r + 1e-6
                || (ep.0 - join.0).hypot(ep.1 - join.1) <= r + 1e-6
            {
                continue;
            }
            if crate::geometry::point_segment_distance(
                ep.0, ep.1, fixed.0, fixed.1, join.0, join.1,
            ) <= r + 1e-6
            {
                offer(project_t(ep));
            }
        }
        if point_segment_distance(fixed.0, fixed.1, other) > r + 1e-6
            && point_segment_distance(join.0, join.1, other) > r + 1e-6
        {
            let (ox, oy) = (other.x2 - other.x1, other.y2 - other.y1);
            let denom = dx * oy - dy * ox;
            if denom.abs() > 1e-8 * len * ox.hypot(oy) {
                let (rx, ry) = (other.x1 - fixed.0, other.y1 - fixed.1);
                let t = (rx * oy - ry * ox) / denom;
                let u = (rx * dy - ry * dx) / denom;
                if (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u) {
                    offer(t);
                }
            }
        }
    }

    best_t.map(|t| (fixed.0 + t * dx, fixed.1 + t * dy))
}

fn find_corner_neighbour<'a>(
    project: &'a Project,
    terminals: &TerminalCopper<'_>,
    trace: &BoardTrace,
    net: &str,
    join: (f64, f64),
    touching: &[&'a BoardTrace],
) -> Option<(&'a BoardTrace, (f64, f64))> {
    if touching.len() != 1 {
        return None;
    }
    let other = touching[0];
    let d1 = (other.x1 - join.0).hypot(other.y1 - join.1);
    let d2 = (other.x2 - join.0).hypot(other.y2 - join.1);
    let join_tol = (other.width + trace.width) / 2.0 + 1e-6;
    let (near, far) = if d1 <= join_tol && d1 < d2 {
        ((other.x1, other.y1), (other.x2, other.y2))
    } else if d2 <= join_tol && d2 < d1 {
        ((other.x2, other.y2), (other.x1, other.y1))
    } else {
        return None;
    };
    let length = (far.0 - near.0).hypot(far.1 - near.1);
    if length <= 1e-5 {
        return None;
    }
    let trim = (2.0 * other.width + 1.0).min(length / 3.0);
    let a = (
        near.0 + (far.0 - near.0) * trim / length,
        near.1 + (far.1 - near.1) * trim / length,
    );
    let b = (
        far.0 - (far.0 - near.0) * trim / length,
        far.1 - (far.1 - near.1) * trim / length,
    );
    let trace_contact = project
        .board
        .traces
        .iter()
        .filter(|t| {
            t.id != trace.id
                && t.id != other.id
                && t.layer == trace.layer
                && t.net_name.as_deref() == Some(net)
        })
        .any(|t| touches_segment_interior(near, far, a, b, other.width, t));
    let via_contact = terminals.vias.iter().any(|v| {
        (v.x - far.0).hypot(v.y - far.1) > v.diameter / 2.0 + other.width
            && crate::geometry::point_segment_distance(v.x, v.y, a.0, a.1, b.0, b.1)
                < v.diameter / 2.0 + other.width / 2.0
    });
    let pad_contact = terminals.pads.iter().any(|p| {
        let bounds = p.bounds();
        p.land().point_sdf(far.0, far.1) > other.width / 2.0
            && segment_rect_distance(
                a,
                b,
                p.cx,
                p.cy,
                (bounds[2] - bounds[0]) / 2.0,
                (bounds[3] - bounds[1]) / 2.0,
            ) < other.width / 2.0
    });
    (!trace_contact && !via_contact && !pad_contact).then_some((other, far))
}

fn acute_at_fixed(
    board_state: &Project,
    terminals: &TerminalCopper<'_>,
    net: &str,
    layer: &str,
    start: (f64, f64),
    width: f64,
    segs: &[InteractiveRouteSegment],
) -> bool {
    if terminals.point_inside(start) {
        return false;
    }
    let Some(first) = segs.first() else {
        return false;
    };
    let Some(uf) = unit_vec(first.x2 - first.x1, first.y2 - first.y1) else {
        return false;
    };
    board_state
        .board
        .traces
        .iter()
        .filter(|t| t.layer == layer && t.net_name.as_deref() == Some(net))
        .any(|t| {
            let tol = (width + t.width) / 2.0 + 1e-6;
            let d1 = (t.x1 - start.0).hypot(t.y1 - start.1);
            let d2 = (t.x2 - start.0).hypot(t.y2 - start.1);
            let ut = if d1 <= tol && d1 <= d2 {
                unit_vec(t.x2 - t.x1, t.y2 - t.y1)
            } else if d2 <= tol {
                unit_vec(t.x1 - t.x2, t.y1 - t.y2)
            } else {
                None
            };
            ut.is_some_and(|u| uf.0 * u.0 + uf.1 * u.1 > 1e-3)
        })
}

fn can_merge_at_target(
    working: &Project,
    terminals: &TerminalCopper<'_>,
    net: &str,
    layer: &str,
    target: (f64, f64),
    legs: [((f64, f64), f64); 2],
    c0: &[InteractiveRouteSegment],
    c1: &[InteractiveRouteSegment],
) -> bool {
    let [(start0, w0), (start1, w1)] = legs;
    if (w0 - w1).abs() >= 1e-6 {
        return false;
    }
    let (Some(s0), Some(s1)) = (c0.last(), c1.last()) else {
        return false;
    };
    let Some(dot_target) = unit_vec(s0.x1 - s0.x2, s0.y1 - s0.y2)
        .zip(unit_vec(s1.x1 - s1.x2, s1.y1 - s1.y2))
        .map(|(a, b)| a.0 * b.0 + a.1 * b.1)
    else {
        return false;
    };
    if dot_target >= -1.0 + 1e-4 {
        return false;
    }
    let (mdx, mdy) = (s1.x1 - s0.x1, s1.y1 - s0.y1);
    if mdx.hypot(mdy) < 1e-6 {
        return false;
    }
    let m_angle = mdy.atan2(mdx).to_degrees().rem_euclid(45.0);
    if m_angle.min(45.0 - m_angle) > 0.4 {
        return false;
    }
    if terminals.point_inside(target)
        && !terminals.same_anchor(start0, target, w0)
        && !terminals.same_anchor(start1, target, w1)
    {
        return false;
    }
    !working.board.traces.iter().any(|t| {
        if t.layer != layer || t.net_name.as_deref() != Some(net) {
            return false;
        }
        let dist = point_segment_distance(target.0, target.1, t);
        if dist > (w0 + t.width) / 2.0 + 1e-6 {
            return false;
        }
        let (vx, vy) = (t.x2 - t.x1, t.y2 - t.y1);
        let l2 = vx * vx + vy * vy;
        let closest = if l2 <= f64::EPSILON {
            (t.x1, t.y1)
        } else {
            let s = (((target.0 - t.x1) * vx + (target.1 - t.y1) * vy) / l2).clamp(0.0, 1.0);
            (t.x1 + s * vx, t.y1 + s * vy)
        };
        let is_leg_origin = (closest.0 - start0.0).hypot(closest.1 - start0.1) < 1e-6
            || (closest.0 - start1.0).hypot(closest.1 - start1.1) < 1e-6;
        !is_leg_origin
    })
}

fn assemble_with_merge(
    w0: f64,
    c0: &[InteractiveRouteSegment],
    w1: f64,
    c1: &[InteractiveRouteSegment],
    merged: bool,
) -> Vec<(f64, InteractiveRouteSegment)> {
    if merged {
        let s0 = c0.last().unwrap();
        let s1 = c1.last().unwrap();
        let mut out = Vec::with_capacity(c0.len() + c1.len() - 1);
        for s in &c0[..c0.len() - 1] {
            out.push((w0, s.clone()));
        }
        out.push((
            w0,
            InteractiveRouteSegment {
                bulge: 0.0,
                x1: s0.x1,
                y1: s0.y1,
                x2: s1.x1,
                y2: s1.y1,
            },
        ));
        for s in &c1[..c1.len() - 1] {
            out.push((w1, s.clone()));
        }
        out
    } else {
        c0.iter()
            .map(|s| (w0, s.clone()))
            .chain(c1.iter().map(|s| (w1, s.clone())))
            .collect()
    }
}

fn pair_conflicts_with(
    working: &Project,
    terminals: &TerminalCopper<'_>,
    w0: f64,
    c0: &[InteractiveRouteSegment],
    w1: f64,
    c1: &[InteractiveRouteSegment],
    merged: bool,
) -> (bool, bool, bool) {
    let (Some(s0), Some(s1)) = (c0.last(), c1.last()) else {
        return (true, true, false);
    };
    let dot_target = unit_vec(s0.x1 - s0.x2, s0.y1 - s0.y2)
        .zip(unit_vec(s1.x1 - s1.x2, s1.y1 - s1.y2))
        .map(|(a, b)| a.0 * b.0 + a.1 * b.1);
    let acute_at_target = dot_target.is_none_or(|d| d > 1e-3);
    let target_90 = dot_target.is_some_and(|d| d.abs() < 1e-3);
    let min_sep = (w0 + w1) / 2.0 + working.design_rules.min_clearance - 1e-6;
    let close_violation = |a: &InteractiveRouteSegment, b: &InteractiveRouteSegment| {
        segment_segment_distance((a.x1, a.y1), (a.x2, a.y2), (b.x1, b.y1), (b.x2, b.y2)) < min_sep
            && !terminals.segment_inside((a.x1, a.y1), (a.x2, a.y2))
            && !terminals.segment_inside((b.x1, b.y1), (b.x2, b.y2))
    };
    let mutual_spacing_violation = if merged {
        let mut chain: Vec<InteractiveRouteSegment> = Vec::with_capacity(c0.len() + c1.len() - 1);
        chain.extend_from_slice(&c0[..c0.len() - 1]);
        chain.push(InteractiveRouteSegment {
            bulge: 0.0,
            x1: s0.x1,
            y1: s0.y1,
            x2: s1.x1,
            y2: s1.y1,
        });
        chain.extend(c1[..c1.len() - 1].iter().rev().cloned());
        chain.iter().enumerate().any(|(i, a)| {
            chain.iter().enumerate().skip(i + 1).any(|(j, b)| {
                segments_collinear_overlap(a, w0, b, w1) || (j > i + 1 && close_violation(a, b))
            })
        })
    } else {
        c0.iter().enumerate().any(|(i, a)| {
            c1.iter().enumerate().any(|(j, b)| {
                segments_collinear_overlap(a, w0, b, w1)
                    || (!(i + 1 == c0.len() && j + 1 == c1.len()) && close_violation(a, b))
            })
        })
    };
    (mutual_spacing_violation, acute_at_target, target_90)
}

#[allow(clippy::too_many_arguments)]
fn evaluate_pair(
    working: &Project,
    terminals: &TerminalCopper<'_>,
    net: &str,
    layer: &str,
    target: (f64, f64),
    legs: [((f64, f64), f64); 2],
    c0: &[InteractiveRouteSegment],
    c1: &[InteractiveRouteSegment],
) -> Option<DualLegKey> {
    let [(start0, w0), (start1, w1)] = legs;
    let merged = can_merge_at_target(working, terminals, net, layer, target, legs, c0, c1);
    let (spacing_bad, acute_target, target_90) =
        pair_conflicts_with(working, terminals, w0, c0, w1, c1, merged);
    if spacing_bad || acute_target {
        return None;
    }
    let assembled = assemble_with_merge(w0, c0, w1, c1, merged);
    let acute_fixed = usize::from(acute_at_fixed(working, terminals, net, layer, start0, w0, c0))
        + usize::from(acute_at_fixed(working, terminals, net, layer, start1, w1, c1));
    let short_outside = assembled
        .iter()
        .filter(|(_, s)| {
            (s.x2 - s.x1).hypot(s.y2 - s.y1) < SHORT_SEGMENT - 1e-6
                && !terminals.segment_inside((s.x1, s.y1), (s.x2, s.y2))
        })
        .count();
    let bends_90 = internal_90_bends(c0) + internal_90_bends(c1) + usize::from(target_90);
    let total_segs = assembled.len();
    let total_len: f64 = assembled
        .iter()
        .map(|(_, s)| (s.x2 - s.x1).hypot(s.y2 - s.y1))
        .sum();
    Some((
        acute_fixed,
        short_outside,
        bends_90,
        total_segs,
        (total_len * 1000.0).round() as i64,
    ))
}

#[allow(clippy::too_many_arguments)]
fn find_dual_leg_detour(
    working: &Project,
    pads: &[BoardPad],
    terminals: &TerminalCopper<'_>,
    keepouts: &mut KeepoutCache,
    net: &str,
    layer: &str,
    target: (f64, f64),
    legs: [((f64, f64), f64); 2],
    cands0: &[Vec<InteractiveRouteSegment>],
    cands1: &[Vec<InteractiveRouteSegment>],
) -> Option<(
    Vec<InteractiveRouteSegment>,
    Vec<InteractiveRouteSegment>,
    DualLegKey,
)> {
    let [(_, w0), (_, w1)] = legs;
    let step = ((w0 + w1) / 2.0 + working.design_rules.min_clearance + 1.0).max(SHORT_SEGMENT + 0.5);
    let dirs = [
        (1.0, 0.0),
        (-1.0, 0.0),
        (0.0, 1.0),
        (0.0, -1.0),
        (1.0, 1.0),
        (1.0, -1.0),
        (-1.0, 1.0),
        (-1.0, -1.0),
    ];
    let mut best: Option<(
        Vec<InteractiveRouteSegment>,
        Vec<InteractiveRouteSegment>,
        DualLegKey,
    )> = None;
    for (detour_idx, other_cands) in [(0usize, cands1), (1usize, cands0)] {
        let (start_detour, w_detour) = legs[detour_idx];
        let scene_detour = build_scene(
            keepouts.get_or_collect(working, pads, net, layer, w_detour),
            working,
            net,
            layer,
            w_detour,
        );
        let self_min_sep = w_detour + working.design_rules.min_clearance - 1e-6;
        for c_other in other_cands {
            let Some(s_other) = c_other.last() else {
                continue;
            };
            let Some(u_other) = unit_vec(s_other.x1 - s_other.x2, s_other.y1 - s_other.y2) else {
                continue;
            };
            for &(dx, dy) in &dirs {
                let u_dir = unit_vec(dx, dy).unwrap();
                if u_dir.0 * u_other.0 + u_dir.1 * u_other.1 > 1e-3 {
                    continue;
                }
                let wp = (target.0 + dx * step, target.1 + dy * step);
                if crate::leg_through_candidates_with_exempt(
                    &scene_detour,
                    wp,
                    target,
                    vec![vec![wp, target]],
                    |a, b| terminals.segment_inside(a, b),
                )
                .is_empty()
                {
                    continue;
                }
                let prefixes =
                    crate::quick_leg_candidates_with_exempt(&scene_detour, start_detour, wp, |a, b| {
                        terminals.segment_inside(a, b)
                    });
                for prefix in prefixes {
                    let Some(last_p) = prefix.last() else {
                        continue;
                    };
                    let Some(u_prev) = unit_vec(last_p.x1 - wp.0, last_p.y1 - wp.1) else {
                        continue;
                    };
                    let Some(u_app) = unit_vec(target.0 - wp.0, target.1 - wp.1) else {
                        continue;
                    };
                    let dot_wp = u_prev.0 * u_app.0 + u_prev.1 * u_app.1;
                    if dot_wp > 1e-3 {
                        continue;
                    }
                    let mut combined = prefix;
                    if dot_wp < -1.0 + 1e-6 {
                        let last_seg = combined.last_mut().unwrap();
                        last_seg.x2 = target.0;
                        last_seg.y2 = target.1;
                    } else {
                        combined.push(InteractiveRouteSegment {
                            bulge: 0.0,
                            x1: wp.0,
                            y1: wp.1,
                            x2: target.0,
                            y2: target.1,
                        });
                    }
                    let last_c = combined.last().unwrap();
                    let prior_len = combined.len().saturating_sub(2);
                    if combined[..prior_len].iter().any(|s| {
                        segment_segment_distance(
                            (s.x1, s.y1),
                            (s.x2, s.y2),
                            (last_c.x1, last_c.y1),
                            (last_c.x2, last_c.y2),
                        ) < self_min_sep
                    }) {
                        continue;
                    }
                    let (cand0, cand1) = if detour_idx == 0 {
                        (&combined, c_other)
                    } else {
                        (c_other, &combined)
                    };
                    let Some(key) = evaluate_pair(working, terminals, net, layer, target, legs, cand0, cand1)
                    else {
                        continue;
                    };
                    if best.as_ref().is_none_or(|cur| key < cur.2) {
                        best = Some((cand0.clone(), cand1.clone(), key));
                    }
                }
            }
        }
    }
    best
}

fn merge_preserved_prefix(prefix: &mut BoardTrace, emitted: &mut Vec<(f64, InteractiveRouteSegment)>) {
    let split_pt = (prefix.x2, prefix.y2);
    let touching_split: Vec<usize> = emitted
        .iter()
        .enumerate()
        .filter(|(_, (_, s))| {
            (s.x1 - split_pt.0).hypot(s.y1 - split_pt.1) < 1e-6
                || (s.x2 - split_pt.0).hypot(s.y2 - split_pt.1) < 1e-6
        })
        .map(|(i, _)| i)
        .collect();
    if touching_split.len() == 1 {
        let idx = touching_split[0];
        let (seg_w, seg) = &emitted[idx];
        if (*seg_w - prefix.width).abs() < 1e-6
            && (seg.x1 - split_pt.0).hypot(seg.y1 - split_pt.1) < 1e-6
            && unit_vec(prefix.x2 - prefix.x1, prefix.y2 - prefix.y1)
                .zip(unit_vec(seg.x2 - seg.x1, seg.y2 - seg.y1))
                .is_some_and(|(a, b)| a.0 * b.0 + a.1 * b.1 > 1.0 - 1e-4)
        {
            prefix.x2 = seg.x2;
            prefix.y2 = seg.y2;
            emitted.remove(idx);
        }
    }
}

pub(super) fn endpoint_drag(
    project: &Project,
    request: &DragRouteRequest,
    trace: &BoardTrace,
    pads: &[BoardPad],
    max_cells: Option<usize>,
) -> Result<Candidate, String> {
    if request.traces.len() != 1 {
        return Err("endpoint dragging requires one selected trace".into());
    }
    let (join, fixed) = match request.drag_endpoint.as_deref() {
        Some("start") => ((trace.x1, trace.y1), (trace.x2, trace.y2)),
        Some("end") => ((trace.x2, trace.y2), (trace.x1, trace.y1)),
        _ => return Err("invalid dragged endpoint".into()),
    };
    let target = (
        join.0 + request.cursor_x - request.grab_x,
        join.1 + request.cursor_y - request.grab_y,
    );
    if (target.0 - join.0).hypot(target.1 - join.1) < 1e-6 {
        return Err("endpoint did not move".into());
    }
    let Some(net) = trace.net_name.as_deref() else {
        return Err("trace has no net".into());
    };
    let terminals = TerminalCopper::new(project, pads, net, &trace.layer);
    let mut keepouts = KeepoutCache::default();
    let anchored = terminals.point_touches(join, trace.width)
        || project
            .board
            .zones
            .iter()
            .any(|z| z.net_name == net && z.layer == trace.layer);
    let touching: Vec<&BoardTrace> = project
        .board
        .traces
        .iter()
        .filter(|t| {
            t.id != trace.id
                && t.layer == trace.layer
                && t.net_name.as_deref() == Some(net)
                && point_segment_distance(join.0, join.1, t) <= (t.width + trace.width) / 2.0 + 1e-6
        })
        .collect();
    let terminal_stub_neighbour = touching.len() == 1
        && terminals.segment_inside(
            (touching[0].x1, touching[0].y1),
            (touching[0].x2, touching[0].y2),
        );
    let neighbour = if !anchored || terminal_stub_neighbour {
        find_corner_neighbour(project, &terminals, trace, net, join, &touching)
    } else {
        None
    };
    let mut removed = vec![trace.id.clone()];
    if let Some((other, _)) = neighbour {
        removed.push(other.id.clone());
    }
    let interior_split = find_interior_split_point(
        project,
        &terminals,
        trace,
        net,
        fixed,
        join,
        neighbour.map(|(other, _)| other.id.as_str()),
    );
    let fixed = if let Some(split_pt) = interior_split {
        split_pt
    } else {
        retract_terminal_stubs(
            project,
            &terminals,
            net,
            &trace.layer,
            &mut removed,
            fixed,
            trace.width,
        )
    };
    let neighbour = neighbour.map(|(other, far)| {
        let retracted_far = retract_terminal_stubs(
            project,
            &terminals,
            net,
            &trace.layer,
            &mut removed,
            far,
            other.width,
        );
        (other, retracted_far)
    });
    // A same-net track interior needs an explicit split before it can be a
    // junction; don't silently create copper that only looks connected.
    if project
        .board
        .traces
        .iter()
        .filter(|t| {
            !removed.contains(&t.id) && t.net_name.as_deref() == Some(net) && t.layer == trace.layer
        })
        .any(|t| {
            point_segment_distance(target.0, target.1, t) < 1e-6
                && (t.x1 - target.0).hypot(t.y1 - target.1) > 1e-6
                && (t.x2 - target.0).hypot(t.y2 - target.1) > 1e-6
        })
    {
        return Err("endpoint lands inside an existing trace".into());
    }
    let mut working = project.clone();
    working.board.traces.retain(|t| !removed.contains(&t.id));
    let mut preserved_prefix = interior_split.map(|split_pt| BoardTrace {
        bulge: 0.0,
        id: "__preserved-prefix__".into(),
        layer: trace.layer.clone(),
        width: trace.width,
        net_name: trace.net_name.clone(),
        x1: match request.drag_endpoint.as_deref() {
            Some("start") => trace.x2,
            _ => trace.x1,
        },
        y1: match request.drag_endpoint.as_deref() {
            Some("start") => trace.y2,
            _ => trace.y1,
        },
        x2: split_pt.0,
        y2: split_pt.1,
    });
    if let Some(prefix) = preserved_prefix.as_ref() {
        working.board.traces.push(prefix.clone());
    }
    let mut operations: Vec<ChangeSetOperation> = removed
        .iter()
        .map(|id| ChangeSetOperation::RemoveTrace {
            trace_id: id.clone(),
        })
        .collect();
    let mut active_legs = Vec::new();
    for (start, width) in [(fixed, trace.width)]
        .into_iter()
        .chain(if let Some((other, far)) = neighbour {
            let skip_terminal_leg = terminal_stub_neighbour
                && terminals.same_anchor(far, target, trace.width)
                && !working.board.traces.iter().any(|t| {
                    t.layer == trace.layer
                        && t.net_name.as_deref() == Some(net)
                        && point_segment_distance(far.0, far.1, t)
                            <= (t.width + other.width) / 2.0 + 1e-6
                        && !terminals.trace_touches_anchor_of(t, target)
                });
            if skip_terminal_leg {
                None
            } else {
                Some((far, other.width))
            }
        } else if !touching.is_empty()
            || (anchored && !terminals.same_anchor(join, target, trace.width))
        {
            Some((join, trace.width))
        } else {
            None
        })
    {
        if (start.0 - target.0).hypot(start.1 - target.1) >= 1e-6 {
            active_legs.push((start, width));
        }
    }
    if active_legs.is_empty() && preserved_prefix.is_none() {
        return Err("endpoint route is empty".into());
    }
    let resolve_leg = |start: (f64, f64), width: f64| ResolvedInteractiveRoute {
        start: InteractiveRoutePoint {
            x: start.0,
            y: start.1,
        },
        end: InteractiveRoutePoint {
            x: target.0,
            y: target.1,
        },
        endpoint_pad_centres: terminals.leg_pad_centres(start, target, width),
    };
    let chosen: Vec<(f64, Vec<InteractiveRouteSegment>)> = if active_legs.is_empty() {
        Vec::new()
    } else if active_legs.len() == 2 {
        let legs = [active_legs[0], active_legs[1]];
        let [(start0, w0), (start1, w1)] = legs;
        let scene0 = build_scene(
            keepouts.get_or_collect(&working, pads, net, &trace.layer, w0),
            &working,
            net,
            &trace.layer,
            w0,
        );
        let scene1 = build_scene(
            keepouts.get_or_collect(&working, pads, net, &trace.layer, w1),
            &working,
            net,
            &trace.layer,
            w1,
        );
        let cands0 = quick_interactive_leg_candidates(&scene0, &terminals, start0, target);
        let cands1 = quick_interactive_leg_candidates(&scene1, &terminals, start1, target);
        let mut best_pair: Option<(usize, usize, DualLegKey)> = None;
        for (i0, c0) in cands0.iter().enumerate() {
            for (i1, c1) in cands1.iter().enumerate() {
                let Some(key) =
                    evaluate_pair(&working, &terminals, net, &trace.layer, target, legs, c0, c1)
                else {
                    continue;
                };
                if best_pair.as_ref().is_none_or(|cur| key < cur.2) {
                    best_pair = Some((i0, i1, key));
                }
            }
        }
        let best_detour = if best_pair
            .as_ref()
            .is_some_and(|(_, _, key)| key.0 == 0 && key.1 == 0)
        {
            None
        } else {
            find_dual_leg_detour(
                &working,
                pads,
                &terminals,
                &mut keepouts,
                net,
                &trace.layer,
                target,
                legs,
                &cands0,
                &cands1,
            )
        };
        let winner = match (best_pair, best_detour) {
            (Some((i0, i1, k_pair)), Some((s0, s1, k_det))) => {
                if k_det < k_pair {
                    Some(vec![(w0, s0), (w1, s1)])
                } else {
                    Some(vec![(w0, cands0[i0].clone()), (w1, cands1[i1].clone())])
                }
            }
            (Some((i0, i1, _)), None) => Some(vec![(w0, cands0[i0].clone()), (w1, cands1[i1].clone())]),
            (None, Some((s0, s1, _))) => Some(vec![(w0, s0), (w1, s1)]),
            (None, None) => None,
        };
        if let Some(selected_legs) = winner {
            selected_legs
        } else {
            let mut best_seq: Option<((usize, usize), Vec<(f64, Vec<InteractiveRouteSegment>)>)> =
                None;
            let mut last_err: Option<String> = None;
            for order in [[0usize, 1usize], [1usize, 0usize]] {
                let mut seq_board = working.clone();
                let mut per_leg: [Option<Vec<InteractiveRouteSegment>>; 2] = [None, None];
                let mut order_ok = true;
                for &idx in &order {
                    let (start, width) = active_legs[idx];
                    let mut resolved = resolve_leg(start, width);
                    let leg_scene = build_scene(
                        keepouts.get_or_collect(&seq_board, pads, net, &trace.layer, width),
                        &seq_board,
                        net,
                        &trace.layer,
                        width,
                    );
                    let res = if let Some(fast) =
                        quick_interactive_leg(&leg_scene, &terminals, start, target)
                    {
                        Ok(Some(fast))
                    } else {
                        interactive_route_segments_on(
                            &leg_scene,
                            pads,
                            &mut resolved,
                            true,
                            true,
                            max_cells,
                        )
                        .map(|opt| opt.and_then(|(s, complete)| complete.then_some(s)))
                    };
                    match res {
                        Ok(Some(segs))
                            if !segs.is_empty()
                                && (resolved.end.x - target.0).hypot(resolved.end.y - target.1)
                                    < 1e-6 =>
                        {
                            for s in &segs {
                                seq_board.board.traces.push(BoardTrace {
                                    bulge: 0.0,
                                    id: next_board_id(&seq_board.board, "drag-trace"),
                                    layer: trace.layer.clone(),
                                    width,
                                    net_name: trace.net_name.clone(),
                                    x1: s.x1,
                                    y1: s.y1,
                                    x2: s.x2,
                                    y2: s.y2,
                                });
                            }
                            per_leg[idx] = Some(segs);
                        }
                        Ok(_) => {
                            last_err = Some(format!(
                                "no clear route to the dragged endpoint for {net}"
                            ));
                            order_ok = false;
                            break;
                        }
                        Err(e) => {
                            if e == SEARCH_LIMIT {
                                return Err(e);
                            }
                            last_err = Some(e);
                            order_ok = false;
                            break;
                        }
                    }
                }
                if order_ok {
                    let s0 = per_leg[0].take().unwrap();
                    let s1 = per_leg[1].take().unwrap();
                    let merged = can_merge_at_target(
                        &working,
                        &terminals,
                        net,
                        &trace.layer,
                        target,
                        legs,
                        &s0,
                        &s1,
                    );
                    let (spacing_bad, acute_target, _) =
                        pair_conflicts_with(&working, &terminals, w0, &s0, w1, &s1, merged);
                    let score = (
                        usize::from(spacing_bad || acute_target),
                        outside_short_segments(&terminals, &s0)
                            + outside_short_segments(&terminals, &s1),
                    );
                    if best_seq.as_ref().is_none_or(|(best_score, _)| score < *best_score) {
                        best_seq = Some((score, vec![(w0, s0), (w1, s1)]));
                    }
                    if score.0 == 0 && score.1 == 0 {
                        break;
                    }
                }
            }
            match best_seq {
                Some((_, seq_legs)) => seq_legs,
                None => {
                    return Err(last_err
                        .unwrap_or_else(|| format!("no clear route to the dragged endpoint for {net}")));
                }
            }
        }
    } else {
        let (start, width) = active_legs[0];
        let mut resolved = resolve_leg(start, width);
        let leg_scene = build_scene(
            keepouts.get_or_collect(&working, pads, net, &trace.layer, width),
            &working,
            net,
            &trace.layer,
            width,
        );
        let segments = quick_interactive_leg_candidates(&leg_scene, &terminals, start, target)
            .into_iter()
            .enumerate()
            .min_by_key(|(idx, c)| {
                (
                    usize::from(acute_at_fixed(
                        &working,
                        &terminals,
                        net,
                        &trace.layer,
                        start,
                        width,
                        c,
                    )),
                    outside_short_segments(&terminals, c),
                    internal_90_bends(c),
                    *idx,
                )
            })
            .map(|(_, c)| c);
        let segments = if let Some(fast) = segments {
            Some(fast)
        } else {
            interactive_route_segments_on(&leg_scene, pads, &mut resolved, true, true, max_cells)?
                .and_then(|(s, complete)| complete.then_some(s))
        };
        let Some(segments) = segments.filter(|s| {
            !s.is_empty() && (resolved.end.x - target.0).hypot(resolved.end.y - target.1) < 1e-6
        }) else {
            return Err(format!("no clear route to the dragged endpoint for {net}"));
        };
        vec![(width, segments)]
    };
    let mut emitted: Vec<(f64, InteractiveRouteSegment)> = if chosen.len() == 2 {
        let legs = [active_legs[0], active_legs[1]];
        let merged = can_merge_at_target(
            &working,
            &terminals,
            net,
            &trace.layer,
            target,
            legs,
            &chosen[0].1,
            &chosen[1].1,
        );
        assemble_with_merge(chosen[0].0, &chosen[0].1, chosen[1].0, &chosen[1].1, merged)
    } else {
        chosen
            .into_iter()
            .flat_map(|(width, segments)| segments.into_iter().map(move |s| (width, s)))
            .collect()
    };
    if let Some(prefix) = preserved_prefix.as_mut() {
        working.board.traces.retain(|t| t.id != prefix.id);
        merge_preserved_prefix(prefix, &mut emitted);
    }
    let mut trace_segs = Vec::new();
    if let Some(prefix) = preserved_prefix {
        trace_segs.push(prefix);
    }
    for (width, segment) in emitted {
        trace_segs.push(BoardTrace {
            bulge: 0.0,
            id: String::new(),
            layer: trace.layer.clone(),
            width,
            net_name: trace.net_name.clone(),
            x1: segment.x1,
            y1: segment.y1,
            x2: segment.x2,
            y2: segment.y2,
        });
    }
    super::merge_collinear_with_board(
        &mut trace_segs,
        &mut working.board.traces,
        &mut operations,
        &terminals,
    );
    let mut output = Vec::new();
    for mut replacement in trace_segs {
        replacement.id = next_board_id(&working.board, "drag-trace");
        working.board.traces.push(replacement.clone());
        operations.push(ChangeSetOperation::AddTrace {
            trace: replacement.clone(),
        });
        output.push(replacement);
    }
    if output.is_empty() {
        return Err("endpoint route is empty".into());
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
        quick_legs: 0,
    })
}
