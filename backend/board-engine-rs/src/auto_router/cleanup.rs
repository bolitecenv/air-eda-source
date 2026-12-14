//! Clearance-aware string pulling of scalar copper after routing. Work on physical
//! degree-two chains, never across a pad, via, branch, width or layer transition.
use crate::common::{connectivity::board_connectivity, drc::*, footprint::*, geometry::*};
use crate::ComponentFootprint;
use core_rs::{BoardTrace, Project};
use std::collections::{BTreeSet, HashMap};

mod contour;
mod joints;
mod polish;
pub(super) use joints::{align_joints, align_selected};
pub(super) use polish::{polish_completed, select_hdi_shortcuts, settle_hdi, smooth_hdi};

type Point = (f64, f64);
type Key = (u64, u64);
const EPS: f64 = 1e-6;
fn key(p: Point) -> Key {
    (
        if p.0 == 0.0 { 0 } else { p.0.to_bits() },
        if p.1 == 0.0 { 0 } else { p.1.to_bits() },
    )
}
fn ends(t: &BoardTrace) -> [Point; 2] {
    [(t.x1, t.y1), (t.x2, t.y2)]
}
fn length(points: &[Point]) -> f64 {
    points
        .windows(2)
        .map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1))
        .sum()
}
fn copper(layer: &str) -> bool {
    matches!(layer, "front_copper" | "back_copper")
        || (layer.starts_with("in") && layer.ends_with("_copper"))
}
pub(super) fn pad_on(p: &BoardPad, layer: &str) -> bool {
    p.plated
        || (p.side == "front" && layer == "front_copper")
        || (p.side == "back" && layer == "back_copper")
}

#[allow(clippy::too_many_arguments)]
pub(super) fn segment_clears_board(
    project: &Project,
    pads: &[BoardPad],
    traces: &[BoardTrace],
    graphics: &[BoardTrace],
    outline: Option<&Vec<[f64; 2]>>,
    layer: &str,
    net: Option<&str>,
    width: f64,
    a: Point,
    b: Point,
    ignore_trace: &dyn Fn(&str) -> bool,
) -> bool {
    let rules = &project.design_rules;
    // Reject distant copper before computing exact distances. The half
    // sum of pad dimensions bounds its radius at every rotation.
    let near = |p: Point, q: Point, r: f64| {
        p.0.max(q.0) >= a.0.min(b.0) - r
            && p.0.min(q.0) <= a.0.max(b.0) + r
            && p.1.max(q.1) >= a.1.min(b.1) - r
            && p.1.min(q.1) <= a.1.max(b.1) + r
    };
    !pads.iter().any(|p| {
        let center = (p.cx, p.cy);
        let radius = (p.w + p.h + width) / 2. + rules.pad_track_clearance(p.plated);
        near(center, center, radius)
            && p.net.as_deref() != net
            && pad_on(p, layer)
            && p.land().line_gap([a.0, a.1], [b.0, b.1], width)
                < rules.pad_track_clearance(p.plated) - EPS
    }) && !traces.iter().chain(graphics.iter()).any(|u| {
        let radius = (width + u.width) / 2. + rules.min_clearance;
        u.layer == layer
            && near((u.x1, u.y1), (u.x2, u.y2), radius)
            && !ignore_trace(&u.id)
            && u.net_name.as_deref() != net
            && segment_segment_distance(a, b, ends(u)[0], ends(u)[1])
                < width / 2.0 + u.width / 2.0 + rules.min_clearance - EPS
    }) && !project.board.vias.iter().any(|v| {
        v.connects_layer(layer)
            && v.net_name.as_deref() != net
            && point_segment_distance(v.x, v.y, a.0, a.1, b.0, b.1)
                < width / 2.0 + v.diameter_on(layer) / 2.0 + rules.min_via_track_clearance - EPS
    }) && outline.is_none_or(|o| {
        point_in_polygon(a.0, a.1, o)
            && point_in_polygon(b.0, b.1, o)
            && segment_polygon_boundary_distance(a, b, o)
                >= width / 2.0 + rules.min_edge_clearance - EPS
    })
}

/// Both orders of the shortest octilinear (0°/45°/90°) connection.
/// Never emits arbitrary-angle shortcuts or gratuitous 90° H+V elbows.
pub(super) fn shortcuts(a: Point, b: Point) -> Vec<Vec<Point>> {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    if dx.abs() < EPS || dy.abs() < EPS || (dx.abs() - dy.abs()).abs() < EPS {
        return vec![vec![a, b]];
    }
    let d = dx.abs().min(dy.abs());
    vec![
        vec![a, (a.0 + dx.signum() * d, a.1 + dy.signum() * d), b],
        vec![a, (b.0 - dx.signum() * d, b.1 - dy.signum() * d), b],
    ]
}

fn merge_collinear_points(pts: Vec<Point>) -> Vec<Point> {
    let mut out: Vec<Point> = Vec::with_capacity(pts.len());
    for p in pts {
        if let Some(&last) = out.last() {
            if (p.0 - last.0).hypot(p.1 - last.1) < EPS {
                continue;
            }
        }
        out.push(p);
    }
    let mut i = 1;
    while i + 1 < out.len() {
        let (px, py) = out[i - 1];
        let (cx, cy) = out[i];
        let (nx, ny) = out[i + 1];
        if (nx - px).hypot(ny - py) < EPS {
            out.remove(i + 1);
            out.remove(i);
            i = i.saturating_sub(1).max(1);
            continue;
        }
        let cross = (cx - px) * (ny - cy) - (cy - py) * (nx - cx);
        let scale = (cx - px).hypot(cy - py) * (nx - cx).hypot(ny - cy);
        if scale < EPS || cross.abs() < EPS * scale.max(1.0) {
            out.remove(i);
            i = i.saturating_sub(1).max(1);
        } else {
            i += 1;
        }
    }
    out
}

fn has_self_contact(pts: &[Point]) -> bool {
    if pts.len() < 4 {
        return false;
    }
    for i in 0..pts.len() - 1 {
        for j in i + 2..pts.len() - 1 {
            if segment_segment_distance(pts[i], pts[i + 1], pts[j], pts[j + 1]) < EPS {
                return true;
            }
        }
    }
    false
}

fn is_sharp_turn(u: (f64, f64), v: (f64, f64)) -> bool {
    let lu = u.0.hypot(u.1);
    let lv = v.0.hypot(v.1);
    lu >= EPS && lv >= EPS && (u.0 * v.0 + u.1 * v.1) / (lu * lv) <= 0.09
}

fn dir_bucket(a: Point, b: Point) -> usize {
    let dx = b.0 - a.0;
    let dy = b.1 - a.1;
    if dx.abs() < EPS && dy.abs() < EPS {
        return 0;
    }
    ((dy.atan2(dx) / std::f64::consts::FRAC_PI_4).round() as i32).rem_euclid(8) as usize
}

pub(super) fn project_onto_segment(p: Point, a: Point, b: Point) -> (f64, Point) {
    let dx = b.0 - a.0;
    let dy = b.1 - a.1;
    let len2 = dx * dx + dy * dy;
    if len2 <= EPS * EPS {
        return (0.0, a);
    }
    let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0);
    (t, (a.0 + t * dx, a.1 + t * dy))
}

fn segment_intersection_point(a: Point, b: Point, c: Point, d: Point) -> Option<Point> {
    let r = (b.0 - a.0, b.1 - a.1);
    let s = (d.0 - c.0, d.1 - c.1);
    let denom = r.0 * s.1 - r.1 * s.0;
    if denom.abs() <= EPS * (r.0.hypot(r.1) * s.0.hypot(s.1)).max(1.0) {
        return None;
    }
    let ca = (c.0 - a.0, c.1 - a.1);
    let t = (ca.0 * s.1 - ca.1 * s.0) / denom;
    let u = (ca.0 * r.1 - ca.1 * r.0) / denom;
    if (-EPS..=1.0 + EPS).contains(&t) && (-EPS..=1.0 + EPS).contains(&u) {
        let t = t.clamp(0.0, 1.0);
        Some((a.0 + t * r.0, a.1 + t * r.1))
    } else {
        None
    }
}

/// Replace sharp 90° corners (both pure H+V bends and 45°+45° V-notch
/// triangles) and acute (<85°) hairpins with clearance-checked 45° chamfers,
/// flat bypasses, or smooth 45°-ortho-45° trapezoids. Always preserves exact
/// endpoints and octilinear headings.
fn chamfer_right_angles(
    points: &[Point],
    trace_width: f64,
    clear: impl Fn(Point, Point) -> bool,
) -> Vec<Point> {
    let mut pts = merge_collinear_points(points.to_vec());
    if pts.len() < 3 {
        return pts;
    }
    let max_bevel = (trace_width * 2.5).max(4.0);
    for _pass in 0..4 {
        let mut changed = false;
        let mut i = 1;
        while i + 1 < pts.len() {
            let prev = pts[i - 1];
            let curr = pts[i];
            let next = pts[i + 1];
            let (ux, uy) = (curr.0 - prev.0, curr.1 - prev.1);
            let (vx, vy) = (next.0 - curr.0, next.1 - curr.1);
            let lu = ux.hypot(uy);
            let lv = vx.hypot(vy);
            if lu < EPS || lv < EPS {
                i += 1;
                continue;
            }
            let cos_turn = (ux * vx + uy * vy) / (lu * lv);
            // Gentle bends (<= 85° heading change, e.g. 45° miters) are already clean.
            if cos_turn > 0.09 {
                i += 1;
                continue;
            }
            let min_leg = lu.min(lv);
            let mut applied = false;

            if cos_turn >= -0.09 {
                // ~90° bend: either a 45°+45° V-notch or a pure H+V corner.
                let u_diag = ux.abs() > EPS
                    && uy.abs() > EPS
                    && (ux.abs() - uy.abs()).abs() < 1e-3 * lu.max(1.0);
                let v_diag = vx.abs() > EPS
                    && vy.abs() > EPS
                    && (vx.abs() - vy.abs()).abs() < 1e-3 * lv.max(1.0);
                let u_ortho = ux.abs() < 1e-3 * lu.max(1.0) || uy.abs() < 1e-3 * lu.max(1.0);
                let v_ortho = vx.abs() < 1e-3 * lv.max(1.0) || vy.abs() < 1e-3 * lv.max(1.0);

                if (u_diag && v_diag) || (u_ortho && v_ortho) {
                    let mut candidates: Vec<f64> = Vec::new();
                    if u_diag && v_diag {
                        // V-notch triangle: try full flattening first, then
                        // progressively shallower 45°-ortho-45° trapezoids.
                        for &frac in &[1.0, 0.75, 0.5, 0.35, 0.25] {
                            candidates.push(min_leg * frac);
                        }
                    } else if min_leg <= max_bevel {
                        // Tiny H+V jog: collapsing the full short leg removes
                        // the 90° corner with zero extra segments.
                        for &frac in &[1.0, 0.75, 0.5] {
                            candidates.push(min_leg * frac);
                        }
                        for &fixed in &[1.5, 1.0, 0.5] {
                            if fixed < min_leg - 0.1 {
                                candidates.push(fixed);
                            }
                        }
                    } else {
                        let target = max_bevel.min(min_leg * 0.45);
                        for &frac in &[1.0, 0.75, 0.5] {
                            candidates.push(target * frac);
                        }
                        for &fixed in &[2.0, 1.5, 1.0, 0.5] {
                            if fixed < target - 0.1 {
                                candidates.push(fixed);
                            }
                        }
                    }

                    for d in candidates {
                        if d < 0.25 || d > min_leg + EPS {
                            continue;
                        }
                        let q1 = if (d - lu).abs() < EPS {
                            prev
                        } else {
                            (curr.0 - ux / lu * d, curr.1 - uy / lu * d)
                        };
                        let q2 = if (d - lv).abs() < EPS {
                            next
                        } else {
                            (curr.0 + vx / lv * d, curr.1 + vy / lv * d)
                        };
                        let bevel_len = (q2.0 - q1.0).hypot(q2.1 - q1.1);
                        let rem1 = (q1.0 - prev.0).hypot(q1.1 - prev.1);
                        let rem2 = (next.0 - q2.0).hypot(next.1 - q2.1);
                        // Avoid introducing new sub-0.3 mm segments (DFM_SHORT_SEGMENT)
                        // unless collapsing an already-short two-leg V-notch.
                        if (rem1 >= EPS && rem1 < 3.0 - EPS)
                            || (rem2 >= EPS && rem2 < 3.0 - EPS)
                            || (bevel_len < 3.0 - EPS
                                && !(rem1 < EPS && rem2 < EPS && lu < 3.0 - EPS && lv < 3.0 - EPS))
                        {
                            continue;
                        }
                        if bevel_len < 0.25 || !clear(q1, q2) {
                            continue;
                        }
                        let mut cand = Vec::with_capacity(pts.len() + 1);
                        cand.extend_from_slice(&pts[..i]);
                        if (q1.0 - prev.0).hypot(q1.1 - prev.1) >= EPS {
                            cand.push(q1);
                        }
                        if (q2.0 - next.0).hypot(q2.1 - next.1) >= EPS {
                            cand.push(q2);
                        }
                        cand.extend_from_slice(&pts[i + 1..]);
                        let cand = merge_collinear_points(cand);
                        if !has_self_contact(&cand) && cand != pts {
                            pts = cand;
                            changed = true;
                            applied = true;
                            break;
                        }
                    }
                }
            } else {
                // Acute hairpin (<85° interior angle): try octilinear shortcut
                // from prev -> next, then truncated chords across the apex.
                let old_pair_len = lu + lv;
                'hairpin: for &frac in &[1.0, 0.75, 0.5, 0.35] {
                    let d = min_leg * frac;
                    if d < 0.25 {
                        continue;
                    }
                    let q1 = if (d - lu).abs() < EPS {
                        prev
                    } else {
                        (curr.0 - ux / lu * d, curr.1 - uy / lu * d)
                    };
                    let q2 = if (d - lv).abs() < EPS {
                        next
                    } else {
                        (curr.0 + vx / lv * d, curr.1 + vy / lv * d)
                    };
                    for path in shortcuts(q1, q2) {
                        if path.windows(2).any(|w| {
                            (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1) < 0.25 || !clear(w[0], w[1])
                        }) {
                            continue;
                        }
                        let mut cand = Vec::with_capacity(pts.len() + 2);
                        cand.extend_from_slice(&pts[..i]);
                        if (q1.0 - prev.0).hypot(q1.1 - prev.1) >= EPS {
                            cand.push(q1);
                        }
                        for &mid in &path[1..path.len() - 1] {
                            cand.push(mid);
                        }
                        if (q2.0 - next.0).hypot(q2.1 - next.1) >= EPS {
                            cand.push(q2);
                        }
                        cand.extend_from_slice(&pts[i + 1..]);
                        let cand = merge_collinear_points(cand);
                        let new_len = length(&cand);
                        if new_len < length(&pts) - EPS
                            && length(&path) < old_pair_len - EPS
                            && !has_self_contact(&cand)
                            && cand != pts
                        {
                            pts = cand;
                            changed = true;
                            applied = true;
                            break 'hairpin;
                        }
                    }
                }
            }

            if !applied {
                i += 1;
            }
        }
        if !changed {
            break;
        }
    }
    pts
}

#[derive(Clone)]
struct PullState {
    sharp: usize,
    segs: usize,
    wire: f64,
    prev_i: usize,
    prev_d: usize,
    last_vec: (f64, f64),
    path: Vec<Point>,
}

fn pull_better(cand: &PullState, cur: &PullState) -> bool {
    (cand.sharp, cand.segs) < (cur.sharp, cur.segs)
        || ((cand.sharp, cand.segs) == (cur.sharp, cur.segs) && cand.wire < cur.wire - EPS)
}

/// Count opposite turns separated by at most 1 mm. Use signed cross
/// products so the result is independent of the chain's orientation.
fn short_jogs(points: &[Point]) -> usize {
    let turn = |a: Point, b: Point, c: Point| (b.0 - a.0) * (c.1 - b.1) - (b.1 - a.1) * (c.0 - b.0);
    points
        .windows(4)
        .filter(|w| {
            length(&w[1..3]) <= 10.0 + EPS && turn(w[0], w[1], w[2]) * turn(w[1], w[2], w[3]) < -EPS
        })
        .count()
}

/// Reconsider up to six adjacent legs around a short jog. Keep a change only if it
/// removes a short jog without adding bends, sharp corners or wire length.
fn relax_jogs(mut pts: Vec<Point>, clear: &impl Fn(Point, Point) -> bool) -> Vec<Point> {
    let sharp = |p: &[Point]| {
        p.windows(3)
            .filter(|w| {
                is_sharp_turn(
                    (w[1].0 - w[0].0, w[1].1 - w[0].1),
                    (w[2].0 - w[1].0, w[2].1 - w[1].1),
                )
            })
            .count()
    };
    let mut jogs = short_jogs(&pts);
    let mut start = 0;
    while jogs > 0 && start + 2 < pts.len() {
        let last = (start + 6).min(pts.len() - 1);
        // Pulling one corner in isolation can just move a jog to its
        // neighbour. Compare whole chains, including both boundary turns.
        'span: for end in (start + 2..=last).rev() {
            let span = &pts[start..=end];
            if short_jogs(&pts[start.saturating_sub(2)..=(end + 2).min(pts.len() - 1)]) == 0 {
                break;
            }
            let options = shortcuts(pts[start], pts[end]).into_iter()
                .chain(std::iter::once_with(|| split_transition(span, clear)).flatten());
            for path in options {
                if path.windows(2).any(|w| length(w) < 3.0 - EPS)
                    || length(&path) > length(span) + EPS
                {
                    continue;
                }
                let mut candidate = pts.clone();
                candidate.splice(start..=end, path);
                let candidate = merge_collinear_points(candidate);
                let count = short_jogs(&candidate);
                if count < jogs
                    && candidate.len() >= 2
                    && sharp(&candidate) <= sharp(&pts)
                    && candidate.first() == pts.first()
                    && candidate.last() == pts.last()
                    && !has_self_contact(&candidate)
                    && candidate.windows(2).all(|w| {
                        pts.windows(2).any(|old| old == w)
                            || (length(w) >= 3.0 - EPS && clear(w[0], w[1]))
                    })
                {
                    pts = candidate;
                    jogs = count;
                    break 'span;
                }
            }
        }
        start += 1;
    }
    pts
}

/// Try shifting a 45° transition away from both endpoints. A pair of
/// obstacles can block both shortest one-bend paths while leaving the
/// middle clear. Try both axis-diagonal-axis and diagonal-axis-diagonal.
fn split_transition(points: &[Point], clear: &impl Fn(Point, Point) -> bool) -> Option<Vec<Point>> {
    if points.len() < 4 || (points.len() == 4 && short_jogs(points) == 0) {
        return None;
    }
    let a = points[0];
    let b = *points.last()?;
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let d = dx.abs().min(dy.abs());
    let diagonal = (dx.signum() * d, dy.signum() * d);
    let axis = (dx - diagonal.0, dy - diagonal.1);
    for (outer, mid) in [(axis, diagonal), (diagonal, axis)] {
        // Do not replace one staircase with another short reverse bend.
        if mid.0.hypot(mid.1) <= 10.0 || outer.0.hypot(outer.1) < 6.0 {
            continue;
        }
        for fraction in [0.5, 0.25, 0.75, 0.125, 0.875, 0.375, 0.625] {
            let first = (a.0 + fraction * outer.0, a.1 + fraction * outer.1);
            let last = (first.0 + mid.0, first.1 + mid.1);
            let candidate = [a, first, last, b];
            if length(&candidate) <= length(points) + EPS
                && candidate
                    .windows(2)
                    .all(|w| length(w) >= 3.0 - EPS && clear(w[0], w[1]))
            {
                return Some(candidate.to_vec());
            }
        }
    }
    None
}

fn pull(points: &[Point], clear: impl Fn(Point, Point) -> bool) -> Vec<Point> {
    let n = points.len();
    if n < 3 {
        return points.to_vec();
    }
    let mut lengths = vec![0.0; n];
    for i in 1..n {
        lengths[i] = lengths[i - 1] + length(&points[i - 1..=i]);
    }
    let mut best: Vec<[Option<PullState>; 8]> = vec![std::array::from_fn(|_| None); n];
    let try_push = |best: &mut Vec<[Option<PullState>; 8]>, i: usize, j: usize, path: Vec<Point>| {
        let m = path.len();
        let len = length(&path);
        let first_vec = (path[1].0 - path[0].0, path[1].1 - path[0].1);
        let last_vec = (path[m - 1].0 - path[m - 2].0, path[m - 1].1 - path[m - 2].1);
        let out_d = dir_bucket(path[m - 2], path[m - 1]);
        if i == 0 {
            let cand = PullState {
                sharp: 0,
                segs: m - 1,
                wire: len,
                prev_i: 0,
                prev_d: 0,
                last_vec,
                path,
            };
            let slot = &mut best[j][out_d];
            if slot.as_ref().is_none_or(|cur| pull_better(&cand, cur)) {
                *slot = Some(cand);
            }
            return;
        }
        for prev_d in 0..8 {
            let Some(prev) = best[i][prev_d].as_ref() else {
                continue;
            };
            let turn_sharp = usize::from(is_sharp_turn(prev.last_vec, first_vec));
            let cand = PullState {
                sharp: prev.sharp + turn_sharp,
                segs: prev.segs + m - 1,
                wire: prev.wire + len,
                prev_i: i,
                prev_d,
                last_vec,
                path: path.clone(),
            };
            let slot = &mut best[j][out_d];
            if slot.as_ref().is_none_or(|cur| pull_better(&cand, cur)) {
                *slot = Some(cand);
            }
        }
    };

    for j in 1..n {
        // An unchanged edge is always a valid fallback, including a necessary
        // fine-pitch neck. New shortcuts cannot introduce sub-0.3 mm fragments.
        try_push(&mut best, j - 1, j, points[j - 1..=j].to_vec());
        for i in j.saturating_sub(64)..j - 1 {
            for path in shortcuts(points[i], points[j]) {
                let len = length(&path);
                if len > lengths[j] - lengths[i] + EPS {
                    continue;
                }
                if path
                    .windows(2)
                    .any(|w| length(w) < 3.0 - EPS || !clear(w[0], w[1]))
                {
                    continue;
                }
                try_push(&mut best, i, j, path);
            }
        }
    }

    let (mut best_d, _) = (0..8)
        .filter_map(|d| best[n - 1][d].as_ref().map(|s| (d, s)))
        .min_by(|(_, a), (_, b)| {
            if pull_better(a, b) {
                std::cmp::Ordering::Less
            } else if pull_better(b, a) {
                std::cmp::Ordering::Greater
            } else {
                std::cmp::Ordering::Equal
            }
        })
        .expect("populated end state");
    let mut chunks = vec![];
    let mut j = n - 1;
    while j > 0 {
        let state = best[j][best_d].as_ref().expect("valid backpointer");
        chunks.push(state.path.clone());
        let next_i = state.prev_i;
        let next_d = state.prev_d;
        j = next_i;
        best_d = next_d;
    }
    let mut result = vec![points[0]];
    for chunk in chunks.into_iter().rev() {
        result.extend_from_slice(&chunk[1..]);
    }
    if let Some(shorter) = split_transition(&result, &clear) {
        return shorter;
    }
    // Never count retraced copper as useful routing or create a self-contact.
    for i in 0..result.len() - 1 {
        for j in i + 2..result.len() - 1 {
            if segment_segment_distance(result[i], result[i + 1], result[j], result[j + 1]) < EPS {
                return points.to_vec();
            }
        }
    }
    relax_jogs(result, &clear)
}

/// IDs explicitly identify newly generated copper; retained/manual tracks are
/// obstacles only. Length-tuned nets and saved pair members are left intact.
/// Return the original geometry unless whole-board DRC and connectivity agree.
pub fn cleanup_routes(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    eligible: &BTreeSet<String>,
    length_nets: &BTreeSet<String>,
) -> Vec<BoardTrace> {
    cleanup_impl(project, library, eligible, length_nets, false)
}

/// Generate edits together. The caller rechecks all pad partitions, refilled
/// planes and physical issues before committing any change.
pub(super) fn propose_dense_cleanup(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    eligible: &BTreeSet<String>,
    length_nets: &BTreeSet<String>,
) -> Vec<BoardTrace> {
    cleanup_impl(project, library, eligible, length_nets, true)
}

fn cleanup_impl(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    eligible: &BTreeSet<String>,
    length_nets: &BTreeSet<String>,
    batch: bool,
) -> Vec<BoardTrace> {
    if project
        .board
        .parts
        .iter()
        .any(|p| resolve_part_geometry(&p.footprint_ref, library).is_none())
    {
        return project.board.traces.clone();
    }
    let pads = resolve_board_pads(project, library);
    let regions = crate::common::pour_geometry::resolved_copper_regions(project, library);
    let graphics = crate::common::copper_graphics::resolved(project, library);
    let outline = board_outline_polygon(&project.board);
    let mut excluded = length_nets.clone();
    for pair in &project.board.diff_pair_constraints {
        excluded.insert(pair.plus_net.clone());
        excluded.insert(pair.minus_net.clone());
    }
    let original = &project.board.traces;
    let mut traces = original.clone();
    let mut adjacency: HashMap<(String, String, Key), Vec<usize>> = HashMap::new();
    for (i, t) in original
        .iter()
        .enumerate()
        .filter(|(_, t)| copper(&t.layer) && t.net_name.is_some())
    {
        for p in ends(t) {
            adjacency
                .entry((t.net_name.clone().unwrap(), t.layer.clone(), key(p)))
                .or_default()
                .push(i);
        }
    }
    let allowed = |i: usize| {
        eligible.contains(&original[i].id)
            && original[i]
                .net_name
                .as_ref()
                .is_some_and(|n| !excluded.contains(n))
            && copper(&original[i].layer)
    };
    let mut neighbors = vec![[None; 2]; original.len()];
    for (i, t) in original.iter().enumerate().filter(|(i, _)| allowed(*i)) {
        let net = t.net_name.as_ref().unwrap();
        for (side, p) in ends(t).into_iter().enumerate() {
            let incident = &adjacency[&(net.clone(), t.layer.clone(), key(p))];
            if incident.len() != 2 {
                continue;
            }
            let other = *incident.iter().find(|&&j| j != i).unwrap();
            if !allowed(other) || original[other].width != t.width {
                continue;
            }
            // Fix terminal contacts. Same-net body contacts are checked after
            // extracting the chain, so a wide crank touching its own copper
            // is not mistaken for a branch that must be kept.
            let protected = |a: Point, b: Point| {
                pads.iter().any(|pad| {
                    pad.net == t.net_name
                        && pad_on(pad, &t.layer)
                        && pad.land().line_gap([a.0, a.1], [b.0, b.1], t.width) <= EPS
                        && (pad.land().point_sdf(p.0, p.1) <= t.width / 2.0 + 0.6
                            || (pad.land().point_sdf(a.0, a.1) > t.width / 2.0 + 0.6
                                && pad.land().point_sdf(b.0, b.1) > t.width / 2.0 + 0.6))
                }) || project.board.vias.iter().any(|v| {
                    v.net_name == t.net_name
                        && point_segment_distance(v.x, v.y, a.0, a.1, b.0, b.1)
                            <= v.diameter / 2.0 + t.width / 2.0 + EPS
                        // Anchor the actual layer-change point, not every bend
                        // inside the annulus/track contact radius. Nearby bends
                        // can move; the contact-witness and refill-aware gates
                        // below still require the barrel to remain connected.
                        && ((p.0 - v.x).hypot(p.1 - v.y) <= EPS
                            || ends(t).iter().all(|q| {
                                (q.0 - v.x).hypot(q.1 - v.y)
                                    > v.diameter / 2.0 + t.width / 2.0 + EPS
                            }))
                })
            };
            if !protected(ends(t)[0], ends(t)[1]) {
                neighbors[i][side] = Some(other);
            }
        }
    }
    // Links must be reciprocal; one side may detect a protected interior touch.
    let links = neighbors.clone();
    for (i, ns) in neighbors.iter_mut().enumerate() {
        for n in ns {
            if n.is_some_and(|j| !links[j].contains(&Some(i))) {
                *n = None;
            }
        }
    }
    let mut visited = BTreeSet::new();
    let mut removed = BTreeSet::new();
    let mut chain_edits: Vec<(Vec<String>, Vec<BoardTrace>)> = Vec::new();
    let mut used_ids: BTreeSet<_> = original
        .iter()
        .map(|t| t.id.clone())
        .chain(project.board.vias.iter().map(|v| v.id.clone()))
        .chain(project.board.zones.iter().map(|z| z.id.clone()))
        .chain(project.board.parts.iter().map(|p| p.id.clone()))
        .chain(project.board.copper_graphics.iter().map(|g| g.id.clone()))
        .collect();
    let mut serial = 0;
    let baseline_connectivity = board_connectivity(project, library);
    for start in 0..original.len() {
        if !allowed(start)
            || visited.contains(&start)
            || neighbors[start].iter().all(Option::is_some)
        {
            continue;
        }
        let start_side = if neighbors[start][0].is_none() { 0 } else { 1 };
        let mut points = vec![ends(&original[start])[start_side]];
        let mut chain = vec![];
        let (mut current, mut side) = (start, start_side);
        loop {
            if !visited.insert(current) {
                break;
            }
            chain.push(current);
            let end = ends(&original[current])[1 - side];
            points.push(end);
            let Some(next) = neighbors[current][1 - side] else {
                break;
            };
            side = if key(ends(&original[next])[0]) == key(end) {
                0
            } else {
                1
            };
            current = next;
        }
        if chain.len() < 2 {
            continue;
        }
        let t = &original[start];
        let clear = |a: Point, b: Point| {
            segment_clears_board(
                &project,
                &pads,
                &traces,
                &graphics,
                outline.as_ref(),
                &t.layer,
                t.net_name.as_deref(),
                t.width,
                a,
                b,
                &|id| removed.contains(id),
            )
        };
        let old: Vec<_> = chain.iter().map(|&i| &original[i]).collect();
        let old_id_set: BTreeSet<&str> = old.iter().map(|u| u.id.as_str()).collect();
        let first_pt = points[0];
        let last_pt = *points.last().unwrap();
        // Pin any mid-segment contact with a same-net via, branch trace, or pad so
        // pulling simplifies the sawtooth sub-spans on either side instead of
        // pulling straight off the interior junction and failing loses_via/changes_branch.
        let mut pins_per_seg: Vec<Vec<(f64, Point)>> = vec![Vec::new(); points.len() - 1];
        for v in &project.board.vias {
            if v.net_name != t.net_name {
                continue;
            }
            let via_reach = v.diameter / 2.0 + t.width / 2.0 + EPS;
            if (v.x - first_pt.0).hypot(v.y - first_pt.1) <= via_reach
                || (v.x - last_pt.0).hypot(v.y - last_pt.1) <= via_reach
            {
                continue;
            }
            let mut best: Option<(usize, f64, f64, Point)> = None;
            for (seg_idx, seg) in points.windows(2).enumerate() {
                let (a, b) = (seg[0], seg[1]);
                let d = point_segment_distance(v.x, v.y, a.0, a.1, b.0, b.1);
                if d <= via_reach
                    && (a.0 - v.x)
                        .hypot(a.1 - v.y)
                        .max((b.0 - v.x).hypot(b.1 - v.y))
                        + t.width / 2.0
                        >= v.drill / 2.0 - EPS
                    && best.is_none_or(|(_, bd, _, _)| d < bd)
                {
                    let (tp, proj) = project_onto_segment((v.x, v.y), a, b);
                    best = Some((seg_idx, d, tp, proj));
                }
            }
            if let Some((seg_idx, _, tp, proj)) = best {
                pins_per_seg[seg_idx].push((tp, proj));
            }
        }
        for pad in &pads {
            if pad.net != t.net_name || !pad_on(pad, &t.layer) {
                continue;
            }
            if pad.land().point_sdf(first_pt.0, first_pt.1) <= t.width / 2.0 + 0.6
                || pad.land().point_sdf(last_pt.0, last_pt.1) <= t.width / 2.0 + 0.6
            {
                continue;
            }
            let mut best: Option<(usize, f64, f64, Point)> = None;
            for (seg_idx, seg) in points.windows(2).enumerate() {
                let (a, b) = (seg[0], seg[1]);
                if pad.land().line_gap([a.0, a.1], [b.0, b.1], t.width) <= EPS {
                    let d = point_segment_distance(pad.cx, pad.cy, a.0, a.1, b.0, b.1);
                    if best.is_none_or(|(_, bd, _, _)| d < bd) {
                        let (tp, proj) = project_onto_segment((pad.cx, pad.cy), a, b);
                        best = Some((seg_idx, d, tp, proj));
                    }
                }
            }
            if let Some((seg_idx, _, tp, proj)) = best {
                pins_per_seg[seg_idx].push((tp, proj));
            }
        }
        for u in &traces {
            if removed.contains(&u.id)
                || old_id_set.contains(u.id.as_str())
                || u.net_name != t.net_name
                || u.layer != t.layer
            {
                continue;
            }
            let [u0, u1] = ends(u);
            let tol = (u.width + t.width) / 2.0 + EPS;
            for &ue in &[u0, u1] {
                if (ue.0 - first_pt.0).hypot(ue.1 - first_pt.1) <= EPS
                    || (ue.0 - last_pt.0).hypot(ue.1 - last_pt.1) <= EPS
                {
                    continue;
                }
                let mut best: Option<(usize, f64, f64, Point)> = None;
                for (seg_idx, seg) in points.windows(2).enumerate() {
                    let (a, b) = (seg[0], seg[1]);
                    let d = point_segment_distance(ue.0, ue.1, a.0, a.1, b.0, b.1);
                    if d <= tol && best.is_none_or(|(_, bd, _, _)| d < bd) {
                        let (tp, proj) = project_onto_segment(ue, a, b);
                        best = Some((seg_idx, d, tp, proj));
                    }
                }
                if let Some((seg_idx, _, tp, proj)) = best {
                    pins_per_seg[seg_idx].push((tp, proj));
                }
            }
            for (seg_idx, seg) in points.windows(2).enumerate() {
                let (a, b) = (seg[0], seg[1]);
                let u0_at_end =
                    (u0.0 - a.0).hypot(u0.1 - a.1) <= EPS || (u0.0 - b.0).hypot(u0.1 - b.1) <= EPS;
                let u1_at_end =
                    (u1.0 - a.0).hypot(u1.1 - a.1) <= EPS || (u1.0 - b.0).hypot(u1.1 - b.1) <= EPS;
                if !u0_at_end && !u1_at_end {
                    if let Some(ix) = segment_intersection_point(a, b, u0, u1) {
                        pins_per_seg[seg_idx].push(project_onto_segment(ix, a, b));
                    }
                }
            }
        }
        let mut expanded_pts: Vec<Point> = vec![points[0]];
        let mut pinned_indices: Vec<usize> = vec![0];
        for (seg_idx, seg) in points.windows(2).enumerate() {
            let (a, b) = (seg[0], seg[1]);
            let a_idx = expanded_pts.len() - 1;
            let interior_pins = &mut pins_per_seg[seg_idx];
            interior_pins
                .sort_by(|x, y| x.0.partial_cmp(&y.0).unwrap_or(std::cmp::Ordering::Equal));
            let mut pin_b = false;
            for &(_, proj) in interior_pins.iter() {
                if (proj.0 - a.0).hypot(proj.1 - a.1) <= EPS {
                    pinned_indices.push(a_idx);
                } else if (proj.0 - b.0).hypot(proj.1 - b.1) <= EPS {
                    pin_b = true;
                } else if expanded_pts
                    .last()
                    .is_some_and(|last| (proj.0 - last.0).hypot(proj.1 - last.1) > EPS)
                {
                    expanded_pts.push(proj);
                    pinned_indices.push(expanded_pts.len() - 1);
                }
            }
            expanded_pts.push(b);
            if pin_b {
                pinned_indices.push(expanded_pts.len() - 1);
            }
        }
        pinned_indices.push(expanded_pts.len() - 1);
        pinned_indices.sort_unstable();
        pinned_indices.dedup();

        let validate_pts = |cand_pts: &[Point]| -> Option<Vec<BoardTrace>> {
            if cand_pts.len() < 2 || has_self_contact(cand_pts) {
                return None;
            }
            let replacement: Vec<_> = cand_pts
                .windows(2)
                .map(|w| BoardTrace {
                    x1: w[0].0,
                    y1: w[0].1,
                    x2: w[1].0,
                    y2: w[1].1,
                    ..t.clone()
                })
                .collect();
            // Degree-two endpoints alone do not describe a poured net: a trace
            // body can be the only bridge to a land, barrel, other track or island.
            // Preserve every such contact witness before shortening this chain.
            let loses_contact = |touch: &dyn Fn(&BoardTrace) -> bool| {
                old.iter().any(|u| touch(u)) && !replacement.iter().any(touch)
            };
            let loses_pad = pads
                .iter()
                .filter(|p| p.net == t.net_name && pad_on(p, &t.layer))
                .any(|p| {
                    loses_contact(&|u| p.land().line_gap([u.x1, u.y1], [u.x2, u.y2], u.width) <= EPS)
                });
            let loses_via = project
                .board
                .vias
                .iter()
                .filter(|v| v.net_name == t.net_name)
                .any(|v| {
                    loses_contact(&|u| {
                        point_segment_distance(v.x, v.y, u.x1, u.y1, u.x2, u.y2)
                            <= (v.diameter + u.width) / 2.0 + EPS
                            && (u.x1 - v.x)
                                .hypot(u.y1 - v.y)
                                .max((u.x2 - v.x).hypot(u.y2 - v.y))
                                + u.width / 2.0
                                >= v.drill / 2.0 - EPS
                    })
                });
            let changes_branch = traces
                .iter()
                .filter(|u| {
                    u.net_name == t.net_name
                        && u.layer == t.layer
                        && !removed.contains(&u.id)
                        && !old_id_set.contains(u.id.as_str())
                })
                .any(|u| {
                    let touch = |v: &BoardTrace| {
                        segment_segment_distance(ends(u)[0], ends(u)[1], ends(v)[0], ends(v)[1])
                            <= (u.width + v.width) / 2.0 + EPS
                    };
                    old.iter().any(|v| touch(v)) != replacement.iter().any(touch)
                });
            let loses_plane = regions
                .iter()
                .filter(|r| Some(&r.net_name) == t.net_name.as_ref() && r.layer == t.layer)
                .any(|r| loses_contact(&|u| r.contacts_trace(u)));
            if loses_pad || loses_via || changes_branch || loses_plane {
                return None;
            }
            if batch {
                return Some(replacement);
            }
            // Refill-aware connectivity is authoritative. Even shortening a foreign
            // track can alter a thermal spoke/island when pours are regenerated;
            // cached contact witnesses cannot prove those resulting connections.
            let mut scratch = project.clone();
            scratch.board.traces = traces
                .iter()
                .filter(|u| !removed.contains(&u.id) && !old_id_set.contains(u.id.as_str()))
                .cloned()
                .chain(replacement.iter().cloned())
                .collect();
            let progress = board_connectivity(&scratch, library);
            if baseline_connectivity.nets.iter().any(|n| {
                !progress.nets.iter().any(|m| {
                    m.net_name == n.net_name
                        && m.required_segments == n.required_segments
                        && m.connected_segments >= n.connected_segments
                })
            }) {
                return None;
            }
            Some(replacement)
        };

        let clean_span = |sub: &[Point]| -> Vec<Point> {
            let pulled = pull(sub, &clear);
            let chamfered = chamfer_right_angles(&pulled, t.width, &clear);
            if chamfered != pulled {
                pull(&chamfered, &clear)
            } else {
                chamfered
            }
        };

        let accepted_replacement = if pinned_indices.len() == 2 {
            let cleaned_pts = clean_span(&points);
            // A tangent changes the directions at both ends. Do not optimize
            // pinned subspans independently: the turn across a pin may form
            // a short zigzag even if both subspans are smooth in isolation.
            let tightened = if cleaned_pts.len() >= 4 {
                let lines = contour::Contours::near_chain(
                    project, &pads, &traces, &graphics, &removed, t, &points,
                );
                let net = t.net_name.as_ref().unwrap();
                let mut trial = lines.simplify(cleaned_pts.clone(), &clear);
                // Keep branches, via centres and constrained power paths fixed.
                if short_jogs(&trial) > 0
                    && !project
                        .board
                        .power_paths
                        .iter()
                        .any(|p| p.nets.contains(net))
                {
                    for _ in 0..2 {
                        let end = trial[0];
                        if adjacency
                            .get(&(net.clone(), t.layer.clone(), key(end)))
                            .is_some_and(|v| v.len() == 1)
                            && !project.board.vias.iter().any(|v| {
                                v.net_name == t.net_name
                                    && (v.x - end.0).hypot(v.y - end.1)
                                        <= (v.diameter + t.width) / 2. + EPS
                            })
                        {
                            if let Some(pad) = pads.iter().find(|p| {
                                p.net == t.net_name
                                    && pad_on(p, &t.layer)
                                    && !p.plated
                                    && p.land().point_sdf(end.0, end.1) <= EPS
                            }) {
                                trial = contour::Contours::escape(trial, pad, t.width, &clear);
                            }
                        }
                        trial.reverse();
                    }
                }
                if trial != cleaned_pts
                    && trial != points
                    && contour::joins_are_smooth(&cleaned_pts, &trial, |point| {
                        let mut incident = traces.iter().filter(|u| {
                            u.net_name == t.net_name
                                && u.layer == t.layer
                                && ends(u).contains(&point)
                                && !old_id_set.contains(u.id.as_str())
                                && !removed.contains(&u.id)
                        });
                        let [a, b] = ends(incident.next()?);
                        incident
                            .next()
                            .is_none()
                            .then_some(if a == point { b } else { a })
                    })
                {
                    validate_pts(&trial)
                } else {
                    None
                }
            } else {
                None
            };
            // Retry the ordinary pull if a tangent loses a contact or refill.
            tightened.or_else(|| {
                if cleaned_pts == points {
                    None
                } else {
                    validate_pts(&cleaned_pts)
                }
            })
        } else {
            let num_subs = pinned_indices.len() - 1;
            let orig_subs: Vec<&[Point]> = pinned_indices
                .windows(2)
                .map(|w| &expanded_pts[w[0]..=w[1]])
                .collect();
            let cleaned_subs: Vec<Vec<Point>> = orig_subs
                .iter()
                .map(|sub| {
                    let has_short = sub
                        .windows(2)
                        .any(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1) < 3.0 - EPS);
                    if sub.len() >= 4 || has_short {
                        clean_span(sub)
                    } else {
                        sub.to_vec()
                    }
                })
                .collect();
            let assemble = |mask: &[bool]| -> Vec<Point> {
                let mut joined: Vec<Point> = Vec::new();
                for (r, &use_cleaned) in mask.iter().enumerate() {
                    let slice: &[Point] = if use_cleaned {
                        &cleaned_subs[r]
                    } else {
                        orig_subs[r]
                    };
                    if joined.is_empty() {
                        joined.extend_from_slice(slice);
                    } else if slice.len() > 1 {
                        joined.extend_from_slice(&slice[1..]);
                    }
                }
                merge_collinear_points(joined)
            };
            let all_mask = vec![true; num_subs];
            let all_pts = assemble(&all_mask);
            if all_pts != points {
                if let Some(rep) = validate_pts(&all_pts) {
                    Some(rep)
                } else {
                    let mut best_mask = vec![false; num_subs];
                    let mut best_rep = None;
                    for r in 0..num_subs {
                        if cleaned_subs[r] == orig_subs[r] {
                            continue;
                        }
                        let mut trial_mask = best_mask.clone();
                        trial_mask[r] = true;
                        let trial_pts = assemble(&trial_mask);
                        if trial_pts != points {
                            if let Some(rep) = validate_pts(&trial_pts) {
                                best_mask = trial_mask;
                                best_rep = Some(rep);
                            }
                        }
                    }
                    best_rep
                }
            } else {
                None
            }
        };

        let Some(mut replacement) = accepted_replacement else {
            continue;
        };
        for trace in &mut replacement {
            let id = loop {
                serial += 1;
                let id = format!("ar-clean-{serial}");
                if used_ids.insert(id.clone()) {
                    break id;
                }
            };
            trace.id = id;
        }
        let old_ids: Vec<String> = chain.iter().map(|&i| original[i].id.clone()).collect();
        for id in &old_ids {
            removed.insert(id.clone());
        }
        traces.extend(replacement.clone());
        chain_edits.push((old_ids, replacement));
    }
    if batch {
        traces.retain(|t| !removed.contains(&t.id));
        return traces;
    }
    if !removed.is_empty() {
        traces.retain(|t| !removed.contains(&t.id));
        let mut candidate = project.clone();
        candidate.board.traces = traces.clone();
        // Uncapped exact fingerprints, not counts: a hidden replacement clearance
        // issue must not be mistaken for an improvement elsewhere on the board.
        let before = routing_issue_fingerprints(project, library);
        let after_issues = routing_issue_fingerprints(&candidate, library);
        let batch_ok = after_issues.is_subset(&before) && {
            let after_conn = board_connectivity(&candidate, library);
            !baseline_connectivity.nets.iter().any(|n| {
                !after_conn.nets.iter().any(|m| {
                    m.net_name == n.net_name
                        && m.required_segments == n.required_segments
                        && m.connected_segments >= n.connected_segments
                })
            })
        };
        if !batch_ok {
            // Do not discard every cleaned chain across the whole board because
            // a single chain altered an issue fingerprint or pour spoke. Use
            // binary-split commit to isolate offending chains in O(k log N)
            // exact DRC + connectivity checks instead of O(N).
            let mut accepted = original.clone();
            let mut current_issues = before;
            fn commit_slice(
                project: &Project,
                library: &HashMap<String, ComponentFootprint>,
                baseline_connectivity: &crate::common::connectivity::BoardConnectivity,
                edits: &[(Vec<String>, Vec<BoardTrace>)],
                accepted: &mut Vec<BoardTrace>,
                current_issues: &mut BTreeSet<String>,
            ) {
                if edits.is_empty() {
                    return;
                }
                let old_set: BTreeSet<&str> = edits
                    .iter()
                    .flat_map(|(ids, _)| ids.iter().map(String::as_str))
                    .collect();
                let mut trial = project.clone();
                trial.board.traces = accepted
                    .iter()
                    .filter(|t| !old_set.contains(t.id.as_str()))
                    .cloned()
                    .chain(edits.iter().flat_map(|(_, rep)| rep.iter().cloned()))
                    .collect();
                let trial_issues = routing_issue_fingerprints(&trial, library);
                let ok = trial_issues.is_subset(current_issues) && {
                    let trial_conn = board_connectivity(&trial, library);
                    !baseline_connectivity.nets.iter().any(|n| {
                        !trial_conn.nets.iter().any(|m| {
                            m.net_name == n.net_name
                                && m.required_segments == n.required_segments
                                && m.connected_segments >= n.connected_segments
                        })
                    })
                };
                if ok {
                    *accepted = trial.board.traces;
                    *current_issues = trial_issues;
                } else if edits.len() > 1 {
                    let mid = edits.len() / 2;
                    commit_slice(
                        project,
                        library,
                        baseline_connectivity,
                        &edits[..mid],
                        accepted,
                        current_issues,
                    );
                    commit_slice(
                        project,
                        library,
                        baseline_connectivity,
                        &edits[mid..],
                        accepted,
                        current_issues,
                    );
                }
            }
            commit_slice(
                project,
                library,
                &baseline_connectivity,
                &chain_edits,
                &mut accepted,
                &mut current_issues,
            );
            traces = accepted;
        }
    }
    let mut after_pull = project.clone();
    after_pull.board.traces = traces;
    prune_redundant_same_net_traces(&after_pull, library, &pads, &excluded, eligible)
}

/// Remove redundant cycle traces and dangling dead-end stubs among newly
/// autorouted (`eligible`) traces on multi-pad nets, verified by exact
/// connectivity and uncapped DRC. Never touches kept/manual copper, poured
/// nets, length-matched nets, or diff pairs.
fn prune_redundant_same_net_traces(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    pads: &[BoardPad],
    excluded: &BTreeSet<String>,
    eligible: &BTreeSet<String>,
) -> Vec<BoardTrace> {
    let traces = project.board.traces.clone();
    let poured_nets: BTreeSet<&str> = project
        .board
        .zones
        .iter()
        .map(|z| z.net_name.as_str())
        .collect();
    let candidate_nets: BTreeSet<String> = traces
        .iter()
        .filter(|t| {
            copper(&t.layer)
                && (eligible.contains(&t.id) || t.id.starts_with("ar-clean-"))
                && t.net_name.as_deref().is_some_and(|n| {
                    !excluded.contains(n) && !poured_nets.contains(n)
                })
        })
        .filter_map(|t| t.net_name.clone())
        .collect();
    if candidate_nets.is_empty() {
        return traces;
    }

    let mut to_remove: BTreeSet<String> = BTreeSet::new();
    for net in candidate_nets {
        let net_pads: Vec<&BoardPad> = pads
            .iter()
            .filter(|p| p.net.as_deref() == Some(net.as_str()))
            .collect();
        if net_pads.len() < 2 {
            continue;
        }
        let net_vias: Vec<&core_rs::BoardVia> = project
            .board
            .vias
            .iter()
            .filter(|v| v.net_name.as_deref() == Some(net.as_str()))
            .collect();
        let net_trace_indices: Vec<usize> = traces
            .iter()
            .enumerate()
            .filter(|(_, t)| copper(&t.layer) && t.net_name.as_deref() == Some(net.as_str()))
            .map(|(i, _)| i)
            .collect();
        if net_trace_indices.len() < 2 {
            continue;
        }
        let n_pads = net_pads.len();
        let n_vias = net_vias.len();
        let n_tr = net_trace_indices.len();
        let total = n_pads + n_vias + n_tr;
        let pad_node = |i: usize| i;
        let via_node = |i: usize| n_pads + i;
        let tr_node = |i: usize| n_pads + n_vias + i;

        let mut adj: Vec<Vec<usize>> = vec![Vec::new(); total];
        let mut add_edge = |u: usize, v: usize| {
            adj[u].push(v);
            adj[v].push(u);
        };
        for (vi, via) in net_vias.iter().enumerate() {
            for (pi, pad) in net_pads.iter().enumerate() {
                if pad.land().point_sdf(via.x, via.y) <= via.diameter / 2.0 + EPS {
                    add_edge(via_node(vi), pad_node(pi));
                }
            }
        }
        for (ti, &idx) in net_trace_indices.iter().enumerate() {
            let t = &traces[idx];
            for (pi, pad) in net_pads.iter().enumerate() {
                if pad_on(pad, &t.layer)
                    && pad.land().line_gap([t.x1, t.y1], [t.x2, t.y2], t.width) <= EPS
                {
                    add_edge(tr_node(ti), pad_node(pi));
                }
            }
            for (vi, via) in net_vias.iter().enumerate() {
                if point_segment_distance(via.x, via.y, t.x1, t.y1, t.x2, t.y2)
                    <= (via.diameter + t.width) / 2.0 + EPS
                {
                    add_edge(tr_node(ti), via_node(vi));
                }
            }
            for (tj, &jdx) in net_trace_indices.iter().enumerate().skip(ti + 1) {
                let u = &traces[jdx];
                if u.layer == t.layer
                    && segment_segment_distance(
                        (t.x1, t.y1),
                        (t.x2, t.y2),
                        (u.x1, u.y1),
                        (u.x2, u.y2),
                    ) <= (t.width + u.width) / 2.0 + EPS
                {
                    add_edge(tr_node(ti), tr_node(tj));
                }
            }
        }

        let pad_components = |disabled: &[bool]| -> Vec<usize> {
            let mut comp = vec![usize::MAX; total];
            let mut cid = 0;
            let mut stack = Vec::new();
            for start in 0..n_pads {
                if comp[start] != usize::MAX {
                    continue;
                }
                comp[start] = cid;
                stack.push(start);
                while let Some(u) = stack.pop() {
                    for &v in &adj[u] {
                        if v >= n_pads + n_vias && disabled[v - (n_pads + n_vias)] {
                            continue;
                        }
                        if comp[v] == usize::MAX {
                            comp[v] = cid;
                            stack.push(v);
                        }
                    }
                }
                cid += 1;
            }
            comp.truncate(n_pads);
            comp
        };

        let mut disabled = vec![false; n_tr];
        let baseline_comp = pad_components(&disabled);
        let mut removable: Vec<usize> = (0..n_tr)
            .filter(|&ti| {
                let t = &traces[net_trace_indices[ti]];
                eligible.contains(&t.id) || t.id.starts_with("ar-clean-")
            })
            .collect();
        // Prune longest redundant cycle/stub traces first.
        removable.sort_by(|&a, &b| {
            let ta = &traces[net_trace_indices[a]];
            let tb = &traces[net_trace_indices[b]];
            let la = (ta.x2 - ta.x1).hypot(ta.y2 - ta.y1);
            let lb = (tb.x2 - tb.x1).hypot(tb.y2 - tb.y1);
            lb.total_cmp(&la)
        });
        for ti in removable {
            disabled[ti] = true;
            if pad_components(&disabled) == baseline_comp {
                to_remove.insert(traces[net_trace_indices[ti]].id.clone());
            } else {
                disabled[ti] = false;
            }
        }
    }

    if to_remove.is_empty() {
        return traces;
    }

    let mut candidate = project.clone();
    candidate.board.traces = traces
        .iter()
        .filter(|t| !to_remove.contains(&t.id))
        .cloned()
        .collect();
    let before_issues = routing_issue_fingerprints(project, library);
    let after_issues = routing_issue_fingerprints(&candidate, library);
    let before_conn = board_connectivity(project, library);
    let conn_preserved = |cand: &Project| {
        let after_conn = board_connectivity(cand, library);
        !before_conn.nets.iter().any(|n| {
            !after_conn.nets.iter().any(|m| {
                m.net_name == n.net_name
                    && m.required_segments == n.required_segments
                    && m.connected_segments >= n.connected_segments
            })
        })
    };
    if after_issues.is_subset(&before_issues) && conn_preserved(&candidate) {
        return candidate.board.traces;
    }
    // Per-net fallback: keep redundant-trace pruning for every net whose
    // removal preserves exact DRC and connectivity.
    let mut by_net: HashMap<String, BTreeSet<String>> = HashMap::new();
    for t in &traces {
        if to_remove.contains(&t.id) {
            if let Some(net) = &t.net_name {
                by_net.entry(net.clone()).or_default().insert(t.id.clone());
            }
        }
    }
    let mut accepted = traces;
    let mut current_issues = before_issues;
    for (_, ids) in by_net {
        let mut trial = project.clone();
        trial.board.traces = accepted
            .iter()
            .filter(|t| !ids.contains(&t.id))
            .cloned()
            .collect();
        let trial_issues = routing_issue_fingerprints(&trial, library);
        if trial_issues.is_subset(&current_issues) && conn_preserved(&trial) {
            accepted = trial.board.traces;
            current_issues = trial_issues;
        }
    }
    accepted
}

/// Remove gratuitous layer-hop via pairs (`L_home -> v1 -> L_hop -> v2 -> L_home`)
/// on newly autorouted nets when `v1` and `v2` can be joined directly on `L_home`
/// with exact clearance, connectivity, and DRC preservation.
pub fn collapse_redundant_vias(
    project: &mut Project,
    library: &HashMap<String, ComponentFootprint>,
    eligible_traces: &mut BTreeSet<String>,
    eligible_vias: &BTreeSet<String>,
    length_nets: &BTreeSet<String>,
) -> bool {
    if project
        .board
        .parts
        .iter()
        .any(|p| resolve_part_geometry(&p.footprint_ref, library).is_none())
    {
        return false;
    }
    let pads = resolve_board_pads(project, library);
    let graphics = crate::common::copper_graphics::resolved(project, library);
    let outline = board_outline_polygon(&project.board);
    let mut excluded = length_nets.clone();
    for pair in &project.board.diff_pair_constraints {
        excluded.insert(pair.plus_net.clone());
        excluded.insert(pair.minus_net.clone());
    }
    for pp in &project.board.power_paths {
        for n in &pp.nets {
            excluded.insert(n.clone());
        }
    }
    for z in &project.board.zones {
        excluded.insert(z.net_name.clone());
    }

    let mut used_ids: BTreeSet<String> = project
        .board
        .traces
        .iter()
        .map(|t| t.id.clone())
        .chain(project.board.vias.iter().map(|v| v.id.clone()))
        .chain(project.board.zones.iter().map(|z| z.id.clone()))
        .chain(project.board.parts.iter().map(|p| p.id.clone()))
        .chain(project.board.copper_graphics.iter().map(|g| g.id.clone()))
        .collect();
    let mut serial = 0usize;
    let mut any_collapsed = false;

    for _pass in 0..8 {
        let mut collapsed_this_pass = false;
        let nets: BTreeSet<String> = project
            .board
            .vias
            .iter()
            .filter(|v| eligible_vias.contains(&v.id))
            .filter_map(|v| v.net_name.clone())
            .filter(|n| !excluded.contains(n))
            .collect();

        for net in nets {
            let net_vias: Vec<core_rs::BoardVia> = project
                .board
                .vias
                .iter()
                .filter(|v| v.net_name.as_deref() == Some(net.as_str()))
                .cloned()
                .collect();
            if net_vias.len() < 2 {
                continue;
            }
            let net_traces: Vec<BoardTrace> = project
                .board
                .traces
                .iter()
                .filter(|t| copper(&t.layer) && t.net_name.as_deref() == Some(net.as_str()))
                .cloned()
                .collect();
            // Map each eligible via to the exact set of incident traces by layer.
            let touches_pad = |v: &core_rs::BoardVia| {
                pads.iter().any(|p| {
                    p.net.as_deref() == Some(net.as_str())
                        && p.land().point_sdf(v.x, v.y) <= v.diameter / 2.0 + EPS
                })
            };
            let via_incident = |v: &core_rs::BoardVia| -> HashMap<String, Vec<usize>> {
                let mut by_layer: HashMap<String, Vec<usize>> = HashMap::new();
                for (ti, t) in net_traces.iter().enumerate() {
                    if point_segment_distance(v.x, v.y, t.x1, t.y1, t.x2, t.y2)
                        <= (v.diameter + t.width) / 2.0 + EPS
                    {
                        by_layer.entry(t.layer.clone()).or_default().push(ti);
                    }
                }
                by_layer
            };

            let mut adj: HashMap<(String, Key), Vec<usize>> = HashMap::new();
            for (ti, t) in net_traces.iter().enumerate() {
                for p in ends(t) {
                    adj.entry((t.layer.clone(), key(p))).or_default().push(ti);
                }
            }
            let via_at: HashMap<Key, usize> = net_vias
                .iter()
                .enumerate()
                .map(|(vi, v)| (key((v.x, v.y)), vi))
                .collect();

            let mut found_collapse = None;
            'via_search: for (vi1, v1) in net_vias.iter().enumerate() {
                if !eligible_vias.contains(&v1.id) || touches_pad(v1) {
                    continue;
                }
                let inc1 = via_incident(v1);
                if inc1.len() != 2 {
                    continue;
                }
                let layers1: Vec<(&String, &Vec<usize>)> = inc1.iter().collect();
                for &(hop_layer, hop_indices) in &layers1 {
                    if hop_indices.len() != 1 {
                        continue;
                    }
                    let home_layer = layers1
                        .iter()
                        .find(|&&(l, _)| l != hop_layer)
                        .unwrap()
                        .0
                        .clone();
                    let start_ti = hop_indices[0];
                    let start_t = &net_traces[start_ti];
                    if !eligible_traces.contains(&start_t.id) {
                        continue;
                    }
                    let width = start_t.width;
                    let v1_pt = (v1.x, v1.y);
                    // Trace endpoints must start right at v1.
                    let mut curr_pt = if (start_t.x1 - v1_pt.0).hypot(start_t.y1 - v1_pt.1) < EPS {
                        (start_t.x2, start_t.y2)
                    } else if (start_t.x2 - v1_pt.0).hypot(start_t.y2 - v1_pt.1) < EPS {
                        (start_t.x1, start_t.y1)
                    } else {
                        continue;
                    };
                    let mut bridge_ids = vec![start_t.id.clone()];
                    let mut curr_ti = start_ti;
                    let mut seen_ti = BTreeSet::from([start_ti]);
                    let mut target_vi: Option<usize> = None;
                    let mut valid_chain = true;
                    loop {
                        // Reject chains that contact any pad on the hop layer.
                        let curr_t = &net_traces[curr_ti];
                        if pads.iter().any(|p| {
                            p.net.as_deref() == Some(net.as_str())
                                && pad_on(p, hop_layer)
                                && p.land().line_gap(
                                    [curr_t.x1, curr_t.y1],
                                    [curr_t.x2, curr_t.y2],
                                    curr_t.width,
                                ) <= EPS
                        }) {
                            valid_chain = false;
                            break;
                        }
                        if let Some(&vi2) = via_at.get(&key(curr_pt)) {
                            if vi2 != vi1 {
                                target_vi = Some(vi2);
                                break;
                            }
                            valid_chain = false;
                            break;
                        }
                        let Some(inc) = adj.get(&(hop_layer.clone(), key(curr_pt))) else {
                            valid_chain = false;
                            break;
                        };
                        if inc.len() != 2 {
                            valid_chain = false;
                            break;
                        }
                        let next_ti = *inc.iter().find(|&&j| j != curr_ti).unwrap();
                        if !seen_ti.insert(next_ti) {
                            valid_chain = false;
                            break;
                        }
                        let next_t = &net_traces[next_ti];
                        if !eligible_traces.contains(&next_t.id)
                            || (next_t.width - width).abs() > EPS
                        {
                            valid_chain = false;
                            break;
                        }
                        bridge_ids.push(next_t.id.clone());
                        curr_pt = if key((next_t.x1, next_t.y1)) == key(curr_pt) {
                            (next_t.x2, next_t.y2)
                        } else {
                            (next_t.x1, next_t.y1)
                        };
                        curr_ti = next_ti;
                    }
                    let Some(vi2) = target_vi else {
                        continue;
                    };
                    if !valid_chain {
                        continue;
                    }
                    let v2 = &net_vias[vi2];
                    if !eligible_vias.contains(&v2.id) || touches_pad(v2) {
                        continue;
                    }
                    let inc2 = via_incident(v2);
                    if inc2.len() != 2
                        || !inc2.contains_key(&home_layer)
                        || inc2.get(hop_layer).map(Vec::len) != Some(1)
                    {
                        continue;
                    }

                    // Try connecting v1 -> v2 directly on home_layer with an octilinear path.
                    let clear_home = |a: Point, b: Point| {
                        segment_clears_board(
                            project,
                            &pads,
                            &project.board.traces,
                            &graphics,
                            outline.as_ref(),
                            &home_layer,
                            Some(net.as_str()),
                            width,
                            a,
                            b,
                            &|_| false,
                        )
                    };
                    let v2_pt = (v2.x, v2.y);
                    for path in shortcuts(v1_pt, v2_pt) {
                        if path.windows(2).any(|w| {
                            (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1) < EPS || !clear_home(w[0], w[1])
                        }) {
                            continue;
                        }
                        found_collapse = Some((
                            v1.id.clone(),
                            v2.id.clone(),
                            bridge_ids,
                            home_layer.clone(),
                            width,
                            path,
                        ));
                        break 'via_search;
                    }
                }
            }

            if let Some((v1_id, v2_id, bridge_ids, home_layer, width, path)) = found_collapse {
                let bridge_set: BTreeSet<&str> = bridge_ids.iter().map(String::as_str).collect();
                let mut replacement = Vec::new();
                for w in path.windows(2) {
                    let id = loop {
                        serial += 1;
                        let id = format!("ar-clean-via-{serial}");
                        if used_ids.insert(id.clone()) {
                            break id;
                        }
                    };
                    replacement.push(BoardTrace {
                        bulge: 0.0,
                        id,
                        net_name: Some(net.clone()),
                        layer: home_layer.clone(),
                        width,
                        x1: w[0].0,
                        y1: w[0].1,
                        x2: w[1].0,
                        y2: w[1].1,
                    });
                }
                let before_issues = routing_issue_fingerprints(project, library);
                let before_conn = board_connectivity(project, library);
                let mut candidate = project.clone();
                candidate
                    .board
                    .traces
                    .retain(|t| !bridge_set.contains(t.id.as_str()));
                candidate
                    .board
                    .vias
                    .retain(|v| v.id != v1_id && v.id != v2_id);
                candidate.board.traces.extend(replacement.iter().cloned());
                let after_conn = board_connectivity(&candidate, library);
                let conn_ok = !before_conn.nets.iter().any(|n| {
                    !after_conn.nets.iter().any(|m| {
                        m.net_name == n.net_name
                            && m.required_segments == n.required_segments
                            && m.connected_segments >= n.connected_segments
                    })
                });
                if conn_ok && routing_issue_fingerprints(&candidate, library).is_subset(&before_issues)
                {
                    for t in &replacement {
                        eligible_traces.insert(t.id.clone());
                    }
                    *project = candidate;
                    collapsed_this_pass = true;
                    any_collapsed = true;
                }
            }
        }
        if !collapsed_this_pass {
            break;
        }
    }
    any_collapsed
}

fn canonicalize_ar_ids_in_str(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < bytes.len() {
        let boundary = i == 0 || {
            let prev = bytes[i - 1];
            !prev.is_ascii_alphanumeric() && prev != b'_' && prev != b'-'
        };
        if boundary && bytes[i..].starts_with(b"ar-") {
            let mut j = i + 3;
            while j < bytes.len()
                && (bytes[j].is_ascii_alphanumeric()
                    || matches!(bytes[j], b'_' | b'-' | b'+' | b'.'))
            {
                j += 1;
            }
            if j > i + 3 {
                out.push_str("<ar>");
                i = j;
                continue;
            }
        }
        let ch = text[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn canonicalize_json_value(val: &mut serde_json::Value) {
    match val {
        serde_json::Value::String(s) => {
            *s = canonicalize_ar_ids_in_str(s);
        }
        serde_json::Value::Array(items) => {
            for item in items {
                canonicalize_json_value(item);
            }
        }
        serde_json::Value::Object(map) => {
            for v in map.values_mut() {
                canonicalize_json_value(v);
            }
        }
        _ => {}
    }
}

pub(super) fn canonicalize_issue_fingerprint(mut issue: core_rs::ValidationIssue) -> String {
    if let Some(loc) = issue.location.as_mut() {
        if let Some(tid) = loc.trace_id.as_mut() {
            if tid.starts_with("ar-") {
                *tid = "<ar>".to_string();
            }
        }
    }
    issue.message = canonicalize_ar_ids_in_str(&issue.message);
    let mut val = serde_json::to_value(&issue).unwrap();
    if let Some(detail) = val.get_mut("detail") {
        canonicalize_json_value(detail);
    }
    serde_json::to_string(&val).unwrap()
}

pub(super) fn routing_issue_fingerprints(
    p: &Project,
    library: &HashMap<String, ComponentFootprint>,
) -> BTreeSet<String> {
    issue_fingerprints(p, library, true)
}

/// Used only when the caller separately compares every net's physical
/// connectivity, including nets beyond the manufacturing report limit.
pub(super) fn physical_issue_fingerprints(
    p: &Project,
    library: &HashMap<String, ComponentFootprint>,
) -> BTreeSet<String> {
    issue_fingerprints(p, library, false)
}

fn issue_fingerprints(
    p: &Project,
    library: &HashMap<String, ComponentFootprint>,
    include_opens: bool,
) -> BTreeSet<String> {
    board_copper_drc_uncapped(p, library)
        .into_iter()
        .chain(board_manufacturing_drc(p, library))
        .chain(design_intent_drc(p, library))
        .chain(diff_pair_constraint_drc(p))
        .chain(core_rs::run_board_drc(p).issues)
        .chain(crate::common::reference_plane::reference_plane_issues(
            p, library,
        ))
        .filter(|issue| include_opens || issue.code != "BOARD_NET_UNROUTED")
        .map(canonicalize_issue_fingerprint)
        .collect()
}

#[cfg(test)]
mod tests {

    use super::*;

    fn trace(id: &str, a: Point, b: Point, net: &str) -> BoardTrace {
        BoardTrace {
            bulge: 0.0,
            id: id.into(),
            x1: a.0,
            y1: a.1,
            x2: b.0,
            y2: b.1,
            width: 1.5,
            layer: "front_copper".into(),
            net_name: Some(net.into()),
        }
    }
    fn board(points: &[Point]) -> Project {
        let mut p = Project::default();
        p.board.traces = points
            .windows(2)
            .enumerate()
            .map(|(i, w)| trace(&format!("ar-{i}"), w[0], w[1], "N"))
            .collect();
        p
    }
    fn clean(p: &Project) -> Vec<BoardTrace> {
        cleanup_routes(
            p,
            &HashMap::new(),
            &p.board.traces.iter().map(|t| t.id.clone()).collect(),
            &BTreeSet::new(),
        )
    }
    #[test]
    fn diagonal_jog_can_shift_without_losing_endpoints_or_clearance() {
        let path = vec![(0., 0.), (20., 0.), (25., 5.), (45., 5.)];
        assert_eq!(short_jogs(&path), 1);
        assert_eq!(relax_jogs(path.clone(), &|_, _| false), path);
        for better in [
            relax_jogs(path.clone(), &|_, _| true),
            split_transition(&path, &|_, _| true).unwrap(),
        ] {
            assert_eq!(better.first(), path.first());
            assert_eq!(better.last(), path.last());
            assert!(length(&better) <= length(&path) + EPS);
            assert_eq!(short_jogs(&better), 0);
        }
    }

    #[test]
    fn relaxes_a_staircase_when_individual_elbow_flips_are_blocked() {
        let chain = vec![
            (0., 0.), (8., 0.), (12., 4.), (20., 4.),
            (24., 0.), (32., 0.),
        ];
        let direct = |a: Point, b: Point| a == (0., 0.) && b == (32., 0.);
        assert!(short_jogs(&chain) > 0);
        assert_eq!(relax_jogs(chain.clone(), &direct), [(0., 0.), (32., 0.)]);
        assert_eq!(relax_jogs(chain.clone(), &|_, _| false), chain);
    }

    #[test]
    fn shift_transition_keeps_endpoints_and_checks_all_legs() {
        let route = [(0., 0.), (10., 0.), (20., 10.), (50., 10.), (60., 20.)];
        let clear = |a, b| {
            [(10., 10.), (30., 0.)].iter().all(|&p| {
                segment_segment_distance(a, b, p, p) > EPS
            })
        };
        let shifted = split_transition(&route, &clear).unwrap();
        assert_eq!(shifted, [(0., 0.), (20., 0.), (40., 20.), (60., 20.)]);
        assert!(split_transition(&route, &|_, _| false).is_none());
        assert!(split_transition(&shifted, &clear).is_none());
    }

    #[test]
    fn pulls_reentrant_relay_crank_without_arbitrary_angles() {
        let points = [
            (129., 257.5),
            (127., 257.5),
            (121., 251.5),
            (125., 247.5),
            (115., 237.5),
        ];
        let out = pull(&points, |_, _| true);
        assert_eq!(out.len(), 3);
        assert!(length(&out) < length(&points));
        assert_eq!(out[0], points[0]);
        assert_eq!(out.last(), points.last());
        for w in out.windows(2) {
            let (dx, dy) = ((w[1].0 - w[0].0).abs(), (w[1].1 - w[0].1).abs());
            assert!(dx < EPS || dy < EPS || (dx - dy).abs() < EPS);
        }
    }
    #[test]
    fn retains_obstacle_detour_and_no_tiny_shortcuts() {
        let points = [(0., 0.), (0., 10.), (20., 10.), (20., 0.)];
        let out = pull(&points, |a, b| {
            segment_segment_distance(a, b, (10., -5.), (10., 5.)) >= 3.0
        });
        assert!(length(&out) <= length(&points));
        assert!(out.windows(2).all(|w| segment_segment_distance(
            w[0],
            w[1],
            (10., -5.),
            (10., 5.)
        ) >= 3.0));
        assert_eq!(
            pull(&[(0., 0.), (0., 10.), (1., 10.), (1., 0.)], |_, _| true),
            vec![(0., 0.), (0., 10.), (1., 10.), (1., 0.)]
        );
    }
    #[test]
    fn board_cleanup_preserves_branch_via_and_retained_copper() {
        let mut p = board(&[
            (0., 0.),
            (10., 0.),
            (10., 10.),
            (30., 10.),
            (30., 0.),
            (40., 0.),
        ]);
        p.board
            .traces
            .push(trace("branch", (10., 10.), (10., 30.), "N"));
        p.board.vias.push(core_rs::BoardVia {
            id: "via".into(),
            x: 30.,
            y: 10.,
            diameter: 6.,
            drill: 3.,
            net_name: Some("N".into()),
            stack: None,
        });
        let mut eligible: BTreeSet<_> = p.board.traces.iter().map(|t| t.id.clone()).collect();
        eligible.remove("branch");
        let out = cleanup_routes(&p, &HashMap::new(), &eligible, &BTreeSet::new());
        assert!(out.iter().any(|t| t.id == "branch"));
        for point in [(10., 10.), (30., 10.)] {
            assert!(out.iter().filter(|t| ends(t).contains(&point)).count() >= 2);
        }
    }
    #[test]
    fn interior_same_net_contact_is_not_bypassed() {
        let mut p = board(&[(0., 0.), (0., 20.), (40., 20.), (40., 0.)]);
        p.board
            .traces
            .push(trace("tee", (20., 20.), (20., 40.), "N"));
        let out = clean(&p);
        assert!(out.iter().any(|t| t.id == "ar-1"));
        assert!(out.iter().any(|t| t.id == "tee"));
    }
    #[test]
    fn detour_follows_the_via_clearance_without_grid_rounding() {
        let initial = [(0., 0.), (14., 14.), (46., 14.), (60., 0.)];
        let mut p = board(&initial);
        p.board.vias.push(core_rs::BoardVia {
            id: "keep".into(),
            x: 30.,
            y: 0.,
            diameter: 6.,
            drill: 3.,
            net_name: Some("OTHER".into()),
            stack: None,
        });
        let gap = 3. + 0.75 + p.design_rules.min_via_track_clearance;
        let out = clean(&p);
        assert_eq!(out.len(), 3);
        let mut total = 0.;
        let mut closest = f64::INFINITY;
        for t in &out {
            total += length(&ends(t));
            let (dx, dy) = ((t.x2 - t.x1).abs(), (t.y2 - t.y1).abs());
            assert!(dy < EPS || (dx - dy).abs() < EPS);
            closest = closest.min(point_segment_distance(30., 0., t.x1, t.y1, t.x2, t.y2));
        }
        assert!(closest >= gap && closest - gap < 5. * EPS, "{closest} vs {gap}");
        assert!(total < length(&initial));
        assert!((total - (60. + 2. * closest * (2f64.sqrt() - 1.))).abs() < EPS);
    }

    #[test]
    fn foreign_track_and_through_via_block_shortcuts() {
        let mut p = board(&[(0., 0.), (0., 20.), (40., 20.), (40., 0.)]);
        p.board
            .traces
            .push(trace("foreign", (20., -10.), (20., 10.), "OTHER"));
        let out = clean(&p);
        for t in out.iter().filter(|t| t.net_name.as_deref() == Some("N")) {
            assert!(
                segment_segment_distance(ends(t)[0], ends(t)[1], (20., -10.), (20., 10.))
                    >= 3.0 - EPS
            );
        }
        p.board.traces.pop();
        p.board.vias.push(core_rs::BoardVia {
            id: "foreign-via".into(),
            x: 20.,
            y: 0.,
            diameter: 6.,
            drill: 3.,
            net_name: Some("OTHER".into()),
            stack: None,
        });
        for t in clean(&p) {
            assert!(point_segment_distance(20., 0., t.x1, t.y1, t.x2, t.y2) >= 5.75 - EPS);
        }
    }
    #[test]
    fn constrained_net_and_width_transition_remain_unchanged() {
        let mut p = board(&[(0., 0.), (0., 20.), (40., 20.), (40., 0.)]);
        let eligible = p.board.traces.iter().map(|t| t.id.clone()).collect();
        let out = cleanup_routes(
            &p,
            &HashMap::new(),
            &eligible,
            &BTreeSet::from(["N".into()]),
        );
        assert_eq!(
            serde_json::to_value(out).unwrap(),
            serde_json::to_value(&p.board.traces).unwrap()
        );
        p.board.traces[1].width = 10.0;
        assert_eq!(clean(&p).len(), 3);
    }
    #[test]
    fn cleanup_reduces_segments_and_is_idempotent() {
        let mut p = board(&[(0., 0.), (10., 0.), (20., 10.), (30., 10.), (40., 20.)]);
        p.board.traces = clean(&p);
        assert_eq!(p.board.traces.len(), 2);
        assert_eq!(
            serde_json::to_value(clean(&p)).unwrap(),
            serde_json::to_value(&p.board.traces).unwrap()
        );
    }
    #[test]
    fn wide_crank_self_contact_is_not_a_terminal() {
        let mut p = board(&[
            (129., 257.5),
            (127., 257.5),
            (121., 251.5),
            (125., 247.5),
            (115., 237.5),
        ]);
        for t in &mut p.board.traces {
            t.width = 10.;
        }
        let out = clean(&p);
        assert_eq!(out.len(), 2);
        assert!(out.iter().all(|t| t.width == 10.));
    }
    #[test]
    fn via_contact_radius_does_not_freeze_a_zigzag_before_the_barrel() {
        // Selected relay-board +3V3 route: retain the three-way junction at
        // (73,115.5) and the via at (93,129.5), remove the intervening zigzags.
        let mut p = board(&[
            (73., 115.5),
            (75., 117.5),
            (73., 119.5),
            (83., 129.5),
            (89., 129.5),
            (91., 127.5),
            (93., 129.5),
        ]);
        for t in &mut p.board.traces {
            t.width = 2.4;
        }
        let eligible = p.board.traces.iter().map(|t| t.id.clone()).collect();
        let mut from_pad = trace("retained-pad", (57.5, 115.5), (73., 115.5), "N");
        from_pad.width = 2.4;
        let mut branch = trace("retained-branch", (73., 115.5), (71., 117.5), "N");
        branch.width = 2.4;
        p.board.traces.extend([from_pad.clone(), branch.clone()]);
        p.board.vias.push(core_rs::BoardVia {
            id: "endpoint-via".into(),
            x: 93.,
            y: 129.5,
            diameter: 6.,
            drill: 3.,
            net_name: Some("N".into()),
            stack: None,
        });
        let out = cleanup_routes(&p, &HashMap::new(), &eligible, &BTreeSet::new());
        assert_eq!(out.len(), 4);
        for retained in [from_pad, branch] {
            assert_eq!(
                serde_json::to_value(out.iter().find(|t| t.id == retained.id).unwrap()).unwrap(),
                serde_json::to_value(retained).unwrap()
            );
        }
        assert!(out.iter().any(|t| ends(t).contains(&(93., 129.5))));
        assert_eq!(
            out.iter()
                .filter(|t| ends(t).contains(&(73., 115.5)))
                .count(),
            3
        );
    }
    #[test]
    fn saved_pair_members_are_not_independently_shortened() {
        let mut p = board(&[(0., 0.), (0., 20.), (40., 20.), (40., 0.)]);
        p.board.diff_pair_constraints.push(
            serde_json::from_value(serde_json::json!({
                "id":"pair", "plus_net":"N", "minus_net":"M", "spacing":1.5
            }))
            .unwrap(),
        );
        assert_eq!(
            serde_json::to_value(clean(&p)).unwrap(),
            serde_json::to_value(&p.board.traces).unwrap()
        );
    }

    fn two_terminal_board() -> (Project, HashMap<String, ComponentFootprint>) {
        let mut p = Project::default();
        p.schematic.components.push(
            serde_json::from_value(serde_json::json!({
                "id": "r1",
                "refdes": "R1",
                "value": "10k",
                "footprint_ref": "FP_2P"
            }))
            .unwrap(),
        );
        p.schematic.nets.push(
            serde_json::from_value(serde_json::json!({
                "name": "VBUS",
                "pins": ["r1:1", "r1:2"]
            }))
            .unwrap(),
        );
        p.board.parts.push(core_rs::BoardPart {
            id: "bp1".into(),
            component_id: "r1".into(),
            component_path: None,
            source_key: None,
            refdes: "R1".into(),
            footprint_ref: "FP_2P".into(),
            x: 10.0,
            y: 40.0,
            layer: "front".into(),
            rotation: 0.0,
            flipped: false,
            lock: None,
        });
        let fp = ComponentFootprint {
            id: "fp-2p".into(),
            supplier: String::new(),
            supplier_part_number: String::new(),
            manufacturer: None,
            mpn: None,
            symbol_ref: None,
            footprint_ref: Some("FP_2P".into()),
            model_3d_ref: None,
            origin: None,
            model_3d: None,
            source_footprint: None,
            footprint_model: Some(crate::FootprintModel {
                width: 80.0,
                height: 20.0,
                body: crate::FootprintBody {
                    x: 0.0,
                    y: 0.0,
                    width: 80.0,
                    height: 20.0,
                    round: None,
                },
                pads: vec![
                    crate::FootprintPad {
                        pin: "1".into(),
                        x: 7.0,
                        y: 7.0,
                        width: 6.0,
                        height: 6.0,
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
                        x: 67.0,
                        y: 7.0,
                        width: 6.0,
                        height: 6.0,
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
            pins: vec![],
            added_at: String::new(),
        };
        let library = HashMap::from([("fp-2p".to_string(), fp)]);
        (p, library)
    }

    fn offset_joint() -> Project {
        let mut p = Project::default();
        p.board.traces = vec![
            trace("ar-a", (10., 50.), (40., 50.), "N"),
            trace("ar-b", (40.65, 50.25), (60.9, 30.), "N"),
        ];
        p.board.traces[0].width = 1.52;
        p.board.traces[1].width = 1.6;
        p
    }

    #[test]
    fn hdi_joint_filter_uses_net_names_and_respects_locked_segments() {
        let reporter = super::super::ProgressReporter::new(None, String::new());
        let mut p = offset_joint();
        let lib = HashMap::new();
        align_selected(&mut p, &lib, |i, net| i == 0 || net != "N", &reporter);
        assert_eq!(ends(&p.board.traces[0])[1], (40., 50.));
        assert_eq!(ends(&p.board.traces[1])[0], (40.65, 50.25));
        align_selected(&mut p, &lib, |_, net| net != "N", &reporter);
        assert_eq!(ends(&p.board.traces[0])[1], ends(&p.board.traces[1])[0]);
    }

    #[test]
    fn overlapping_caps_share_the_exact_intersection_after_routing() {
        let mut p = offset_joint();
        let reporter = super::super::ProgressReporter::new(None, String::new());
        align_joints(&mut p, &HashMap::new(), |_, _| false, &reporter);
        let a = &p.board.traces[0];
        let b = &p.board.traces[1];
        assert_eq!(ends(a)[1], ends(b)[0]);
        assert_eq!(ends(a)[0], (10., 50.));
        assert_eq!(ends(b)[1], (60.9, 30.));
        assert!((a.x2 - 40.9).abs() < EPS);
        assert_eq!(a.y2, 50.);
        assert_eq!((a.width, b.width), (1.52, 1.6));
    }

    #[test]
    fn align_both_ends_of_a_short_diagonal_only_with_unique_continuations() {
        let reporter = super::super::ProgressReporter::new(None, String::new());
        let mut p = Project::default();
        p.board.traces = vec![
            trace("ar-left", (10., 50.), (39.6, 50.), "N"),
            trace("ar-mid", (40.3, 50.3), (40.65, 50.65), "N"),
            trace("ar-right", (41.15, 50.98), (55., 50.98), "N"),
        ];
        align_joints(&mut p, &HashMap::new(), |_, _| false, &reporter);
        assert_eq!(ends(&p.board.traces[0])[1], ends(&p.board.traces[1])[0]);
        assert_eq!(ends(&p.board.traces[1])[1], ends(&p.board.traces[2])[0]);
    }

    #[test]
    fn offset_joint_skips_branches_fixed_copper_and_unrelated_ends() {
        let reporter = super::super::ProgressReporter::new(None, String::new());
        for case in 0..7 {
            let mut p = offset_joint();
            match case {
                0 => p.board.traces[1].layer = "back_copper".into(),
                1 => p.board.traces[1].net_name = Some("B".into()),
                2 => p.board.traces[1].id = "manual".into(),
                3 => p
                    .board
                    .traces
                    .push(trace("ar-c", (40., 50.), (40., 70.), "N")),
                4 => p.board.traces[0].x2 = 35.,
                5 => p
                    .board
                    .traces
                    .push(trace("other", (40.9, 50.), (40.9, 70.), "B")),
                _ => {}
            }
            let before = serde_json::to_value(&p.board.traces).unwrap();
            align_joints(
                &mut p,
                &HashMap::new(),
                |i, _| case == 6 && i == 0,
                &reporter,
            );
            assert_eq!(
                before,
                serde_json::to_value(&p.board.traces).unwrap(),
                "case {case}"
            );
        }
    }

    fn polish_via(id: &str, y: f64) -> core_rs::BoardVia {
        core_rs::BoardVia {
            id: id.into(),
            x: 50.,
            y,
            diameter: 6.,
            drill: 3.,
            net_name: Some("VBUS".into()),
            stack: None,
        }
    }

    #[test]
    fn polish_slides_terminal_caps_and_respects_frozen_copper() {
        let (mut p, lib) = two_terminal_board();
        let reporter = super::super::ProgressReporter::new(None, String::new());
        p.board.traces = vec![
            trace("ar-a", (20., 49.), (40., 49.), "VBUS"),
            trace("ar-b", (40., 49.), (42., 51.), "VBUS"),
            trace("ar-c", (42., 51.), (80., 51.), "VBUS"),
        ];
        p.board.vias = vec![
            polish_via("arv-fixed", 20.),
            polish_via("stitch-1", 30.),
            polish_via("arv-spare", 70.),
        ];
        polish_completed(&mut p, &lib, 1, 1, &reporter);
        assert_eq!(p.board.traces.len(), 3);
        assert_eq!(p.board.vias.len(), 2);
        assert_eq!(p.board.vias[0].id, "arv-fixed");
        assert_eq!(p.board.vias[1].id, "stitch-1");
        polish_completed(&mut p, &lib, 0, 1, &reporter);
        assert_eq!(p.board.traces.len(), 1);
        let t = &p.board.traces[0];
        assert_eq!(t.y1, t.y2);
        assert!(board_connectivity(&p, &lib).open_connections.is_empty());
    }

    #[test]
    fn polish_keeps_single_layer_via_bridging_a_gap() {
        let (mut p, lib) = two_terminal_board();
        p.board.traces = vec![
            trace("ar-a", (20., 50.), (48., 50.), "VBUS"),
            trace("ar-b", (52., 50.), (80., 50.), "VBUS"),
        ];
        p.board.vias.push(polish_via("arv-bridge", 50.));
        let reporter = super::super::ProgressReporter::new(None, String::new());
        assert!(board_connectivity(&p, &lib).open_connections.is_empty());
        polish_completed(&mut p, &lib, 0, 0, &reporter);
        assert_eq!(p.board.vias.len(), 1);
        p.board.vias.clear();
        assert_eq!(board_connectivity(&p, &lib).open_connections.len(), 1);
    }

    #[test]
    fn island_search_joins_a_retained_stub_and_honors_cancellation() {
        use super::super::{islands, ProgressReporter};
        let (mut p, library) = two_terminal_board();
        let outline = [(0., 0.), (100., 0.), (100., 100.), (0., 100.), (0., 0.)];
        for (i, w) in outline.windows(2).enumerate() {
            let mut edge = trace(&format!("edge{i}"), w[0], w[1], "unused");
            edge.layer = "board_outline".into();
            edge.net_name = None;
            p.board.traces.push(edge);
        }
        p.board.traces.push(trace("stub", (20., 50.), (62., 50.), "VBUS"));
        let reporter = ProgressReporter::new(None, String::new());
        let cancelled = reporter.clone().with_cancel(std::sync::Arc::new(
            std::sync::atomic::AtomicBool::new(true),
        ));
        assert!(islands::candidate(&p, &library, &cancelled).is_none());
        let candidate = islands::candidate(&p, &library, &reporter).unwrap();
        assert!(candidate.wirelength < 25.);
        assert!(candidate.vias.is_empty());
        p.board.traces.extend(candidate.traces);
        assert!(board_connectivity(&p, &library).open_connections.is_empty());
    }

    #[test]
    fn exit_diagnostics_follow_physical_connectivity() {
        use super::super::diagnostics::diagnose_open;
        let (mut p, library) = two_terminal_board();
        let gaps = diagnose_open(&p, &library);
        assert_eq!(gaps.len(), 1);
        let gap = &gaps[0];
        assert_eq!(gap.net, "VBUS");
        assert_eq!((gap.a.pads, gap.b.pads), (1, 1));
        assert!(gap.a.live && gap.b.live);
        assert!((gap.nearest_mm - 6.).abs() < 1e-6);
        p.board.traces.push(trace("join", (20., 50.), (80., 50.), "VBUS"));
        assert!(diagnose_open(&p, &library).is_empty());
    }

    #[test]
    fn local_reroute_moves_only_a_selected_unconstrained_blocker() {
        check_local_reroute(false);
        check_local_reroute(true);
    }

    fn check_local_reroute(hdi: bool) {
        use super::super::{bridge::repair_pass, NetRoute};
        let (mut p, mut library) = two_terminal_board();
        if hdi {
            // Terminate both ends of the movable trace; otherwise the HDI
            // manufacturing gate rejects the moved dangling end.
            let model = library.get_mut("fp-2p").unwrap().footprint_model.as_mut().unwrap();
            for (pin, y) in [("3", 15.), ("4", 85.)] {
                let mut pad = model.pads[0].clone();
                pad.pin = pin.into();
                pad.x = 21.;
                pad.y = y - 43.;
                model.pads.push(pad);
            }
            p.schematic.nets.push(core_rs::Net {
                name: "OTHER".into(),
                pins: vec!["r1:3".into(), "r1:4".into()],
            });
            p.schematic.synchronize_top_module_from_legacy_view();
            p.board.layer_count = 10;
            p.design_rules = core_rs::DesignRulesConfig::jlcpcb_hdi(2);
        }
        let routes = ["VBUS", "OTHER"].map(|name| NetRoute {
            name: name.into(),
            width: 1.5,
            anchors: vec![],
        });
        let wall = trace("wall", (34., 15.), (34., 85.), "OTHER");
        p.board.traces = vec![wall.clone()];
        let owned = BTreeSet::from([wall.id.clone()]);
        let empty = BTreeSet::new();
        let constrained = BTreeSet::from(["OTHER".into()]);
        for (nets, lengths, ids) in [
            (&routes[..], &empty, &empty),
            (&routes[..1], &empty, &owned),
            (&routes[..], &constrained, &owned),
        ] {
            assert!(repair_pass(&mut p, &library, nets, lengths, Some(ids)).is_none());
            assert_eq!(p.board.traces.len(), 1);
            assert_eq!(ends(&p.board.traces[0]), ends(&wall));
        }
        let before = routing_issue_fingerprints(&p, &library);
        let remaining = repair_pass(&mut p, &library, &routes, &empty, Some(&owned)).unwrap();
        assert!(remaining.is_empty());
        let legs: Vec<_> = p
            .board
            .traces
            .iter()
            .filter(|t| t.net_name == wall.net_name)
            .collect();
        assert_eq!(legs.len(), 3);
        assert_eq!(ends(legs[0])[0], ends(&wall)[0]);
        assert_eq!(ends(legs[2])[1], ends(&wall)[1]);
        assert!(legs.windows(2).all(|w| ends(w[0])[1] == ends(w[1])[0]));
        assert!(legs
            .iter()
            .all(|t| t.width == wall.width && t.layer == wall.layer));
        assert!(routing_issue_fingerprints(&p, &library).is_subset(&before));
    }

    #[test]
    fn bridge_joins_only_open_unconstrained_islands() {
        use super::super::{bridge::close_gaps, NetRoute};
        let (mut p, library) = two_terminal_board();
        let routes = [NetRoute {
            name: "VBUS".into(),
            width: 1.5,
            anchors: vec![],
        }];
        let lengths = BTreeSet::new();
        assert!(close_gaps(&mut p, &library, &routes, &BTreeSet::from(["VBUS".into()])).is_none());
        p.board
            .traces
            .push(trace("wall", (50., 0.), (50., 90.), "OTHER"));
        assert!(close_gaps(&mut p, &library, &routes, &lengths).is_none());
        p.board.traces = vec![trace("stub", (20., 50.), (60., 50.), "VBUS")];
        assert!(close_gaps(&mut p, &library, &routes, &lengths)
            .unwrap()
            .is_empty());
        assert_eq!(p.board.traces.len(), 2);
        assert_eq!(length(&ends(&p.board.traces[1])), 20.);
        assert!(close_gaps(&mut p, &library, &routes, &lengths).is_none());
    }

    #[test]
    fn escape_requires_full_track_width_inside_smd_pad() {
        let (p, library) = two_terminal_board();
        let mut pad = resolve_board_pads(&p, &library).remove(0);
        let path = vec![(20., 50.), (30., 50.), (32., 52.), (50., 52.)];
        let escape =
            |p: &BoardPad, width| contour::Contours::escape(path.clone(), p, width, &|_, _| true);
        assert_eq!(escape(&pad, 1.5), vec![(20., 52.), (50., 52.)]);
        assert_eq!(escape(&pad, 3.), path);
        assert_eq!(
            contour::Contours::escape(path.clone(), &pad, 1.5, &|_, _| false),
            path
        );
        pad.plated = true;
        assert_eq!(escape(&pad, 1.5), path);
    }

    #[test]
    fn prunes_redundant_parallel_loop_trace_between_connected_pads() {
        let (mut p, library) = two_terminal_board();
        // Pad 1 centre = (10 + 7 + 3, 40 + 7 + 3) = (20, 50)
        // Pad 2 centre = (10 + 67 + 3, 40 + 7 + 3) = (80, 50)
        // Two parallel tracks connecting pad 1 (20,50) to pad 2 (80,50):
        // direct horizontal track (length 60) + a wider loop around the outside
        // whose top segment is longer (length 80), separated by a foreign pad
        // at (50, 35) so string-pulling cannot collapse the loop.
        p.board.traces = vec![
            trace("ar-direct", (20., 50.), (80., 50.), "VBUS"),
            trace("ar-dup-l1", (20., 50.), (10., 50.), "VBUS"),
            trace("ar-dup-l2", (10., 50.), (10., 20.), "VBUS"),
            trace("ar-dup-top", (10., 20.), (90., 20.), "VBUS"),
            trace("ar-dup-r2", (90., 20.), (90., 50.), "VBUS"),
            trace("ar-dup-r1", (90., 50.), (80., 50.), "VBUS"),
            trace("foreign-block", (45., 35.), (55., 35.), "OTHER"),
        ];
        let eligible: BTreeSet<_> = p
            .board
            .traces
            .iter()
            .filter(|t| t.net_name.as_deref() == Some("VBUS"))
            .map(|t| t.id.clone())
            .collect();
        let out = cleanup_routes(&p, &library, &eligible, &BTreeSet::new());
        let vbus: Vec<_> = out
            .iter()
            .filter(|t| t.net_name.as_deref() == Some("VBUS"))
            .collect();
        assert_eq!(
            vbus.len(),
            1,
            "redundant parallel detour should be pruned, leaving only a single direct track: {:?}",
            vbus
        );
        let len = (vbus[0].x2 - vbus[0].x1).hypot(vbus[0].y2 - vbus[0].y1);
        assert!((len - 60.0).abs() < 1e-6, "expected 60.0 length, got {len}");
    }

    #[test]
    fn flattens_unnecessary_v_notch_triangle_and_chamfers_90_degree_corners() {
        // Unnecessary 45°+45° V-notch (reproduces MCU_RST_OUT-175/176):
        // via at (485.25, 316.0), radius 2.5, track width 1.6, clearance 1.5 ->
        // direct horizontal line y = 321.55 has distance 5.55 > 4.8.
        let mut p = board(&[
            (452.0, 321.55),
            (478.0, 321.55),
            (482.0, 325.55),
            (486.0, 321.55),
            (550.0, 321.55),
        ]);
        for t in &mut p.board.traces {
            t.width = 1.6;
        }
        p.board.vias.push(core_rs::BoardVia {
            id: "other-via".into(),
            x: 485.25,
            y: 316.0,
            diameter: 5.0,
            drill: 2.5,
            net_name: Some("OTHER".into()),
            stack: None,
        });
        let out = clean(&p);
        assert_eq!(
            out.len(),
            1,
            "unnecessary V-notch should flatten into a single straight trace: {:?}",
            out
        );

        // Pure 90° H+V L-corner with an obstacle inside the bend cannot collapse
        // to a single 45° diagonal; it must instead be chamfered at 45° into
        // H -> 45° -> V with no 90° bends remaining.
        let mut p90 = board(&[(0.0, 0.0), (20.0, 0.0), (20.0, 20.0)]);
        p90.board.vias.push(core_rs::BoardVia {
            id: "inner-via".into(),
            x: 8.0,
            y: 8.0,
            diameter: 6.0,
            drill: 3.0,
            net_name: Some("OTHER".into()),
            stack: None,
        });
        let out90 = clean(&p90);
        assert_eq!(
            out90.len(),
            3,
            "obstacle-guarded 90° corner should chamfer to H -> 45° -> V: {:?}",
            out90
        );
        for w in out90.windows(2) {
            let u = (w[0].x2 - w[0].x1, w[0].y2 - w[0].y1);
            let v = (w[1].x2 - w[1].x1, w[1].y2 - w[1].y1);
            let cos = (u.0 * v.0 + u.1 * v.1) / (u.0.hypot(u.1) * v.0.hypot(v.1));
            assert!(
                cos > 0.5,
                "expected 45° chamfered bend (cos > 0.5), got cos={cos:.3} in {:?}",
                out90
            );
        }
    }

    #[test]
    fn chamfers_obstacle_forced_v_notch_into_45_trapezoid() {
        // Obstacle genuinely prevents flattening y = 0 completely, so the
        // 45°+45° V-notch apex at (10, 6) should be chamfered into a smooth
        // 45°-horizontal-45° trapezoid without any 90° corner.
        let pts = [(4.0, 0.0), (10.0, 6.0), (16.0, 0.0)];
        let out = chamfer_right_angles(&pts, 1.6, |a, b| {
            point_segment_distance(10.0, -1.0, a.0, a.1, b.0, b.1) >= 4.0
        });
        assert_eq!(out.len(), 4, "expected 45°-horizontal-45° trapezoid: {:?}", out);
        for w in out.windows(3) {
            let u = (w[1].0 - w[0].0, w[1].1 - w[0].1);
            let v = (w[2].0 - w[1].0, w[2].1 - w[1].1);
            let cos = (u.0 * v.0 + u.1 * v.1) / (u.0.hypot(u.1) * v.0.hypot(v.1));
            assert!(cos > 0.5, "trapezoid should have no 90° bends: {:?}", out);
        }
    }

    #[test]
    fn collapses_redundant_layer_hop_via_pair_when_home_layer_is_clear() {
        let mut p = Project::default();
        p.board.traces = vec![
            trace("ar-1", (0.0, 0.0), (20.0, 0.0), "SIG"),
            BoardTrace {
                bulge: 0.0,
                id: "ar-2".into(),
                x1: 20.0,
                y1: 0.0,
                x2: 40.0,
                y2: 0.0,
                width: 1.5,
                layer: "back_copper".into(),
                net_name: Some("SIG".into()),
            },
            trace("ar-3", (40.0, 0.0), (60.0, 0.0), "SIG"),
        ];
        p.board.vias = vec![
            core_rs::BoardVia {
                id: "arv-1".into(),
                x: 20.0,
                y: 0.0,
                diameter: 5.0,
                drill: 2.5,
                net_name: Some("SIG".into()),
                stack: None,
            },
            core_rs::BoardVia {
                id: "arv-2".into(),
                x: 40.0,
                y: 0.0,
                diameter: 5.0,
                drill: 2.5,
                net_name: Some("SIG".into()),
                stack: None,
            },
        ];
        let mut eligible_traces: BTreeSet<String> =
            p.board.traces.iter().map(|t| t.id.clone()).collect();
        let eligible_vias: BTreeSet<String> = p.board.vias.iter().map(|v| v.id.clone()).collect();
        let collapsed = collapse_redundant_vias(
            &mut p,
            &HashMap::new(),
            &mut eligible_traces,
            &eligible_vias,
            &BTreeSet::new(),
        );
        assert!(collapsed, "clear home-layer hop should collapse");
        assert!(p.board.vias.is_empty(), "both redundant vias should be removed");
        assert!(p.board.traces.iter().all(|t| t.layer == "front_copper"));
    }

    #[test]
    fn cleanup_flattens_led2_style_sawtooth() {
        let p = board(&[
            (491.75, 357.5),
            (493.75, 355.5),
            (497.75, 355.5),
            (499.75, 353.5),
            (501.75, 355.5),
            (507.75, 355.5),
            (511.75, 351.5),
            (515.75, 351.5),
        ]);
        let out = clean(&p);
        assert!(
            out.len() <= 2,
            "sawtooth chain should flatten to <= 2 clean segments, got {}: {:?}",
            out.len(),
            out
        );
        let short_count = out
            .iter()
            .filter(|t| (t.x2 - t.x1).hypot(t.y2 - t.y1) < 3.0)
            .count();
        assert_eq!(short_count, 0, "unexpected short segments: {:?}", out);
    }

    #[test]
    fn cleanup_simplifies_jagged_chain_despite_unchanged_short_pad_escape() {
        // Mirror PMOD_IO7: an unavoidable 1.7-unit (< 3.0) first segment that stays as-is
        // (renamed ar-PMOD_IO7-549 -> ar-clean-*), followed by a sawtooth tail.
        // Previously raw ar-* IDs in DFM_SHORT_SEGMENT caused after_issues.is_subset(&before)
        // to reject cleaning the entire chain.
        let p = board(&[
            (614.55, 212.7),
            (615.75, 211.5), // ~1.697 units (< 3.0)
            (609.75, 205.5),
            (609.75, 203.5), // 2.0 units (< 3.0)
            (611.75, 201.5), // 2.828 units (< 3.0)
            (617.75, 201.5),
            (619.75, 199.5), // 2.828 units (< 3.0)
            (621.75, 199.5), // 2.0 units (< 3.0)
            (629.75, 207.5),
            (629.75, 349.5),
        ]);
        let before_short = p
            .board
            .traces
            .iter()
            .filter(|t| (t.x2 - t.x1).hypot(t.y2 - t.y1) < 3.0)
            .count();
        assert_eq!(before_short, 5);
        let out = clean(&p);
        let after_short = out
            .iter()
            .filter(|t| (t.x2 - t.x1).hypot(t.y2 - t.y1) < 3.0)
            .count();
        assert!(
            out.len() < p.board.traces.len() && after_short < before_short,
            "chain should simplify despite unchanged short escape leg: before={} traces/{} short, after={} traces/{} short ({:?})",
            p.board.traces.len(),
            before_short,
            out.len(),
            after_short,
            out
        );
        // Also verify canonicalize_ar_ids_in_str ignores non-ID prose containing "ar-".
        assert_eq!(
            canonicalize_ar_ids_in_str("near-linear trace ar-LED2-297 and ar-clean-12 failed"),
            "near-linear trace <ar> and <ar> failed"
        );
    }

    #[test]
    fn chamfer_right_angles_never_introduces_sub_3mm_fragments() {
        let pts = [(0.0, 0.0), (4.0, 0.0), (4.0, 4.0)];
        let out = chamfer_right_angles(&pts, 1.6, |_, _| true);
        for w in out.windows(2) {
            let len = (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1);
            assert!(
                len >= 3.0 - EPS,
                "chamfer should not introduce sub-3.0mm segment (len={len:.3}): {:?}",
                out
            );
        }
    }

    #[test]
    fn cleanup_flattens_sawtooth_with_mid_segment_via() {
        // Reproduces LED2 ar-LED2-266..280 on back_copper with mid-segment via
        // arv-LED2-27 at (499.75, 335.50) and branch ar-clean-85 on front_copper.
        let pts = [
            (464.25, 376.00),
            (464.25, 356.00),
            (461.75, 353.50),
            (461.75, 351.50),
            (475.75, 337.50),
            (475.75, 333.50),
            (481.75, 327.50),
            (487.75, 333.50),
            (489.75, 333.50),
            (495.75, 339.50),
            (501.75, 333.50),
            (503.75, 333.50),
            (505.75, 331.50),
            (515.75, 341.50),
            (517.75, 341.50),
            (537.75, 361.50),
        ];
        let mut p = Project::default();
        p.board.traces = pts
            .windows(2)
            .enumerate()
            .map(|(i, w)| BoardTrace {
                bulge: 0.0,
                id: format!("ar-LED2-{}", 266 + i),
                x1: w[0].0,
                y1: w[0].1,
                x2: w[1].0,
                y2: w[1].1,
                width: 1.6,
                layer: "back_copper".into(),
                net_name: Some("LED2".into()),
            })
            .collect();
        p.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: "ar-clean-85".into(),
            x1: 499.75,
            y1: 335.50,
            x2: 499.75,
            y2: 315.50,
            width: 1.6,
            layer: "front_copper".into(),
            net_name: Some("LED2".into()),
        });
        p.board.vias.push(core_rs::BoardVia {
            id: "arv-LED2-27".into(),
            x: 499.75,
            y: 335.50,
            diameter: 6.0,
            drill: 3.0,
            net_name: Some("LED2".into()),
            stack: None,
        });

        let eligible: BTreeSet<String> = p.board.traces.iter().map(|t| t.id.clone()).collect();
        let out = cleanup_routes(&p, &HashMap::new(), &eligible, &BTreeSet::new());
        let back: Vec<_> = out.iter().filter(|t| t.layer == "back_copper").collect();
        assert!(
            back.len() <= 6,
            "sawtooth spans around mid-segment via should flatten (got {} back traces: {:?})",
            back.len(),
            back
        );
        assert!(
            back.iter().all(|t| (t.x2 - t.x1).hypot(t.y2 - t.y1) >= 3.0 - EPS),
            "expected zero < 3.0 segments on back_copper, got: {:?}",
            back
        );
        assert!(
            back.iter().any(|t| {
                point_segment_distance(499.75, 335.50, t.x1, t.y1, t.x2, t.y2) <= 3.0 + 0.8 + EPS
            }),
            "cleaned chain must remain connected to mid-segment via arv-LED2-27"
        );
    }

    #[test]
    fn cleanup_flattens_sawtooth_with_mid_segment_branch_trace() {
        // Reproduces NRST ar-NRST-300..309 on back_copper with mid-segment branch
        // traces touching at (415.75, 219.50) and (379.75, 199.50).
        let pts = [
            (428.25, 210.00),
            (428.25, 209.50),
            (425.75, 209.50),
            (411.75, 223.50),
            (401.75, 213.50),
            (399.75, 215.50),
            (387.75, 203.50),
            (385.75, 205.50),
            (373.75, 193.50),
            (369.75, 193.50),
            (363.75, 199.50),
        ];
        let mut p = Project::default();
        p.board.traces = pts
            .windows(2)
            .enumerate()
            .map(|(i, w)| BoardTrace {
                bulge: 0.0,
                id: format!("ar-NRST-{}", 300 + i),
                x1: w[0].0,
                y1: w[0].1,
                x2: w[1].0,
                y2: w[1].1,
                width: 1.6,
                layer: "back_copper".into(),
                net_name: Some("NRST".into()),
            })
            .collect();
        p.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: "ar-clean-94".into(),
            x1: 415.75,
            y1: 219.50,
            x2: 467.75,
            y2: 271.50,
            width: 1.6,
            layer: "back_copper".into(),
            net_name: Some("NRST".into()),
        });
        p.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: "ar-NRST-319".into(),
            x1: 377.75,
            y1: 201.50,
            x2: 379.75,
            y2: 199.50,
            width: 1.6,
            layer: "back_copper".into(),
            net_name: Some("NRST".into()),
        });
        p.board.vias.push(core_rs::BoardVia {
            id: "arv-NRST-31".into(),
            x: 428.25,
            y: 210.00,
            diameter: 6.0,
            drill: 3.0,
            net_name: Some("NRST".into()),
            stack: None,
        });
        p.board.vias.push(core_rs::BoardVia {
            id: "arv-NRST-30".into(),
            x: 363.75,
            y: 199.50,
            diameter: 6.0,
            drill: 3.0,
            net_name: Some("NRST".into()),
            stack: None,
        });

        let eligible: BTreeSet<String> = p.board.traces.iter().map(|t| t.id.clone()).collect();
        let out = cleanup_routes(&p, &HashMap::new(), &eligible, &BTreeSet::new());
        let trunk: Vec<_> = out
            .iter()
            .filter(|t| t.id != "ar-clean-94" && t.id != "ar-NRST-319")
            .collect();
        assert!(
            trunk.len() <= 6,
            "sawtooth between mid-segment branches should simplify (got {} trunk segs: {:?})",
            trunk.len(),
            trunk
        );
        // Both branch points must remain connected to the simplified trunk.
        for &(bx, by) in &[(415.75, 219.50), (379.75, 199.50)] {
            assert!(
                trunk
                    .iter()
                    .any(|t| point_segment_distance(bx, by, t.x1, t.y1, t.x2, t.y2) <= 1.6 + EPS),
                "branch at ({bx}, {by}) lost contact: {:?}",
                trunk
            );
        }
    }

    #[test]
    fn cleanup_post_chamfer_pull_never_recreates_90_degree_corner() {
        let assert_no_sharp_corners = |label: &str, pts: &[Point], obs: Option<(Point, f64)>| {
            let mut p = board(pts);
            for t in &mut p.board.traces {
                t.width = 1.6;
            }
            if let Some((op, rad)) = obs {
                p.board.vias.push(core_rs::BoardVia {
                    id: "foreign-obs".into(),
                    x: op.0,
                    y: op.1,
                    diameter: rad * 2.0,
                    drill: rad,
                    net_name: Some("OTHER".into()),
                    stack: None,
                });
            }
            let out = clean(&p);
            let vertices: Vec<Point> = std::iter::once((out[0].x1, out[0].y1))
                .chain(out.iter().map(|t| (t.x2, t.y2)))
                .collect();
            for w in vertices.windows(3) {
                assert!(
                    !is_sharp_turn((w[1].0 - w[0].0, w[1].1 - w[0].1), (w[2].0 - w[1].0, w[2].1 - w[1].1)),
                    "{label}: expected zero 90°/sharp interior corners, got: {:?}",
                    vertices
                );
            }
            for t in &out {
                let len = (t.x2 - t.x1).hypot(t.y2 - t.y1);
                assert!(len >= 3.0 - EPS, "{label}: unexpected < 3.0 segment {len:.3}: {:?}", out);
            }
            let mut p2 = p.clone();
            p2.board.traces = out.clone();
            assert_eq!(
                serde_json::to_value(clean(&p2)).unwrap(),
                serde_json::to_value(&out).unwrap(),
                "{label}: cleanup must be idempotent"
            );
        };

        // 1. PMOD_IO3-style 90° corner followed by long 45° run
        assert_no_sharp_corners(
            "PMOD_IO3",
            &[
                (568.0, 212.7),
                (551.75, 212.7),
                (551.75, 197.5),
                (491.75, 137.5),
            ],
            None,
        );

        // 2. NRST-style detour with obstacle preventing direct bypass across the corner
        assert_no_sharp_corners(
            "NRST",
            &[
                (539.75, 331.5),
                (521.75, 349.5),
                (521.75, 387.5),
                (272.55, 387.5),
                (261.05, 376.0),
            ],
            Some(((510.0, 360.0), 6.0)),
        );

        // 3. LED1-style corner with obstacle preventing direct diagonal across (402.75, 222.5)
        assert_no_sharp_corners(
            "LED1",
            &[
                (427.75, 265.5),
                (402.75, 240.5),
                (402.75, 222.5),
                (391.625, 222.5),
            ],
            Some(((396.0, 231.0), 4.0)),
        );
    }
}
