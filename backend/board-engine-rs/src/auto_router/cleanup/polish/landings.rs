//! Residual 45-degree contacts after the ordinary two-leg join pass.
//! Try a common point for the whole fork. A fixed stitch pins that point,
//! while a movable leg may slide its next elbow or land on its original via.
//! The caller works on a scratch board and verifies connectivity and DRC.
use super::*;
// Trace index and endpoint (0 or 1).
type End = (usize, usize);
type Junctions = HashMap<(Option<String>, String, (i64, i64)), Vec<End>>;

fn diff(a: Point, b: Point) -> Point {
    (a.0 - b.0, a.1 - b.1)
}

fn dot(a: Point, b: Point) -> f64 {
    a.0 * b.0 + a.1 * b.1
}

fn cross(a: Point, b: Point) -> f64 {
    a.0 * b.1 - a.1 * b.0
}

fn unit(v: Point) -> Point {
    let d = v.0.hypot(v.1);
    (v.0 / d, v.1 / d)
}

fn along(a: Point, v: Point, t: f64) -> Point {
    (a.0 + t * v.0, a.1 + t * v.1)
}

fn moved(t: &BoardTrace, k: usize, a: Point, b: Point) -> BoardTrace {
    let mut t = t.clone();
    let [x, y] = if k == 0 { [a, b] } else { [b, a] };
    (t.x1, t.y1) = x;
    (t.x2, t.y2) = y;
    t
}

pub(super) fn settle(
    q: &mut Project,
    nt: usize,
    pads: &[BoardPad],
    graphics: &[BoardTrace],
    outline: Option<&Vec<[f64; 2]>>,
    progress: &ProgressReporter,
) {
    let mut adj = Junctions::new();
    for (i, t) in q.board.traces.iter().enumerate() {
        if copper(&t.layer) && t.net_name.is_some() && length(&ends(t)) > EPS {
            for (k, p) in ends(t).into_iter().enumerate() {
                adj.entry((t.net_name.clone(), t.layer.clone(), junction(p)))
                    .or_default()
                    .push((i, k));
            }
        }
    }
    let mut loose = std::collections::BTreeMap::new();
    for ((n, l, _), es) in &adj {
        if es.len() == 1 {
            loose.entry((n, l)).or_insert_with(Vec::new).push(es[0]);
        }
    }
    for (_, mut ends_in_net) in loose {
        ends_in_net.sort_unstable();
        let groups = contacts(&q.board.traces, &ends_in_net);
        let mut used = BTreeSet::new();
        for group in groups {
            if progress.is_cancelled() {
                return;
            }
            if group.iter().any(|e| used.contains(&e.0)) {
                continue;
            }
            let ts = &q.board.traces;
            let clear = |t: &BoardTrace| {
                segment_clears_board(
                    q,
                    pads,
                    ts,
                    graphics,
                    outline,
                    &t.layer,
                    t.net_name.as_deref(),
                    t.width,
                    ends(t)[0],
                    ends(t)[1],
                    &|_| false,
                )
            };
            let best = plan(q, nt, &adj, &group, &used, pads, clear);
            if let Some(edits) = best {
                for (i, t) in edits {
                    q.board.traces[i] = t;
                    used.insert(i);
                }
                used.extend(group.iter().map(|e| e.0));
            }
        }
    }
}

// Resolve forks as a unit before considering simple pairs. Each indexed
// trace can move at most once, even when it supplies a neighboring elbow.
fn contacts(ts: &[BoardTrace], ends_in_net: &[End]) -> Vec<Vec<End>> {
    let mut groups = Vec::<Vec<End>>::new();
    for &(i, k) in ends_in_net {
        let mut group = vec![(i, k)];
        let a = ends(&ts[i])[k];
        let dir = unit(diff(ends(&ts[i])[1 - k], a));
        for &(j, h) in ends_in_net {
            if i == j {
                continue;
            }
            let b = ends(&ts[j])[h];
            if length(&[a, b]) <= (ts[i].width + ts[j].width) / 2. + EPS
                && (dot(dir, unit(diff(ends(&ts[j])[1 - h], b))) + std::f64::consts::FRAC_1_SQRT_2)
                    .abs()
                    < EPS
            {
                group.push((j, h));
            }
        }
        if group.len() == 3 && group[1].0 != group[2].0 || group.len() == 2 && (i, k) < group[1] {
            groups.push(group)
        }
    }
    groups.sort_by_key(|g| std::cmp::Reverse(g.len()));

    groups
}

// Select the smallest total endpoint displacement among clear solutions.
// Directions are fixed: the other ends must stay put, slide along a
// neighboring run or meet the same via. Never move a multiway junction.
fn plan(
    q: &Project,
    nt: usize,
    adj: &Junctions,
    group: &[End],
    used: &BTreeSet<usize>,
    pads: &[BoardPad],
    clear: impl Fn(&BoardTrace) -> bool,
) -> Option<Vec<(usize, BoardTrace)>> {
    let ts = &q.board.traces;
    let mutable = |i: usize| i >= nt && ts[i].id.starts_with("ar-");
    let point = |(i, k): End| ends(&ts[i])[k];
    let dir = |(i, k): End| unit(diff(point((i, 1 - k)), point((i, k))));
    // Try existing tips and exact intersections first, then
    // nearby points in 0.01 mm steps along the original lines.
    let mut sites = vec![];
    for &e in group {
        let a = point(e);
        let u = dir(e);
        sites.push(a);
        for &f in group {
            let v = dir(f);
            let d = cross(u, v);
            if d.abs() > EPS {
                sites.push(along(a, u, cross(diff(point(f), a), v) / d));
            }
        }
        for step in 1..=12 {
            for sign in [-1., 1.] {
                sites.push(along(a, u, step as f64 * sign * 0.1));
            }
        }
    }
    let mut best = None;
    let mut score = f64::INFINITY;
    'site: for at in sites {
        let mut edits = Vec::new();
        let mut cost = 0.;
        for &(i, k) in group {
            let t = &ts[i];
            let tip = point((i, k));
            let far = point((i, 1 - k));
            let u = dir((i, k));
            if at == tip {
                continue;
            }
            if !mutable(i) || length(&[tip, at]) > 1.5 * t.width {
                continue 'site;
            }
            cost += length(&[tip, at]);
            let mut end = far;
            if cross(diff(at, tip), u).abs() > EPS {
                let connected = adj.get(&(t.net_name.clone(), t.layer.clone(), junction(far)))?;
                if connected.len() == 2 {
                    let Some(&(j, h)) = connected.iter().find(|&&(j, _)| j != i) else {
                        continue 'site;
                    };
                    let v = dir((j, h));
                    let det = cross(u, v);
                    if !mutable(j)
                        || used.contains(&j)
                        || edits.iter().any(|(id, _)| *id == j)
                        || det.abs() < EPS
                        || group.iter().any(|e| e.0 == j)
                    {
                        continue 'site;
                    }
                    end = along(at, u, cross(diff(far, at), v) / det);
                    let other = point((j, 1 - h));
                    let adj_trace = moved(&ts[j], h, end, other);
                    if dot(diff(other, end), v) <= EPS || !clear(&adj_trace) {
                        continue 'site;
                    }
                    edits.push((j, adj_trace));
                } else if connected.len() == 1 {
                    let base = along(at, u, dot(diff(far, at), u));
                    let via = q
                        .board
                        .vias
                        .iter()
                        .filter(|v| v.net_name == t.net_name && v.connects_layer(&t.layer))
                        .find(|v| {
                            length(&[far, (v.x, v.y)])
                                <= (v.diameter_on(&t.layer) + t.width) / 2. + EPS
                        });
                    let land = if via.is_none() && q.design_rules.hdi_steps.is_some() {
                        pads.iter().find(|p| {
                            p.net == t.net_name
                                && pad_on(p, &t.layer)
                                && p.land().point_sdf(far.0, far.1) <= EPS
                        })
                    } else {
                        None
                    };
                    if via.is_none() && land.is_none() {
                        continue 'site;
                    }
                    let Some(p) = (0..=12)
                        .flat_map(|j| [j, -j])
                        .map(|j| along(base, u, j as f64 * 0.1))
                        .find(|&p| {
                            (via.is_some_and(|v| {
                                length(&[p, (v.x, v.y)]) <= v.diameter_on(&t.layer) / 2. + EPS
                            }) || land.is_some_and(|pad| pad.land().point_sdf(p.0, p.1) <= EPS))
                                && clear(&moved(t, k, at, p))
                        })
                    else {
                        continue 'site;
                    };
                    end = p;
                } else {
                    continue 'site;
                }
                cost += length(&[far, end]);
            }
            let trace = moved(t, k, at, end);
            if length(&[far, end]) > 1.5 * t.width || dot(diff(end, at), u) <= EPS || !clear(&trace)
            {
                continue 'site;
            }
            edits.push((i, trace));
        }
        if cost < score {
            score = cost;
            best = Some(edits);
        }
    }

    best
}

// A two-leg link shorter than its width can have overlapping outer caps
// even though its elbow is already exact. Replace the elbow with the nearest
// octilinear stroke only if it still touches all the same copper.
pub(super) fn compact(
    q: &mut Project,
    nt: usize,
    pads: &[BoardPad],
    graphics: &[BoardTrace],
    outline: Option<&Vec<[f64; 2]>>,
) {
    use crate::common::connectivity::{trace_touches_pad, traces_touch, via_touches_trace};
    let mut adj = Junctions::new();
    for (i, t) in q.board.traces.iter().enumerate() {
        for (k, p) in ends(t).into_iter().enumerate() {
            adj.entry((t.net_name.clone(), t.layer.clone(), junction(p)))
                .or_default()
                .push((i, k));
        }
    }
    let mut pairs: Vec<_> = adj.values().filter(|v| v.len() == 2).collect();
    pairs.sort_unstable();
    let mut used = BTreeSet::new();
    for pair in pairs {
        let [(i, k), (j, h)] = [pair[0], pair[1]];
        if i < nt || j < nt || i == j || used.contains(&i) || used.contains(&j) {
            continue;
        }
        let ts = &q.board.traces;
        let (a, b) = (&ts[i], &ts[j]);
        let (x, y) = (ends(a)[1 - k], ends(b)[1 - h]);
        let tip = ends(a)[k];
        let loose = |p| adj[&(a.net_name.clone(), a.layer.clone(), junction(p))].len() == 1;
        if !loose(x)
            || !loose(y)
            || a.width != b.width
            || length(&[x, y]) > a.width + EPS
            || (dot(unit(diff(x, tip)), unit(diff(y, tip))) + std::f64::consts::FRAC_1_SQRT_2).abs()
                > EPS
        {
            continue;
        }
        // A wide power connection can be shorter than its own width
        // when search stops at the first grid cell inside an SMD land.
        // Extend the free ends towards the land centres along the existing
        // headings before considering any replacement of the elbow.
        let extend = |t: &BoardTrace, k: usize, tip: Point| {
            let u = unit(diff(tip, ends(t)[k]));
            let pad = pads.iter().find(|p| {
                p.net == t.net_name
                    && pad_on(p, &t.layer)
                    && p.land().point_sdf(tip.0, tip.1) <= EPS
            })?;
            let n = dot(diff((pad.cx, pad.cy), tip), u);
            if n <= EPS || n > t.width {
                return None;
            }
            let end = along(tip, u, n);
            if pad.land().point_sdf(end.0, end.1) > EPS
                || !segment_clears_board(
                    q,
                    pads,
                    ts,
                    graphics,
                    outline,
                    &t.layer,
                    t.net_name.as_deref(),
                    t.width,
                    tip,
                    end,
                    &|_| false,
                )
            {
                return None;
            }
            Some(moved(t, 1 - k, end, ends(t)[k]))
        };
        let left = extend(a, k, x);
        let right = extend(b, h, y);
        if length(&[
            ends(left.as_ref().unwrap_or(a))[1 - k],
            ends(right.as_ref().unwrap_or(b))[1 - h],
        ]) > a.width + EPS
        {
            if let Some(t) = left {
                q.board.traces[i] = t;
            }
            if let Some(t) = right {
                q.board.traces[j] = t;
            }
            used.extend([i, j]);
            continue;
        }
        let mut dirs = [(1., 0.), (0., 1.), unit((1., 1.)), unit((1., -1.))];
        dirs.sort_by(|&u, &v| {
            cross(diff(y, x), u)
                .abs()
                .total_cmp(&cross(diff(y, x), v).abs())
        });
        for u in dirs {
            let mid = ((x.0 + y.0) / 2., (x.1 + y.1) / 2.);
            let project = |p| along(mid, u, dot(diff(p, mid), u));
            let (s, e) = (project(x), project(y));
            if length(&[s, e]) < EPS || length(&[s, x]) > a.width / 4. {
                continue;
            }
            let t = moved(a, 0, s, e);
            if !segment_clears_board(
                q,
                pads,
                ts,
                graphics,
                outline,
                &t.layer,
                t.net_name.as_deref(),
                t.width,
                s,
                e,
                &|_| false,
            ) {
                continue;
            }
            if pads.iter().any(|p| {
                p.net == t.net_name
                    && (trace_touches_pad(a, p) || trace_touches_pad(b, p))
                    && !trace_touches_pad(&t, p)
            }) || q.board.vias.iter().any(|v| {
                v.net_name == t.net_name
                    && (via_touches_trace(v, a) || via_touches_trace(v, b))
                    && !via_touches_trace(v, &t)
            }) || ts.iter().any(|r| {
                r.net_name == t.net_name
                    && (traces_touch(a, r) || traces_touch(b, r))
                    && !traces_touch(&t, r)
            }) {
                continue;
            }
            q.board.traces[i] = t;
            q.board.traces[j].net_name = None;
            used.extend([i, j]);
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trace(id: &str, a: Point, b: Point) -> BoardTrace {
        BoardTrace {
            bulge: 0.0,
            id: id.into(),
            net_name: Some("N".into()),
            layer: "front_copper".into(),
            width: 1.6,
            x1: a.0,
            y1: a.1,
            x2: b.0,
            y2: b.1,
        }
    }
    fn apply(p: &mut Project, nt: usize) {
        settle(
            p,
            nt,
            &[],
            &[],
            None,
            &ProgressReporter::new(None, String::new()),
        );
    }

    #[test]
    fn hdi_short_elbow_preserves_fixed_and_shared_endpoints() {
        let mut p = Project {
            design_rules: core_rs::DesignRulesConfig::jlcpcb_hdi(2),
            ..Default::default()
        };
        let a = trace("ar-a", (5., 5.), (5.5, 5.5));
        let b = trace("ar-b", (5.5, 5.5), (6., 5.5));
        p.board.traces = vec![a.clone(), b.clone()];
        compact(&mut p, 1, &[], &[], None);
        assert!(p.board.traces.iter().all(|t| t.net_name.is_some()));
        p.board.traces.push(trace("fixed", (6., 5.5), (12., 5.5)));
        compact(&mut p, 0, &[], &[], None);
        assert!(p.board.traces.iter().all(|t| t.net_name.is_some()));
        p.board.traces = vec![a, b];
        compact(&mut p, 0, &[], &[], None);
        assert_eq!(
            p.board
                .traces
                .iter()
                .filter(|t| t.net_name.is_some())
                .count(),
            1
        );
        assert_eq!(p.board.traces[0].width, 1.6);
    }

    #[test]
    fn all_three_legs_share_one_point_at_a_fork() {
        let mut p = Project::default();
        p.board.traces = vec![
            trace("ar-a", (20., 10.), (20., 19.)),
            trace("ar-b", (22., 21.), (30., 21.)),
            trace("ar-c", (10., 31.), (21., 20.)),
        ];
        apply(&mut p, 0);
        let t = &p.board.traces;
        assert_eq!(ends(&t[0])[1], (20., 21.));
        assert_eq!(ends(&t[1])[0], (20., 21.));
        assert_eq!(ends(&t[2])[1], (20., 21.));
    }

    #[test]
    fn keeps_stitch_and_slides_only_the_free_elbow() {
        let mut p = Project::default();
        p.board.traces = vec![
            trace("stitch-t-ground", (30., 22.), (20., 22.)),
            trace("ar-b", (17.8, 20.), (19.5, 21.7)),
            trace("ar-c", (10., 20.), (17.8, 20.)),
        ];
        let mut frozen = p.clone();
        apply(&mut frozen, 2);
        assert_eq!(ends(&frozen.board.traces[1]), ends(&p.board.traces[1]));
        apply(&mut p, 0);
        let t = &p.board.traces;
        assert_eq!(ends(&t[0]), [(30., 22.), (20., 22.)]);
        assert_eq!(ends(&t[1]), [(18., 20.), (20., 22.)]);
        assert_eq!(ends(&t[2]), [(10., 20.), (18., 20.)]);
    }
}
