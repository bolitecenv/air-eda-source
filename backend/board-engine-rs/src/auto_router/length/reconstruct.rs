//! Replace short windows of a tuned route without changing their length.
//! All distances are canvas units. The search has no board-specific net names.
use super::*;
use crate::auto_router::islands::hdi::reservation;
use crate::common::{
    connectivity::board_connectivity,
    drc::board_copper_drc_uncapped,
    reference_plane::{reference_layer, reference_plane_issues},
};
mod bezier;
pub use bezier::route_bezier_lengths;
mod round;
mod smooth;
type P = (f64, f64);
fn sub(a: P, b: P) -> P {
    (a.0 - b.0, a.1 - b.1)
}
fn step(a: P, v: P, d: f64) -> P {
    (a.0 + d * v.0, a.1 + d * v.1)
}
fn dot(a: P, b: P) -> f64 {
    a.0 * b.0 + a.1 * b.1
}
fn cross(a: P, b: P) -> f64 {
    a.0 * b.1 - a.1 * b.0
}
fn norm(a: P) -> f64 {
    dot(a, a).sqrt()
}
fn ends(t: &BoardTrace) -> [P; 2] {
    [(t.x1, t.y1), (t.x2, t.y2)]
}
fn score(path: &[P]) -> f64 {
    let mut prev = (0., 0.);
    let mut turn = 0.;
    let mut last = 0.;
    let mut cost = 0.;
    for (i, w) in path.windows(2).enumerate() {
        let d = sub(w[1], w[0]);
        let l = norm(d);
        if l < 1e-7 {
            return f64::INFINITY;
        }
        let v = (d.0 / l, d.1 / l);
        if i > 0 {
            let cosine = dot(prev, v);
            let sine = cross(prev, v);
            if cosine < -0.001 {
                cost += 500.;
            }
            if cosine < 0.999 {
                cost += 9.;
                if cosine < 0.1 {
                    cost += 30.;
                }
            }
            if turn * sine < -0.01 {
                cost += if last <= 10.000001 { 48. } else { 2. };
            }
            turn = sine;
        }
        cost += (2.2 - l).max(0.) * 12.;
        last = l;
        prev = v;
    }
    cost
}
const D: f64 = std::f64::consts::FRAC_1_SQRT_2;
const DIR: [P; 8] = [
    (1., 0.),
    (D, D),
    (0., 1.),
    (-D, D),
    (-1., 0.),
    (-D, -D),
    (0., -1.),
    (D, -D),
];
// With three legs the endpoint and the sum of lengths determine all
// lengths. A fourth leg supplies one free variable, sampled on each leg.
fn solve(v: &[P], delta: P, len: f64, mut emit: impl FnMut(&[f64])) {
    if v.len() == 1 {
        if norm(sub(delta, step((0., 0.), v[0], len))) < 1e-7 {
            emit(&[len]);
        }
        return;
    }
    let mut lengths = [0.; 4];
    for free in 0..if v.len() == 4 { 4 } else { 1 } {
        let mut indices = (0..v.len()).filter(|&i| v.len() != 4 || i != free);
        let i = indices.next().unwrap();
        let j = indices.next().unwrap();
        let k = indices.next();
        let values: &[f64] = if v.len() == 4 {
            &[1.6, 2.3, 3., 4., 5., 6.5, 8., 10.1, 10.5, 14., 20.]
        } else {
            &[0.]
        };
        for &t in values {
            let rem = step(delta, v[free], -t);
            let total = len - t;
            lengths[free] = t;
            if let Some(k) = k {
                let a = sub(v[i], v[k]);
                let b = sub(v[j], v[k]);
                let r = step(rem, v[k], -total);
                let det = cross(a, b);
                if det.abs() < 1e-9 {
                    continue;
                }
                lengths[i] = cross(r, b) / det;
                lengths[j] = cross(a, r) / det;
                lengths[k] = total - lengths[i] - lengths[j];
            } else {
                let det = cross(v[i], v[j]);
                if det.abs() < 1e-9 {
                    continue;
                }
                lengths[i] = cross(rem, v[j]) / det;
                lengths[j] = cross(v[i], rem) / det;
                if (lengths[i] + lengths[j] - total).abs() > 1e-7 {
                    continue;
                }
            }
            if lengths[..v.len()].iter().all(|&d| d >= 0.35) {
                emit(&lengths[..v.len()]);
            }
        }
    }
}
fn alternatives(p: &[P], i: usize, j: usize, mut accept: impl FnMut(f64, &[P])) {
    let delta = sub(p[j], p[i]);
    let len = polyline_len(&p[i..=j]);
    let lo = i.saturating_sub(2);
    let hi = (j + 3).min(p.len());
    let orig = score(&p[lo..hi]);
    let mut trial = |v: &[P]| {
        if j + 1 < p.len() && dot(*v.last().unwrap(), sub(p[j + 1], p[j])) < -1e-7 {
            return;
        }
        solve(v, delta, len, |lengths| {
            let mut q = [(0., 0.); 10];
            let mut m = i - lo + 1;
            q[..m].copy_from_slice(&p[lo..=i]);
            for k in 0..v.len() - 1 {
                q[m] = step(q[m - 1], v[k], lengths[k]);
                m += 1;
            }
            q[m..m + hi - j].copy_from_slice(&p[j..hi]);
            m += hi - j;
            if q[..m].windows(3).any(|w| {
                let a = sub(w[1], w[0]);
                let b = sub(w[2], w[1]);
                dot(a, b) > 0.999999 * norm(a) * norm(b)
            }) {
                return;
            }
            let gain = orig - score(&q[..m]);
            if gain >= 1. {
                accept(gain, &q[i - lo..=i - lo + v.len()]);
            }
        });
    };
    for (d, &first) in DIR.iter().enumerate() {
        if i > 0 && dot(first, sub(p[i], p[i - 1])) < -1e-7 {
            continue;
        }
        trial(&[DIR[d]]);
        for h in [6, 7, 1, 2] {
            let e = (d + h) % 8;
            trial(&[DIR[d], DIR[e]]);
            for f in [6, 7, 1, 2] {
                let g = (e + f) % 8;
                trial(&[DIR[d], DIR[e], DIR[g]]);
                if j - i >= 4 && h % 2 == 1 && f % 2 == 1 {
                    for z in [7, 1] {
                        trial(&[DIR[d], DIR[e], DIR[g], DIR[(g + z) % 8]]);
                    }
                }
            }
        }
    }
}
fn distance(a: P, b: P, c: P, d: P) -> f64 {
    let (x, y) = closest_points_segment_segment(a, b, c, d);
    norm(sub(x, y)).max(0.)
}
struct Obstacle {
    a: P,
    b: P,
    r: f64,
}
impl Obstacle {
    fn clear(&self, a: P, b: P) -> bool {
        let (c, d, r) = (self.a, self.b, self.r);
        a.0.min(b.0) > c.0.max(d.0) + r
            || a.0.max(b.0) < c.0.min(d.0) - r
            || a.1.min(b.1) > c.1.max(d.1) + r
            || a.1.max(b.1) < c.1.min(d.1) - r
            || distance(a, b, c, d) >= r
    }
}
fn spaced(path: &[P], start: usize, end: usize, width: f64) -> bool {
    for i in start..end {
        let (a, b) = (path[i], path[i + 1]);
        for (k, w) in path.windows(2).enumerate() {
            if i.abs_diff(k) < 2 {
                continue;
            }
            let d = distance(a, b, w[0], w[1]);
            if d < 1e-6 || (dot(sub(b, a), sub(w[1], w[0])) < -1e-6 && d < width + 1.61) {
                return false;
            }
        }
    }
    true
}
fn optimize(mut path: Vec<P>, width: f64, clear: impl Fn(P, P) -> bool) -> Vec<P> {
    for _ in 0..10 {
        let mut best = 0.;
        let mut chosen = None;
        for i in 0..path.len() - 2 {
            for j in i + 2..=(i + 7).min(path.len() - 1) {
                alternatives(&path, i, j, |gain, r| {
                    if gain <= best + 0.001 || r.len() > j - i + 1 {
                        return;
                    }
                    if !r.windows(2).all(|w| clear(w[0], w[1])) {
                        return;
                    }
                    let mut q = path[..i].to_vec();
                    q.extend_from_slice(r);
                    q.extend_from_slice(&path[j + 1..]);
                    if spaced(&q, i, i + r.len() - 1, width) {
                        best = gain;
                        chosen = Some(q);
                    }
                });
            }
        }
        let Some(next) = chosen else {
            break;
        };
        path = next;
    }
    path
}
fn key(p: P) -> (i64, i64) {
    ((p.0 * 1e6).round() as i64, (p.1 * 1e6).round() as i64)
}
type Lib = HashMap<String, ComponentFootprint>;
// A raster grid with through-via halos leaves no free cells in a fine-pitch
// HDI escape. Use the actual land on the run layer and the specified gaps.
pub(super) fn clearance<'a>(
    project: &'a Project,
    t: &BoardTrace,
    path: &[P],
    extra: &[BoardTrace],
    pads: &'a [BoardPad],
    launch: bool,
) -> impl Fn(P, P) -> bool + 'a {
    let board = &project.board;
    let ts = &board.traces;
    let rules = &project.design_rules;
    let net = t.net_name.as_deref().unwrap_or_default();
    let layer = &t.layer;
    let radius = if launch { MAX_AMPLITUDE + 2. } else { 25. };
    let outline = board_outline_polygon(board);

    let mut pairs = HashMap::new();
    for pair in &board.diff_pair_constraints {
        for n in [&pair.plus_net, &pair.minus_net] {
            pairs.insert(n.as_str(), pair);
        }
    }
    let pair = pairs.get(net);
    let reference = pair
        .and_then(|p| p.reference_layer.as_deref())
        .map(reference_layer);
    let r = t.width / 2.;
    let policy =
        core_rs::ClearancePolicy::for_nets(rules, ts.iter().filter_map(|s| s.net_name.as_deref()));
    let mut obs = Vec::new();
    let mut add = |a: P, b: P, gap: f64| {
        let ob = Obstacle {
            a,
            b,
            r: r + gap - 1e-8,
        };
        if path.windows(2).any(|w| {
            !Obstacle {
                a,
                b,
                r: ob.r + radius,
            }
            .clear(w[0], w[1])
        }) {
            obs.push(ob);
        }
    };
    let unassigned = net.is_empty();
    for u in ts.iter().chain(extra) {
        if u.layer != *layer
            || (if unassigned {
                u.id == t.id
            } else {
                u.net_name == t.net_name
            })
        {
            continue;
        }
        let (gap, _) = policy.track_track(
            t.net_name.as_deref(),
            u.net_name.as_deref(),
            &board.diff_pair_constraints,
        );
        if u.bulge == 0. {
            let [a, b] = ends(u);
            add(a, b, u.width / 2. + gap);
        } else {
            for chord in u.chords() {
                let [a, b] = ends(&chord);
                add(a, b, u.width / 2. + gap);
            }
        }
    }
    for v in &board.vias {
        let a = (v.x, v.y);
        if (launch || unassigned || v.net_name != t.net_name) && v.connects_layer(layer) {
            let dia = v.diameter_on(layer);
            add(a, a, dia / 2. + rules.via_trace_gap(dia, v.drill));
        }
        if let Some(z) = reference.as_ref().filter(|z| {
            v.connects_layer(z)
                && !board
                    .zones
                    .iter()
                    .any(|q| q.layer == **z && Some(&q.net_name) == v.net_name.as_ref())
        }) {
            add(a, a, v.diameter_on(z) / 2. + rules.min_clearance + 0.11);
        }
    }
    let lands: Vec<_> = pads
        .iter()
        .filter(|p| {
            (launch || unassigned || p.net != t.net_name)
                && (p.plated
                    || (layer == "front_copper" && p.side == "front")
                    || (layer == "back_copper" && p.side == "back"))
        })
        .collect();
    move |a, b| {
        obs.iter().all(|o| o.clear(a, b))
            && outline
                .as_deref()
                .is_none_or(|poly| track_inside_outline(a, b, poly, rules.min_edge_clearance + r))
            && lands.iter().all(|p| {
                segment_copper_pad_distance(a, b, p.cx, p.cy, p.w / 2., p.h / 2., p.round)
                    >= r + rules.pad_track_clearance(p.plated)
            })
    }
}
fn propose_mode(project: &Project, lib: &Lib, nets: &[String], round: bool) -> Vec<BoardTrace> {
    let board = &project.board;
    let ts = &board.traces;

    let pads = resolve_board_pads(project, lib);
    let pins: BTreeSet<_> = pads
        .iter()
        .map(|p| key((p.cx, p.cy)))
        .chain(board.vias.iter().map(|v| key((v.x, v.y))))
        .collect();
    let mut adj = HashMap::new();
    let names: BTreeSet<_> = nets.iter().map(String::as_str).collect();
    for (i, t) in ts.iter().enumerate() {
        for pt in ends(t) {
            adj.entry((&t.layer, &t.net_name, key(pt)))
                .or_insert_with(Vec::new)
                .push(i);
        }
    }
    let mut seen = vec![false; ts.len()];
    let mut out = Vec::new();
    let mut extra = Vec::<BoardTrace>::new();
    for (id, t) in ts.iter().enumerate() {
        if seen[id] {
            continue;
        }
        seen[id] = true;
        let net = t.net_name.as_deref().unwrap_or_default();
        let layer = &t.layer;
        if !names.contains(net)
            || !layer.ends_with("_copper")
            || super::super::grid::is_fixed_pour_stub(t)
            || board.diff_pair_constraints.iter().any(|p| {
                p.reference_layer
                    .as_deref()
                    .is_some_and(|s| reference_layer(s) == *layer)
            })
        {
            out.push(t.clone());
            continue;
        }
        let mut path = ends(t).to_vec();
        let mut ids = vec![id];
        for _ in 0..2 {
            while let Some(&pt) = path.last() {
                if pins.contains(&key(pt)) {
                    break;
                }
                let neighbors = &adj[&(layer, &t.net_name, key(pt))];
                if neighbors.len() != 2 {
                    break;
                }
                let Some(&k) = neighbors.iter().find(|&&k| !seen[k]) else {
                    break;
                };
                let u = &ts[k];
                if u.width != t.width || super::super::grid::is_fixed_pour_stub(u) {
                    break;
                }
                let [a, b] = ends(u);
                if pt != a && pt != b {
                    break;
                }
                path.push(if pt == a { b } else { a });
                ids.push(k);
                seen[k] = true;
            }
            path.reverse();
            ids.reverse();
        }
        let mut keep = || out.extend(ids.iter().map(|&k| ts[k].clone()));
        if ids.len() < 3
            || path.first() == path.last()
            || ids
                .iter()
                .any(|&k| ts[k].bulge != 0. || ts[k].id.starts_with("lm-arc-"))
        {
            keep();
            continue;
        }
        let clear = clearance(project, t, &path, &extra, &pads, false);
        let (next, owners) = if round {
            round::fillet(&path, t.width + project.design_rules.min_clearance, clear)
        } else {
            let q = optimize(path.clone(), t.width, |a, b| {
                clear(a, b)
                    && [a, b].iter().all(|&pt| {
                        path.windows(2)
                            .any(|w| norm(sub(pt, closest_point_on_segment(pt, w[0], w[1]))) <= 22.)
                    })
            });
            let owners = (0..q.len()).collect();
            (q, owners)
        };
        if path == next {
            keep();
            continue;
        }
        let mut replacement = Vec::new();
        for (index, (a, b, bulge)) in round::compact(&next, &owners).into_iter().enumerate() {
            let w = [a, b];
            let k = ids[index.min(ids.len() - 1)];
            let id = if round {
                loop {
                    let id = format!("lm-arc-{}", LM_SEQ.fetch_add(1, Ordering::Relaxed));
                    if !ts.iter().any(|t| t.id == id) && !board.vias.iter().any(|v| v.id == id) {
                        break id;
                    }
                }
            } else {
                ts[k].id.clone()
            };
            let u = BoardTrace {
                bulge,
                id,
                x1: w[0].0,
                y1: w[0].1,
                x2: w[1].0,
                y2: w[1].1,
                ..ts[k].clone()
            };
            replacement.push(u);
        }
        if (replacement.iter().map(BoardTrace::length).sum::<f64>() - polyline_len(&path)).abs()
            > 1e-6
        {
            keep();
            continue;
        }
        extra.extend(replacement.iter().flat_map(BoardTrace::chords));
        out.extend(replacement);
    }
    out
}
// Check the *filled* board: even a DRC-clean detour can cut a power island.
pub(super) fn connected(p: &Project, lib: &Lib) -> HashMap<String, usize> {
    board_connectivity(p, lib)
        .nets
        .into_iter()
        .map(|n| (n.net_name, n.connected_segments))
        .collect()
}
fn clean(p: &Project, lib: &Lib) -> bool {
    reservation::gaps(p) == 0
        && reference_plane_issues(p, lib).is_empty()
        && board_copper_drc_uncapped(p, lib).is_empty()
}
// Never accept a partial extension that takes a pair outside its skew
// budget. If a pair already violates the budget, allow improvements.
fn protect_pairs(project: &Project, candidate: &[BoardTrace], names: &[String]) -> Vec<String> {
    let mut selected = names.to_vec();
    for pair in &project.board.diff_pair_constraints {
        let plus = &pair.plus_net;
        let minus = &pair.minus_net;
        if !selected.contains(plus) && !selected.contains(minus) {
            continue;
        }
        let previous = (net_total_length(project, plus) - net_total_length(project, minus)).abs();
        let length = |n: &String| {
            if !selected.contains(n) {
                return net_total_length(project, n);
            }
            candidate
                .iter()
                .filter(|t| t.net_name.as_ref() == Some(n))
                .map(BoardTrace::length)
                .sum()
        };
        if (length(plus) - length(minus)).abs() > pair.max_skew.max(previous) + 1e-7 {
            selected.retain(|n| n != plus && n != minus);
        }
    }
    selected
}
pub(super) fn commit(
    p: &mut Project,
    lib: &Lib,
    baseline: &HashMap<String, usize>,
    candidate: &[BoardTrace],
    names: &[String],
) -> usize {
    commit_checked(p, lib, baseline, candidate, names, &|_| true)
}

fn commit_checked(
    p: &mut Project,
    lib: &Lib,
    baseline: &HashMap<String, usize>,
    candidate: &[BoardTrace],
    names: &[String],
    accept: &dyn Fn(&Project) -> bool,
) -> usize {
    let names = protect_pairs(p, candidate, names);
    if names.is_empty() {
        return 0;
    }
    let selected = |t: &BoardTrace| t.net_name.as_ref().is_some_and(|n| names.contains(n));
    let old = std::mem::take(&mut p.board.traces);
    p.board.traces = old
        .iter()
        .filter(|t| !selected(t))
        .chain(candidate.iter().filter(|t| selected(t)))
        .cloned()
        .collect();
    if clean(p, lib) {
        let after = connected(p, lib);
        if baseline
            .iter()
            .all(|(n, c)| after.get(n).copied().unwrap_or(0) >= *c)
            && accept(p)
        {
            return names.len();
        }
    }
    p.board.traces = old;
    if names.len() == 1 {
        return 0;
    }
    let (a, b) = names.split_at(names.len() / 2);
    commit_checked(p, lib, baseline, candidate, a, accept)
        + commit_checked(p, lib, baseline, candidate, b, accept)
}
/// Reconstruct existing tuned nets, preserving pin, via and branch endpoints.
/// Returns the number of modified nets accepted by the board-level checks.
pub fn reconstruct_lengths(p: &mut Project, lib: &Lib, nets: &[String]) -> usize {
    apply_mode(p, lib, nets, false)
}
/// Round the tuned nets without moving pads, vias, or branches.
pub fn round_lengths(p: &mut Project, lib: &Lib, nets: &[String]) -> usize {
    apply_mode(p, lib, nets, true)
}

/// Smooth a selected set of previously tuned nets without retargeting them.
pub fn smooth_tuned_lengths(p: &mut Project, lib: &Lib, nets: &[String]) -> usize {
    smooth::smooth(p, lib, nets)
}
fn apply_mode(p: &mut Project, lib: &Lib, nets: &[String], round: bool) -> usize {
    if nets.is_empty() {
        return 0;
    }
    let candidate = propose_mode(p, lib, nets, round);
    let mut changed = Vec::new();
    for n in nets {
        let geometry = |t: &BoardTrace| (t.id.clone(), ends(t));
        let on_net = |t: &&BoardTrace| t.net_name.as_ref() == Some(n);
        let old = p
            .board
            .traces
            .iter()
            .filter(on_net)
            .map(geometry)
            .collect::<HashMap<_, _>>();
        if candidate
            .iter()
            .filter(on_net)
            .any(|t| old.get(&t.id) != Some(&ends(t)))
            && !changed.contains(n)
        {
            changed.push(n.clone());
        }
    }
    if changed.is_empty() {
        return 0;
    }
    let baseline = connected(p, lib);
    commit(p, lib, &baseline, &candidate, &changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn staircase() -> Vec<P> {
        vec![
            (10., 10.),
            (15., 10.),
            (18., 13.),
            (23., 13.),
            (26., 16.),
            (31., 16.),
        ]
    }
    fn fixture() -> Project {
        let mut p = Project::default();
        p.board.traces = staircase()
            .windows(2)
            .enumerate()
            .map(|(i, w)| BoardTrace {
                bulge: 0.0,
                id: i.to_string(),
                net_name: Some("A".into()),
                width: 1.,
                layer: "front_copper".into(),
                x1: w[0].0,
                y1: w[0].1,
                x2: w[1].0,
                y2: w[1].1,
            })
            .collect();
        p
    }
    #[test]
    fn rounded_chain_is_stable_on_subsequent_passes() {
        let mut p = fixture();
        let path = [
            (20., 20.),
            (30., 20.),
            (30., 32.),
            (36., 32.),
            (36., 20.),
            (46., 20.),
        ];
        p.board.traces.truncate(path.len() - 1);
        for (t, w) in p.board.traces.iter_mut().zip(path.windows(2)) {
            (t.x1, t.y1) = w[0];
            (t.x2, t.y2) = w[1];
        }
        let nets = ["A".into()];
        let lib = Lib::new();
        assert_eq!(round_lengths(&mut p, &lib, &nets), 1);
        assert_eq!(p.board.traces.iter().filter(|t| t.bulge != 0.).count(), 4);
        let ids: BTreeSet<_> = p.board.traces.iter().map(|t| &t.id).collect();
        assert_eq!(ids.len(), p.board.traces.len());
        let before = serde_json::to_value(&p.board.traces).unwrap();
        assert_eq!(round_lengths(&mut p, &lib, &nets), 0);
        assert_eq!(reconstruct_lengths(&mut p, &lib, &nets), 0);
        assert_eq!(before, serde_json::to_value(&p.board.traces).unwrap());
    }
    #[test]
    fn pair_skew_rejects_unilateral_extension() {
        let mut p = fixture();
        let mut second = p.board.traces.clone();
        for t in &mut second {
            t.net_name = Some("B".into());
            t.id.push('B');
            t.y1 += 20.;
            t.y2 += 20.;
        }
        p.board.traces.extend(second);
        p.board
            .diff_pair_constraints
            .push(core_rs::BoardDiffPairConstraint {
                id: "AB".into(),
                plus_net: "A".into(),
                minus_net: "B".into(),
                spacing: 1.,
                max_skew: 1.,
                length_tolerance: 1.,
                reference_layer: None,
                target_impedance_ohms: 90.,
            });
        let mut next = p.board.traces.clone();
        next[4].x2 += 5.;
        next[9].x2 += 5.;
        assert!(protect_pairs(&p, &next, &["A".into()]).is_empty());
        assert_eq!(protect_pairs(&p, &next, &["A".into(), "B".into()]).len(), 2);
    }
    #[test]
    fn explicit_reconstruction_returns_board_operations() {
        use crate::compute_jobs::{compute_job, ComputeKind, ComputeRequest};
        let p = fixture();
        let reporter = crate::auto_router::ProgressReporter::new(None, p.id.clone());
        let mut req = ComputeRequest {
            kind: ComputeKind::MatchLengths,
            options: serde_json::json!({"reconstruct_only":true}),
        };
        assert!(compute_job(&p, &Lib::new(), &req, &reporter).is_err());
        req.options["nets"] = serde_json::json!(["A"]);
        let output = compute_job(&p, &Lib::new(), &req, &reporter).unwrap();
        assert_eq!(output.result["reconstructed"], 1);
        assert!(!output.operations.is_empty());
    }
    #[test]
    fn short_reversals_collapse_without_length_loss() {
        let p = staircase();
        let q = optimize(p.clone(), 1., |_, _| true);
        assert!(score(&q) < score(&p));
        assert_eq!(p.first(), q.first());
        assert_eq!(p.last(), q.last());
        assert!((polyline_len(&p) - polyline_len(&q)).abs() < 1e-7);
        assert_eq!(optimize(p.clone(), 1., |_, _| false), p);
    }
    #[test]
    fn preserves_branch_and_unselected_copper() {
        let mut p = fixture();
        let mut branch = p.board.traces[0].clone();
        branch.id = "branch".into();
        branch.x1 = 18.;
        branch.y1 = 13.;
        branch.x2 = 18.;
        branch.y2 = 20.;
        p.board.traces.push(branch);
        let before = serde_json::to_value(&p.board.traces).unwrap();
        assert_eq!(reconstruct_lengths(&mut p, &Lib::new(), &["B".into()]), 0);
        assert_eq!(before, serde_json::to_value(&p.board.traces).unwrap());
        let out = propose_mode(&p, &Lib::new(), &["A".into()], false);
        assert_eq!(
            out.iter().filter(|t| ends(t).contains(&(18., 13.))).count(),
            3
        );
    }
    #[test]
    fn reconstruct_existing_net_and_reject_crossing() {
        let mut p = fixture();
        let lib = Lib::new();
        let before = net_total_length(&p, "A");
        assert_eq!(reconstruct_lengths(&mut p, &lib, &["A".into()]), 1);
        assert!((net_total_length(&p, "A") - before).abs() < 1e-7);
        let mut other = p.board.traces[0].clone();
        other.net_name = Some("B".into());
        other.id = "other".into();
        other.x1 = 20.;
        other.x2 = 20.;
        other.y1 = 30.;
        other.y2 = 40.;
        p.board.traces.push(other);
        let before = serde_json::to_value(&p.board.traces).unwrap();
        let mut bad = p.board.traces.clone();
        bad[0].x1 = 10.;
        bad[0].y1 = 35.;
        bad[0].x2 = 30.;
        bad[0].y2 = 35.;
        assert_eq!(
            commit(&mut p, &lib, &HashMap::new(), &bad, &["A".into()]),
            0
        );
        assert_eq!(before, serde_json::to_value(&p.board.traces).unwrap());
    }
}

#[cfg(test)]
mod integration {
    use super::*;
    #[test]
    fn hdi_generation_preserves_width_and_respects_foreign_copper() {
        let mut p = Project::default();
        p.board.layer_count = 4;
        p.design_rules = core_rs::DesignRulesConfig::jlcpcb_hdi(1);
        p.design_rules.min_track_width = 0.8;
        p.design_rules.min_clearance = 0.8;
        let run = BoardTrace {
            bulge: 0.0,
            id: "start".into(),
            layer: "front_copper".into(),
            net_name: Some("A".into()),
            width: 0.8,
            x1: 10.,
            x2: 110.,
            y1: 50.,
            y2: 50.,
        };
        let other = BoardTrace {
            id: "barrier".into(),
            net_name: Some("B".into()),
            y1: 52.,
            y2: 52.,
            ..run.clone()
        };
        p.board.traces = vec![run, other];
        assert!(
            clean(&p, &Lib::new()),
            "{:?}",
            board_copper_drc_uncapped(&p, &Lib::new())
        );
        let result = match_lengths(&mut p, &Lib::new(), &["A".into()], Some(114.25), 0.001, 4);
        assert!((result[0].after - 114.25).abs() < 1e-6);
        assert!(p
            .board
            .traces
            .iter()
            .filter(|t| t.net_name.as_deref() == Some("A"))
            .all(|t| t.y1 <= 50. && t.y2 <= 50. && t.width == 0.8));
        assert!(clean(&p, &Lib::new()));
    }
}

mod dense;
pub use dense::tune_dense_groups;
