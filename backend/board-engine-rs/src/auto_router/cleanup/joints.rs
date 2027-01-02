//! The fine grid can land on the round cap of a track from a different
//! pitch. Copper contact is enough for routing, but the editable lines
//! should share an endpoint wherever the two runs can meet cleanly.
use super::*;
use crate::auto_router::ProgressReporter;

type End = (usize, usize);

fn meeting(a: Point, x: Point, b: Point, y: Point, reach: f64) -> Option<Point> {
    let sub = |a: Point, b: Point| (a.0 - b.0, a.1 - b.1);
    let dot = |a: Point, b: Point| a.0 * b.0 + a.1 * b.1;
    let cross = |a: Point, b: Point| a.0 * b.1 - a.1 * b.0;
    let unit = |p: Point| {
        let d = p.0.hypot(p.1);
        if d > EPS { Some((p.0 / d, p.1 / d)) } else { None }
    };
    let u = unit(sub(x, a))?;
    let v = unit(sub(y, b))?;
    let gap = sub(b, a);
    let det = cross(u, v);
    // Only straight continuations and 45-degree bends, never a hairpin.
    if dot(u, v) > -0.7 {
        return None;
    }
    let p = if det.abs() < EPS {
        if cross(gap, u).abs() > EPS {
            return None;
        }
        ((a.0 + b.0) / 2., (a.1 + b.1) / 2.)
    } else {
        if (det.abs() - std::f64::consts::FRAC_1_SQRT_2).abs() > EPS {
            return None;
        }
        let t = cross(gap, v) / det;
        (a.0 + t * u.0, a.1 + t * u.1)
    };
    // Do not reverse a short run or chase a remote intersection.
    if dot(sub(x, p), u) <= EPS
        || dot(sub(y, p), v) <= EPS
        || length(&[a, p]) > reach * 1.5
        || length(&[b, p]) > reach * 1.5
    {
        return None;
    }
    Some(p)
}

pub(in crate::auto_router) fn align_joints(
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    fixed: impl Fn(usize, &str) -> bool,
    progress: &ProgressReporter,
) {
    if progress.is_cancelled()
        || !p.board.power_paths.is_empty()
        || !p.board.diff_pair_constraints.is_empty()
    {
        return;
    }
    align_by_id(p, lib, fixed, progress);
}

// HDI passes can target a validated set of unconstrained generated traces.
// The caller additionally rechecks the complete design after the edit.
pub(in crate::auto_router) fn align_selected(
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    fixed_net: impl Fn(usize, &str) -> bool,
    progress: &ProgressReporter,
) {
    // HDI locks nets. The ordinary cleanup callback receives trace IDs.
    // Compute the mask once before mutating the project.
    let locked: Vec<_> = p
        .board
        .traces
        .iter()
        .enumerate()
        .map(|(i, t)| t.net_name.as_deref().is_none_or(|name| fixed_net(i, name)))
        .collect();
    align_by_id(p, lib, |i, _| locked[i], progress);
}

fn align_by_id(
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    fixed: impl Fn(usize, &str) -> bool,
    progress: &ProgressReporter,
) {
    let proposals = joint_proposals(&p.board.traces, fixed, progress);
    if proposals.is_empty() || progress.is_cancelled() {
        return;
    }
    let pads = resolve_board_pads(p, lib);
    let graphics = crate::common::copper_graphics::resolved(p, lib);
    let outline = board_outline_polygon(&p.board);
    let mut q = p.clone();
    let mut changed = false;
    for (pair, at) in proposals {
        if progress.is_cancelled() {
            return;
        }
        if !pair.iter().all(|&(i, k)| {
            let t = &q.board.traces[i];
            let far = ends(t)[1 - k];
            let tip = ends(t)[k];
            let forward = (tip.0 - far.0) * (at.0 - far.0) + (tip.1 - far.1) * (at.1 - far.1);
            // A trimmed cap must not lose an existing branch contact.
            let retained = length(&[far, at]) >= length(&[far, tip])
                || q.board.traces.iter().enumerate().all(|(j, other)| {
                    if pair.iter().any(|&(id, _)| id == j)
                        || other.layer != t.layer
                        || other.net_name != t.net_name
                    {
                        return true;
                    }
                    let [a, b] = ends(other);
                    let reach = (t.width + other.width) / 2. + EPS;
                    point_segment_distance(tip.0, tip.1, a.0, a.1, b.0, b.1) > reach
                        || segment_segment_distance(far, at, a, b) <= reach
                });
            forward > EPS
                && retained
                && segment_clears_board(
                    &q,
                    &pads,
                    &q.board.traces,
                    &graphics,
                    outline.as_ref(),
                    &t.layer,
                    t.net_name.as_deref(),
                    t.width,
                    at,
                    far,
                    &|_| false,
                )
        }) {
            continue;
        }
        for (i, k) in pair {
            let t = &mut q.board.traces[i];
            if k == 0 {
                (t.x1, t.y1) = at;
            } else {
                (t.x2, t.y2) = at;
            }
        }
        changed = true;
    }
    if !changed || progress.is_cancelled() {
        return;
    }
    let before = board_connectivity(p, lib);
    let after = board_connectivity(&q, lib);
    if before.open_connections.len() != after.open_connections.len()
        || before.nets.len() != after.nets.len()
    {
        return;
    }
    if !before.nets.iter().all(|n| {
        after.nets.iter().any(|m| {
            m.net_name == n.net_name
                && m.required_segments == n.required_segments
                && m.connected_segments == n.connected_segments
        })
    }) {
        return;
    }
    if !before.open_connections.is_empty() {
        use crate::common::{
            connectivity::pour_pad_components, pour_geometry::resolved_copper_regions,
        };
        let old = resolved_copper_regions(p, lib);
        let new = resolved_copper_regions(&q, lib);
        for n in &before.nets {
            if n.required_segments != n.connected_segments
                && !crate::auto_router::bridge::preserves_groups(
                    &pour_pad_components(p, lib, &old, &n.net_name).pads,
                    &pour_pad_components(&q, lib, &new, &n.net_name).pads,
                )
            {
                return;
            }
        }
    }
    if physical_issue_fingerprints(&q, lib).is_subset(&physical_issue_fingerprints(p, lib))
        && !progress.is_cancelled()
    {
        p.board.traces = q.board.traces;
    }
}

fn joint_proposals(
    traces: &[BoardTrace],
    fixed: impl Fn(usize, &str) -> bool,
    progress: &ProgressReporter,
) -> Vec<([End; 2], Point)> {
    let mut groups = std::collections::BTreeMap::new();
    for (i, t) in traces.iter().enumerate() {
        let Some(net) = t.net_name.as_deref() else {
            continue;
        };
        if copper(&t.layer) {
            groups
                .entry((net, t.layer.as_str()))
                .or_insert_with(Vec::new)
                .extend([(i, 0usize), (i, 1)]);
        }
    }
    let point = |(i, k): End| ends(&traces[i])[k];
    let mut proposals = Vec::new();
    for (_, mut tips) in groups {
        if progress.is_cancelled() {
            return Vec::new();
        }
        tips.sort_by(|&a, &b| point(a).0.total_cmp(&point(b).0));
        let max_width = tips
            .iter()
            .map(|&(i, _)| traces[i].width)
            .fold(0., f64::max);
        // Count exact connections and protected ends as well. Never pull
        // a corner apart, or guess which branch to move at a junction.
        let mut degree = vec![0; tips.len()];
        let mut pairs = vec![];
        for (i, &e) in tips.iter().enumerate() {
            let a = point(e);
            for j in i + 1..tips.len() {
                let f = tips[j];
                let b = point(f);
                if b.0 - a.0 > max_width + EPS {
                    break;
                }
                let reach = (traces[e.0].width + traces[f.0].width) / 2.;
                let gap = length(&[a, b]);
                if e.0 == f.0 || gap > reach + EPS {
                    continue;
                }
                // A very short leg can put both caps within reach. Only
                // competing continuations are ambiguous, but an exact
                // junction always locks its endpoint.
                if gap > EPS {
                    let Some(at) =
                        meeting(a, point((e.0, 1 - e.1)), b, point((f.0, 1 - f.1)), reach)
                    else {
                        continue;
                    };
                    if degree[i] == 0 && degree[j] == 0 {
                        pairs.push((i, j, at));
                    }
                }
                degree[i] += 1;
                degree[j] += 1;
            }
        }
        for (i, j, at) in pairs {
            if degree[i] != 1 || degree[j] != 1 {
                continue;
            }
            let (e, f) = (tips[i], tips[j]);
            if [e, f]
                .iter()
                .any(|&(k, _)| !traces[k].id.starts_with("ar-") || fixed(k, &traces[k].id))
            {
                continue;
            }
            proposals.push(([e, f], at));
        }
    }
    proposals
}
