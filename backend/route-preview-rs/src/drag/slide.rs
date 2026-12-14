use super::context::{
    board_outline_polygon, next_board_id, straight_leg_is_clear_with, touches_segment_interior,
    unit_vec, KeepoutCache, TerminalCopper, SHORT_SEGMENT,
};
use super::{point_segment_distance, BoardPad, Project};
use crate::geometry::{segment_rect_distance, segment_segment_distance};
use crate::OwnCopper;
use core_rs::{BoardTrace, ChangeSetOperation};
use std::collections::BTreeSet;

/// Adjacent trace, retained far endpoint, and new corner position.
pub type SlidingNeighbor = (BoardTrace, (f64, f64), (f64, f64));
/// Removed traces, far endpoint, new corner, width, and whether the corner lies
/// inside the traversed chain rather than on the fallback neighboring line.
pub type SlidingChain = (Vec<BoardTrace>, (f64, f64), (f64, f64), f64, bool);

/// A degree-two corner can slide along its adjacent track. Keep the far end
/// fixed, and decline to replace a track with any intermediate contacts.
pub fn drag_sliding_neighbour(
    project: &Project,
    pads: &[BoardPad],
    selected: &BTreeSet<String>,
    trace: &BoardTrace,
    join: (f64, f64),
    delta: (f64, f64),
) -> Option<SlidingNeighbor> {
    let net = trace.net_name.as_deref()?;
    let terminals = TerminalCopper::new(project, pads, net, &trace.layer);
    drag_sliding_neighbour_with(project, &terminals, selected, trace, join, delta)
}

fn drag_sliding_neighbour_with(
    project: &Project,
    terminals: &TerminalCopper<'_>,
    selected: &BTreeSet<String>,
    trace: &BoardTrace,
    join: (f64, f64),
    delta: (f64, f64),
) -> Option<SlidingNeighbor> {
    let net = trace.net_name.as_deref()?;
    if project
        .board
        .zones
        .iter()
        .any(|z| z.net_name == net && z.layer == trace.layer)
    {
        return None;
    }
    if terminals.point_touches(join, trace.width) {
        return None;
    }
    let nearby: Vec<&BoardTrace> = project
        .board
        .traces
        .iter()
        .filter(|other| {
            other.id != trace.id
                && other.layer == trace.layer
                && other.net_name.as_deref() == Some(net)
                && point_segment_distance(join.0, join.1, other)
                    <= (trace.width + other.width) / 2.0 + 1e-6
        })
        .collect();
    if nearby.len() != 1 || selected.contains(&nearby[0].id) {
        return None;
    }
    let other = nearby[0];
    let far = if (other.x1 - join.0).hypot(other.y1 - join.1) < 1e-6 {
        (other.x2, other.y2)
    } else if (other.x2 - join.0).hypot(other.y2 - join.1) < 1e-6 {
        (other.x1, other.y1)
    } else {
        return None;
    };
    let (nx, ny) = (far.0 - join.0, far.1 - join.1);
    let nlen = nx.hypot(ny);
    if nlen < 1e-5 {
        return None;
    }
    // The interior must have no other copper or pad contact; both endpoints
    // remain explicit graph vertices after replacement.
    let trim = (trace.width.max(other.width) * 2.0 + 1.0).min(nlen / 3.0);
    let inner_a = (join.0 + nx * trim / nlen, join.1 + ny * trim / nlen);
    let inner_b = (far.0 - nx * trim / nlen, far.1 - ny * trim / nlen);
    if project
        .board
        .traces
        .iter()
        .filter(|t| {
            t.id != trace.id
                && t.id != other.id
                && t.layer == trace.layer
                && t.net_name.as_deref() == Some(net)
        })
        .any(|t| touches_segment_interior(join, far, inner_a, inner_b, other.width, t))
    {
        return None;
    }
    if terminals.vias.iter().any(|v| {
        (v.x - far.0).hypot(v.y - far.1) > v.diameter / 2.0 + other.width
            && crate::geometry::point_segment_distance(
                v.x, v.y, inner_a.0, inner_a.1, inner_b.0, inner_b.1,
            ) < v.diameter / 2.0 + other.width / 2.0
    }) {
        return None;
    }
    if terminals.pads.iter().any(|p| {
        let bounds = p.bounds();
        p.land().point_sdf(far.0, far.1) > other.width / 2.0
            && segment_rect_distance(
                inner_a,
                inner_b,
                p.cx,
                p.cy,
                (bounds[2] - bounds[0]) / 2.0,
                (bounds[3] - bounds[1]) / 2.0,
            ) < other.width / 2.0
    }) {
        return None;
    }
    let (tx, ty) = (trace.x2 - trace.x1, trace.y2 - trace.y1);
    let cross = |a: (f64, f64), b: (f64, f64)| a.0 * b.1 - a.1 * b.0;
    let denom = cross((tx, ty), (nx, ny));
    if denom.abs() < 1e-8 * tx.hypot(ty) * nlen {
        return None;
    }
    let origin = (trace.x1 + delta.0, trace.y1 + delta.1);
    let offset = (join.0 - origin.0, join.1 - origin.1);
    let along = cross(offset, (nx, ny)) / denom;
    let neighbor_position = cross(offset, (tx, ty)) / denom;
    // Never run the corner beyond the fixed far end or collapse the leg.
    if neighbor_position >= 1.0 - 1e-5 {
        return None;
    }
    let target = (origin.0 + along * tx, origin.1 + along * ty);
    Some((other.clone(), far, target))
}

/// Follow an unbranched chain until the moved line intersects it. This handles
/// short fragments between a selected segment and its actual diagonal corner.
/// Every traversed track is retracted in the same candidate.
pub fn drag_sliding_chain(
    project: &Project,
    pads: &[BoardPad],
    selected: &BTreeSet<String>,
    trace: &BoardTrace,
    join: (f64, f64),
    delta: (f64, f64),
) -> Option<SlidingChain> {
    let net = trace.net_name.as_deref()?;
    let terminals = TerminalCopper::new(project, pads, net, &trace.layer);
    let mut keepouts = KeepoutCache::default();
    drag_sliding_chain_cached(project, pads, &terminals, &mut keepouts, selected, trace, join, delta)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn drag_sliding_chain_cached(
    project: &Project,
    pads: &[BoardPad],
    terminals: &TerminalCopper<'_>,
    keepouts: &mut KeepoutCache,
    selected: &BTreeSet<String>,
    trace: &BoardTrace,
    join: (f64, f64),
    delta: (f64, f64),
) -> Option<SlidingChain> {
    let net = trace.net_name.as_deref()?;
    if project
        .board
        .zones
        .iter()
        .any(|z| z.net_name == net && z.layer == trace.layer)
    {
        return None;
    }
    let (tx, ty) = (trace.x2 - trace.x1, trace.y2 - trace.y1);
    let moved_away = if (join.0 - trace.x1).hypot(join.1 - trace.y1) < 1e-6 {
        (tx, ty)
    } else {
        (-tx, -ty)
    };
    let origin = (trace.x1 + delta.0, trace.y1 + delta.1);
    let cross = |a: (f64, f64), b: (f64, f64)| a.0 * b.1 - a.1 * b.0;
    let mut node = join;
    let mut previous = trace.id.as_str();
    let mut removed: Vec<BoardTrace> = Vec::new();
    let mut short_hit: Option<SlidingChain> = None;
    let outline = board_outline_polygon(&project.board);
    for _ in 0..64 {
        if terminals.point_touches(node, trace.width) {
            break;
        }
        let same: Vec<&BoardTrace> = project
            .board
            .traces
            .iter()
            .filter(|t| {
                t.id != previous
                    && !selected.contains(&t.id)
                    && !removed.iter().any(|r| r.id == t.id)
                    && t.layer == trace.layer
                    && t.net_name.as_deref() == Some(net)
            })
            .collect();
        let adjacent: Vec<&&BoardTrace> = same
            .iter()
            .filter(|t| {
                (t.x1 - node.0).hypot(t.y1 - node.1) < 1e-6
                    || (t.x2 - node.0).hypot(t.y2 - node.1) < 1e-6
            })
            .collect();
        if adjacent.len() != 1 {
            break;
        }
        let next = *adjacent[0];
        let far = if (next.x1 - node.0).hypot(next.y1 - node.1) < 1e-6 {
            (next.x2, next.y2)
        } else {
            (next.x1, next.y1)
        };
        let (nx, ny) = (far.0 - node.0, far.1 - node.1);
        let nlen = nx.hypot(ny);
        if nlen < 1e-6 {
            break;
        }
        // A tiny backtrack may overlap the next collinear track, as when a
        // previous grid snap left a fractional stub. It is one chain, not a
        // branch, provided the long track starts at the stub's far end.
        let continuation = |t: &&BoardTrace| {
            let (ox, oy) = (t.x2 - t.x1, t.y2 - t.y1);
            (nx * oy - ny * ox).abs() <= 1e-6 * nlen * ox.hypot(oy)
                && ((t.x1 - far.0).hypot(t.y1 - far.1) < 1e-6
                    || (t.x2 - far.0).hypot(t.y2 - far.1) < 1e-6)
        };
        // A crossing through this vertex is a junction even when the other
        // track's endpoints are elsewhere.
        if same
            .iter()
            .filter(|t| t.id != next.id && !continuation(t))
            .any(|t| {
                point_segment_distance(node.0, node.1, t) < 1e-6
                    && (t.x1 - node.0).hypot(t.y1 - node.1) > 1e-6
                    && (t.x2 - node.0).hypot(t.y2 - node.1) > 1e-6
            })
        {
            break;
        }
        let trim = (next.width * 2.0 + 1.0).min(nlen / 3.0);
        let inner_a = (node.0 + nx * trim / nlen, node.1 + ny * trim / nlen);
        let inner_b = (far.0 - nx * trim / nlen, far.1 - ny * trim / nlen);
        if same
            .iter()
            .filter(|t| t.id != next.id && !continuation(t))
            .any(|t| segment_segment_distance(inner_a, inner_b, (t.x1, t.y1), (t.x2, t.y2)) < 1e-6)
            || terminals.vias.iter().any(|v| {
                (v.x - far.0).hypot(v.y - far.1) > v.diameter / 2.0 + next.width
                    && crate::geometry::point_segment_distance(
                        v.x, v.y, inner_a.0, inner_a.1, inner_b.0, inner_b.1,
                    ) < v.diameter / 2.0 + next.width / 2.0
            })
            || terminals.pads.iter().any(|p| {
                let b = p.bounds();
                p.land().point_sdf(far.0, far.1) > next.width / 2.0
                    && segment_rect_distance(
                        inner_a,
                        inner_b,
                        p.cx,
                        p.cy,
                        (b[2] - b[0]) / 2.0,
                        (b[3] - b[1]) / 2.0,
                    ) < next.width / 2.0
            })
        {
            break;
        }
        let denom = cross((tx, ty), (nx, ny));
        if denom.abs() > 1e-8 * tx.hypot(ty) * nlen {
            let offset = (node.0 - origin.0, node.1 - origin.1);
            let along = cross(offset, (nx, ny)) / denom;
            let s = cross(offset, (tx, ty)) / denom;
            let target = (origin.0 + along * tx, origin.1 + along * ty);
            if (-1e-6..=1.0 + 1e-6).contains(&s) {
                let residual = (far.0 - target.0).hypot(far.1 - target.1);
                if residual < 1e-6
                    || residual >= SHORT_SEGMENT - 1e-6
                    || terminals.segment_inside(far, target)
                {
                    removed.push(next.clone());
                    return Some((removed, far, target, next.width, true));
                }
                if short_hit.is_none() {
                    let mut hit_removed = removed.clone();
                    hit_removed.push(next.clone());
                    short_hit = Some((hit_removed, far, target, next.width, true));
                }
            } else if short_hit.is_some() && s < -1e-6 {
                let ext_len = (target.0 - node.0).hypot(target.1 - node.1);
                let full_len = (target.0 - far.0).hypot(target.1 - far.1);
                let collapsed_len: f64 = removed
                    .iter()
                    .map(|r| (r.x2 - r.x1).hypot(r.y2 - r.y1))
                    .sum();
                let len_ok = full_len >= SHORT_SEGMENT - 1e-6 || terminals.segment_inside(far, target);
                let angle_ok = unit_vec(nx, ny)
                    .zip(unit_vec(moved_away.0, moved_away.1))
                    .is_some_and(|(a, b)| a.0 * b.0 + a.1 * b.1 <= 1e-3);
                if len_ok && ext_len <= 2.5 * collapsed_len + 15.0 && angle_ok {
                    let cached_keepouts =
                        keepouts.get_or_collect(project, pads, net, &trace.layer, next.width);
                    let edge = next.width / 2.0 + project.design_rules.min_edge_clearance;
                    let own_copper = project
                        .board
                        .traces
                        .iter()
                        .filter(|t| {
                            !selected.contains(&t.id)
                                && !removed.iter().any(|r| r.id == t.id)
                                && t.id != next.id
                                && t.layer == trace.layer
                                && t.net_name.as_deref() == Some(net)
                        })
                        .map(|t| OwnCopper {
                            a: (t.x1, t.y1),
                            b: (t.x2, t.y2),
                            radius: (t.width + next.width) / 2.0,
                        });
                    if straight_leg_is_clear_with(
                        cached_keepouts,
                        outline.as_ref(),
                        edge,
                        own_copper,
                        far,
                        target,
                    ) {
                        removed.push(next.clone());
                        return Some((removed, far, target, next.width, false));
                    }
                }
            }
        }
        removed.push(next.clone());
        node = far;
        previous = &next.id;
    }
    if let Some(hit) = short_hit {
        return Some(hit);
    }
    drag_sliding_neighbour_with(project, terminals, selected, trace, join, delta).map(
        |(old, far, target)| {
            let width = old.width;
            (vec![old], far, target, width, false)
        },
    )
}

/// When a dragged trace shrinks below `SHORT_SEGMENT` between two sliding chains,
/// collapse it into the single non-acute corner where both sliding lines meet.
#[allow(clippy::too_many_arguments)]
pub(super) fn try_collapse_short_middle(
    working: &mut Project,
    pads: &[BoardPad],
    terminals: &TerminalCopper<'_>,
    keepouts: &mut KeepoutCache,
    operations: &mut Vec<ChangeSetOperation>,
    output: &mut Vec<BoardTrace>,
    trace: &BoardTrace,
    left: &SlidingChain,
    right: &SlidingChain,
) -> bool {
    let Some(net) = trace.net_name.as_deref() else {
        return false;
    };
    let chain_dir = |chain: &SlidingChain| -> Option<(f64, f64)> {
        let d = (chain.2 .0 - chain.1 .0, chain.2 .1 - chain.1 .1);
        if d.0.hypot(d.1) > 1e-6 {
            return Some(d);
        }
        let last = chain.0.last()?;
        let (d1, d2) = (
            (last.x1 - chain.1 .0, last.y1 - chain.1 .1),
            (last.x2 - chain.1 .0, last.y2 - chain.1 .1),
        );
        if d1.0.hypot(d1.1) >= d2.0.hypot(d2.1) {
            Some(d1)
        } else {
            Some(d2)
        }
    };
    let (Some(lv), Some(rv)) = (chain_dir(left), chain_dir(right)) else {
        return false;
    };
    let cross = |a: (f64, f64), b: (f64, f64)| a.0 * b.1 - a.1 * b.0;
    let denom = cross(lv, rv);
    if denom.abs() <= 1e-8 * lv.0.hypot(lv.1) * rv.0.hypot(rv.1) {
        return false;
    }
    let delta_far = (right.1 .0 - left.1 .0, right.1 .1 - left.1 .1);
    let u = cross(delta_far, rv) / denom;
    let v = cross(delta_far, lv) / denom;
    if u <= 1e-6 || v <= 1e-6 {
        return false;
    }
    let corner = (left.1 .0 + u * lv.0, left.1 .1 + u * lv.1);
    let len_l = (corner.0 - left.1 .0).hypot(corner.1 - left.1 .1);
    let len_r = (corner.0 - right.1 .0).hypot(corner.1 - right.1 .1);
    if (len_l < SHORT_SEGMENT - 1e-6 && !terminals.segment_inside(left.1, corner))
        || (len_r < SHORT_SEGMENT - 1e-6 && !terminals.segment_inside(right.1, corner))
    {
        return false;
    }
    let non_acute = unit_vec(left.1 .0 - corner.0, left.1 .1 - corner.1)
        .zip(unit_vec(right.1 .0 - corner.0, right.1 .1 - corner.1))
        .is_some_and(|(a, b)| a.0 * b.0 + a.1 * b.1 <= 1e-3);
    if !non_acute {
        return false;
    }
    for old in left.0.iter().chain(right.0.iter()) {
        if !working.board.traces.iter().any(|t| t.id == old.id) {
            return false;
        }
    }
    let is_removed = |id: &str| {
        left.0.iter().any(|o| o.id == id) || right.0.iter().any(|o| o.id == id)
    };
    let outline = board_outline_polygon(&working.board);
    {
        let k1 = keepouts.get_or_collect(working, pads, net, &trace.layer, left.3);
        let edge1 = left.3 / 2.0 + working.design_rules.min_edge_clearance;
        let own1 = working
            .board
            .traces
            .iter()
            .filter(|t| !is_removed(&t.id) && t.layer == trace.layer && t.net_name.as_deref() == Some(net))
            .map(|t| OwnCopper {
                a: (t.x1, t.y1),
                b: (t.x2, t.y2),
                radius: (t.width + left.3) / 2.0,
            });
        if !straight_leg_is_clear_with(k1, outline.as_ref(), edge1, own1, left.1, corner) {
            return false;
        }
    }
    {
        let k2 = keepouts.get_or_collect(working, pads, net, &trace.layer, right.3);
        let edge2 = right.3 / 2.0 + working.design_rules.min_edge_clearance;
        let own2 = working
            .board
            .traces
            .iter()
            .filter(|t| !is_removed(&t.id) && t.layer == trace.layer && t.net_name.as_deref() == Some(net))
            .map(|t| OwnCopper {
                a: (t.x1, t.y1),
                b: (t.x2, t.y2),
                radius: (t.width + right.3) / 2.0,
            })
            .chain(std::iter::once(OwnCopper {
                a: left.1,
                b: corner,
                radius: (left.3 + right.3) / 2.0,
            }));
        if !straight_leg_is_clear_with(k2, outline.as_ref(), edge2, own2, right.1, corner) {
            return false;
        }
    }
    working.board.traces.retain(|t| !is_removed(&t.id));
    for old in left.0.iter().chain(right.0.iter()) {
        operations.push(ChangeSetOperation::RemoveTrace {
            trace_id: old.id.clone(),
        });
    }
    for ((a, b), width) in [((left.1, corner), left.3), ((right.1, corner), right.3)] {
        let leg = BoardTrace {
            bulge: 0.0,
            id: next_board_id(&working.board, "drag-trace"),
            layer: trace.layer.clone(),
            width,
            net_name: trace.net_name.clone(),
            x1: a.0,
            y1: a.1,
            x2: b.0,
            y2: b.1,
        };
        working.board.traces.push(leg.clone());
        operations.push(ChangeSetOperation::AddTrace { trace: leg.clone() });
        output.push(leg);
    }
    true
}
