//! Clearance-aware string pulling of scalar copper after routing. Work on physical
//! degree-two chains, never across a pad, via, branch, width or layer transition.
use crate::common::{connectivity::board_connectivity, drc::*, footprint::*, geometry::*};
use crate::ComponentFootprint;
use core_rs::{BoardTrace, Project};
use std::collections::{BTreeSet, HashMap};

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
fn pad_on(p: &BoardPad, layer: &str) -> bool {
    p.plated
        || (p.side == "front" && layer == "front_copper")
        || (p.side == "back" && layer == "back_copper")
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
                        if (q2.0 - q1.0).hypot(q2.1 - q1.1) < 0.25 || !clear(q1, q2) {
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

fn pull(points: &[Point], clear: impl Fn(Point, Point) -> bool) -> Vec<Point> {
    let n = points.len();
    if n < 3 {
        return points.to_vec();
    }
    let mut lengths = vec![0.0; n];
    for i in 1..n {
        lengths[i] = lengths[i - 1] + length(&points[i - 1..=i]);
    }
    let mut best: Vec<(usize, f64, usize, Vec<Point>)> =
        vec![(usize::MAX, f64::INFINITY, 0, vec![]); n];
    best[0] = (0, 0.0, 0, vec![]);
    for j in 1..n {
        // An unchanged edge is always a valid fallback, including a necessary
        // fine-pitch neck. New shortcuts cannot introduce sub-0.3 mm fragments.
        best[j] = (
            best[j - 1].0 + 1,
            best[j - 1].1 + length(&points[j - 1..=j]),
            j - 1,
            points[j - 1..=j].to_vec(),
        );
        for i in j.saturating_sub(64)..j - 1 {
            for path in shortcuts(points[i], points[j]) {
                let len = length(&path);
                let cost = (best[i].0 + path.len() - 1, best[i].1 + len);
                if len > lengths[j] - lengths[i] + EPS
                    || cost.0 > best[j].0
                    || (cost.0 == best[j].0 && cost.1 >= best[j].1 - EPS)
                {
                    continue;
                }
                if path
                    .windows(2)
                    .any(|w| length(w) < 3.0 - EPS || !clear(w[0], w[1]))
                {
                    continue;
                }
                best[j] = (cost.0, cost.1, i, path);
            }
        }
    }
    let mut chunks = vec![];
    let mut j = n - 1;
    while j > 0 {
        chunks.push(best[j].3.clone());
        j = best[j].2;
    }
    let mut result = vec![points[0]];
    for chunk in chunks.into_iter().rev() {
        result.extend_from_slice(&chunk[1..]);
    }
    // Never count retraced copper as useful routing or create a self-contact.
    for i in 0..result.len() - 1 {
        for j in i + 2..result.len() - 1 {
            if segment_segment_distance(result[i], result[i + 1], result[j], result[j + 1]) < EPS {
                return points.to_vec();
            }
        }
    }
    result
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
        let rules = &project.design_rules;
        let clear = |a: Point, b: Point| {
            !pads.iter().any(|p| {
                p.net != t.net_name
                    && pad_on(p, &t.layer)
                    && p.land().line_gap([a.0, a.1], [b.0, b.1], t.width)
                        < rules.min_clearance - EPS
            }) && !traces.iter().chain(graphics.iter()).any(|u| {
                !removed.contains(&u.id)
                    && u.layer == t.layer
                    && u.net_name != t.net_name
                    && segment_segment_distance(a, b, ends(u)[0], ends(u)[1])
                        < t.width / 2.0 + u.width / 2.0 + rules.min_clearance - EPS
            }) && !project.board.vias.iter().any(|v| {
                v.net_name != t.net_name
                    && point_segment_distance(v.x, v.y, a.0, a.1, b.0, b.1)
                        < t.width / 2.0 + v.diameter / 2.0 + rules.min_via_track_clearance - EPS
            }) && outline.as_ref().is_none_or(|o| {
                point_in_polygon(a.0, a.1, o)
                    && point_in_polygon(b.0, b.1, o)
                    && segment_polygon_boundary_distance(a, b, o)
                        >= t.width / 2.0 + rules.min_edge_clearance - EPS
            })
        };
        let pulled = pull(&points, clear);
        let chamfered = chamfer_right_angles(&pulled, t.width, clear);
        let cleaned_pts = if chamfered != pulled {
            pull(&chamfered, clear)
        } else {
            chamfered
        };
        if cleaned_pts == points {
            continue;
        }
        let replacement: Vec<_> = cleaned_pts
            .windows(2)
            .map(|w| BoardTrace {
                x1: w[0].0,
                y1: w[0].1,
                x2: w[1].0,
                y2: w[1].1,
                ..t.clone()
            })
            .collect();
        let old: Vec<_> = chain.iter().map(|&i| &original[i]).collect();
        // Degree-two endpoints alone do not describe a poured net: a trace
        // body can be the only bridge to a land, barrel, other track or island.
        // Preserve every such contact witness before shortening this chain.
        let loses_contact = |touch: &dyn Fn(&BoardTrace) -> bool| {
            old.iter().any(|t| touch(t)) && !replacement.iter().any(touch)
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
                    && !old.iter().any(|t| t.id == u.id)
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
            continue;
        }
        let mut replacement = replacement;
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
        // Refill-aware connectivity is authoritative. Even shortening a foreign
        // track can alter a thermal spoke/island when pours are regenerated;
        // cached contact witnesses cannot prove those resulting connections.
        let mut scratch = project.clone();
        scratch.board.traces = traces
            .iter()
            .filter(|u| !removed.contains(&u.id) && !old.iter().any(|v| v.id == u.id))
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
            continue;
        }
        let old_ids: Vec<String> = chain.iter().map(|&i| original[i].id.clone()).collect();
        for id in &old_ids {
            removed.insert(id.clone());
        }
        traces.extend(replacement.clone());
        chain_edits.push((old_ids, replacement));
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
                    let rules = &project.design_rules;
                    let clear_home = |a: Point, b: Point| {
                        !pads.iter().any(|p| {
                            p.net.as_deref() != Some(net.as_str())
                                && pad_on(p, &home_layer)
                                && p.land().line_gap([a.0, a.1], [b.0, b.1], width)
                                    < rules.min_clearance - EPS
                        }) && !project.board.traces.iter().chain(graphics.iter()).any(|u| {
                            u.layer == home_layer
                                && u.net_name.as_deref() != Some(net.as_str())
                                && segment_segment_distance(a, b, ends(u)[0], ends(u)[1])
                                    < width / 2.0 + u.width / 2.0 + rules.min_clearance - EPS
                        }) && !project.board.vias.iter().any(|v| {
                            v.net_name.as_deref() != Some(net.as_str())
                                && point_segment_distance(v.x, v.y, a.0, a.1, b.0, b.1)
                                    < width / 2.0
                                        + v.diameter / 2.0
                                        + rules.min_via_track_clearance
                                        - EPS
                        }) && outline.as_ref().is_none_or(|o| {
                            point_in_polygon(a.0, a.1, o)
                                && point_in_polygon(b.0, b.1, o)
                                && segment_polygon_boundary_distance(a, b, o)
                                    >= width / 2.0 + rules.min_edge_clearance - EPS
                        })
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

pub(super) fn routing_issue_fingerprints(
    p: &Project,
    library: &HashMap<String, ComponentFootprint>,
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
        .map(|i| serde_json::to_string(&i).unwrap())
        .collect()
}

#[cfg(test)]
mod tests {

    use super::*;

    fn trace(id: &str, a: Point, b: Point, net: &str) -> BoardTrace {
        BoardTrace {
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

    #[test]
    fn prunes_redundant_parallel_loop_trace_between_connected_pads() {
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
}
