//! Final pass for completed free-routing jobs. Work on a scratch board and
//! recheck actual connectivity with freshly resolved zones before committing.
use super::*;
use crate::auto_router::ProgressReporter;
use crate::common::{connectivity::pour_pad_components, pour_geometry::resolved_copper_regions};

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
    trim_vias(&mut q, lib, nv, progress);
    if progress.is_cancelled() {
        return;
    }
    let regions = resolved_copper_regions(&q, lib);
    let pads = resolve_board_pads(&q, lib);
    let graphics = crate::common::copper_graphics::resolved(&q, lib);
    let outline = board_outline_polygon(&q.board);
    for _ in 0..3 {
        let edits = plan_sweep(&q, nt, &pads, &graphics, outline.as_ref(), progress);
        if edits.is_empty() {
            break;
        }
        let mut removed = BTreeSet::new();
        for (ids, path) in edits {
            if progress.is_cancelled() {
                return;
            }
            let net = q.board.traces[ids[0]].net_name.clone().unwrap();
            let old = ids.map(|i| q.board.traces[i].clone());
            let roots = pour_pad_components(&q, lib, &regions, &net);
            for (i, s) in ids.into_iter().zip(path.windows(2)) {
                let t = &mut q.board.traces[i];
                (t.x1, t.y1) = s[0];
                (t.x2, t.y2) = s[1];
            }
            // Keep indices stable until the end of this sweep.
            for &i in &ids[path.len() - 1..] {
                let t = &mut q.board.traces[i];
                t.net_name = None;
            }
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
            break;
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
// Plan disjoint three-leg windows against both the original copper and
// earlier proposals. A rejected proposal cannot invalidate another edit.
fn plan_sweep(
    q: &Project,
    nt: usize,
    pads: &[BoardPad],
    graphics: &[BoardTrace],
    outline: Option<&Vec<[f64; 2]>>,
    progress: &ProgressReporter,
) -> Vec<([usize; 3], Vec<Point>)> {
    let mut adj: HashMap<_, Vec<usize>> = HashMap::new();
    for (i, t) in q.board.traces.iter().enumerate() {
        for pt in ends(t) {
            adj.entry((t.net_name.clone(), t.layer.clone(), key(pt)))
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
        let incident = |p| &adj[&(t.net_name.clone(), t.layer.clone(), key(p))];
        let other = |p: Point| {
            let list = incident(p);
            if list.len() != 2 {
                return None;
            }
            let &j = list.iter().find(|&&j| j != i)?;
            let u = &q.board.traces[j];
            if j < nt || u.width != t.width {
                return None;
            }
            Some((j, ends(u).into_iter().find(|&z| z != p)?))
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
        // At a free end the new trace cap must fit entirely inside
        // the same pad or annulus that the old trace touched.
        let inside = |pt: Point, at: Point| {
            let r = t.width / 2.;
            q.board.vias.iter().any(|v| {
                v.net_name == t.net_name
                    && v.connects_layer(&t.layer)
                    && (v.x - pt.0).hypot(v.y - pt.1) <= v.diameter / 2. + r
                    && (v.x - at.0).hypot(v.y - at.1) + r <= v.diameter / 2. + EPS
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
                t.width,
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
                || path.windows(2).any(|s| length(s) < t.width)
            {
                return;
            }
            for (u, v) in [(x, path[1]), (y, path[path.len() - 2])] {
                if !movable(u) {
                    for &l in incident(u) {
                        if l == j || l == k {
                            continue;
                        }
                        let Some(z) = ends(&q.board.traces[l]).into_iter().find(|&p| p != u) else {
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
        visit_shortcuts(x, y, movable, inside, consider);
        if let Some(path) = best {
            for s in path.windows(2) {
                let mut temp = t.clone();
                (temp.x1, temp.y1) = s[0];
                (temp.x2, temp.y2) = s[1];
                obstacles.push(temp);
            }
            changed.extend([j, i, k]);
            edits.push(([j, i, k], path));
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
) {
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
    }
}
