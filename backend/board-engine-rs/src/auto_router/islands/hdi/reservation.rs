//! Reference copper is not an obstacle on the signal layer. Reserve its
//! projection on the designated plane for tracks and intersecting barrels.
use super::*;
use crate::common::reference_plane::reference_layer;

pub(in crate::auto_router::islands) struct Corridor {
    layer: usize,
    a: P,
    b: P,
    r: f64,
}
pub(super) fn corridors(p: &Project, layers: &[String]) -> Vec<Corridor> {
    let mut result = Vec::new();
    for pair in &p.board.diff_pair_constraints {
        let Some(reference) = pair.reference_layer.as_deref().map(reference_layer) else {
            continue;
        };
        let Some(layer) = layers.iter().position(|l| l == &reference) else {
            continue;
        };
        let Some(gap) = p
            .board
            .zones
            .iter()
            .filter(|z| z.layer == reference && z.net_name.eq_ignore_ascii_case("GND"))
            .map(|z| z.clearance)
            .reduce(f64::max)
        else {
            continue;
        };
        for t in &p.board.traces {
            if t.net_name.as_ref() == Some(&pair.plus_net)
                || t.net_name.as_ref() == Some(&pair.minus_net)
            {
                result.push(Corridor {
                    layer,
                    a: (t.x1, t.y1),
                    b: (t.x2, t.y2),
                    r: t.width / 2. + gap,
                });
            }
        }
    }
    result
}
pub(super) fn obstructs(
    paths: &[Corridor],
    x: f64,
    y: f64,
    lo: usize,
    hi: usize,
    diameter: f64,
) -> bool {
    paths.iter().any(|c| {
        (lo..=hi).contains(&c.layer)
            && point_segment_distance(x, y, c.a.0, c.a.1, c.b.0, c.b.1) < c.r + diameter / 2.
    })
}
pub(in crate::auto_router::islands) fn paint_map(m: &mut Map, paths: &[Corridor]) {
    for c in paths {
        let track = (c.r + m.width / 2.).hypot(m.g.cell * 0.708);
        let barrel = c.r + m.via.diameter / 2.;
        let inner = c.r + 1.75;
        visit(&m.g, c.a, c.b, track.max(barrel).max(inner), |i, q| {
            let d = point_segment_distance(q.0, q.1, c.a.0, c.a.1, c.b.0, c.b.1);
            let k = i + c.layer * m.n;
            if d < track {
                m.track[k] = BLOCK;
            }
            if d < barrel {
                m.barrel[i] = BLOCK;
            }
            if d < inner {
                if let Some(mask) = &mut m.partial {
                    mask[k] = BLOCK;
                    if let Some(v) = &mut m.laser {
                        v[k] = BLOCK;
                    }
                }
            }
        });
    }
}

// The scratch pass runs without zone fills. Shortcuts and bridge repairs
// can move a segment after A*, so check the projection before accepting them.
pub(super) fn clear(t: &BoardTrace, layers: &[String], paths: &[Corridor]) -> bool {
    t.net_name
        .as_deref()
        .is_some_and(|n| n.eq_ignore_ascii_case("GND"))
        || !paths.iter().any(|c| {
            t.layer == layers[c.layer]
                && segment_segment_distance(c.a, c.b, (t.x1, t.y1), (t.x2, t.y2)) + 1e-8
                    < c.r + t.width / 2.
        })
}

// A nominal GND zone is insufficient after the final refill. Check both
// legs against the same connected copper region, including escape leads.
pub(in crate::auto_router) fn supported(
    p: &Project,
    lib: &HashMap<String, ComponentFootprint>,
    nt: usize,
) -> bool {
    let regions = resolved_copper_regions(p, lib);
    p.board.diff_pair_constraints.iter().all(|pair| {
        let tracks: Vec<_> = p.board.traces[nt..]
            .iter()
            .filter(|t| {
                t.net_name.as_ref() == Some(&pair.plus_net)
                    || t.net_name.as_ref() == Some(&pair.minus_net)
            })
            .collect();
        if tracks.is_empty() {
            return true;
        }
        let Some(reference) = pair.reference_layer.as_deref().map(reference_layer) else {
            return false;
        };
        regions.iter().any(|r| {
            r.layer == reference
                && r.net_name.eq_ignore_ascii_case("GND")
                && tracks
                    .iter()
                    .all(|t| pairs::supported(p, t, &reference, r, &p.board.vias))
        })
    })
}

// Count overlapping but non-coincident 45-degree tips. Branch points
// and aligned endpoints are not loose tips.
pub(in crate::auto_router) fn gaps(p: &Project) -> usize {
    trace_gaps(&p.linear_copper().board.traces)
}

pub(in crate::auto_router) fn trace_gaps<'a>(
    traces: impl IntoIterator<Item = &'a BoardTrace>,
) -> usize {
    let mut groups = BTreeMap::new();
    for t in traces {
        let Some(n) = t.net_name.as_deref() else {
            continue;
        };
        let d = (t.x2 - t.x1).hypot(t.y2 - t.y1);
        if d < 1e-6 {
            continue;
        }
        let ends = groups.entry((n, &t.layer)).or_insert_with(BTreeMap::new);
        let (a, b) = ((t.x1, t.y1), (t.x2, t.y2));
        for (u, v) in [(a, b), (b, a)] {
            let key = ((u.0 * 1e6).round() as i64, (u.1 * 1e6).round() as i64);
            ends.entry(key).and_modify(|e| *e = None).or_insert(Some((
                u,
                ((v.0 - u.0) / d, (v.1 - u.1) / d),
                t.width,
            )));
        }
    }
    let mut hits = 0;
    for group in groups.into_values() {
        let tips: Vec<_> = group.into_values().flatten().collect();
        for (i, &(a, u, w)) in tips.iter().enumerate() {
            for &(b, v, h) in &tips[..i] {
                if (a.0 - b.0).hypot(a.1 - b.1) <= (w + h) / 2. + 1e-6
                    && (u.0 * v.0 + u.1 * v.1 + std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-6
                {
                    hits += 1;
                }
            }
        }
    }
    hits
}

// Protect the longest runs first. Limit early fanout pressure to a small
// batch and leave remaining pairs for the normal post-routing pass.
pub(super) fn prioritize(p: &mut Project, nt: usize, nv: usize) {
    let mut runs = Vec::new();
    for pair in &p.board.diff_pair_constraints {
        let names = [&pair.plus_net, &pair.minus_net];
        let length: f64 = p.board.traces[nt..]
            .iter()
            .filter(|t| t.net_name.as_ref().is_some_and(|n| names.contains(&n)))
            .map(BoardTrace::length)
            .sum();
        if length > 0. {
            runs.push((length, names));
        }
    }
    runs.sort_by(|a, b| b.0.total_cmp(&a.0));
    let keep: BTreeSet<_> = runs
        .into_iter()
        .take(3)
        .flat_map(|(_, names)| names)
        .collect();
    let tracks = p.board.traces.split_off(nt);
    let vias = p.board.vias.split_off(nv);
    p.board.traces.extend(
        tracks
            .into_iter()
            .filter(|t| t.net_name.as_ref().is_some_and(|n| keep.contains(n))),
    );
    p.board.vias.extend(
        vias.into_iter()
            .filter(|v| v.net_name.as_ref().is_some_and(|n| keep.contains(n))),
    );
}

// Three collinear lands and one side land can share an orthogonal tee.
// Keep all four land centres within the track and tips inside their lands.
fn tee(lands: [P; 4], radius: f64, width: f64) -> Vec<[P; 4]> {
    let mut out = Vec::new();
    for swap in [false, true] {
        let xy = |(x, y): P| if swap { (y, x) } else { (x, y) };
        for i in 0..4 {
            let mut points = lands.map(xy);
            points.swap(i, 3);
            points[..3].sort_by(|a, b| a.1.total_cmp(&b.1));
            let [(x, y), mid, end, (bx, by)] = points;
            if (mid.0 - x).abs() > 1e-6
                || (end.0 - x).abs() > 1e-6
                || !(y < mid.1 && mid.1 < end.1 && y < by && by < end.1)
                || (bx - x).abs() <= radius
            {
                continue;
            }
            let sign = (bx - x).signum();
            for step in 0..=4 {
                let tx = x + sign * radius * 0.24 * step as f64;
                let tip = tx + sign * (bx - tx).abs().max(width * 0.75);
                if (tip - bx).abs() <= radius {
                    out.push([(tx, y), (tx, end.1), (tx, by), (tip, by)].map(xy));
                }
            }
        }
    }
    out
}

pub(super) fn join_stubs(
    p: &mut Project,
    start: usize,
    fixed: &BTreeSet<String>,
    valid: impl Fn(&Project, &str) -> bool,
) {
    let old = gaps(p);
    if old == 0 {
        return;
    }
    let ts = &p.board.traces;
    for i in start..ts.len() {
        let a = &ts[i];
        let Some(net) = a.net_name.as_deref() else {
            continue;
        };
        let u = (a.x2 - a.x1, a.y2 - a.y1);
        let len = u.0.hypot(u.1);
        if len > 1.5 * a.width || len < 1e-6 || !bridge::unconstrained(p, net, fixed) {
            continue;
        }
        for (bidx, b) in ts.iter().enumerate().take(i).skip(start) {
            if a.net_name != b.net_name || a.layer != b.layer || a.width != b.width {
                continue;
            }
            let v = (b.x2 - b.x1, b.y2 - b.y1);
            let d = v.0.hypot(v.1);
            if d < 1e-6
                || d > 1.5 * b.width
                || ((u.0 * v.0 + u.1 * v.1).abs() / (len * d) - std::f64::consts::FRAC_1_SQRT_2)
                    .abs()
                    > 1e-6
            {
                continue;
            }
            let ends = [(a.x1, a.y1), (a.x2, a.y2), (b.x1, b.y1), (b.x2, b.y2)];
            if !ends[..2].iter().any(|l| {
                ends[2..]
                    .iter()
                    .any(|r| (l.0 - r.0).hypot(l.1 - r.1) < a.width)
            }) {
                continue;
            }
            let mut radius = a.width / 2.;
            let mut lands = [(0., 0.); 4];
            let found = ends.into_iter().zip(&mut lands).all(|((x, y), land)| {
                let Some(v) = p.board.vias.iter().find(|v| {
                    v.net_name == a.net_name
                        && v.stack.as_ref().is_some_and(|s| {
                            s.kind == ViaKind::Micro
                                && (s.start_layer == a.layer || s.end_layer == a.layer)
                                && s.layer_diameters.is_empty()
                        })
                        && (v.x - x).hypot(v.y - y) <= v.diameter / 2.
                }) else {
                    return false;
                };
                radius = radius.min(v.diameter / 2.);
                *land = (v.x, v.y);
                true
            });
            if !found {
                continue;
            }
            for [l, r, s, t] in tee(lands, radius, a.width) {
                let mut trial = p.clone();
                for (idx, x, y) in [(i, l, r), (bidx, s, t)] {
                    let tr = &mut trial.board.traces[idx];
                    (tr.x1, tr.y1, tr.x2, tr.y2) = (x.0, x.1, y.0, y.1);
                }
                if gaps(&trial) < old && valid(&trial, net) {
                    *p = trial;
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn touching_tips_are_not_aligned_or_a_branch() {
        let mut p = Project::new("overlapping tips");
        let trace = |id: &str, a: P, b: P| BoardTrace {
            bulge: 0.0,
            id: id.into(),
            layer: "front_copper".into(),
            net_name: Some("N".into()),
            width: 2.,
            x1: a.0,
            y1: a.1,
            x2: b.0,
            y2: b.1,
        };
        p.board.traces.push(trace("a", (0., 0.), (10., 0.)));
        p.board.traces.push(trace("b", (11., 1.), (21., 11.)));
        assert_eq!(gaps(&p), 1);
        p.board.traces.push(trace("c", (10., 0.), (11., 1.)));
        assert_eq!(gaps(&p), 0);
    }

    #[test]
    fn tee_joins_only_a_row_and_an_interior_branch() {
        for flip in [false, true] {
            let xy = |(x, y): P| if flip { (y, x) } else { (x, y) };
            let row = [(0., 4.), (3., 3.8), (0., 0.), (0., 8.)].map(xy);
            let options = tee(row, 1.25, 4.);
            assert!(!options.is_empty());
            for [a, b, c, d] in options {
                assert!(point_segment_distance(c.0, c.1, a.0, a.1, b.0, b.1) < 1e-6);
                for (x, y) in row {
                    assert!(
                        point_segment_distance(x, y, a.0, a.1, b.0, b.1)
                            .min(point_segment_distance(x, y, c.0, c.1, d.0, d.1))
                            <= 1.25
                    );
                }
            }
            let mut outside = row;
            outside[1] = xy((3., 9.));
            assert!(tee(outside, 1.25, 4.).is_empty());
        }
    }
}
