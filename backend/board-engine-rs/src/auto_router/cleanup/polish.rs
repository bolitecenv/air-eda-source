//! Final pass for completed free-routing jobs. Work on a scratch board and
//! recheck actual connectivity with freshly resolved zones before committing.
mod landings;
use super::*;
use crate::auto_router::ProgressReporter;
use crate::common::{connectivity::pour_pad_components, pour_geometry::resolved_copper_regions};

/// The HDI router also finishes partially routed boards. It emits only
/// unconstrained nets after nt, and checks the scratch geometry before commit.
pub(in crate::auto_router) fn settle_hdi(
    q: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    nt: usize,
    progress: &ProgressReporter,
) {
    let pads = resolve_board_pads(q, lib);
    let graphics = crate::common::copper_graphics::resolved(q, lib);
    let outline = board_outline_polygon(&q.board);
    for _ in 0..2 {
        landings::settle(q, nt, &pads, &graphics, outline.as_ref(), progress);
    }
    landings::compact(q, nt, &pads, &graphics, outline.as_ref());
}

pub(in crate::auto_router) fn smooth_hdi(
    q: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    nt: usize,
    progress: &ProgressReporter,
) {
    let pads = resolve_board_pads(q, lib);
    let graphics = crate::common::copper_graphics::resolved(q, lib);
    let outline = board_outline_polygon(&q.board);
    // Keep indices stable for the HDI caller's per-net connectivity rollback.
    for reroute in [false, true] {
        for (ids, path) in plan_sweep(q, nt, &pads, &graphics, outline.as_ref(), progress, reroute)
        {
            apply_shortcut(q, &ids, &path);
        }
    }
}

// A single invalid edit must not discard unrelated improvements on a
// large plane net. Preserve indices until the end of each disjoint sweep.
pub(in crate::auto_router) fn select_hdi_shortcuts(
    q: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    nt: usize,
    progress: &ProgressReporter,
    mut keep: impl FnMut(&Project, &str) -> bool,
) {
    let pads = resolve_board_pads(q, lib);
    let graphics = crate::common::copper_graphics::resolved(q, lib);
    let outline = board_outline_polygon(&q.board);
    for reroute in [false, true] {
        for (ids, path) in plan_sweep(q, nt, &pads, &graphics, outline.as_ref(), progress, reroute)
        {
            if progress.is_cancelled() {
                return;
            }
            let old: Vec<_> = ids.iter().map(|&i| q.board.traces[i].clone()).collect();
            let Some(net) = old[0].net_name.as_deref() else {
                continue;
            };
            apply_shortcut(q, &ids, &path);
            if !keep(q, net) {
                for (i, t) in ids.into_iter().zip(old) {
                    q.board.traces[i] = t;
                }
            }
        }
        let suffix = q.board.traces.split_off(nt);
        q.board
            .traces
            .extend(suffix.into_iter().filter(|t| t.net_name.is_some()));
    }
}

fn apply_shortcut(q: &mut Project, ids: &[usize], path: &[Point]) {
    // Use the widest leg for clearance checks and for the actual
    // replacement so a width transition cannot become a neck-down.
    let width = ids
        .iter()
        .map(|&i| q.board.traces[i].width)
        .fold(0., f64::max);
    for (i, s) in ids.iter().copied().zip(path.windows(2)) {
        let t = &mut q.board.traces[i];
        t.width = width;
        (t.x1, t.y1) = s[0];
        (t.x2, t.y2) = s[1];
    }
    // Keep indices stable until the end of this sweep.
    for &i in &ids[path.len() - 1..] {
        let t = &mut q.board.traces[i];
        t.net_name = None;
    }
}

pub(in crate::auto_router) fn polish_completed(
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    nt: usize,
    nv: usize,
    progress: &ProgressReporter,
) {
    if progress.is_cancelled()
        || !p.board.power_paths.is_empty()
        || !p.board.diff_pair_constraints.is_empty()
    {
        return;
    }
    let before = board_connectivity(p, lib);
    if !before.open_connections.is_empty()
        || before
            .nets
            .iter()
            .any(|n| n.connected_segments != n.required_segments)
    {
        return;
    }
    progress.report(|s| s.message = "余分なビアと短い折り返しを整理中…".into());
    let baseline = physical_issue_fingerprints(p, lib);
    let mut q = p.clone();
    // Grid landings can touch without sharing an endpoint. Expose those
    // bends to the same chain search as exact grid junctions.
    align_joints(&mut q, lib, |i, _| i < nt, progress);
    trim_vias(&mut q, lib, nv, progress);
    if progress.is_cancelled() {
        return;
    }
    let regions = resolved_copper_regions(&q, lib);
    let pads = resolve_board_pads(&q, lib);
    let graphics = crate::common::copper_graphics::resolved(&q, lib);
    let outline = board_outline_polygon(&q.board);
    // Exhaust bend-removing shortcuts before spending a turn on a
    // smoother detour. Then revisit the neighboring bends once.
    let mut stalled = false;
    for pass in 0..=4 {
        let reroute = pass == 3;
        if stalled && pass < 3 {
            continue;
        }
        let edits = plan_sweep(
            &q,
            nt,
            &pads,
            &graphics,
            outline.as_ref(),
            progress,
            reroute,
        );

        let mut removed = BTreeSet::new();
        for (ids, path) in edits {
            if progress.is_cancelled() {
                return;
            }
            let net = q.board.traces[ids[0]].net_name.clone().unwrap();
            let old: Vec<_> = ids.iter().map(|&i| q.board.traces[i].clone()).collect();
            let roots = pour_pad_components(&q, lib, &regions, &net);
            apply_shortcut(&mut q, &ids, &path);
            let next = pour_pad_components(&q, lib, &regions, &net);
            if crate::auto_router::bridge::preserves_groups(&roots.pads, &next.pads) {
                removed.extend(ids[path.len() - 1..].iter().copied());
            } else {
                for (i, t) in ids.into_iter().zip(old) {
                    q.board.traces[i] = t;
                }
            }
        }
        if removed.is_empty() {
            stalled = true;
            continue;
        }
        let mut idx = 0;
        q.board.traces.retain(|_| {
            idx += 1;
            !removed.contains(&(idx - 1))
        });
    }
    if progress.is_cancelled() {
        return;
    }
    landings::settle(&mut q, nt, &pads, &graphics, outline.as_ref(), progress);
    let after = board_connectivity(&q, lib);
    if after.open_connections.is_empty()
        && after.nets.len() == before.nets.len()
        && before.nets.iter().all(|n| {
            after.nets.iter().any(|m| {
                m.net_name == n.net_name
                    && m.required_segments == n.required_segments
                    && m.connected_segments == n.connected_segments
            })
        })
        && physical_issue_fingerprints(&q, lib).is_subset(&baseline)
        && !progress.is_cancelled()
    {
        *p = q;
    }
}

fn trim_vias(
    q: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    nv: usize,
    progress: &ProgressReporter,
) {
    let regions = resolved_copper_regions(q, lib);
    // A barrel can also bridge two tracks on one layer or contact a pour.
    // Check the pad groups after each deletion, including previous edits.
    for i in (nv..q.board.vias.len()).rev() {
        if progress.is_cancelled() {
            return;
        }
        let v = &q.board.vias[i];
        let Some(net) = v.net_name.clone() else {
            continue;
        };
        if !v.id.starts_with("arv-")
            || v.stack.is_some()
            || q.board.zones.iter().any(|z| z.net_name == net)
        {
            continue;
        }
        let mut layers = q
            .board
            .traces
            .iter()
            .filter(|t| {
                t.net_name == v.net_name
                    && v.connects_layer(&t.layer)
                    && point_segment_distance(v.x, v.y, t.x1, t.y1, t.x2, t.y2)
                        <= (v.diameter + t.width) / 2. + EPS
            })
            .map(|t| &t.layer);
        if let Some(layer) = layers.next() {
            if layers.any(|l| l != layer) {
                continue;
            }
        }
        let old = pour_pad_components(q, lib, &regions, &net);
        let removed = q.board.vias.remove(i);
        let new = pour_pad_components(q, lib, &regions, &net);
        if !crate::auto_router::bridge::preserves_groups(&old.pads, &new.pads) {
            q.board.vias.insert(i, removed);
        }
    }
}
// Different grid origins can produce the same physical junction a few
// ulps apart. Match the tolerance used when counting unbranched bends.
fn junction(p: Point) -> (i64, i64) {
    ((p.0 / EPS).round() as i64, (p.1 / EPS).round() as i64)
}

// Plan disjoint three- to five-leg windows against both the original copper and
// earlier proposals. A rejected proposal cannot invalidate another edit.
fn plan_sweep(
    q: &Project,
    nt: usize,
    pads: &[BoardPad],
    graphics: &[BoardTrace],
    outline: Option<&Vec<[f64; 2]>>,
    progress: &ProgressReporter,
    reroute: bool,
) -> Vec<(Vec<usize>, Vec<Point>)> {
    let mut adj: HashMap<_, Vec<usize>> = HashMap::new();
    for (i, t) in q.board.traces.iter().enumerate() {
        for pt in ends(t) {
            adj.entry((t.net_name.clone(), t.layer.clone(), junction(pt)))
                .or_default()
                .push(i);
        }
    }
    let mut changed = BTreeSet::new();
    let mut edits = vec![];
    let mut obstacles = graphics.to_vec();
    for i in nt..q.board.traces.len() {
        if progress.is_cancelled() {
            return vec![];
        }
        let t = &q.board.traces[i];
        let [a, b] = ends(t);
        if length(&[a, b]) > 10. + EPS || !copper(&t.layer) || t.net_name.is_none() {
            continue;
        }
        let incident = |p| &adj[&(t.net_name.clone(), t.layer.clone(), junction(p))];
        let other = |p: Point| {
            let list = incident(p);
            if list.len() != 2 {
                return None;
            }
            let &j = list.iter().find(|&&j| j != i)?;
            let u = &q.board.traces[j];
            if j < nt {
                return None;
            }
            Some((
                j,
                ends(u).into_iter().find(|&z| junction(z) != junction(p))?,
            ))
        };
        let (Some((j, x)), Some((k, y))) = (other(a), other(b)) else {
            continue;
        };
        if j == k
            || x == y
            || [j, i, k]
                .iter()
                .any(|n| changed.contains(n) || !q.board.traces[*n].id.starts_with("ar-"))
        {
            continue;
        }
        let old = [x, a, b, y];
        if short_jogs(&old) == 0 {
            continue;
        }
        let width = t
            .width
            .max(q.board.traces[j].width)
            .max(q.board.traces[k].width);
        // Keep the cap inside its original pad. At a via the centerline
        // must reach the copper disk on this layer, not just graze it.
        let inside = |pt: Point, at: Point| {
            let r = width / 2.;
            q.board.vias.iter().any(|v| {
                v.net_name == t.net_name
                    && v.connects_layer(&t.layer)
                    && (v.x - pt.0).hypot(v.y - pt.1) <= v.diameter_on(&t.layer) / 2. + r
                    && (v.x - at.0).hypot(v.y - at.1) <= v.diameter_on(&t.layer) / 2. + EPS
            }) || pads.iter().any(|pad| {
                pad.net == t.net_name
                    && pad_on(pad, &t.layer)
                    && pad.land().point_sdf(pt.0, pt.1) <= r
                    && pad.land().point_sdf(at.0, at.1) <= -r + EPS
            })
        };
        let clear = |a, b| {
            segment_clears_board(
                q,
                pads,
                &q.board.traces,
                &obstacles,
                outline,
                &t.layer,
                t.net_name.as_deref(),
                width,
                a,
                b,
                &|_| false,
            )
        };
        let movable = |p| incident(p).len() == 1;
        let mut best = None;
        let mut score = (3, length(&old));
        let consider = |path: Vec<Point>| {
            let len = length(&path);
            if len > length(&old) + EPS
                || (path.len() - 1, len) >= score
                || path.windows(2).any(|s| length(s) < width)
            {
                return;
            }
            for (u, v) in [(x, path[1]), (y, path[path.len() - 2])] {
                if !movable(u) {
                    for &l in incident(u) {
                        if l == j || l == k {
                            continue;
                        }
                        let Some(z) = ends(&q.board.traces[l])
                            .into_iter()
                            .find(|&p| junction(p) != junction(u))
                        else {
                            return;
                        };
                        if is_sharp_turn((u.0 - z.0, u.1 - z.1), (v.0 - u.0, v.1 - u.1)) {
                            return;
                        }
                    }
                }
            }
            if path.windows(2).all(|s| clear(s[0], s[1])) {
                score = (path.len() - 1, len);
                best = Some(path);
            }
        };
        let (left, right) = visit_shortcuts(x, y, movable, inside, consider);
        if reroute && best.is_none() && incident(x).len() <= 2 && incident(y).len() <= 2 {
            best = search_two_turns(
                &left,
                &right,
                length(&old),
                width,
                |path| {
                    contour::joins_are_smooth(&old, path, |p| {
                        let &l = incident(p).iter().find(|&&l| l != j && l != k)?;
                        ends(&q.board.traces[l])
                            .into_iter()
                            .find(|&z| junction(z) != junction(p))
                    })
                },
                clear,
            );
        }
        let mut ids = vec![j, i, k];
        if best.is_none() && !reroute {
            let outer = |p: Point, inner: usize| {
                let list = incident(p);
                if list.len() != 2 {
                    return None;
                }
                let &l = list.iter().find(|&&l| l != inner)?;
                let t = &q.board.traces[l];
                if l < nt
                    || changed.contains(&l)
                    || ids.contains(&l)
                    || !t.id.starts_with("ar-")
                    || t.width != width
                {
                    return None;
                }
                Some((
                    l,
                    ends(t).into_iter().find(|&z| junction(z) != junction(p))?,
                ))
            };
            let left = outer(x, j);
            let right = outer(y, k);
            if (left.is_some() || right.is_some())
                && (left.is_some() || movable(x))
                && (right.is_some() || movable(y))
                && (left.is_none() || left.map(|v| v.0) != right.map(|v| v.0))
            {
                if let Some(path) =
                    slide(&old, left.map(|v| v.1), right.map(|v| v.1), width, &clear)
                {
                    if let Some((l, _)) = left {
                        ids.insert(0, l)
                    }
                    if let Some((l, _)) = right {
                        ids.push(l)
                    }
                    best = Some(path);
                }
            }
        }
        if let Some(path) = best {
            for s in path.windows(2) {
                let mut temp = t.clone();
                temp.width = width;
                (temp.x1, temp.y1) = s[0];
                (temp.x2, temp.y2) = s[1];
                obstacles.push(temp);
            }
            changed.extend(ids.iter().copied());
            edits.push((ids, path));
        }
    }

    edits
}

fn visit_shortcuts(
    x: Point,
    y: Point,
    movable: impl Fn(Point) -> bool,
    inside: impl Fn(Point, Point) -> bool,
    mut consider: impl FnMut(Vec<Point>),
) -> (Vec<Point>, Vec<Point>) {
    for path in shortcuts(x, y) {
        consider(path);
    }
    // Project out the separation normal to a legal straight track.
    // Split that displacement between the two terminals in several ratios.
    for (dx, dy) in [(1., 0.), (0., 1.), (1., 1.), (1., -1.)] {
        let gap = ((y.0 - x.0) * dx + (y.1 - x.1) * dy) / (dx * dx + dy * dy);
        for f in [0.5, 0., 1., 0.25, 0.75] {
            let u = (x.0 + gap * dx * f, x.1 + gap * dy * f);
            let v = (y.0 - gap * dx * (1. - f), y.1 - gap * dy * (1. - f));
            if (u == x || movable(x) && inside(x, u)) && (v == y || movable(y) && inside(y, v)) {
                consider(vec![u, v]);
            }
        }
    }
    {
        // Sample one-bend alternatives on the terminal copper (10 units/mm).
        let offsets = |p: Point| {
            let mut out = vec![p];
            if movable(p) {
                for d in [0.5, 1., 1.5, 2., 2.5, 3., 4., 5., 6., 8.] {
                    for (u, v) in [
                        (0., 1.),
                        (1., 0.),
                        (-1., 0.),
                        (0., -1.),
                        (1., 1.),
                        (-1., 1.),
                        (-1., -1.),
                        (1., -1.),
                    ] {
                        let at = (p.0 + u * d, p.1 + v * d);
                        if inside(p, at) {
                            out.push(at);
                        }
                    }
                }
            }
            out
        };
        let left = offsets(x);
        let right = offsets(y);
        for &u in &left {
            for &v in &right {
                for path in shortcuts(u, v) {
                    consider(path);
                }
            }
        }
        (left, right)
    }
}

// Bounded A* for two-turn detours. A node keeps the first bend and
// its incoming direction, so equal-distance arrivals never overwrite
// each other. Finish with the two possible octilinear one-turn tails.
fn search_two_turns(
    starts: &[Point],
    goals: &[Point],
    limit: f64,
    width: f64,
    join: impl Fn(&[Point]) -> bool,
    clear: impl Fn(Point, Point) -> bool,
) -> Option<Vec<Point>> {
    use std::{cmp::Reverse, collections::BinaryHeap};
    let distance = |a: Point, b: Point| {
        let dx = (a.0 - b.0).abs();
        let dy = (a.1 - b.1).abs();
        dx.max(dy) + (std::f64::consts::SQRT_2 - 1.) * dx.min(dy)
    };
    let sharp = |a: Point, b: Point, c: Point| {
        is_sharp_turn((b.0 - a.0, b.1 - a.1), (c.0 - b.0, c.1 - b.1))
    };
    let mut queue = BinaryHeap::new();
    // Non-negative distances have the same order as their IEEE bits.
    // Index breaks ties deterministically, without comparing coordinates.
    let mut nodes = Vec::new();
    for &a in starts {
        for &b in goals {
            let h = distance(a, b);
            if h <= limit + EPS {
                queue.push(Reverse((h.to_bits(), nodes.len())));
                nodes.push((a, a, b));
            }
        }
    }
    let mut visibility = HashMap::new();
    // Cap work per window, including large pads with many launch points.
    for _ in 0..2048 {
        let Reverse((_, idx)) = queue.pop()?;
        let (a, p, b) = nodes[idx];
        if a == p {
            // Split either component of the octile shortest path.
            let dx = b.0 - a.0;
            let dy = b.1 - a.1;
            let d = dx.abs().min(dy.abs());
            let diag = (d * dx.signum(), d * dy.signum());
            for (u, v) in [diag, (dx - diag.0, dy - diag.1)] {
                let run = u.hypot(v);
                if run < 2. * width {
                    continue;
                }
                for f in [
                    0.5,
                    0.25,
                    0.75,
                    0.125,
                    0.875,
                    0.375,
                    0.625,
                    width / run,
                    1. - width / run,
                ] {
                    let q = (a.0 + u * f, a.1 + v * f);
                    let g = run * f;
                    let estimate = g + distance(q, b);
                    if g + EPS >= width && estimate <= limit + EPS {
                        queue.push(Reverse((estimate.to_bits(), nodes.len())));
                        nodes.push((a, q, b));
                    }
                }
            }
            // Also probe outside the shortest-path rectangle when moving
            // the two landings has freed some length for a detour.
            for (u, v) in [
                (1., 0.),
                (0., 1.),
                (-1., 0.),
                (0., -1.),
                (1., 1.),
                (-1., 1.),
                (-1., -1.),
                (1., -1.),
            ] {
                if u * dx + v * dy <= 0. {
                    continue;
                }
                for g in [width, 2. * width, 4. * width, 8. * width] {
                    let f = g / f64::hypot(u, v);
                    let q = (a.0 + u * f, a.1 + v * f);
                    let estimate = g + distance(q, b);
                    if estimate <= limit + EPS {
                        queue.push(Reverse((estimate.to_bits(), nodes.len())));
                        nodes.push((a, q, b));
                    }
                }
            }
            continue;
        }
        for tail in shortcuts(p, b) {
            if tail.len() != 3 || sharp(a, p, tail[1]) || dir_bucket(a, p) == dir_bucket(p, tail[1])
            {
                continue;
            }
            let path = [a, p, tail[1], b];
            if short_jogs(&path) > 0
                || path.windows(2).any(|w| length(w) + EPS < width)
                || length(&path) > limit + EPS
                || !join(&path)
            {
                continue;
            }
            if path.windows(2).all(|w| {
                let edge = (key(w[0]), key(w[1]));
                *visibility.entry(edge).or_insert_with(|| clear(w[0], w[1]))
            }) {
                return Some(path.to_vec());
            }
        }
    }
    None
}

// Slide the two bends on either side of a jog along their existing
// tracks, keeping the outer endpoints and approach angles fixed.
fn slide(
    old: &[Point; 4],
    left: Option<Point>,
    right: Option<Point>,
    width: f64,
    clear: &impl Fn(Point, Point) -> bool,
) -> Option<Vec<Point>> {
    let samples = |p: Point, anchor: Option<Point>| {
        let mut out = vec![p];
        if let Some(a) = anchor {
            let (x, y) = ((p.0 - a.0).abs(), (p.1 - a.1).abs());
            if x.min(y) > EPS && (x - y).abs() > EPS {
                return out;
            }
            let dx = (p.0 - a.0).signum();
            let dy = (p.1 - a.1).signum();
            let dx = if (p.0 - a.0).abs() < EPS { 0. } else { dx };
            let dy = if (p.1 - a.1).abs() < EPS { 0. } else { dy };
            for step in [
                0.1, 0.25, 0.5, 0.75, 1., 1.25, 1.5, 1.75, 2., 2.5, 3., 3.5, 4., 4.5, 5., 6., 7.,
                8., 9., 10.,
            ] {
                for f in [step, -step] {
                    let q = (p.0 + dx * f, p.1 + dy * f);
                    if (q.0 - a.0) * dx + (q.1 - a.1) * dy > EPS {
                        out.push(q);
                    }
                }
            }
        }
        out
    };
    let limit = length(old)
        + left.map_or(0., |p| length(&[p, old[0]]))
        + right.map_or(0., |p| length(&[p, old[3]]));
    let mut best = None;
    let mut score = (usize::MAX, limit);
    let right_points = samples(old[3], right);
    for a in samples(old[0], left) {
        for &b in &right_points {
            for mut path in shortcuts(a, b) {
                if let Some(p) = left {
                    path.insert(0, p);
                }
                if let Some(p) = right {
                    path.push(p);
                }
                if length(&path) > limit + EPS
                    || (path.len(), length(&path)) >= score
                    || short_jogs(&path) > 0
                    || path.windows(2).any(|w| length(w) < width)
                    || path.windows(3).any(|w| {
                        is_sharp_turn(
                            (w[1].0 - w[0].0, w[1].1 - w[0].1),
                            (w[2].0 - w[1].0, w[2].1 - w[1].1),
                        )
                    })
                {
                    continue;
                }
                if path.windows(2).all(|w| clear(w[0], w[1])) {
                    score = (path.len(), length(&path));
                    best = Some(path);
                }
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn junctions_tolerate_roundoff_at_branch_points() {
        assert_eq!(junction((1., 0.1 + 0.2)), junction((1., 0.3)));
        assert_ne!(junction((1., 0.3 + 2. * EPS)), junction((1., 0.3)));
    }

    #[test]
    fn sliding_keeps_the_outer_anchors_and_avoids_short_reversals() {
        let old = [(0., 0.), (10., 0.), (12., 2.), (30., 2.)];
        let start = (-8., -8.);
        let end = (38., 10.);
        let path = slide(&old, Some(start), Some(end), 1.5, &|_, _| true).unwrap();
        assert_eq!(path.first(), Some(&start));
        assert_eq!(path.last(), Some(&end));
        assert_eq!(short_jogs(&path), 0);
        assert!(length(&path) <= length(&[start, old[0], old[1], old[2], old[3], end]) + EPS);
        assert!(slide(&old, Some(start), Some(end), 1.5, &|_, _| false).is_none());
    }

    #[test]
    fn two_turn_search_crosses_a_slot_without_a_short_reversal() {
        let a = (0., 0.);
        let b = (34., 4.);
        let old = [a, (15., 0.), (19., 4.), b];
        assert_eq!(short_jogs(&old), 1);
        // The middle track has to run between two obstacles.
        let clear = |u: Point, v: Point| v.0 <= 5. || u.0 >= 29. || (u.1 == 2. && v.1 == 2.);
        let path = search_two_turns(&[a], &[b], length(&old), 1.5, |_| true, clear).unwrap();
        assert_eq!(path, [a, (2., 2.), (32., 2.), b]);
        assert_eq!(short_jogs(&path), 0);
        assert!((length(&path) - length(&old)).abs() < EPS);
    }

    #[test]
    fn two_turn_search_respects_length_clearance_and_join_limits() {
        let route = |limit, join, clear| {
            search_two_turns(
                &[(0., 0.)],
                &[(34., 4.)],
                limit,
                1.5,
                |_| join,
                |_, _| clear,
            )
        };
        assert!(route(35., true, true).is_none());
        assert!(route(36., false, true).is_none());
        assert!(route(36., true, false).is_none());
    }
}
